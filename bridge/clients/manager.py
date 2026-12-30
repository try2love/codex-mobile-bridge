"""Allowlisted desktop integrations with durable at-most-once mutation receipts."""
import hashlib
import base64
import hmac
import logging
import os
import json
import re
import sqlite3
import threading
import time
import socket
import subprocess
import secrets
import sys
import uuid
import weakref
from collections import OrderedDict
from pathlib import Path
from contextlib import closing, contextmanager, nullcontext, ExitStack
from concurrent.futures import Future

from bridge.features.sessions.offline_delivery import (
    DeliveryBlocked, admit as admit_delivery, fingerprint as delivery_fingerprint, proof as delivery_proof, require_intent)
from bridge.clients.claude.accounts import ClaudeLoginDatabaseUnavailable
from bridge.clients.component_update import ComponentUpdate
from bridge.clients.deepseek.adapter import DeepSeek, BRIDGE_REVISION, LIFECYCLE_REVISIONS, UPDATE_REASON
from bridge.clients.errors import (BridgeUnavailable, DesktopInternalError, HistoryPageTooLarge,
                                   TaskStateUnavailable, ResumePreflightBlocked)
from bridge.clients.codex.catalog import ModelStore, MODEL_REFRESH_SECONDS
from bridge.clients.discovery import DISCOVERY_REVISION
from bridge.features.accounts.draft_identity import draft_identity
from bridge.features.auth.auth import replace_session_file
from bridge.app.lifecycle import private_json
from bridge.platforms.windows import session as windows_session
from bridge.features.sessions.pins import SessionPins
from bridge.features.sessions.archive import ArchiveCommands
from bridge.features.sessions.projects import Projects
from bridge.features.sessions.timeline import Timeline, content_identity, encoded
from bridge.features.sessions.stream_json import has_stored_text
from bridge.features.sessions.tool_images import public_turns
from bridge.features.sessions.file_changes import PRIVATE_FIELDS, recorded_changes
from bridge.features.sessions import sync as history_sync
from bridge.features.sessions.changes import SessionWait
from bridge.features.sessions.display_metadata import DisplayMetadata, RenameCommands
from bridge.features.sessions.organization_commands import OrganizationCommands
from bridge.features.sessions.organization import OrganizationNotSent
from bridge.features.sessions.suggestions import SuggestionCache
from bridge.clients import desktop_suggestions
from bridge.features.sessions.create import project_directory, project_directory_listing
from bridge.clients.codex.remote import ssh_read, payload
from bridge.resources import source_text

READS = {'list', 'detail', 'catalog', 'projects', 'create-models', 'account', 'access', 'organization', 'tasks',
         'revert-preview', 'artifact', 'side-chat'}
WRITES = {'prediction', 'send', 'stop', 'settings', 'respond', 'create', 'access', 'resume', 'fork', 'revert', 'pin', 'archive', 'rename', 'organization', 'goal', 'compact', 'stop-task', 'edit-message', 'queue-action', 'create-side-chat'}


CLAUDE_HISTORY_NOTICE = '客户端尚未提供当前可选模型，历史模型仅供查看'

ANTIGRAVITY_MODEL_REFRESH_SECONDS = 60

LIFECYCLE_GATE_WAIT = 2

_HISTORY_SYNC_LOCAL = threading.local()
_DETAIL_SCOPE_LOCAL = threading.local()
# Automatic Claude recovery after the desktop App restarts. Only the local
# macOS foreground path is watched: a restarted Claude destroys the injected
# renderer connector, and re-injection needs the App frontmost and the desktop
# interactive. The watcher reuses the explicit initialization helper, so all
# focus and lock-screen guards stay in one place.
CLAUDE_RECOVERY_INTERVAL = 1.0
CLAUDE_RECOVERY_GRACE = 5.0
CLAUDE_RECOVERY_RETRIES = 3
CLAUDE_RECOVERY_RETRY_DELAY = 2.0
CLAUDE_BUNDLE_ID = 'com.anthropic.claudefordesktop'


CLIENT_SETTINGS_UNREADABLE = '网关客户端设置无法读取。请恢复当前用户对 {path} 的读取权限，然后重启网关。'
CLIENT_SETTINGS_FALLBACK = 'settings.user.json'


def settings_path(directory):
    """Use a user-owned sidecar when a legacy settings file is unreadable."""
    directory = Path(directory)
    primary = directory/'settings.json'
    fallback = directory/CLIENT_SETTINGS_FALLBACK
    try:
        with fallback.open('rb'):
            return fallback
    except FileNotFoundError:
        pass
    except PermissionError:
        return fallback
    try:
        with primary.open('rb'):
            return primary
    except FileNotFoundError:
        return primary
    except PermissionError:
        return directory/CLIENT_SETTINGS_FALLBACK


def read_client_settings(path):
    """Distinguish an unreadable existing file from an unconfigured gateway."""
    try:
        return json.loads(path.read_text(encoding='utf-8-sig'))
    except FileNotFoundError:
        return {}
    except PermissionError:
        return None


@contextmanager
def _closing_gate(gate, *, opening=False):
    # Do not let a close command wait behind a stalled reconnect until the
    # phone times out, then unexpectedly quit later. This limits queueing only;
    # fresh task verification and normal native shutdown keep their own budgets.
    started = time.monotonic()
    if not gate.acquire(timeout=LIFECYCLE_GATE_WAIT):
        logging.getLogger(__name__).warning(
            'Client lifecycle provider=codex stage=operation-wait outcome=busy elapsed_ms=%.1f',
            (time.monotonic() - started) * 1000)
        raise ValueError('有 Codex 操作正在进行，尚未执行启动，请稍后重试' if opening else
                         '有 Codex 操作正在进行，尚未执行关闭，请稍后重试')
    try:
        yield
    finally:
        gate.release()


@contextmanager
def _lifecycle_phase(provider, phase):
    started, completed = time.monotonic(), False
    try:
        yield
        completed = True
    finally:
        elapsed = (time.monotonic() - started) * 1000
        if not completed or elapsed >= 2000:
            logging.getLogger(__name__).warning(
                'Client lifecycle provider=%s stage=%s outcome=%s elapsed_ms=%.1f',
                provider, phase, 'completed' if completed else 'failed', elapsed)


def _claude_catalog_sources(value, account=None, *, legacy=False):
    """Keep model provenance separate from native setting capabilities."""
    account = account or {}
    groups = [group for group in account.get('groups', []) if isinstance(group, dict)]
    sources = {row['id']: group.get('source', 'account-catalog') for group in groups
               for row in group.get('models', []) if isinstance(row, dict) and isinstance(row.get('id'), str)}
    offered = {row['id']: {**row, 'source': sources.get(row['id'], 'account-catalog')}
               for row in account.get('models', []) if isinstance(row, dict) and isinstance(row.get('id'), str)}
    native_source = value.get('source') or ('cached-unverified' if legacy else 'desktop-catalog')
    for row in value.get('models', []):
        if not isinstance(row, dict) or not isinstance(row.get('id'), str):
            continue
        source = row.get('source', native_source)
        prior = offered.get(row['id'], {})
        # Preserve native reasoning metadata, but history cannot override a known provider source.
        if prior and source in ('session-history', 'cached-unverified'):
            source = prior['source']
        offered[row['id']] = {**prior, **row, 'source': source}
    result = {**value, 'models': list(offered.values()), 'modelSourcesVersion': 1}
    origins = {row['source'] for row in result['models']}
    result['source'] = next(iter(origins)) if len(origins) == 1 else 'mixed' if origins else native_source
    notices = [value['notice']] if value.get('notice') and value['notice'] != CLAUDE_HISTORY_NOTICE else []
    for group in groups:
        if group.get('notice') and group['notice'] not in notices:
            notices.append(group['notice'])
    if 'cached-unverified' in origins:
        notices.append('列表包含来源尚未核验的旧缓存条目，可刷新模型列表或手动输入。')
    elif 'session-history' in origins:
        notices.append(CLAUDE_HISTORY_NOTICE if origins == {'session-history'} else
                       '列表包含当前接入模型及历史模型，历史模型的可用性需由客户端确认。')
    if notices:
        result['notice'] = '\n'.join(notices)
    else:
        result.pop('notice', None)
    return result


def _read_detail_page(manager, provider, adapter, binding, body, read, budget):
    """One cursor, one binding. Only an explicit history size signal may retry."""
    limit = body.get('historyLimit', 40)
    while budget:
        budget -= 1
        try:
            return read(body), limit, budget
        except HistoryPageTooLarge:
            if type(limit) is not int or not 1 < limit <= 100:
                raise
            with manager.read_lock:
                if (manager.binding_epochs[provider] != binding or
                        adapter is not None and manager.adapters.get(provider) is not adapter):
                    raise BridgeUnavailable('客户端状态已变化，请重试') from None
            limit = max(1, limit // 4)
            body = {**body, 'historyLimit': limit}
    return None, limit, 0


def _copy_read(value):
    # Native responses are JSON; only containers need copying, not large strings.
    if isinstance(value, dict):
        return {key: _copy_read(item) for key, item in value.items()}
    if isinstance(value, list):
        return [_copy_read(item) for item in value]
    return value


class ClientAdapters(dict):
    """Keys describe available clients. Indexed operations start one client;
    get()/values() inspect only already constructed adapters."""
    def __init__(self):
        super().__init__()
        self.factories = {}
        self.lock = threading.RLock()

    def defer(self, provider, factory):
        with self.lock:
            self.factories[provider] = factory
            super().__setitem__(provider, None)

    def __getitem__(self, provider):
        with self.lock:
            adapter = super().__getitem__(provider)
            if adapter is None:
                adapter = self.factories[provider]()
                super().__setitem__(provider, adapter)
                del self.factories[provider]
            return adapter

    def __setitem__(self, provider, adapter):
        with self.lock:
            self.factories.pop(provider, None)
            super().__setitem__(provider, adapter)

    def pop(self, provider, *default):
        with self.lock:
            self.factories.pop(provider, None)
            return super().pop(provider, *default)

    def discard(self, provider):
        with self.lock:
            self.factories.pop(provider, None)
            super().pop(provider, None)


class DesktopSessions:
    def __init__(self, directory, bridge=None, *, gateway_running=False, instance=None, instance_owner=None):
        if instance is not None and (bridge is not None or instance_owner is None):
            raise ValueError('独立桌面配置不能借用默认执行环境')
        self.instance, self.instance_owner = instance, instance_owner
        self.instances = None
        self.bridge = bridge
        self.gateway_running = gateway_running
        self.closed = threading.Event()
        self.startup_thread = None
        self.runtime_preparation_thread = None
        self.runtime_preparation_cancel = threading.Event()
        self.deepseek_upgrade_timer = None
        self.zcode_upgrade_timer = None
        self.claude_recovery_thread = None
        self.claude_recovery_lock = threading.Lock()
        self.claude_recovery_state = {}
        self.client_lock = threading.RLock()
        self.client_cache = None
        self.client_snapshot = None
        self.client_snapshot_lock = threading.Lock()
        self.client_status_event_lock = threading.Lock()
        self.client_refreshing = False
        self.client_refresh_error = False
        self.client_refresh_retry_at = 0
        self.workspace_roots = {}
        self.account_stores = {}
        self.account_operations = set()
        from bridge.features.accounts.desktop_login import DesktopLogins
        self.desktop_logins = DesktopLogins()
        self.cli_sync_status = {}
        self.deepseek_recovery = None
        self.claude_quit = None
        self.codex_quit = None
        self.zcode_pipe = None
        self.directory = Path(directory)/'desktop-sessions'
        from bridge.features.workspace.history_images import HistoryImages
        self.history_images = HistoryImages()
        self.directory.mkdir(parents=True, exist_ok=True, mode=0o700)
        self.session_pins = {provider: SessionPins(self.directory/provider, provider) for provider in ('claude', 'deepseek')}
        self.display_metadata = DisplayMetadata(self.directory, private_json)
        self.rename_commands = RenameCommands(self.directory, private_json)
        self.organization_commands = OrganizationCommands(self.directory, private_json)
        self.model_store = ModelStore(self.directory)
        self.directory_projects = Projects(self.directory/'projects')
        self.model_locks = {}
        self.model_refreshing = set()
        self.model_retry_at = {}
        self.model_capabilities = weakref.WeakKeyDictionary()
        self.model_timers = {}
        self.model_lock = threading.Lock()
        self.config_path = settings_path(self.directory)
        saved = read_client_settings(self.config_path)
        self.settings_unavailable = saved is None
        if self.settings_unavailable:
            logging.getLogger(__name__).warning('%s (%s)', CLIENT_SETTINGS_UNREADABLE.format(path=self.config_path.name),
                                                self.config_path)
        self.config = saved if saved is not None else {'enabled': {'codex': False}}
        policy = self.config.get('componentAutoRestart', {})
        self.component_updates = {key: ComponentUpdate(isinstance(policy, dict) and policy.get(key, True))
                                  for key in ('codex', 'deepseek', 'zcode')}
        self.claude_wsl = None
        self.wsl_inventory_scanned = False
        self.wsl_inventory_errors = []
        self.wsl_distributions = []
        self.wsl_start_lock = threading.Lock()
        if sys.platform == 'win32' and instance is None:
            from bridge.clients.claude.wsl import WslClaudeEntries
            self.claude_wsl = WslClaudeEntries(self.directory)
        self.adapters = ClientAdapters()
        if instance is None or instance.family == 'deepseek':
            self.adapters.defer('deepseek', self._make_deepseek)
        if instance is None or instance.family == 'claude':
            self.adapters.defer('claude', self._make_claude)
        if bridge is not None and getattr(bridge, 'cli_access', None) is not None:
            bridge.desktop_sessions = self
        self.deepseek_restore_error = None
        if instance is not None and any(key in self.config for key in ('deepseekManualBinding', 'zcodePrototype')):
            raise ValueError('独立配置不能使用默认或第三方客户端绑定')
        self._zcode_config = None
        self._configure_zcode()
        self._configure_antigravity()
        self.locks = {name: threading.RLock() for name in ('codex', 'zcode', 'antigravity', *self.adapters)}
        self.interrupt_locks = {name: threading.RLock() for name in self.locks}
        self.read_lock = threading.Lock()
        self.reads = {}
        self.history_timelines = OrderedDict()
        self.history_scans = OrderedDict()
        self.history_views = OrderedDict()
        self.history_cursor_secret = secrets.token_bytes(32)
        self.suggestion_cache = SuggestionCache()
        self.pending_resumes = {provider: {} for provider in self.locks}
        self.activity = {}
        self.activity_pending = set()
        self.read_epochs = dict.fromkeys(self.locks, 0)
        self.read_changes = dict.fromkeys(self.locks, 0)
        self.binding_epochs = dict.fromkeys(self.locks, 0)
        self.binding_changes = dict.fromkeys(self.locks, 0)
        self.db_lock = threading.Lock()
        self.db = sqlite3.connect(self.directory/'requests.sqlite', check_same_thread=False)
        self.db.execute('CREATE TABLE IF NOT EXISTS requests (id TEXT PRIMARY KEY, fingerprint TEXT, result TEXT)')
        self.db.commit()
        (self.directory/'requests.sqlite').chmod(0o600)
        self.receipt_dbs = {}
        self._codex_guard = lambda: self.require_enabled('codex')
        if self.bridge is not None:
            self.bridge.accounts.require_client_enabled = self._codex_guard
            self.bridge.accounts.select_desktop_application = self._select_codex_application
            self.bridge.accounts.component_update = self.component_updates['codex']
            self.bridge.observation_enabled = lambda: self.enabled('codex')
        if instance is None:
            from bridge.clients.instances import ClientInstances
            self.instances = ClientInstances(self)
        else:
            from bridge.clients.uploads import DesktopUploads
            self.uploads = DesktopUploads(instance.state_root)

    def _require_client_settings(self):
        if self.settings_unavailable:
            raise ValueError(CLIENT_SETTINGS_UNREADABLE.format(path=self.config_path.name))

    def _save_client_settings(self, value):
        self._require_client_settings()
        replace_session_file(self.config_path, json.dumps(value).encode('utf-8'))

    def _make_deepseek(self):
        binding = self.config.get('deepseekManualBinding')
        if binding:
            from bridge.clients.deepseek.manual import ManualDeepSeek, PluginUpgradeRequired
            try:
                adapter = ManualDeepSeek(binding['file'], binding['instanceId'])
                if 'credentialSha256' in binding and adapter.credential != binding['credentialSha256']:
                    raise ValueError('DSH 插件凭据已改变')
                self.deepseek_restore_error = None
                return adapter
            except (OSError, ValueError, TypeError, KeyError) as exc:
                self.deepseek_restore_error = str(exc) if isinstance(exc, PluginUpgradeRequired) else '手动 DSH 绑定无法验证，请重新绑定；不会切换到其他实例'
                raise BridgeUnavailable(self.deepseek_restore_error) from exc
        adapter = DeepSeek(self.directory/'deepseek',
                           str(self.instance.profile.home) if self.instance else self.config.get('deepseekHome'))
        if self.config.get('deepseekAdapterDirectory'):
            try:
                adapter.use_existing(self.config['deepseekAdapterDirectory'])
                self.deepseek_restore_error = None
            except (OSError, ValueError, TypeError) as exc:
                from bridge.clients.deepseek.provenance import ProvenanceError
                self.deepseek_restore_error = str(exc) if isinstance(exc, ProvenanceError) else '已有 Harness 接入无法验证，请重新扫描'
                self.config.setdefault('setup', {})['deepseek'] = {'setupStatus': 'failed', 'reason': self.deepseek_restore_error}
                raise BridgeUnavailable(self.deepseek_restore_error) from exc
        return adapter

    def _make_claude(self):
        from bridge.clients.claude.adapter import Claude
        adapter = Claude(self.directory/'claude', auto_connect=False,
                        hosts=getattr(self.bridge, 'hosts', None), wsl_entries=self.claude_wsl,
                        desktop_only=self.instance is not None, descriptor=lambda: self._descriptor('claude'))
        if getattr(self.bridge, 'cli_access', None) is not None:
            adapter.cli.profile_resolver = self.bridge.cli_access.claude_profile
        return adapter

    def resolve_instance(self, family, entry=None, *, require_enabled=True):
        if self.instance is not None:
            if family != self.instance.family or entry not in (None, self.instance.id):
                raise ValueError('接入实例与平台不匹配')
            self.instance_owner.registry.resolve(family, self.instance.id, require_enabled=require_enabled)
            return self
        return self.instances.resolve(family, entry, require_enabled)

    def instance_rows(self):
        return self.instances.rows() if self.instances is not None else []

    def _select_codex_application(self, value):
        from bridge.clients.application_paths import select
        select(self, 'codex', '', value)

    def instance_control(self, value):
        if self.instances is None:
            raise ValueError('请从网关管理独立接入')
        return self.instances.control(value)

    def zcode_application_capability(self):
        """Adding ZCode only repairs discovery of the one native default App."""
        capability = {'family': 'zcode', 'kind': 'default-application', 'supported': False}
        if sys.platform not in ('darwin', 'win32', 'linux'):
            return {**capability, 'reason': '此系统暂不支持 ZCode 客户端'}
        from bridge.clients.zcode.installation import installation
        row = self.config.get('discovered', {}).get('zcode', {})
        adapter = self.adapters.get('zcode')
        legacy = self.config.get('zcodePrototype') or {}
        paths = [row.get('application') or row.get('executable'), self.config.get('zcodeApplication'),
                 legacy.get('application'), (adapter.config.get('application') if adapter else None)]
        for application in dict.fromkeys(path for path in paths if path):
            try:
                if installation(application):
                    return {**capability, 'reason': 'ZCode 客户端已存在，请使用已有管理入口'}
            except (ValueError, OSError):
                continue
        if self.enabled('zcode'):
            return {**capability, 'reason': '请先停用 ZCode 手机接入，再重新选择客户端应用'}
        return {**capability, 'supported': True}

    def register_zcode_application(self, application):
        self._require_client_settings()
        from bridge.clients.discovery import discover_clients
        from bridge.clients.zcode.installation import installation
        if (not isinstance(application, str) or not application.strip() or
                any(ord(character) < 32 or ord(character) == 127 for character in application)):
            raise ValueError('请选择 ZCode 应用的完整路径')
        path = Path(application)
        if not path.is_absolute() or sys.platform == 'win32' and path.drive.startswith('\\\\'):
            raise ValueError('请选择本机 ZCode 应用的完整路径')
        with self.client_lock:
            capability = self.zcode_application_capability()
            if not capability['supported']:
                raise ValueError(capability['reason'])
            # The dialog may be stale: never replace an installation discovered
            # since it opened, including an App started outside this gateway.
            discovered = discover_clients(self._discovery_preferences())
            if discovered.get('zcode', {}).get('installed'):
                raise ValueError('ZCode 客户端已存在，请使用已有管理入口')
            if self.zcode_pipe and self.zcode_pipe.owner():
                raise ValueError('ZCode 客户端仍有活动连接，请先停用并正常退出后重试')
            if self._zcode_official_status().get('connected'):
                raise ValueError('ZCode 客户端仍有活动连接，请先停用后重试')
            try:
                resolved = path.resolve(strict=True)
                found = installation(resolved)
            except (ValueError, OSError) as exc:
                raise ValueError('所选路径不是可用的 ZCode 客户端应用') from exc
            if not found:
                raise ValueError('所选路径不是可用的 ZCode 客户端应用')
            row = {**found, 'id': 'zcode', 'name': 'ZCode', 'installed': True,
                   'application': str(resolved), 'dataDirectory': str(Path.home()/'.zcode/v2')}
            updated = {**self.config, 'zcodeApplication': str(path),
                       'discovered': {**self.config.get('discovered', {}), 'zcode': row},
                       'enabled': {**self.config.get('enabled', {}), 'zcode': False}}
            self._save_client_settings(updated)
            self.config = updated
            with self.read_lock:
                self._configure_zcode()
            self.client_cache = None
            instance = next(row for row in self.clients(refresh=True)['clients'] if row['id'] == 'zcode')
            return {'entry': 'zcode', 'instance': instance}

    def antigravity_application_capability(self):
        supported = sys.platform in ('darwin', 'win32', 'linux') and not self.enabled('antigravity')
        return {'family': 'antigravity', 'kind': 'default-application', 'supported': supported,
                **({'reason': '请先停用 Antigravity 手机接入，再选择客户端程序'} if not supported else {})}

    def register_antigravity_application(self, application):
        from bridge.platforms.antigravity import installation
        if (not isinstance(application, str) or not application.strip() or
                any(ord(character) < 32 or ord(character) == 127 for character in application)):
            raise ValueError('请选择 Antigravity App、IDE 或 agy 程序的完整路径')
        path = Path(application)
        if not path.is_absolute() or str(path).startswith(('\\\\', '//')):
            raise ValueError('请选择本机 Antigravity 程序的完整路径')
        with self.client_lock:
            capability = self.antigravity_application_capability()
            if not capability['supported']:
                raise ValueError(capability['reason'])
            found = installation(path)
            if not found:
                raise ValueError('所选路径不是可核验的 Antigravity App、IDE 或官方 agy 程序')
            self.config.setdefault('antigravityApplications', {})[found['surface']] = str(path)
            # One default provider, with its native App/IDE/CLI installations;
            # selecting a program does not create or relocate a user profile.
            self.config.setdefault('enabled', {})['antigravity'] = False
            self.scan(scan_wsl=False, inventory_only=True)
            instance = next(row for row in self.clients()['clients'] if row['id'] == 'antigravity')
            return {'entry': 'antigravity', 'instance': instance}

    def _configure_zcode(self):
        if self.instance is not None:
            return
        if sys.platform not in ('darwin', 'win32', 'linux'):
            return
        legacy = self.config.get('zcodePrototype')
        row = self.config.get('discovered', {}).get('zcode', {})
        if not legacy and not row.get('installed'):
            self.adapters.discard('zcode')
            self._zcode_config = None
            return
        from bridge.clients.zcode.connections import selected_mode
        source = row if row.get('installed') else legacy or {}
        application = source.get('application')
        if application:
            if sys.platform == 'darwin':
                from bridge.clients.zcode.pipe_host import PipeHostClient
            else:
                from bridge.clients.zcode.local_pipe_host import LocalPipeClient as PipeHostClient
            if self.zcode_pipe is None or str(self.zcode_pipe.application) != application:
                self.zcode_pipe = PipeHostClient(self.directory.parent, application)
        else:
            self.zcode_pipe = None
        config = {key: source[key] for key in ('application', 'dataDirectory') if key in source}
        if selected_mode(self.config) == 'official-remote':
            config['officialRemote'] = True
        elif self.zcode_pipe is not None and self.zcode_pipe.supported(inventory=True):
            config['privatePipe'] = True
        if self._zcode_config == config and 'zcode' in self.adapters:
            return
        self._zcode_config = config
        directory = self.directory/'zcode'
        def create():
            from bridge.clients.zcode.adapter import ZCodeDesktop, ZCodePrototype
            if config.get('officialRemote'):
                from bridge.clients.local_rpc import LocalService
                from bridge.clients.zcode.official import ZCodeOfficial
                return ZCodeOfficial(directory, config, LocalService(self.directory.parent, 'zcode-official'))
            if config.get('privatePipe') and self.zcode_pipe.supported():
                try:
                    return ZCodePrototype(directory, config, pipe=self.zcode_pipe)
                except (ValueError, KeyError, OSError):
                    pass  # Removed workspaces retain their ordinary desktop entry.
            return ZCodeDesktop(directory, {k: v for k, v in config.items() if k != 'privatePipe'})
        self.adapters.defer('zcode', create)
        if 'zcode' not in self.session_pins:
            self.session_pins['zcode'] = SessionPins(directory, 'zcode')

    def _configure_antigravity(self):
        if self.instance is not None:
            return
        row = self.config.get('discovered', {}).get('antigravity', {})
        explicit_home = self.config.get('antigravityHome')
        if not explicit_home and not row.get('installed'):
            with getattr(self.adapters, 'lock', nullcontext()):
                existing = self.adapters.pop('antigravity', None)
                if hasattr(self.adapters, 'discard'):
                    self.adapters.discard('antigravity')
            if existing is not None and hasattr(existing, 'close'):
                existing.close()
            return
        directory = self.directory/'antigravity'
        home = explicit_home
        if not home and row.get('dataDirectory'):
            data_dir = Path(row['dataDirectory'])
            home = str(data_dir.parent.parent if data_dir.parent.name == '.gemini' else data_dir)
        if 'antigravity' not in self.adapters:
            from bridge.clients.antigravity.adapter import Antigravity
            self.adapters.defer('antigravity', lambda: Antigravity(directory, home=home,
                model_catalog=lambda surface, *, refresh_if=None: self._desktop_model_directory(
                    'antigravity', surface, refresh_if=refresh_if)))
        if 'antigravity' not in self.session_pins:
            self.session_pins['antigravity'] = SessionPins(directory, 'antigravity')

    def _receipts(self, adapter):
        # A recovered connector shares its original mutation receipts with the
        # still-running gateway. Never replay an uncertain request after recovery.
        path = getattr(adapter, 'receipts_path', None)
        if not isinstance(path, (str, Path)):
            return self.db
        path = Path(path).resolve()
        if path == self.directory/'requests.sqlite':
            return self.db
        if path not in self.receipt_dbs:
            if not path.is_file():
                raise BridgeUnavailable('此前接入的操作记录不可用，请重新扫描')
            self.receipt_dbs[path] = sqlite3.connect(path, check_same_thread=False)
        return self.receipt_dbs[path]

    @contextmanager
    def _changing(self, provider, rebind=True, *, interrupt=False):
        # Keep progress reads available during writes, but never join a read from
        # an earlier account/connector generation. Safety checks bypass _read.
        with ExitStack() as stack:
            if not interrupt:
                stack.enter_context(self.locks[provider])
            gate = self.interrupt_locks[provider]
            if rebind or interrupt:
                stack.enter_context(gate)
            else:
                # A new write waits for an existing stop, but an in-flight send
                # must not hold the gate needed to cancel that native request.
                with gate:
                    pass
            if self.closed.is_set():
                raise BridgeUnavailable('客户端连接已关闭')
            if rebind and provider == 'zcode' and self.adapters.get(provider) is not None:
                self.adapters[provider].release_window()
            if rebind:
                self.pending_resumes[provider].clear()
            with self.read_lock:
                self.read_epochs[provider] += 1
                self.read_changes[provider] += 1
                if rebind:
                    self.binding_epochs[provider] += 1
                    self.binding_changes[provider] += 1
            try:
                yield
            finally:
                with self.read_lock:
                    self.read_epochs[provider] += 1
                    self.read_changes[provider] -= 1
                    if rebind:
                        self.binding_epochs[provider] += 1
                        self.binding_changes[provider] -= 1

    @staticmethod
    def _cowork_root(session):
        return next((path for path in session.get('folders') or ()
                     if isinstance(path, str) and Path(path).is_absolute()), None)

    @classmethod
    def _can_reference_host(cls, provider, session):
        if provider not in ('antigravity', 'deepseek', 'claude') or session.get('host') not in (None, 'local'):
            return False
        return session.get('backend') != 'cowork' or bool(cls._cowork_root(session))

    @staticmethod
    def _composer_capabilities(value):
        caps = value.get('capabilities', (value.get('session') or {}).get('capabilities', {}))
        if isinstance(caps, dict) and type(caps.get('attachments')) is bool:
            # Built-in adapters resolve files through the same native prompt
            # route; a legacy adapter's explicit send restriction still wins.
            caps = dict(caps)
            caps.setdefault('send', caps['attachments'])
            caps.setdefault('projectReferences', caps['attachments'])
        return caps if isinstance(caps, dict) else {}

    def _read(self, provider, action, sid=None, body=None):
        body = body or {}
        in_history_scan = (action == 'detail' and getattr(_HISTORY_SYNC_LOCAL, 'in_history_scan', False) is True)
        with self.read_lock:
            if self.closed.is_set():
                raise BridgeUnavailable('客户端连接已关闭')
            adapter = self.adapters[provider]
            epoch = self.read_epochs[provider]
            binding = self.binding_epochs[provider]
            key = (provider, id(adapter), epoch, action, sid, json.dumps(body, sort_keys=True), in_history_scan)
            future = self.reads.get(key) if not self.read_changes[provider] else None
            owner = future is None
            if owner:
                future = Future()
                if not self.read_changes[provider]:
                    self.reads[key] = future
        if owner:
            try:
                if action == 'detail' and not in_history_scan:
                    # The sync scan already owns its budget across pages. Other
                    # detail consumers (including notifications) own a single page.
                    value, _, _ = _read_detail_page(
                        self, provider, adapter, binding, body,
                        lambda options: self._adapter_call(provider, action, sid, options), 6)
                else:
                    value = self._adapter_call(provider, action, sid, body)
                if action == 'detail' and isinstance(value, dict):
                    caps = self._composer_capabilities(value)
                    if type(caps.get('attachments')) is bool:
                        session = value.get('session') or {}
                        if (caps.get('projectReferences') is True and caps.get('send') is True
                                and self._can_reference_host(provider, session)):
                            caps.setdefault('hostReferences', True)
                        value['capabilities'] = caps
                    from bridge.features.sessions.model import desktop_file_attachments, user_display_text
                    for message in value.get('messages', []):
                        if message.get('role') == 'user':
                            text = message.get('text', '')
                            files = desktop_file_attachments(text)
                            if files:
                                message['text'] = user_display_text(text)
                                message.setdefault('attachments', []).extend(files)
                    if provider == 'zcode':
                        from bridge.clients.zcode.attachments import bind_project_files
                        with self.db_lock:
                            bind_project_files(self._receipts(adapter), sid, value.get('messages', []),
                                               value.get('session', {}).get('cwd'))
                    self.history_images.bind(provider, sid, value.get('messages', []))
                    if not in_history_scan:
                        from bridge.features.workspace.files import workspace_references
                        value['files'] = workspace_references(value.get('messages', []), value.get('session', {}).get('cwd'), host_files=True)
                    # A truncated tail or any older page can start or end in
                    # the middle of a turn. Its last turn is not current state.
                    history = value.get('history')
                    partial_history = body.get('historyBefore') is not None or isinstance(history, dict) and history.get('hasMore') is True
                    if not partial_history and value.get('turns') and isinstance(value.get('session'), dict):
                        last = value['turns'][-1]
                        value['session'].update(turnId=last.get('turnId'), turnStatus=last.get('status'))
                future.set_result(value)
            except BaseException as exc:
                future.set_exception(exc)
            finally:
                with self.read_lock:
                    if self.reads.get(key) is future:
                        del self.reads[key]
        # Copy before the last generation check so a slow copy cannot publish
        # a response from an account that was switched in the meantime.
        result = _copy_read(future.result())
        if action == 'detail' and not in_history_scan and isinstance(result, dict):
            # Keep private projection inputs in the read cache. Public details can
            # contain independent copies of the same message under each turn.
            for group in [result, *(result.get('turns') or [])]:
                for message in group.get('messages') or []:
                    for field in PRIVATE_FIELDS:
                        message.pop(field, None)
            if result.get('turns'):
                result['turns'] = public_turns(result['turns'])
        with self.read_lock:
            if self.closed.is_set() or self.binding_epochs[provider] != binding or self.adapters.get(provider) is not adapter:
                raise BridgeUnavailable('客户端状态已变化，请重试')
        # Consumers may annotate rows. Sharing a result object crosses requests.
        return result

    def _model_identity(self, provider, sid, creation=None):
        adapter = self.adapters[provider]
        if provider == 'antigravity':
            row = adapter.store.resolve_session(sid)
            if row is None:
                raise ValueError('找不到此 Antigravity 会话')
            return self._account_model_identity(provider, row['surfaceDirKey'])
        if provider in ('deepseek', 'zcode'):
            return self._account_model_identity(provider)
        if provider == 'claude' and creation is None and sid in adapter.index:
            return self._surface_model_identity(self._account_model_identity(provider), adapter.index[sid]['backend'])
        paths = []
        scope = None
        if provider == 'claude':
            with adapter.cli.lock, adapter.remote_cli.lock:
                local = adapter.cli.index.get(sid)
                remote = adapter.remote_cli.index.get(sid)
            if creation is not None:
                local = creation if creation.get('host', 'local') == 'local' else None
                remote = creation if local is None else None
            if remote:
                host = adapter.remote_cli.hosts.hosts().get(remote['host']) if adapter.remote_cli.hosts else None
                if not host or host['alias'] != remote['alias']:
                    raise BridgeUnavailable('SSH 主机配置已变化')
                scope = ('wsl-cli' if remote.get('runtime') == 'wsl' else 'ssh-cli', remote['host'], remote['alias'], remote['origin'], remote['cwd'],
                         remote.get('projectConfig'))
            elif local:
                profile = adapter.cli.profile_resolver()
                if not profile or profile['origin'] != local['origin']:
                    raise BridgeUnavailable('Claude Code 接入已变化')
                directory = Path(profile['directory'])
                paths.extend((directory/'.credentials.json', directory/'settings.json'))
                paths.extend(Path(profile[key]) for key in ('authPath', 'configPath') if profile.get(key))
                paths.extend((Path(local['cwd'])/'.claude/settings.json', Path(local['cwd'])/'.claude/settings.local.json'))
                scope = ('local-cli', profile['origin'], str(directory), local['cwd'],
                         tuple((name, os.environ.get(name)) for name in ('ANTHROPIC_API_KEY', 'ANTHROPIC_AUTH_TOKEN',
                           'CLAUDE_CODE_OAUTH_TOKEN', 'ANTHROPIC_BASE_URL', 'ANTHROPIC_CUSTOM_HEADERS')))
            else:
                raise ValueError('找不到 Claude 会话')
        stamps = []
        for path in paths:
            try:
                stamps.append(hashlib.sha256(path.read_bytes()).hexdigest())
            except OSError:
                stamps.append(None)
        return ModelStore.key('desktop', provider, scope, stamps)

    @staticmethod
    def _surface_model_identity(directory_identity, surface):
        return ModelStore.key('desktop-surface-models-v1', directory_identity, surface)

    def _desktop_model_directory(self, provider, surface=None, *, refresh=False, refresh_if=None):
        if provider == 'antigravity' and surface is not None:
            def needs_refresh(cached):
                models = cached.get('models')
                legacy = isinstance(models, list) and any(
                    isinstance(row, dict) and not row.get('nativeModel') and not row.get('variants')
                    for row in models)
                return legacy or (refresh_if is not None and refresh_if(cached))

            value = self._account_models(provider, refresh=refresh, surface=surface, refresh_if=needs_refresh)
            has_effort = any(isinstance(row, dict) and bool(row.get('efforts')) for row in value.get('models', []))
            return {**value, 'capabilities': {'models': self.adapters[provider].cli.available(surface),
                    'effort': has_effort, 'manualModels': True, 'manualEffort': False}}
        value = self._account_models(provider, refresh=refresh)
        if provider != 'claude' or surface is None:
            return value
        directory_identity = value['cache']['identity']
        groups = []
        for row in value.get('groups', []):
            if isinstance(row, dict):
                groups.append({**row, **_claude_catalog_sources(row)})
        group = next((row for row in groups if row.get('surface') == surface), None)
        api_only = bool(groups) and all(row.get('surface') == 'api' for row in groups)
        if group is not None:
            selected = group
        elif api_only:
            rows = {row['id']: row for group in groups for row in group['models']}
            selected = {'models': list(rows.values())}
        elif not groups:
            selected = {'models': value.get('models', []), 'source': value.get('source', 'account-catalog')}
        else:
            selected = {'models': []}
        projected = _claude_catalog_sources(selected)
        return {**value, **projected, 'groups': groups, 'cache': {**value['cache'],
            'identity': self._surface_model_identity(directory_identity, surface),
            'directoryIdentity': directory_identity, 'surface': surface}}

    def _cli_model_capabilities(self, sid, identity, value=None):
        """Keep verified controls on the current owner, outside shared catalogs."""
        adapter = self.adapters['claude']
        with adapter.cli.lock, adapter.remote_cli.lock:
            row = adapter.cli.index.get(sid)
            owned = adapter.cli.owned.get(row['nativeId']) if row else adapter.remote_cli.owned.get(sid)
            row = row or adapter.remote_cli.index.get(sid)
            if (not row or not owned or owned.origin != row['origin'] or
                    owned.process.poll() is not None or owned.error):
                return {'models': False, 'effort': False, 'manualModels': False, 'manualEffort': False}
        evidence = self.model_capabilities.get(owned)
        epoch = self.binding_epochs['claude']
        if value is None and evidence and evidence[:2] == (identity, epoch):
            return _copy_read(evidence[2])
        if value is None:
            # The native helper uses the existing process's initialize catalog
            # and reads get_settings; it does not list models or claim a chat.
            value = self._read('claude', 'catalog', sid, {'section': 'models'})
        if self._model_identity('claude', sid) != identity:
            raise BridgeUnavailable('客户端账号或配置已变化，请重试')
        source = value.get('capabilities', {})
        capabilities = {key: source.get(key) is True for key in ('models', 'effort', 'manualModels', 'manualEffort')}
        with adapter.cli.lock, adapter.remote_cli.lock:
            current = adapter.cli.owned.get(row['nativeId']) if sid in adapter.cli.index else adapter.remote_cli.owned.get(sid)
            if (current is not owned or owned.process.poll() is not None or owned.error or
                    self.binding_epochs['claude'] != epoch):
                return {'models': False, 'effort': False, 'manualModels': False, 'manualEffort': False}
            self.model_capabilities[owned] = (identity, epoch, capabilities)
        return _copy_read(capabilities)

    def _draft_account_identity(self, provider, sid, detail, *, suggestions=None):
        """Use verified account ownership only; unknown routes stay transient."""
        if provider in ('zcode', 'antigravity'):
            return detail.get('draftAccountIdentity', '')
        adapter = self.adapters[provider]
        if provider == 'claude':
            with adapter.cli.lock, adapter.remote_cli.lock:
                local = adapter.cli.index.get(sid)
                remote = adapter.remote_cli.index.get(sid)
            if remote:
                owner = (detail.get('session') or {}).get('draftAccountIdentity')
                return draft_identity('claude', 'wsl-cli' if remote.get('runtime') == 'wsl' else 'ssh-cli', remote['host'], owner) if owner else ''
            if local:
                profile = adapter.cli.profile_resolver()
                if not profile or local['origin'] != profile['origin']:
                    return ''
                access = getattr(self.bridge, 'cli_access', None) if self.bridge else None
                if access:
                    with access.lock:
                        identifier = access.index.get('activeClaude')
                        row = next((item for item in access.index['claude'] if item['id'] == identifier), None)
                    if (row and row['kind'] == 'api' and
                            profile['origin'].startswith(row['originBase']+':')):
                        key = json.loads(Path(row['secretPath']).read_text(encoding='utf-8')).get('key')
                        if suggestions is not None:
                            suggestions['route'] = 'claude-api'
                        return draft_identity('claude', 'local-cli', row['id'], row.get('baseUrl'),
                                              row.get('authScheme'), key) if key and row.get('baseUrl') else ''
                from bridge.clients.claude.remote_worker import draft_account_identity
                if suggestions is not None:
                    from bridge.clients.claude.suggestions import local_owner
                    owner = local_owner(profile, local.get('cwd'))
                    if owner:
                        suggestions['route'] = 'claude-code'
                        return draft_identity('claude', 'local-cli', owner)
                owner = draft_account_identity(profile['directory'], local.get('cwd'))
                if owner:
                    return draft_identity('claude', 'local-cli', owner)
                return ''
            if sid not in adapter.index:
                return ''
            store = self._account_store('claude')
            with store.lock:
                kind, fingerprint, gateway = store._current()
                if kind == 'api' and gateway:
                    config = gateway['config']
                    endpoint = config.get('inferenceGatewayBaseUrl')
                    credential = config.get('inferenceGatewayApiKey')
                    owner = ('api', gateway['id'], endpoint,
                             config.get('inferenceGatewayAuthScheme', 'bearer'), credential) if endpoint and credential else None
                    if owner and suggestions is not None:
                        suggestions['savedApi'] = any(item['kind'] == 'api' and item.get('fingerprint') == fingerprint
                                                      for item in store._index()['accounts'])
                elif kind == 'official' and fingerprint:
                    row = next((item for item in store._index()['accounts']
                                if item['kind'] == kind and item.get('fingerprint') == fingerprint), None)
                    owner = ('saved', row['id'], fingerprint) if row else ('current', fingerprint)
                    if suggestions is not None:
                        suggestions['official'] = True
                else:
                    owner = None
            return draft_identity('claude', 'desktop', *owner) if owner else ''

        session = detail.get('session') or {}
        model = session.get('model') or ''
        source = model.split('/', 1)[0]
        kind = {'deepseek-account': 'official', 'deepseek-official': 'api'}.get(source)
        if not kind:
            return ''
        store = self._account_store('deepseek')
        with store.lock:
            snapshot = store.public()
            from bridge.clients.deepseek.accounts import _read, _document, _credential, _fingerprint
            current = _credential(_document(_read(store.path)), kind)
            fingerprint = _fingerprint(kind, current) if current is not None else None
        active = [row for row in snapshot['accounts']
                  if row['id'] in snapshot['activeIds'] and row['kind'] == kind]
        if len(active) != 1:
            return ''
        row = active[0]
        owner = row.get('accountId') if kind == 'official' else None
        owner = owner or fingerprint
        return draft_identity('deepseek', 'desktop', kind, owner) if owner else ''

    def _model_live(self, provider, sid):
        if not self.enabled(provider):
            return False
        adapter = self.adapters[provider]
        if provider == 'zcode':
            return adapter.status().get('connected') is True
        if provider == 'antigravity':
            store = getattr(adapter, 'store', None)
            if store is not None and callable(getattr(store, 'resolve_session', None)):
                row = store.resolve_session(sid)
                if not row:
                    return False
                return adapter.cli.available(row['surfaceDirKey']) is True
            return adapter.status().get('connected') is True
        if provider == 'deepseek':
            return (adapter.directory/'endpoint.json').is_file()
        with adapter.cli.lock, adapter.remote_cli.lock:
            local = adapter.cli.index.get(sid)
            remote = adapter.remote_cli.index.get(sid)
            if local:
                owned = adapter.cli.owned.get(local['nativeId'])
                return self.native_enabled(provider) and bool(owned and owned.origin == local['origin'] and owned.process.poll() is None and not owned.error)
            if remote:
                if not self.native_enabled(provider) and not remote.get('host', '').startswith('wsl-claude:'):
                    return False
                owned = adapter.remote_cli.owned.get(sid)
                return bool(owned and owned.origin == remote['origin'] and owned.process.poll() is None and not owned.error)
        return self.native_enabled(provider) and bool(adapter.desktop and adapter.desktop.connected and not adapter.setup_cancel.is_set()
                    and not adapter.connection_probe_failed and sid in adapter.index)

    def _model_refresh_unsupported(self, provider, sid):
        if provider != 'claude':
            return False
        adapter = self.adapters[provider]
        with adapter.cli.lock, adapter.remote_cli.lock:
            local = adapter.cli.index.get(sid)
            owned = (adapter.cli.owned.get(local['nativeId']) if local else
                     adapter.remote_cli.owned.get(sid))
        return bool(owned and getattr(owned, 'model_list_unsupported', False))

    @staticmethod
    def _model_refresh_seconds(provider):
        return ANTIGRAVITY_MODEL_REFRESH_SECONDS if provider == 'antigravity' else MODEL_REFRESH_SECONDS

    def _cached_model_result(self, provider, sid, identity, persisted, *, error=None, unavailable=False):
        if self._model_identity(provider, sid) != identity:
            raise BridgeUnavailable('客户端账号或配置已变化，请重试')
        result = ModelStore.directory(persisted[1])
        live = self._model_live(provider, sid)
        if not live or unavailable:
            result['capabilities'] = {**result.get('capabilities', {}), 'models': False, 'effort': False}
            result['notice'] = '请先继续这条会话' if provider == 'claude' else '桌面客户端未连接'
        elif provider == 'claude':
            result['capabilities'] = self._cli_model_capabilities(sid, identity)
        result['cache'] = {'state': 'stale' if error or time.time()-persisted[0] >= self._model_refresh_seconds(provider) else 'fresh',
                           'updatedAt': persisted[0], 'identity': identity}
        if error:
            result['modelError'] = error
            if error.startswith('当前 Claude Code 版本不支持刷新模型目录'):
                result['notice'] = error
        if self._model_identity(provider, sid) != identity:
            raise BridgeUnavailable('客户端账号或配置已变化，请重试')
        return result

    def _catalog_models(self, provider, sid, body):
        native_claude = provider == 'claude' and sid in self.adapters[provider].index
        if provider in ('deepseek', 'zcode', 'antigravity') or native_claude:
            if provider == 'antigravity':
                row = self.adapters[provider].store.resolve_session(sid)
                if row is None:
                    raise ValueError('找不到此 Antigravity 会话')
                surface = row['surfaceDirKey']
                identity = None
            else:
                identity = self._model_identity(provider, sid)
                surface = self.adapters[provider].index[sid]['backend'] if native_claude else None
            value = self._desktop_model_directory(provider, surface, refresh=body.get('refresh') is True)
            actual_identity = value.get('cache', {}).get('identity')
            if provider == 'antigravity':
                identity = actual_identity
            if not identity or actual_identity != identity:
                raise BridgeUnavailable('客户端账号或配置已变化，请重试')
            value = {**ModelStore.directory(value), **{key: value[key] for key in
                     ('cache', 'notice', 'modelError') if key in value}}
            if provider == 'antigravity':
                adapter = self.adapters[provider]
                saved = getattr(adapter, '_settings', {}).get(sid, {})
                raw_model = saved.get('model') or ''
                raw_effort = saved.get('effort') or ''
                resolve_display = getattr(getattr(adapter, 'cli', None), 'resolve_model_display', None)
                if callable(resolve_display):
                    proj_model, proj_effort, _ = resolve_display(surface, raw_model, raw_effort)
                else:
                    proj_model, proj_effort = raw_model, raw_effort
                if proj_model:
                    value['currentModel'] = proj_model
                if proj_effort:
                    value['currentEffort'] = proj_effort
            if not self._model_live(provider, sid):
                value['capabilities'] = {'models': False, 'effort': False}
                value['notice'] = '桌面客户端未连接'
            elif provider == 'antigravity':
                has_effort = any(isinstance(row, dict) and bool(row.get('efforts')) for row in value.get('models', []))
                value['capabilities'] = {'models': True, 'effort': has_effort, 'manualModels': True, 'manualEffort': False}
            elif native_claude:
                native = self.adapters[provider].session_capabilities(surface)
                value['capabilities'] = {key: native[key] for key in ('models', 'effort', 'manualModels', 'manualEffort')}
            # Display projection and capability probes can read native state too.
            if self._model_identity(provider, sid) != identity:
                raise BridgeUnavailable('客户端账号或配置已变化，请重试')
            return value
        identity = self._model_identity(provider, sid)
        refresh = body.get('refresh') is True
        try:
            persisted = self.model_store.read(identity)
        except (OSError, sqlite3.DatabaseError, ValueError):
            persisted = None
        if persisted and not refresh:
            if (self._model_live(provider, sid) and not self._model_refresh_unsupported(provider, sid)
                    and time.time() - persisted[0] >= self._model_refresh_seconds(provider)):
                self._start_model_refresh(provider, sid, identity)
            elif self._model_live(provider, sid) and not self._model_refresh_unsupported(provider, sid):
                self._schedule_model_refresh(provider, sid, identity, persisted[0])
            return self._cached_model_result(provider, sid, identity, persisted)
        with self.model_lock:
            lock = self.model_locks.setdefault(identity, threading.Lock())
        with lock:
            if not refresh:
                try:
                    persisted = self.model_store.read(identity)
                except (OSError, sqlite3.DatabaseError, ValueError):
                    persisted = None
                if persisted:
                    return self._cached_model_result(provider, sid, identity, persisted)
            try:
                value = self._read(provider, 'catalog', sid, body)
            except (OSError, ValueError, BridgeUnavailable) as exc:
                if persisted:
                    error = ('当前 Claude Code 版本不支持刷新模型目录，已保留上次结果'
                             if str(exc) == '当前 Claude Code 版本不支持刷新模型目录' else
                             '模型目录刷新失败，已保留上次结果')
                    return self._cached_model_result(provider, sid, identity, persisted, error=error)
                raise
            if self._model_identity(provider, sid) != identity:
                raise BridgeUnavailable('客户端账号或配置已变化，请重试')
            if provider == 'claude':
                self._cli_model_capabilities(sid, identity, value)
            value['cache'] = {'state': 'unavailable', 'updatedAt': None, 'identity': identity}
            if (value.get('modelError') or value.get('capabilities', {}).get('models') is False) and persisted:
                return self._cached_model_result(provider, sid, identity, persisted,
                    error=value.get('modelError') or '模型目录刷新失败，已保留上次结果',
                    unavailable=value.get('capabilities', {}).get('models') is False)
            if isinstance(value.get('models'), list) and value.get('capabilities', {}).get('models') is not False:
                stable = ModelStore.directory(value)
                try:
                    updated_at = self.model_store.write(identity, stable)
                    self._schedule_model_refresh(provider, sid, identity, updated_at, replace=True)
                    value['cache'] = {'state': 'fresh', 'updatedAt': updated_at, 'identity': identity}
                except (OSError, sqlite3.DatabaseError):
                    pass
            if self._model_identity(provider, sid) != identity:
                raise BridgeUnavailable('客户端账号或配置已变化，请重试')
            return value

    def _start_model_refresh(self, provider, sid, identity):
        with self.model_lock:
            if (self.closed.is_set() or not self._model_live(provider, sid) or
                    self._model_refresh_unsupported(provider, sid) or identity in self.model_refreshing or
                    time.time() < self.model_retry_at.get(identity, 0)):
                return
            self.model_refreshing.add(identity)
        def update():
            try:
                if self._model_live(provider, sid) and self._model_identity(provider, sid) == identity:
                    self._catalog_models(provider, sid, {'section': 'models', 'refresh': True})
            except (OSError, ValueError, BridgeUnavailable):
                pass
            finally:
                with self.model_lock:
                    self.model_retry_at[identity] = time.time() + 60
                    self.model_refreshing.discard(identity)
                if (not self.closed.is_set() and self._model_live(provider, sid) and
                        not self._model_refresh_unsupported(provider, sid) and self._model_identity(provider, sid) == identity):
                    try:
                        record = self.model_store.read(identity)
                    except (OSError, sqlite3.DatabaseError, ValueError):
                        record = None
                    self._schedule_model_refresh(provider, sid, identity, record[0] if record else time.time(), retry=True)
        threading.Thread(target=update, daemon=True, name='desktop-model-refresh-'+provider).start()

    def _schedule_model_refresh(self, provider, sid, identity, updated_at, retry=False, replace=False):
        with self.model_lock:
            if replace and identity in self.model_timers:
                self.model_timers.pop(identity).cancel()
            if self.closed.is_set() or not self.enabled(provider) or self._model_refresh_unsupported(provider, sid) or identity in self.model_timers:
                return
            delay = max(60 if retry else 1, updated_at + self._model_refresh_seconds(provider) - time.time())
            def due():
                with self.model_lock:
                    self.model_timers.pop(identity, None)
                if (not self.closed.is_set() and self._model_live(provider, sid) and
                        not self._model_refresh_unsupported(provider, sid) and self._model_identity(provider, sid) == identity):
                    self._start_model_refresh(provider, sid, identity)
            timer = threading.Timer(delay, due)
            timer.daemon = True
            self.model_timers[identity] = timer
            timer.start()

    def _account_model_identity(self, provider, surface=None):
        adapter = self.adapters[provider]
        if provider == 'antigravity' and surface is not None:
            scoped = getattr(_DETAIL_SCOPE_LOCAL, 'antigravity_surface_scope', None)
            if (isinstance(scoped, tuple) and len(scoped) == 3 and scoped[0] == id(adapter)
                    and scoped[1] == surface and isinstance(scoped[2], str) and scoped[2]):
                scope_value = scoped[2]
            else:
                scope_value = adapter.account_scope(surface)
            return ModelStore.key('antigravity-model-directory-v2', str(adapter.home), surface, scope_value)
        if provider == 'antigravity':
            return ModelStore.key('antigravity-account-directory-v2', str(adapter.home), adapter.account_scope())
        if provider == 'zcode':
            return ModelStore.key('desktop-model-directory-v2', provider, str(adapter.home),
                                  adapter.account_scope())
        if provider == 'deepseek' and self.config.get('deepseekManualBinding'):
            if self.deepseek_restore_error:
                raise BridgeUnavailable(self.deepseek_restore_error)
            binding, _ = adapter._connection()
            endpoint = self._deepseek_endpoint(adapter)
            paths = [Path(adapter.binding['profileDirectory'])/'cordis.patch.yml',
                     adapter.home/'.credentials.yaml', adapter.home/'settings.yaml']
            stamps = []
            for path in paths:
                try:
                    stamps.append(hashlib.sha256(path.read_bytes()).hexdigest())
                except OSError:
                    stamps.append(None)
            return ModelStore.key('desktop-model-directory-v2', provider, binding, endpoint, stamps)
        store = self._account_store(provider)
        paths = []
        if provider == 'claude':
            with store.lock:
                kind, fingerprint, _ = store._current()
            if not fingerprint:
                raise BridgeUnavailable('无法确认 Claude 当前账号')
            scope = (str(store.home), str(store.threep), kind, fingerprint)
            paths.append(store.home/'claude_desktop_config.json')
        else:
            from bridge.clients.deepseek.accounts import _read, _document
            with store.lock:
                source = _document(_read(store.path))
            scope = (str(adapter.home), source, os.environ.get('DEEPSEEK_API_KEY') if getattr(self, 'instance', None) is None else None)
            paths.append(adapter.home/'profiles/desktop/cordis.patch.yml')
            paths.extend((adapter.home/'settings.yaml', adapter.home/'cordis.patch.yml'))
        stamps = []
        for path in paths:
            try:
                stamps.append(hashlib.sha256(path.read_bytes()).hexdigest())
            except OSError:
                stamps.append(None)
        return ModelStore.key('desktop-model-directory-v2', provider, scope, stamps)

    def _account_model_live(self, provider, *, surface=None):
        if not self.native_enabled(provider):
            return False
        adapter = self.adapters[provider]
        if provider == 'antigravity' and surface is not None:
            return adapter.cli.available(surface)
        if provider in ('zcode', 'antigravity'):
            return adapter.status().get('connected') is True
        if provider == 'claude':
            try:
                store = self._account_store(provider)
                with store.lock:
                    kind = store._current()[0]
                if kind == 'api':
                    return True
                return bool(adapter.desktop and adapter.desktop.connected and not adapter.setup_cancel.is_set()
                            and not adapter.connection_probe_failed)
            except (OSError, ValueError, sqlite3.Error):
                return False
        return (adapter.directory/'endpoint.json').is_file()

    def _verify_account_model_identity(self, provider, surface, identity, binding):
        if self._account_model_identity(provider, surface) != identity:
            raise BridgeUnavailable('客户端账号或配置已变化，请重试')
        with self.read_lock:
            if self.closed.is_set() or self.binding_epochs[provider] != binding:
                raise BridgeUnavailable('客户端账号或配置已变化，请重试')

    def _account_model_result(self, provider, identity, persisted, error=None, surface=None, *, binding):
        value = ModelStore.directory(persisted[1])
        value['cache'] = {'state': 'stale' if error or time.time()-persisted[0] >= self._model_refresh_seconds(provider) else 'fresh',
                          'updatedAt': persisted[0], 'identity': identity}
        if error:
            value['modelError'] = error
        elif provider == 'antigravity' and self._account_model_live(provider, surface=surface):
            value = self.adapters[provider].cli.overlay_live_quota(surface, value)
        self._verify_account_model_identity(provider, surface, identity, binding)
        return value

    def _account_models(self, provider, refresh=False, surface=None, *, refresh_if=None):
        with self.read_lock:
            binding = self.binding_epochs[provider]
        identity = self._account_model_identity(provider, surface)
        persisted = None
        if refresh or refresh_if is None:
            try:
                persisted = self.model_store.read(identity)
            except (OSError, sqlite3.DatabaseError, ValueError):
                pass
            if persisted and not refresh:
                live = self._account_model_live(provider, surface=surface)
                expired = (provider == 'antigravity' and live and
                           time.time() - persisted[0] >= self._model_refresh_seconds(provider))
                if not expired:
                    if live:
                        self._schedule_account_model_refresh(provider, identity, persisted[0], surface=surface)
                    result = self._account_model_result(provider, identity, persisted, surface=surface, binding=binding)
                    return result
        with self.model_lock:
            lock = self.model_locks.setdefault(identity, threading.Lock())
        with lock:
            if not refresh:
                try:
                    persisted = self.model_store.read(identity)
                except (OSError, sqlite3.DatabaseError, ValueError):
                    persisted = None
                if persisted:
                    live = self._account_model_live(provider, surface=surface)
                    expired = (provider == 'antigravity' and live and
                               time.time() - persisted[0] >= self._model_refresh_seconds(provider))
                    if not expired:
                        if refresh_if is None or not live:
                            if live:
                                self._schedule_account_model_refresh(provider, identity, persisted[0], surface=surface)
                            result = self._account_model_result(provider, identity, persisted, surface=surface, binding=binding)
                            return result
                        if not refresh_if(persisted[1]):
                            self._schedule_account_model_refresh(provider, identity, persisted[0], surface=surface)
                            result = self._account_model_result(provider, identity, persisted, surface=surface, binding=binding)
                            return result
                    refresh = True
            # Disk reads, callbacks and waiting for another reader can all span
            # an external account change, even without a gateway rebind.
            self._verify_account_model_identity(provider, surface, identity, binding)
            try:
                if provider == 'claude':
                    store = self._account_store(provider)
                    with store.lock:
                        kind = store._current()[0]
                    value = store.models()
                    adapter = self.adapters[provider]
                    connected = bool(adapter.desktop and adapter.desktop.connected and not adapter.setup_cancel.is_set()
                                     and not adapter.connection_probe_failed)
                    if connected:
                        native = self._read(provider, 'account')
                        if isinstance(native.get('groups'), list):
                            groups = []
                            for group in native['groups']:
                                if not isinstance(group, dict):
                                    continue
                                catalog = _claude_catalog_sources(group, value if kind == 'api' else None)
                                groups.append({**group, **catalog})
                            models = {row['id']: row for group in groups if isinstance(group, dict)
                                      for row in group.get('models', []) if isinstance(row, dict) and isinstance(row.get('id'), str)}
                            value = {**native, 'groups': groups, 'models': list(models.values()), 'modelSourcesVersion': 1}
                else:
                    value = (self._read(provider, 'account', None, {'surface': surface, 'refresh': refresh})
                             if surface is not None else
                             self._read(provider, 'account', None, {'refresh': True}) if provider == 'antigravity' and refresh
                             else self._read(provider, 'account'))
            except (OSError, ValueError, BridgeUnavailable):
                # A rebind rejection is not a catalog outage, even when the
                # restored credentials resolve to the same model identity.
                self._verify_account_model_identity(provider, surface, identity, binding)
                if persisted:
                    result = self._account_model_result(provider, identity, persisted, '模型目录刷新失败，已保留上次结果', surface=surface, binding=binding)
                    return result
                return {'models': [], 'modelError': '模型目录暂不可用，可手动填写',
                        'cache': {'state': 'unavailable', 'updatedAt': None, 'identity': identity}}
            self._verify_account_model_identity(provider, surface, identity, binding)
            if (value.get('modelError') or value.get('capabilities', {}).get('models') is False
                    or not isinstance(value.get('models'), list)
                    or not value.get('models') and not any(group.get('models') for group in value.get('groups', []) if isinstance(group, dict))):
                if persisted:
                    result = self._account_model_result(provider, identity, persisted,
                                                        value.get('modelError') or '模型目录刷新失败，已保留上次结果', surface=surface, binding=binding)
                    return result
                return {**value, 'cache': {'state': 'unavailable', 'updatedAt': None, 'identity': identity}}
            try:
                updated_at = self.model_store.write(identity, ModelStore.directory(value))
                self._schedule_account_model_refresh(provider, identity, updated_at, replace=True, surface=surface)
            except (OSError, sqlite3.DatabaseError):
                updated_at = time.time()
            self._verify_account_model_identity(provider, surface, identity, binding)
            return {**value, 'cache': {'state': 'fresh', 'updatedAt': updated_at, 'identity': identity}}

    def _schedule_account_model_refresh(self, provider, identity, updated_at, replace=False, surface=None):
        with self.model_lock:
            if replace and identity in self.model_timers:
                self.model_timers.pop(identity).cancel()
            if self.closed.is_set() or not self.gateway_running or not self.enabled(provider) or identity in self.model_timers:
                return
            refresh_seconds = self._model_refresh_seconds(provider)
            delay = max(1, updated_at + refresh_seconds - time.time())
            def due():
                with self.model_lock:
                    self.model_timers.pop(identity, None)
                if self.closed.is_set() or not self._account_model_live(provider, surface=surface):
                    return
                try:
                    self._account_models(provider, refresh=True, surface=surface)
                except (OSError, ValueError, BridgeUnavailable):
                    pass
                finally:
                    if not self.closed.is_set() and self.enabled(provider):
                        try:
                            if self._account_model_identity(provider, surface) == identity:
                                record = self.model_store.read(identity)
                                if record:
                                    self._schedule_account_model_refresh(provider, identity,
                                        max(record[0], time.time()-refresh_seconds+min(refresh_seconds, 300)), surface=surface)
                        except (OSError, sqlite3.DatabaseError, ValueError, BridgeUnavailable):
                            pass
            timer = threading.Timer(delay, due)
            timer.daemon = True
            self.model_timers[identity] = timer
            timer.start()

    def cli_connections(self):
        adapter = self.adapters.get('claude')
        return adapter.cli.cli_connections() + adapter.remote_cli.cli_connections() if adapter else []

    def cli_force_callbacks(self, row):
        adapter = self.adapters.get('claude')
        if adapter and row.get('provider') == 'claude' and row.get('host') == 'local':
            return adapter.cli.cli_force_callbacks(row)
        return {}

    def list_with_activity(self, provider):
        with self.read_lock:
            binding, adapter = self.binding_epochs[provider], self.adapters[provider]
        value = self.call(provider, 'list')
        pins = set(self.session_pins[provider].identifiers())
        value = {**value, 'sessions': [{**row, 'bridgePinned': row['id'] in pins} for row in value.get('sessions', [])]}
        if value.get('connected') is not False:
            self._list_activity(provider, adapter, binding, value.get('sessions', []))
        with self.read_lock:
            if self.binding_epochs[provider] != binding or self.adapters.get(provider) is not adapter:
                raise BridgeUnavailable('客户端状态已变化，请重试')
        return value

    def _display_scope(self, provider, row):
        adapter = self.adapters[provider]
        # Connector directory/home identify the bound instance; host/backend
        # separate CLI, WSL, Code and Cowork without changing their ownership.
        return json.dumps([provider, str(adapter.directory), str(getattr(adapter, 'home', '')),
                           row.get('host', 'local'), row.get('backend', 'desktop')], ensure_ascii=False)

    def _antigravity_session_row(self, sid):
        adapter = self.adapters['antigravity']
        store = getattr(adapter, 'store', None)
        if store is None or not callable(getattr(store, 'resolve_session', None)):
            return None
        raw = store.resolve_session(sid)
        if not raw:
            return None
        build = getattr(adapter, '_session', None)
        return build(raw) if callable(build) else dict(raw)

    def _metadata_row(self, provider, sid):
        result = self._adapter_call(provider, 'list', None, {})
        row = next((row for row in result.get('sessions', []) if row.get('id') == sid), None)
        if not row and provider == 'antigravity':
            row = self._antigravity_session_row(sid)
        if not row:
            raise ValueError('原会话暂不可读，请刷新列表后重试')
        return row

    def _session_metadata(self, provider, action, sid, body):
        with self._changing(provider, rebind=False):
            self.require_enabled(provider)
            row = self._metadata_row(provider, sid)
            scope = self._display_scope(provider, row)
            scoped = str(uuid.uuid5(uuid.NAMESPACE_URL, scope + '\n' + sid))
            capabilities = row.get('capabilities') or {}
            if action == 'rename':
                def read_name():
                    latest = self._metadata_row(provider, sid)
                    return {'title': latest.get('title'), 'identity': {key: latest.get(key)
                        for key in ('id', 'cwd', 'host', 'backend', 'provider', 'modelProvider')}}
                def dispatch_title(title):
                    if capabilities.get('rename') is not True:
                        raise OrganizationNotSent('当前会话尚不能原生改名，请先连接原会话；若仍不可用，请在原客户端修改')
                    try:
                        return self._adapter_call(provider, 'rename', sid, {'title': title, 'id': body['id']})
                    except ResumePreflightBlocked as exc:
                        raise OrganizationNotSent(str(exc)) from exc
                result = self.rename_commands.perform(scoped, body, read_name, dispatch_title)
                self.display_metadata.clear_alias(scope, sid)
                return result
            native = capabilities.get('organization') is True
            def read():
                local = self.display_metadata.snapshot(scope, sid)
                if not native:
                    return local
                result = self._adapter_call(provider, 'organization', sid, {'operation': 'read'})
                return {**local, **result, 'sections': local['sections'], 'sectionId': local['sectionId'],
                        'scope': 'native', 'projectScope': 'native', 'sectionScope': 'bridge'}
            if not body:
                return read()
            if not native or body.get('kind') in ('section', 'create-section'):
                self.display_metadata.change(scope, sid, body)
                return read()
            if body.get('kind') != 'project':
                raise ValueError('请在原客户端中创建项目')
            def dispatch(change):
                result = self._adapter_call(provider, 'organization', sid,
                    {'operation': 'set-project', 'projectId': change['targetId']})
                if result.get('notSent') is True:
                    raise OrganizationNotSent(result.get('message') or '项目设置未发送，请刷新后重试')
                return read()
            return self.organization_commands.perform(scoped, body, read, dispatch)

    def _list_activity(self, provider, adapter, binding, rows):
        """Enrich list indicators asynchronously; never wait for transcripts on list load."""
        candidates = []
        lightweight = getattr(adapter, 'supports_lightweight_detail', False) is True
        with self.read_lock:
            if self.closed.is_set() or self.binding_epochs[provider] != binding:
                return
            for row in rows:
                key = (provider, binding, row['id'])
                signature = (row.get('updatedAt'), row.get('status'))
                cached = self.activity.get(key)
                if cached:
                    row.update({name: value for name, value in cached[1].items() if name != 'lastUserInputAt' or name not in row})
                if cached is None or cached[0] != signature or (cached[1].get('turnStatus') == 'inProgress' and row.get('status') != 'active'):
                    if (row.get('lastUserInputAt') is not None and row.get('status') != 'active'
                            and not (cached and cached[1].get('turnStatus') == 'inProgress')):
                        fields = {name: row[name] for name in ('turnId', 'turnStatus') if name in row}
                        fields['lastUserInputAt'] = row['lastUserInputAt']
                        self.activity[key] = (signature, fields)
                    else:
                        candidates.append((key, signature))
            # Keep only current-account/current-list presentation state.
            valid = {(provider, binding, row['id']) for row in rows}
            self.activity = {k: v for k, v in self.activity.items() if k[0] != provider or k in valid}
            if provider in self.activity_pending or not candidates:
                return
            self.activity_pending.add(provider)
        def refresh():
            try:
                # Changed known sessions precede older sessions still awaiting a baseline.
                candidates.sort(key=lambda item: item[0] not in self.activity)
                for key, signature in candidates[:8]:
                    with self.read_lock:
                        if self.closed.is_set() or self.binding_epochs[provider] != binding or self.adapters.get(provider) is not adapter:
                            return
                    try:
                        detail = (self._read(provider, 'detail', key[2], {'background': True})
                                  if lightweight else self._read(provider, 'detail', key[2]))
                        if detail.get('connected') is False:
                            continue
                        row = detail.get('session') or {}
                        fields = {name: row[name] for name in ('turnId', 'turnStatus') if name in row}
                        # Reuse the existing bounded asynchronous detail enrichment.
                        # Missing native message clocks must never become activity time.
                        user = next((message for message in reversed(detail.get('messages') or [])
                                     if message.get('role') == 'user'), None)
                        stamp = user.get('timestamp') if user else None
                        # Claude and DSH split one native event into text/image
                        # rows, and only its first visible row carries the clock.
                        if stamp is None and user and provider in ('claude', 'deepseek') and ':' in str(user.get('id', '')):
                            event_id = user['id'].split(':', 1)[0]
                            for message in reversed(detail.get('messages') or []):
                                if message.get('role') != 'user':
                                    continue
                                if str(message.get('id', '')).split(':', 1)[0] != event_id:
                                    break
                                if message.get('timestamp') is not None:
                                    stamp = message['timestamp']; break
                        fields['lastUserInputAt'] = stamp
                        with self.read_lock:
                            if not self.closed.is_set() and self.binding_epochs[provider] == binding:
                                self.activity[key] = (signature, fields)
                    except (OSError, ValueError):
                        continue
            finally:
                with self.read_lock:
                    self.activity_pending.discard(provider)
        threading.Thread(target=refresh, daemon=True, name='desktop-activity-'+provider).start()

    def _project_environments(self, provider, host_id=None):
        if provider == 'zcode':
            scope = hashlib.sha256(self.adapters[provider].account_scope().encode()).hexdigest()[:24]
            return [{'key': 'desktop|local|'+scope, 'host': 'local', 'hostLabel': '此电脑', 'surface': 'desktop',
                     'name': 'ZCode', 'createRequiresMessage': True, 'createTitle': False}]
        adapter = self.adapters[provider]
        scoped = {'host_id': host_id} if host_id is not None and provider == 'claude' else {}
        rows = (adapter.remote_cli.wsl.project_environments(**scoped) if provider == 'claude' and
                not self.config.get('enabled', {}).get('claude', False) and self._wsl_claude_enabled()
                else adapter.project_environments(**scoped))
        account_identity = None
        account_identity_error = None
        result = []
        for row in rows:
            scope = row['scope']
            if row['surface'] != 'cli' or provider == 'antigravity':
                if account_identity is None and account_identity_error is None:
                    try:
                        account_identity = self._account_model_identity(provider)
                    except (OSError, ValueError, KeyError, TypeError, BridgeUnavailable) as exc:
                        account_identity_error = exc
                if account_identity_error is not None:
                    continue
                scope += '|' + account_identity
            digest = hashlib.sha256(scope.encode()).hexdigest()[:24]
            result.append({**row, 'key': row['surface']+'|'+row['host']+'|'+digest})
        return result

    @staticmethod
    def _public_project(row):
        return {key: value for key, value in row.items()
                if key not in ('scope', 'origin', 'alias', 'directoryIdentity', 'accountFingerprint')}

    def _project_environment(self, provider, key):
        self.require_enabled(provider)
        parts = key.split('|', 2) if isinstance(key, str) else []
        if len(parts) != 3:
            raise ValueError('运行环境或账号已变化，请重新选择项目')
        selected = next((row for row in self._project_environments(provider, host_id=parts[1]) if row['key'] == key), None)
        if selected is None:
            raise ValueError('运行环境或账号已变化，请重新选择项目')
        return selected

    def creation_models(self, provider, body):
        """Read account/project catalogs without creating or claiming a CLI session."""
        environment = self._project_environment(provider, body.get('environment'))
        project = self.directory_projects.get(body.get('projectKey'))
        if project:
            if project.get('provider') != provider or project.get('environment') != environment['key']:
                raise ValueError('项目或运行环境已变化，请重新选择')
        elif body.get('projectKey'):
            if provider == 'claude':
                adapter = self.adapters[provider]
                if environment['surface'] == 'cli':
                    rows = (adapter.cli_projects(include_remote=False) if environment['host'] == 'local' else
                            adapter.remote_cli.projects(host_id=environment['host']))
                else:
                    rows = []
                    for row in adapter.index.values():
                        if row.get('backend') != environment['surface']:
                            continue
                        cwd = (row.get('folders') or [''])[0] if environment['surface'] == 'cowork' else row.get('cwd')
                        if cwd: rows.append({'key': environment['surface']+':'+cwd, 'cwd': cwd,
                                             'surface': environment['surface'], 'host': 'local'})
            else:
                rows = self._adapter_call(provider, 'projects', None, {}).get('projects', [])
            project = next((row for row in rows if row['key'] == body['projectKey']), None)
            if not project or project.get('surface', 'desktop') != environment['surface'] or project.get('host', 'local') != environment['host']:
                raise ValueError('项目或运行环境已变化，请重新选择')
        elif body.get('path'):
            project = {'cwd': self._project_directory(environment, body['path'])['cwd']}
        else:
            raise ValueError('请先选择新会话的项目目录')
        refresh = body.get('refresh') is True
        if provider == 'claude' and environment['surface'] == 'cli':
            adapter = self.adapters[provider]
            target = {**environment, **project}
            target.setdefault('origin', environment.get('origin'))
            with adapter.cli.lock, adapter.remote_cli.lock:
                index = adapter.cli.index if target['host'] == 'local' else adapter.remote_cli.index
                found = next((row for row in index.values() if row['cwd'] == target['cwd'] and row['origin'] == target['origin'] and row.get('host', 'local') == target['host']), None)
            if found:
                target = {**target, **found}
            identity = self._model_identity(provider, None, creation=target)
            try:
                persisted = self.model_store.read(identity)
            except (OSError, sqlite3.DatabaseError, ValueError):
                persisted = None
            if found and (refresh or not persisted):
                value = self._catalog_models(provider, found['id'], {'refresh': refresh, 'section': 'models'})
                if value.get('models'):
                    return {**value, 'capabilities': {'models': True, 'effort': True, 'manualModels': True, 'manualEffort': True}}
            if persisted:
                return {**_copy_read(persisted[1]), 'cache': {'identity': identity, 'updatedAt': persisted[0],
                        'state': 'stale' if refresh or time.time()-persisted[0]>=self._model_refresh_seconds(provider) else 'fresh'},
                        **({'notice': '当前 CLI 未接入，已保留模型缓存；不会为刷新目录占用会话。'} if refresh and not found else {}),
                        'capabilities': {'models': True, 'effort': True, 'manualModels': True, 'manualEffort': True}}
            return {'models': [], 'cache': {'identity': identity, 'updatedAt': None, 'state': 'unavailable'},
                    'capabilities': {'models': True, 'effort': True, 'manualModels': True, 'manualEffort': True},
                    'notice': '此环境尚无可复用模型目录，可手动填写；不会为读取目录启动 CLI 会话。'}
        value = self._desktop_model_directory(provider, environment['surface'], refresh=refresh)
        has_effort = any(isinstance(row, dict) and bool(row.get('efforts')) for row in value.get('models', []))
        capabilities = {'models': value.get('capabilities', {}).get('models') is True if provider == 'antigravity' else True,
                        'effort': (value.get('capabilities', {}).get('models') is True and has_effort) if provider == 'antigravity' else True,
                        'manualModels': True,
                        'manualEffort': provider != 'antigravity'}
        return {**value, 'capabilities': capabilities}

    def _project_alias(self, environment):
        hosts = self.bridge.hosts if self.bridge else self.adapters['claude'].hosts
        host = hosts.hosts().get(environment['host']) if hosts else None
        if not host or host['alias'] != environment.get('alias'):
            raise ValueError('原 SSH 主机配置已变化')
        return host['alias']

    def _project_directory(self, environment, path, create=False, expected=None):
        if environment['host'] == 'local':
            return project_directory(path, create, expected)
        source = source_text('features/sessions/create.py')
        source += '\nprint(json.dumps(project_directory(**' + payload({
            'value': path, 'create': create, 'expected': expected}) + ')))\n'
        return self._project_read(environment, source)

    def _project_read(self, environment, source):
        if environment['host'].startswith('wsl-claude:'):
            return self.claude_wsl.read(environment['host'], source)
        return ssh_read(self._project_alias(environment), source)

    def register_project(self, provider, environment, path, create=False):
        with self.locks[provider]:
            selected = self._project_environment(provider, environment)
            identity = self._project_directory(selected, path, create)
            row = self.directory_projects.save(selected['host'], selected['hostLabel'], identity,
                scope=provider+'|'+environment, provider=provider, environment=environment,
                surface=selected['surface'], createRequiresMessage=selected['createRequiresMessage'])
            return self._public_project(row)

    def project_directories(self, provider, environment, path=None, hidden=False, name=None, identity=None):
        with self.locks[provider]:
            selected = self._project_environment(provider, environment)
            if selected['host'] == 'local':
                return project_directory_listing(path, hidden, name, identity)
            source = source_text('features/sessions/create.py')
            source += '\nprint(json.dumps(project_directory_listing(**' + payload({
                'value': path, 'hidden': hidden, 'name': name, 'identity': identity}) + ')))\n'
            return self._project_read(selected, source)

    def project_trust(self, provider, projectKey, confirmed):
        if type(confirmed) is not bool or not isinstance(projectKey, str) or not projectKey:
            raise ValueError('工作区确认格式无效')
        with self._changing(provider, rebind=False):
            project = self.directory_projects.get(projectKey)
            if not project or project.get('provider') != provider:
                raise ValueError('请重新选择项目目录')
            environment = self._project_environment(provider, project['environment'])
            self._project_directory(environment, project['cwd'], expected=project['directoryIdentity'])
            return self._adapter_call(provider, 'project-trust', None,
                {'directoryProject': {**environment, **project}, 'confirmed': confirmed})

    def _has_blocking_receipts(self, db, provider, adapter, *, sid=None, exclude_rid=None, statuses=('unknown', 'queued')):
        tables = {row[0] for row in db.execute(
            "SELECT name FROM sqlite_master WHERE type='table' AND name IN ('request_owners', 'request_scopes')")}
        has_owners = 'request_owners' in tables
        has_scopes = 'request_scopes' in tables
        if has_owners and has_scopes:
            query = ('SELECT r.result, COALESCE(o.provider, s.provider), COALESCE(o.sid, s.sid) '
                     'FROM requests r LEFT JOIN request_owners o ON r.id = o.id '
                     'LEFT JOIN request_scopes s ON r.id = s.id')
        elif has_owners:
            query = ('SELECT r.result, o.provider, o.sid '
                     'FROM requests r LEFT JOIN request_owners o ON r.id = o.id')
        elif has_scopes:
            query = ('SELECT r.result, s.provider, s.sid '
                     'FROM requests r LEFT JOIN request_scopes s ON r.id = s.id')
        else:
            query = 'SELECT r.result, NULL, NULL FROM requests r'
        params = ()
        if exclude_rid is not None:
            query += ' WHERE r.id != ?'
            params = (exclude_rid,)
        for raw, row_provider, row_sid in db.execute(query, params):
            if row_provider is not None and row_provider != provider:
                continue
            if sid is not None and row_sid is not None and row_sid != '' and row_sid != sid:
                continue
            payload = json.loads(raw)
            status = payload.get('status')
            if status not in statuses:
                continue
            if (provider == 'antigravity' and status == 'queued'
                    and payload.get('delivery') in ('hook-queue', 'hook-steer')):
                hooks = getattr(adapter, 'hooks', None)
                if hooks is None or not callable(getattr(hooks, 'get_queued_items', None)) or not row_sid:
                    return True
                try:
                    if not hooks.get_queued_items(row_sid):
                        continue
                except (OSError, ValueError, TypeError):
                    return True
            return True
        return False

    def _archive(self, provider, sid, body):
        if (set(body) not in ({'id', 'archived'}, {'id', 'archived', 'disconnect'}) or
                not isinstance(body.get('archived'), bool) or not isinstance(body.get('id'), str) or
                type(body.get('disconnect', False)) is not bool or (body.get('disconnect') and body['archived'] is not True)):
            raise ValueError('归档请求格式无效')
        uuid.UUID(body['id'])
        with self._changing(provider, rebind=False):
            self.require_enabled(provider)
            adapter = self.adapters[provider]
            directory = adapter.directory
            scoped = str(uuid.uuid5(uuid.NAMESPACE_URL, json.dumps([provider, str(directory), str(getattr(adapter, 'home', '')), sid])))
            commands = ArchiveCommands(directory)
            def read():
                return self._adapter_call(provider, 'archive-state', sid, {})
            def prepare(state):
                if not state.get('capabilities', {}).get('archive') or not state.get('capabilities', {}).get('unarchive'):
                    raise ValueError('当前接入尚未确认原生归档和恢复能力')
                if (state.get('runtimeKnown') is not True or state.get('status') not in ('idle', 'active') or
                        (not body.get('disconnect') and (not state.get('archiveSafe') or state.get('status') != 'idle' or state.get('requests')))):
                    raise ValueError('聊天有运行、排队、审批或未知状态，请先在原客户端处理')
                with self.db_lock:
                    db = self._receipts(adapter)
                    if self._has_blocking_receipts(db, provider, adapter, statuses=('unknown', 'queued')):
                        raise ValueError('此接入有排队或待核对操作，请先在原客户端处理')
                options = {'archived': body['archived']}
                if body.get('disconnect'):
                    options['disconnect'] = True
                return lambda: self._adapter_call(provider, 'archive', sid, options)
            result = commands.perform(scoped, body['archived'], body['id'], read, prepare)
            return {**result, 'id': sid}

    def _resume_step(self, provider, adapter, sid, rid, first):
        # The durable receipt identifies the logical request. Only its original
        # adapter generation can continue observing the live subscription.
        pending = self.pending_resumes[provider]
        now = time.monotonic()
        for old in [k for k, (_, _, last) in pending.items() if now - last > 600]:
            del pending[old]
        ticket = pending.get(rid)
        if self.adapters.get(provider) is not adapter or not first and (ticket is None or ticket[0] is not adapter):
            raise ResumePreflightBlocked('原会话接续已过期，请重新连接。')
        if first and len(pending) >= 64:
            raise ResumePreflightBlocked('正在恢复的会话较多，请稍后连接。')
        result, continuation = adapter.resume_step(sid, rid, None if first else ticket[1])
        if result['status'] == 'pending' and continuation is not None:
            pending[rid] = (adapter, continuation, now)
        else:
            pending.pop(rid, None)
        return result

    @staticmethod
    def _history_turns(messages, session):
        # Native adapters may expose only one loaded window. Do not invent an
        # older source cursor or connect/resume a writer to obtain one.
        turns = []
        boundary = 'history'
        for index, message in enumerate(messages):
            if message.get('turnId') and message['turnId'] != 'history':
                boundary = message['turnId']
            elif (message.get('role') == 'user' and message.get('interaction') not in ('response', 'steer', 'supplement')
                  and message.get('kind') != 'steeringUserMessage'
                  and (not turns or not turns[-1]['messages'] or
                       message.get('eventId') != turns[-1]['messages'][-1].get('eventId') or not message.get('eventId'))):
                boundary = 'user:' + str(message.get('id', index))
            if not turns or turns[-1]['id'] != boundary:
                turns.append({'id': boundary, 'messages': [], 'actionable': False,
                              'status': message.get('turnStatus'),
                              'completionKnown': message.get('turnCompletionKnown') is not False and
                              message.get('turnStatus') in ('completed', 'interrupted', 'failed')})
            if message.get('turnStatus'):
                turns[-1]['status'] = message['turnStatus']
                turns[-1]['completionKnown'] = (message.get('turnCompletionKnown') is not False and
                                               message['turnStatus'] in ('completed', 'interrupted', 'failed'))
            turns[-1]['messages'].append(message)
            for source, target in (('turnStartedAt', 'startedAt'), ('turnCompletedAt', 'completedAt')):
                if message.get(source) is not None:
                    turns[-1][target] = message[source]
        if turns and not turns[-1].get('status'):
            turns[-1]['status'] = session.get('turnStatus') or ('inProgress' if session.get('status') == 'active' else 'unknown')
        for turn in turns:
            if not turn.get('status'):
                turn['status'] = 'unknown'
            # Only an explicit failed outcome at the end of a known turn can
            # resolve an unknown status. Live work and unanswered requests win.
            tail = turn['messages'][-1]
            if (turn['id'] != 'history' and turn['status'] == 'unknown' and tail.get('role') == 'error'
                    and tail.get('status') == 'failed' and (turn is not turns[-1] or
                    session.get('status') == 'idle' and not session.get('requests'))):
                turn.update(status='failed', completionKnown=True)
            changes = recorded_changes(turn['messages'])
            if changes:
                turn.update(fileChanges=changes, fileChangesBasis='recorded')
            turn['messages'] = [{**{k: v for k, v in row.items() if k not in PRIVATE_FIELDS},
                                 'kind': row.get('kind') or row.get('type') or row.get('role', 'unknown')}
                                for row in turn['messages']]
        return turns

    def sync_watch_source(self, provider, sid):
        self.require_enabled(provider)
        adapter = self.adapters.get(provider)
        if adapter is None:
            return None
        epoch = self.binding_epochs[provider]

        def current():
            if self.binding_epochs[provider] != epoch or self.adapters.get(provider) is not adapter:
                raise ValueError('原生会话接入已变化')

        if callable(getattr(type(adapter), 'native_watch', None)):
            try:
                native = adapter.native_watch(sid)
            except (OSError, ValueError, KeyError):
                native = None
            if native is not None:
                def native_probe():
                    self.require_enabled(provider)
                    current()
                    return epoch, native.revision

                return native_probe, native, native.interval
        try:
            raw = adapter.record_path(sid)
            path = Path(raw) if raw else None
        except (OSError, ValueError, KeyError, BridgeUnavailable):
            path = None
        if not path or not path.is_absolute():
            # Older or unbound connectors can still use their existing tail
            # read at a conservative interval.
            return None
        paths = [path]
        cursor, cursor_paths = None, ()
        if callable(getattr(type(adapter), 'watch_cursor', None)):
            try:
                cursor, cursor_paths = adapter.watch_cursor(sid)
            except (OSError, ValueError, KeyError, BridgeUnavailable):
                return None
            if path.name in ('transcript.jsonl', 'transcript_full.jsonl'):
                paths = [path.with_name(name) for name in ('transcript.jsonl', 'transcript_full.jsonl')]
            elif path in cursor_paths:
                paths = []  # A shared database write must match this conversation.
        elif path.suffix in ('.db', '.sqlite'):
            paths.append(path.with_name(path.name + '-wal'))

        wait = SessionWait([*paths, *cursor_paths], getattr(adapter, 'session_events', None), sid)
        # A native writer may flush the final message *before* it clears
        # its busy flag. Check just the head after a quiet live interval.
        # Subscribers share this probe. No timer reads an idle transcript.
        observed = None
        due = delay = serial = 0

        def probe():
            nonlocal observed, due, delay, serial
            self.require_enabled(provider)
            current()
            revision = wait.revision
            stamps = tuple(history_sync.watch_file(item) for item in paths)
            if cursor:
                stamps += (cursor(revision),)
            if not any(stamps) and not revision:
                return None
            with self.read_lock:
                current()
                binding = epoch
                identity = (provider, sid, binding, id(adapter))
                view = getattr(self, 'history_views', {}).get(identity)
                # Another conversation may evict the body projection. Keep
                # monitoring this visible turn until a new head or binding.
                prior = observed[2] if observed and observed[0] == binding else None
                live = view.get('liveHead', prior) if view else prior
            now = time.monotonic()
            marker = binding, stamps, live, revision
            if marker != observed:
                observed = marker
                delay = 2.5
                due = now + delay
            elif live and now >= due:
                if callable(getattr(type(adapter), 'watch_activity', None)):
                    state = adapter.watch_activity(sid)
                else:
                    state = self.call(provider, 'detail', sid, {'historyLimit': 1}).get('session') or {}
                delay = min(10, delay * 2)
                due = time.monotonic() + delay
                if (state.get('status') in ('active', 'idle') and
                        (state['status'], bool(state.get('requests'))) != live):
                    serial += 1
            return binding, stamps, serial, revision

        return probe, wait, wait.interval

    @staticmethod
    def _history_source_window(provider, page):
        history = page.get('history') or {}
        revision = history.get('revision')
        if isinstance(revision, (str, int)) and not isinstance(revision, bool) and revision != '':
            return ('native', revision), 0
        before = history.get('before')
        # Claude CLI local and remote cursors bind every page to the transcript
        # file's identity and modification stamp. Desktop UUID cursors do not.
        if provider == 'claude' and isinstance(before, str) and len(before) <= 1024 and '.' not in before:
            try:
                origin, fingerprint, end = json.loads(base64.urlsafe_b64decode(before + '=' * (-len(before) % 4)))
                if (isinstance(origin, str) and isinstance(fingerprint, list) and len(fingerprint) == 5
                        and all(type(value) is int for value in fingerprint) and type(end) is int and 0 < end <= fingerprint[2]):
                    # Complete records filtered by the adapter still cost disk
                    # reads, even on an empty page or after a scan continuation.
                    return ('claude-file', origin, tuple(fingerprint)), fingerprint[2] - end
            except (ValueError, TypeError):
                pass
        return None, 0

    @staticmethod
    def _history_transcript_revision(provider, adapter, sid):
        # A native undo can rewind the cursor without rewriting either log.
        if provider != 'antigravity' or adapter is None:
            return None
        try:
            if callable(getattr(type(adapter), 'record_snapshot', None)):
                raw, cursor = adapter.record_snapshot(sid)
            else:
                raw, cursor = adapter.record_path(sid), None
            path = Path(raw) if raw else None
        except (OSError, ValueError, KeyError, BridgeUnavailable):
            return None
        if path is None or not path.is_absolute() or path.name != 'transcript.jsonl':
            return None
        compact = history_sync.watch_file(path)
        if compact is None:
            return None
        return 'antigravity-files', str(path), cursor, compact, history_sync.watch_file(
            path.with_name('transcript_full.jsonl'))

    @staticmethod
    def _history_page_fingerprint(page):
        session = page.get('session') or {}
        fields = [page.get('history'), page.get('messages', []),
                  session.get('status'), session.get('turnStatus'), bool(session.get('requests'))]
        payload = encoded(fields)
        # Stored strings serialize as previews. A tail edit must invalidate
        # unversioned cached pages even when the first 1024 characters match.
        identity = encoded(content_identity(fields)) if has_stored_text(fields) else payload
        return hashlib.sha256(identity).hexdigest()[:24], len(payload)

    @staticmethod
    def _project_history(batches, newest, more, complete):
        session = newest.get('session') or {}
        history = newest.get('history') or {}
        messages = [message for batch in reversed(batches) for message in batch]
        if newest.get('_turnStream'):
            messages = history_sync.join_turn_events(messages, more=more)
        control = {key: session.get(key) for key in
                   ('status', 'turnStatus', 'requests', 'connected', 'queue', 'access', 'model', 'effort',
                    *history_sync.CONTEXT_FIELDS)}
        if 'artifacts' in session:
            control['artifacts'] = session['artifacts']
        turns = DesktopSessions._history_turns(messages, session)
        # A turn derived from a whole user event keeps its identity when older
        # events are prepended. A native turn ID alone does not prove that the
        # first user message isn't a supplement to an earlier prompt.
        anchored = (newest.get('_turnStream') or
                    messages and not messages[0].get('turnId') and messages[0].get('id')
                    and turns[0]['id'] == 'user:' + str(messages[0]['id']))
        timeline = Timeline()
        timeline.update({'sequence': len(batches) - 1, 'turns': turns,
                         'historyWindowMore': more, 'syncSourceComplete': complete,
                         'syncPartialHead': not complete and not anchored,
                         'syncSourceRevision': history.get('revision') or history.get('before'),
                         'syncControl': control,
                         **{key: session[key] for key in history_sync.CONTEXT_FIELDS if key in session}},
                        conversation=True, retain_attachments=True)
        order_origin = len(timeline.rows)
        for row in timeline.rows:
            row['order'] -= order_origin
        for row in timeline.conversation_rows:
            if row.get('kind') == 'processPage':
                row['order'] -= order_origin
        return timeline

    def history_sync(self, provider, sid, mode, options):
        self.require_enabled(provider)
        options = dict(options)
        transfer_attachments = options.pop('transfer', False)
        scan = options.pop('scan', None)
        with self.read_lock:
            binding = self.binding_epochs[provider]
            adapter = getattr(self, 'adapters', {}).get(provider)
            identity = (provider, sid, binding, id(adapter))
            scope = (identity, mode, options)
            now = time.monotonic()
            if not hasattr(self, 'history_views'):
                self.history_views = OrderedDict()
            for shelf in (self.history_scans, self.history_views):
                for token, record in tuple(shelf.items()):
                    if record['expires'] <= now:
                        shelf.pop(token)
            record = self.history_scans.get(scan)
            if scan and (not record or record['scope'] != scope):
                return {'pending': True, 'scanReset': True}
            if record:
                self.history_scans.pop(scan)
            cached = self.history_views.get(identity)

        native_options = {'historySync': True} if provider in ('zcode', 'deepseek') else {}
        # Charge retries to the same per-request read budget. Keep a successful
        # tail shape across continuations so its fingerprint remains comparable.
        budget = 6
        tail_limit, older_limit, reductions = record['limits'] if record else (40, 100, {})
        # A warm view can suggest a smaller read at the same cursor. A scan
        # continuation must revalidate its own tail at the original size.
        hints = cached['reductions'] if cached and not record else {}

        def read_page(limit, before=None):
            nonlocal budget
            requested = limit
            limit = min(limit, hints.get(before, limit))
            body = {'historyLimit': limit, **native_options}
            if before is not None:
                body['historyBefore'] = before
            page, limit, budget = _read_detail_page(
                self, provider, adapter, binding, body,
                lambda options: self.call(provider, 'detail', sid, options), budget)
            # Record only reductions, never every page in a long history.
            if limit < requested:
                reductions[before] = limit
            return page, limit

        file_revision = DesktopSessions._history_transcript_revision(provider, adapter, sid)
        slice_read = provider == 'antigravity' and mode in ('process', 'body')
        # Only disk-backed idle slices can bypass the tail. A live step may
        # change without changing either log or the native step count.
        reuse_slice = (slice_read and not scan and cached and cached.get('idle')
                       and cached.get('revision_bound') and file_revision is not None
                       and cached['revision'] == file_revision
                       and not history_sync.needs_older(cached['timeline'], mode, options))
        # A reader that just opened a body can finish that exact immutable
        # version without fetching the entire native reply per 16k fragment.
        # First reads, edits, invalidations and file evidence still revalidate.
        chunk = (options.get('key'), options.get('version'), options.get('offset'))
        window = mode == 'body' and 'blocks' in options
        if (not scan and mode == 'body' and not transfer_attachments and cached
                and (not slice_read or window and cached['revision'] == file_revision)
                and options.get('fileIndex') is None and options.get('fileContext') is None
                and cached.get('nextBody') == chunk and options.get('ifVersion') is None):
            reuse_slice = True
        if reuse_slice:
            timeline = cached['timeline']
            newest = {'session': {'cwd': cached.get('cwd')}}
        else:
            if slice_read:
                native_options['background'] = True
                if mode == 'body' and options.get('fileIndex') is not None:
                    native_options['fileReview'] = True
            previous_scan = getattr(_HISTORY_SYNC_LOCAL, 'in_history_scan', False)
            _HISTORY_SYNC_LOCAL.in_history_scan = True
            try:
                newest, tail_limit = read_page(tail_limit)
                if adapter is None:
                    with self.read_lock:
                        constructed = getattr(self, 'adapters', {}).get(provider)
                        if constructed is not None:
                            if self.binding_epochs[provider] != binding:
                                raise BridgeUnavailable('客户端状态已变化，请重试')
                            if record:
                                return {'pending': True, 'scanReset': True}
                            # The first authorized detail read may instantiate a
                            # deferred adapter. Bind the new view to that adapter.
                            adapter = constructed
                            identity = (provider, sid, binding, id(adapter))
                            scope = (identity, mode, options)
                            cached = None
                tail = DesktopSessions._history_page_fingerprint(newest)
                revision, tail_bytes = DesktopSessions._history_source_window(provider, newest)
                revision = revision or file_revision
                native_history = newest.get('history') or {}
                if file_revision and 'revision' not in native_history:
                    newest = {**newest, 'history': {**native_history, 'revision': history_sync.digest(file_revision)}}
                native_cursor = native_history.get('before') if native_history.get('hasMore') else None
                if record:
                    if tail != record['tail'] or revision != record['revision']:
                        return {'pending': True, 'scanReset': True}
                    native_cursor, batches, seen, signatures, checkpoint, revision_bound = record['state']
                else:
                    batches, seen, signatures, checkpoint = [], set(), [], 1
                    revision_bound = revision is not None

                timeline = None
                watch_version = None
                if mode in ('recent', 'watch'):
                    watch_timeline = DesktopSessions._project_history([newest.get('messages', [])], newest,
                        bool(native_history.get('hasMore')),
                        not native_history.get('hasMore') and native_history.get('complete', True))
                    if newest.get('_turnStream'):
                        # Even a wholly unresolved tail must wake a watcher on an edit.
                        watch_timeline.meta['syncSourceRevision'] = tail[0]
                    watch_version = history_sync.watch(watch_timeline)['version']
                    if mode == 'watch':
                        timeline = watch_timeline

                proved_view = cached and cached['tail'] == tail and cached['revision'] == revision
                if proved_view:
                    hints = cached['reductions']
                    proved_view = not history_sync.needs_older(cached['timeline'], mode, options) if mode != 'watch' else False
                else:
                    # Once the source changes, retire old hints. Keep a
                    # smaller size only if this new tail also needed it.
                    if tail_limit == hints.get(None):
                        reductions.pop(None, None)
                    hints = {}
                if proved_view and cached['revision_bound']:
                    timeline = cached['timeline']

                if timeline is None:
                    matches_view = bool(proved_view and tuple(signatures) == cached['signatures'][:len(signatures)])
                    # Checkpoints grow geometrically while looking for an anchor.
                    # A long turn is not projected again for every native 100-row page.
                    payload_bytes = sum(size for _, size in signatures)
                    while not batches or budget:
                        if not batches:
                            native = newest
                            current_signature = tail
                            observed_revision, file_bytes = revision, tail_bytes
                        else:
                            try:
                                native, older_limit = read_page(older_limit, native_cursor)
                                if native is None:
                                    break
                            except HistoryPageTooLarge:
                                # Only the optional older fill can be deferred. Never
                                # skip the record or publish a head without its prompt.
                                if mode != 'recent' or options.get('turnLimit'):
                                    raise
                                candidate = DesktopSessions._project_history(batches, newest, True, False)
                                candidate.meta['syncPageUnavailable'] = True
                                if history_sync.large_recent_start(candidate) is None:
                                    raise
                                timeline = candidate
                                break
                            except BridgeUnavailable:
                                raise
                            except ValueError:
                                if scan:
                                    return {'pending': True, 'scanReset': True}
                                raise
                            current_signature = DesktopSessions._history_page_fingerprint(native)
                            observed_revision, file_bytes = DesktopSessions._history_source_window(provider, native)
                            if file_revision and revision == file_revision:
                                observed_revision = file_revision
                        payload_bytes += current_signature[1]
                        native_history = native.get('history') or {}
                        if revision is not None and observed_revision is not None and observed_revision != revision:
                            return {'pending': True, 'scanReset': True}
                        if observed_revision is None and revision and revision[0] != 'claude-file':
                            revision_bound = False
                        batches.append(native.get('messages', []))
                        signatures.append(current_signature)
                        more = bool(native_history.get('hasMore'))
                        native_cursor = native_history.get('before') if more else None
                        complete = not more and native_history.get('complete', True)
                        if more and (not isinstance(native_cursor, str) or not native_cursor or native_cursor in seen):
                            raise BridgeUnavailable('历史游标未前进，请刷新重试')
                        if native_cursor:
                            seen.add(native_cursor)
                        if matches_view:
                            position = len(signatures) - 1
                            matches_view = (position < len(cached['signatures']) and
                                            current_signature == cached['signatures'][position])
                            if matches_view and len(signatures) == len(cached['signatures']):
                                # An unversioned source must reproduce all contributing
                                # native pages before its existing projection is reused.
                                timeline = cached['timeline']
                                break
                        if not more or len(batches) >= checkpoint and not matches_view:
                            candidate = (watch_timeline if mode == 'recent' and len(batches) == 1 else
                                         DesktopSessions._project_history(batches, newest, more, complete))
                            candidate.meta['syncScanBytes'] = max(file_bytes, payload_bytes)
                            if not more or not history_sync.needs_older(candidate, mode, options):
                                timeline = candidate
                                break
                            checkpoint = len(batches) * 2
            finally:
                _HISTORY_SYNC_LOCAL.in_history_scan = previous_scan
        if timeline is None:
            if file_revision and DesktopSessions._history_transcript_revision(provider, adapter, sid) != file_revision:
                return {'pending': True, 'scanReset': True}
            token = secrets.token_hex(16)
            with self.read_lock:
                if self.binding_epochs[provider] != binding:
                    raise BridgeUnavailable('客户端状态已变化，请重试')
                self.history_scans[token] = {'scope': scope, 'expires': time.monotonic() + 75,
                                            'tail': tail, 'revision': revision, 'limits': (tail_limit, older_limit, reductions),
                                            'state': (native_cursor, batches, seen, signatures, checkpoint, revision_bound)}
                while len(self.history_scans) > 8:
                    self.history_scans.popitem(last=False)
            return {'pending': True, 'scan': token}

        if file_revision and DesktopSessions._history_transcript_revision(provider, adapter, sid) != file_revision:
            return {'pending': True, 'scanReset': True}
        with self.read_lock:
            if self.binding_epochs[provider] != binding or getattr(self, 'adapters', {}).get(provider) is not adapter:
                raise BridgeUnavailable('客户端状态已变化，请重试')
            if getattr(self, 'closed', None) is not None and self.closed.is_set():
                raise BridgeUnavailable('客户端连接已关闭')
            current = self.history_views.get(identity)
            if reuse_slice and current is not cached:
                # A watch or eviction may have retired the view during disk checks.
                return {'pending': True, 'scanReset': True}
            session = newest.get('session') or {}
            idle = session.get('status') == 'idle' and not session.get('requests') and not session.get('loadingHistory')
            if mode != 'watch':
                view = cached if cached and timeline is cached['timeline'] else {
                    'timeline': timeline, 'revision': revision, 'tail': tail, 'reductions': reductions,
                    'revision_bound': revision_bound, 'signatures': tuple(signatures), 'lock': threading.RLock()}
                # Do not republish a concurrent reader's invalidated projection.
                if current is cached:
                    if not reuse_slice:
                        live = (current or {}).get('liveHead')
                        if mode == 'recent':
                            live = ((session.get('status'), bool(session.get('requests')))
                                    if session.get('status') == 'active' or session.get('requests') else None)
                        self.history_views[identity] = {**view, 'expires': time.monotonic() + 45,
                                                        'cwd': session.get('cwd'), 'idle': idle, 'liveHead': live}
                    self.history_views.move_to_end(identity)
                    while len(self.history_views) > 4:
                        self.history_views.popitem(last=False)
            else:
                # Live status and approvals can change before the next log write.
                if current and current['idle'] and (not idle or current['tail'] != tail or current['revision'] != revision):
                    self.history_views.pop(identity)
                view = None
        if view:
            with view['lock']:
                result = history_sync.read(timeline, mode, **options,
                                           **({'from_start': True} if transfer_attachments and mode == 'process' else {}))
        else:
            result = history_sync.read(timeline, mode, **options)
        with self.read_lock:
            if self.binding_epochs[provider] != binding or getattr(self, 'adapters', {}).get(provider) is not adapter:
                raise BridgeUnavailable('客户端状态已变化，请重试')
            if reuse_slice and self.history_views.get(identity) is not cached:
                return {'pending': True, 'scanReset': True}
            if (mode == 'body' and not transfer_attachments and options.get('fileIndex') is None
                    and result.get('next') and result.get('text')
                    and (window or not slice_read and has_stored_text(timeline.details.get(options.get('key'))))):
                current = self.history_views.get(identity)
                if current and current['timeline'] is timeline:
                    current['nextBody'] = (result['key'], result['version'], result['next'])
        if mode == 'recent':
            result['sourceVersion'] = watch_version
        if transfer_attachments:
            result['transferAttachments'] = {row['key']: timeline.source_attachments[row['key']]
                                             for row in result.get('rows', ()) if row['key'] in timeline.source_attachments}
            result['transferSourceComplete'] = timeline.meta.get('syncSourceComplete', False)
        if not history_sync.needs_file_references(mode, result):
            return result
        from bridge.features.workspace.files import workspace_references
        session = newest.get('session') or {}
        if mode == 'body':
            result['files'] = workspace_references([{'role': 'assistant', 'text': result['text']}], session.get('cwd'), host_files=True)
            return result
        result['files'] = workspace_references(history_sync.reference_rows(timeline, result), session.get('cwd'), host_files=True)
        if mode == 'process':
            return result
        result['meta'].update({key: session[key] for key in history_sync.CONTEXT_FIELDS if key in session})
        control = {key: value for key, value in newest.items() if key not in ('messages', 'turns', 'files', 'history')}
        return {**control, **result, 'history': {'before': result['before'], 'hasMore': result['hasMore']}}

    def _conversation(self, provider, sid, body):
        """Project existing native pages; retained display never grants control."""
        allowed = {'historyMode', 'historyBefore', 'historyLimit', 'historyProcess', 'historyDetail',
                   'historyAfter', 'historyVersion', 'historyOffset'}
        if set(body) - allowed or body.get('historyProcess') and body.get('historyDetail'):
            raise ValueError('历史读取参数无效')
        self.require_enabled(provider)
        before_value = body.get('historyBefore', '')
        local_before = before_value if before_value.startswith('timeline.') else None
        token = body.get('historyProcess') or body.get('historyDetail') or local_before
        timeline = None
        with self.read_lock:
            binding = self.binding_epochs[provider]
            scope = (provider, sid, binding)
            native_body = None
            cursor = None
            if token:
                try:
                    prefix, payload, signature, item_key = token.split('.', 3)
                    if prefix != 'timeline' or len(token) > 32768 or not hmac.compare_digest(signature, hmac.new(self.history_cursor_secret, payload.encode(), hashlib.sha256).hexdigest()):
                        raise ValueError()
                    locator = json.loads(base64.urlsafe_b64decode(payload))
                    if locator['scope'] != list(scope):
                        raise ValueError()
                    native_body, epoch = locator['body'], locator['epoch']
                    cursor = epoch + '.' + item_key
                except (ValueError, KeyError, TypeError):
                    raise ValueError('历史游标无效') from None
                timeline = next((value for key, value in self.history_timelines.items()
                                 if key[:3] == scope and value.epoch == epoch), None)
        if native_body is None:
            native_body = {key: body[key] for key in ('historyBefore', 'historyLimit') if key in body}
        value = self.call(provider, 'detail', sid, native_body)
        turns = DesktopSessions._history_turns(value.get('messages', []), value.get('session') or {})
        session = value.get('session') or {}
        before = native_body.get('historyBefore')
        with self.read_lock:
            if self.binding_epochs[provider] != binding:
                raise BridgeUnavailable('客户端状态已变化，请重试')
            # Identity changes retire old projections; normal refreshes reuse
            # the same Timeline and native pagination boundary.
            for key in list(self.history_timelines):
                if key[0] == provider and key[2] != binding:
                    del self.history_timelines[key]
            key = (*scope, before)
            timeline = self.history_timelines.setdefault(key, Timeline())
            recovering = token and timeline.sequence < 0
            timeline.update({'sequence': timeline.sequence + 1, 'turns': turns}, conversation=True)
            fingerprint = hashlib.sha256(json.dumps([(row['key'], row['version']) for row in timeline.rows], separators=(',', ':')).encode()).hexdigest()
            if recovering:
                if fingerprint != locator.get('fingerprint'):
                    timeline.details.clear()
                    raise ValueError('过程记录已变化，请重新展开')
                timeline.epoch = epoch
                for row in timeline.conversation_rows:
                    if row.get('processCursor'):
                        row['processCursor'] = timeline.cursor(row['key'])
            payload = base64.urlsafe_b64encode(json.dumps({'scope': scope, 'body': native_body, 'epoch': timeline.epoch, 'fingerprint': fingerprint}, separators=(',', ':')).encode()).decode()
            signature = hmac.new(self.history_cursor_secret, payload.encode(), hashlib.sha256).hexdigest()
            wrap = lambda raw: 'timeline.' + payload + '.' + signature + '.' + raw.partition('.')[2]
            self.history_timelines.move_to_end(key)
            while len(self.history_timelines) > 16:
                self.history_timelines.popitem(last=False)
            try:
                if body.get('historyProcess'):
                    result = timeline.process(cursor, after=body.get('historyAfter'))
                    result['rows'] = [dict(row, detailCursor=wrap(row['detailCursor'])) for row in result['rows']]
                    return result
                if body.get('historyDetail'):
                    result = timeline.detail(cursor, offset=body.get('historyOffset', 0), version=body.get('historyVersion'))
                    from bridge.features.workspace.files import workspace_references
                    result['files'] = workspace_references([{'role': 'assistant', 'text': result['text']}], session.get('cwd'), host_files=True)
                    return result
                page = timeline.page(limit=100, before=cursor if local_before else None, projection='conversation')
                rows = [dict(row, id=row['key'], detailCursor=wrap(timeline.cursor(row['key'])),
                             **({'processCursor': wrap(row['processCursor'])} if row.get('processCursor') else {})) for row in page['rows']]
                native_history = value.get('history') or {}
                history = {**native_history, 'before': wrap(page['before']) if page['hasMore'] else native_history.get('before'),
                           'hasMore': page['hasMore'] or native_history.get('hasMore', False)}
            finally:
                # Keep identities and bounded previews, never a second retained
                # transcript. Bodies are read through the normal adapter guard.
                timeline.details.clear()
        # Process file references and screenshots stay on the detail route.
        from bridge.features.workspace.files import workspace_references
        return {**value, 'messages': rows, 'turns': [], 'history': history,
                'files': workspace_references(rows, session.get('cwd'), host_files=True)}

    def _delivery_state(self, provider, sid):
        detail = self._adapter_call(provider, 'detail', sid, {'historyLimit': 1})
        session = detail.get('session') or {}
        if session.get('id') != sid:
            return '', False, False, detail
        caps = self._composer_capabilities(detail)
        archived = session.get('archived') is True or detail.get('archived') is True
        connection = session.get('connectionState')
        connected = detail.get('connected') is not False or (
            session.get('controlScope') == 'session' and connection == 'ready')
        ready = connected and not archived and not (detail.get('readOnly') or session.get('readOnly')) and (
            caps.get('send') is True and (caps.get('sendModes') or {}).get('send') is not False and
            session.get('status') == 'idle' and session.get('runtimeKnown') is not False and
            connection not in ('detached', 'closed', 'active', 'awaiting') and
            (connection != 'unknown' or provider == 'deepseek' and detail.get('connected') is True) and
            not (session.get('requests') or detail.get('requests') or detail.get('queued') or session.get('notFullyIdle')))
        try:
            identity = self._draft_account_identity(provider, sid, detail)
        except (OSError, ValueError, KeyError, TypeError, AttributeError, BridgeUnavailable):
            identity = ''
        return identity, ready, archived, detail

    @staticmethod
    def _delivery_observation(detail):
        latest = []
        for name in ('turns', 'messages'):
            values = detail.get(name) or []
            row = values[-1] if isinstance(values, list) and values and isinstance(values[-1], dict) else {}
            latest.append(row.get('id') or row.get('key') or row.get('turnId'))
        return json.dumps(latest if any(latest) else (detail.get('session') or {}).get('updatedAt'))

    def _delivery_receipt(self, provider, sid, rid, account, observation, intent):
        with self.db_lock:
            db = self._receipts(self.adapters[provider])
            old = db.execute('SELECT result FROM requests WHERE id=?', (rid,)).fetchone()
            scope = json.dumps([provider, sid, account], separators=(',', ':'))
            table = db.execute("SELECT 1 FROM sqlite_master WHERE type='table' AND name='offline_delivery_requests'").fetchone()
            blocked = False
            if table:
                bound = db.execute('SELECT scope,fingerprint FROM offline_delivery_requests WHERE id=?', (rid,)).fetchone()
                for result, before in db.execute('SELECT r.result,s.observation FROM requests r JOIN offline_delivery_requests s USING(id) WHERE s.scope=?', (scope,)):
                    status = json.loads(result).get('status')
                    if status in ('unknown', 'uncertain', 'queued') or status in ('accepted', 'sent', 'delivered') and before == observation:
                        blocked = True
                        break
            else:
                bound = None
            if old and bound and bound[0] == scope:
                require_intent(bound[1], intent)
                status = json.loads(old[0]).get('status') or 'unknown'
            else:
                status = 'unknown' if old else 'notFound'
            return status, blocked, scope

    def offline_delivery(self, provider, sid, rid, account, body=None, resolve=None):
        gate = self.locks[provider] if body is None else self._changing(provider, rebind=False)
        with gate:
            self.require_enabled(provider)
            current, ready, archived, detail = self._delivery_state(provider, sid)
            observation = self._delivery_observation(detail)
            intent = delivery_fingerprint(body) if body is not None else None
            status, blocked, scope = (self._delivery_receipt(provider, sid, rid, account, observation, intent)
                                      if current == account else ('notFound', True, None))
            if body is None:
                return delivery_proof(current, account, status=status, ready=ready and not blocked)
            if status != 'notFound':
                return {'id': rid, 'status': status, 'duplicate': True}
            admit_delivery(current, account, ready and not blocked, archived)
            try:
                if resolve is not None:
                    resolve(detail)
            except (ValueError, FileNotFoundError) as exc:
                raise DeliveryBlocked(str(exc)) from exc
            result = self.call(provider, 'send', sid, body, _delivery_scope=(scope, observation, intent))
            return {**result, 'id': rid}

    def call(self, provider, action, sid=None, body=None, *, _delivery_scope=None, _read_suggestion=False):
        if provider not in self.adapters or action not in READS | WRITES:
            raise ValueError('不支持的桌面操作')
        if provider == 'deepseek' and self.deepseek_restore_error:
            raise BridgeUnavailable(self.deepseek_restore_error)
        if action not in ('list', 'projects', 'create', 'create-models', 'account') and (not isinstance(sid, str) or not sid or len(sid) > 512):
            raise ValueError('会话标识无效')
        body = body or {}
        if action in ('side-chat', 'create-side-chat') and (provider != 'antigravity' or
                (action == 'side-chat' and body) or (action == 'create-side-chat' and set(body) != {'id', 'text'})):
            raise ValueError('侧边聊天请求无效')
        if action == 'detail' and body.get('historyMode') == 'conversation':
            return self._conversation(provider, sid, body)
        if any(key in body for key in ('directoryProject', 'projectDirectory')):
            raise ValueError('项目目录必须通过目录选择器登记')
        if action == 'pin':
            self.require_enabled(provider)
            if set(body) not in ({'pinned'}, {'pinned', 'clientId', 'revision'}):
                raise ValueError('聊天置顶设置无效')
            return self.session_pins[provider].set(sid, body['pinned'], body.get('clientId'), body.get('revision'))
        with self.read_lock:
            binding = self.binding_epochs[provider]
        adapter = self.adapters[provider]
        if action == 'prediction':
            return desktop_suggestions.predict(self, provider, sid, body, binding)
        if action == 'archive':
            return self._archive(provider, sid, body)
        if action in ('rename', 'organization'):
            return self._session_metadata(provider, action, sid, body)
        if action == 'account':
            return self._account_models(provider, refresh=body.get('refresh') is True)
        if action == 'create-models':
            return self.creation_models(provider, body)
        if action == 'catalog' and body.get('section') == 'models':
            return self._catalog_models(provider, sid, body)
        if action == 'artifact' and (provider != 'antigravity' or set(body) != {'documentId', 'version'}
                                     or not isinstance(body.get('version'), str)
                                     or not re.fullmatch(r'[0-9a-f]{64}', body['version'])):
            raise ValueError('会话文档请求无效')
        if action in ('revert', 'revert-preview'):
            allowed = {'stepIndex', 'messageId'}
            if action == 'revert':
                allowed.update(('id', 'conversationOnly', 'revision'))
            if (provider != 'antigravity' or set(body) - allowed or type(body.get('stepIndex')) is not int
                    or body['stepIndex'] < 0 or type(body.get('conversationOnly', True)) is not bool
                    or any(not isinstance(body.get(k), str) or not re.fullmatch(r'[0-9a-f]{64}', body[k])
                           for k in ('messageId', 'revision') if k == 'messageId' or k in body)):
                raise ValueError('撤回参数无效')
        if action in READS and not (action == 'access' and 'mode' in body):
            result = self._read(provider, action, sid, body)
            surface_scope = result.pop('_surfaceAccountScope', None) if action == 'detail' and isinstance(result, dict) else None
            candidate = result.pop('_nativeSuggestion', None) if action == 'detail' and isinstance(result, dict) else None
            if action == 'list':
                rows = result.get('sessions', [])
                metadata = self.display_metadata.read_all() if rows else {}
                result['sessions'] = [self.display_metadata.decorate(self._display_scope(provider, row), row, metadata)
                                      for row in rows]
            if action == 'detail' and result.get('session'):
                if callable(getattr(type(adapter), 'resume_step', None)) and result.get('capabilities', {}).get('resume'):
                    result['capabilities'] = {**result['capabilities'], 'progressiveResume': True}
                row = result['session']
                row.pop('composerPrediction', None)
                result['session'] = self.display_metadata.decorate(self._display_scope(provider, row), row)
            if action == 'projects':
                environments = self._project_environments(provider)
                result['createModels'] = True
                for project in result.get('projects', []):
                    environment = next((row for row in environments
                        if row['host'] == project.get('host', 'local') and
                        row['surface'] == project.get('surface', 'desktop')), None)
                    if environment:
                        project['environment'] = environment['key']
                keys = {row['key'] for row in environments}
                registered = [self._public_project(row) for row in self.directory_projects.list(
                    {row['host'] for row in environments})
                    if row.get('provider') == provider and row.get('environment') in keys]
                result['projects'] = result.get('projects', []) + registered
                result['environments'] = [self._public_project(row) for row in environments]
            if action == 'detail' and result.get('session'):
                if (body.get('background') is True or
                        provider == 'antigravity' and bool(body.get('historyBefore')) or
                        result.get('readOnly') is True or result['session'].get('readOnly') is True or
                        provider == 'zcode' and result['session'].get('controlScope') == 'session' and
                        result.get('capabilities', {}).get('models') is False):
                    result['modelCatalogIdentity'] = result['draftAccountIdentity'] = ''
                    return result
                prev_scope = getattr(_DETAIL_SCOPE_LOCAL, 'antigravity_surface_scope', None)
                try:
                    _DETAIL_SCOPE_LOCAL.antigravity_surface_scope = (
                        (id(adapter), result['session'].get('surfaceDirKey'), surface_scope)
                        if (provider == 'antigravity' and isinstance(surface_scope, str) and surface_scope)
                        else None
                    )
                    result['modelCatalogIdentity'] = self._model_identity(provider, sid)
                except (ClaudeLoginDatabaseUnavailable, BridgeUnavailable) as error:
                    if provider != 'antigravity' and not isinstance(error, ClaudeLoginDatabaseUnavailable):
                        raise
                    if provider == 'antigravity':
                        result['modelCatalogIdentity'] = result['draftAccountIdentity'] = ''
                        result['notice'] = 'Antigravity 账号暂不可读，已保留历史和草稿；请稍后重试模型设置'
                        return result
                    # History was read from its native owner. Only account-bound
                    # capabilities require the unreadable Desktop fingerprint.
                    result['modelCatalogIdentity'] = result['draftAccountIdentity'] = ''
                    result.pop('draftContinuation', None)
                    caps = result.get('capabilities') or result['session'].get('capabilities', {})
                    result['capabilities'] = {**caps, 'models': False, 'effort': False,
                                              'manualModels': False, 'manualEffort': False}
                    result['notice'] = 'Claude 账号暂不可读，模型切换与账号草稿暂不可用'
                    return result
                finally:
                    _DETAIL_SCOPE_LOCAL.antigravity_surface_scope = prev_scope
                suggestions = {}
                try:
                    result['draftAccountIdentity'] = self._draft_account_identity(
                        provider, sid, result, suggestions=suggestions)
                except (OSError, ValueError, KeyError, TypeError, AttributeError, BridgeUnavailable):
                    result['draftAccountIdentity'] = ''
                if not body.get('historyBefore'):
                    suggestion = desktop_suggestions.hint(self, provider, sid, result, binding,
                                                          routes=suggestions, candidate=candidate)
                    if suggestion:
                        result['session']['composerPrediction'] = suggestion
                        if _read_suggestion and suggestion['status'] == 'ready':
                            result['_nativeSuggestion'] = candidate
                hint = result.pop('draftContinuation', None)
                session = result['session']
                if (provider == 'claude' and result['draftAccountIdentity'] and hint and
                        session.get('runtime') == 'wsl' and hint.get('entry') == session.get('host') and
                        hint.get('id') == sid and hint.get('accountIdentity') == session.get('draftAccountIdentity')):
                    result['draftContinuation'] = {**hint, 'accountIdentity': result['draftAccountIdentity'],
                        'previousAccountIdentities': [draft_identity('claude', 'wsl-cli', hint['entry'], identity)
                            for identity in hint.get('previousAccountIdentities', [])]}
            return result
        rid = str(uuid.UUID(body.get('id', '')))
        progressive = action == 'resume' and body.get('progressive') is True
        if 'progressive' in body and (not progressive or set(body) != {'id', 'progressive'} or
                                      not callable(getattr(type(adapter), 'resume_step', None))):
            raise ValueError('会话接续请求无效')
        if action == 'compact' and set(body) != {'id'}:
            raise ValueError('上下文压缩请求无效')
        if action == 'stop-task' and (set(body) != {'id', 'taskId'} or
                not isinstance(body.get('taskId'), str) or not 1 <= len(body['taskId']) <= 512):
            raise ValueError('后台任务标识无效')
        if action == 'queue-action' and (not isinstance(body.get('queueId'), str) or not body['queueId'].strip() or
                body.get('operation') not in ('steer', 'queue', 'cancel', 'edit')):
            raise ValueError('排队操作请求无效')
        if action == 'send' and (not isinstance(body.get('text'), str) or
                                 not body['text'].strip() and not (body.get('resolvedImages') or body.get('resolvedFiles') or body.get('references')) or len(body['text']) > 100000):
            raise ValueError('请输入 1–100000 字的消息')
        if action == 'create' and (not isinstance(body.get('title', ''), str) or len(body.get('title', '')) > 120):
            raise ValueError('聊天名称不能超过 120 字')
        if action == 'send' and 'workMode' in body:
            if body['workMode'] not in ('default', 'plan', 'goal') or body.get('mode', 'send') != 'send':
                raise ValueError('工作模式仅用于发送新消息')
            if body['workMode'] == 'goal' and any(body.get(key) for key in ('references', 'resolvedImages', 'resolvedFiles', 'plugins')):
                raise ValueError('请先发送附件和 Skill，再单独设定目标')
        if action == 'goal':
            if provider == 'antigravity':
                if body.get('operation') != 'set' or set(body) - {'id', 'operation', 'objective'}:
                    raise ValueError('目标操作无效，请刷新会话后重试')
                if not isinstance(body.get('objective'), str) or not 1 <= len(body['objective'].strip()) <= 4000:
                    raise ValueError('请输入 1–4000 字的目标')
            else:
                if body.get('operation') not in ('pause', 'resume', 'clear', 'edit') or not isinstance(body.get('expected'), dict):
                    raise ValueError('目标操作无效，请刷新会话后重试')
                if body['operation'] == 'edit' and (not isinstance(body.get('objective'), str) or not 1 <= len(body['objective'].strip()) <= 4000):
                    raise ValueError('请输入 1–4000 字的目标')
        if action == 'edit-message' and (set(body) != {'id', 'messageId', 'text'} or not isinstance(body.get('text'), str) or not 1 <= len(body['text'].strip()) <= 100000):
            raise ValueError('请输入 1–100000 字的消息')
        if action in ('fork', 'edit-message') and (set(body) - {'id', 'messageId', *(['text'] if action == 'edit-message' else [])} or
                                 not isinstance(body.get('messageId'), str) or
                                 not body['messageId'].strip() or len(body['messageId']) > 512):
            raise ValueError('请选择原会话中可分支的消息')
        from bridge.features.sessions.creation_models import intent as creation_intent
        fingerprint = hashlib.sha256(json.dumps([provider, action, sid, creation_intent(body) if action == 'create' else body], sort_keys=True).encode()).hexdigest()
        # Normal chat writes keep progress reads available; account/lifecycle
        # operations additionally invalidate the connector binding.
        interrupt = action in ('stop', 'stop-task') and getattr(type(adapter), 'concurrent_stop', False) is True
        with self._changing(provider, rebind=False, interrupt=interrupt):
            if interrupt and (adapter is not self.adapters[provider] or binding != self.binding_epochs[provider]):
                raise BridgeUnavailable('客户端接入已变化，停止尚未提交，请刷新后重试')
            if self.config.get('enabled', {}).get(provider) is False and not (provider == 'claude' and self._wsl_claude_enabled()):
                raise ValueError('此应用已关闭，请在应用管理中开启')
            native_claude_model_write = (provider == 'claude' and action == 'settings' and
                                         ('model' in body or 'effort' in body) and sid in adapter.index)
            if action == 'settings' and ('modelCatalogIdentity' in body or native_claude_model_write or provider == 'antigravity'):
                current_identity = self._model_identity(provider, sid)
                if 'modelCatalogIdentity' in body and (not body['modelCatalogIdentity'] or
                                                       current_identity != body['modelCatalogIdentity']):
                    raise ValueError('账号已切换，请重新打开模型设置')
            scope = None
            if provider == 'claude':
                from bridge.features.accounts.wsl_account_guard import request_scope
                scope = request_scope(self, provider, action, sid, body)
            reference_files = []
            if action == 'send' and 'references' in body:
                try:
                    workspace = self.workspace_bridge(provider, sid, for_send=True)
                    references = body['references']
                    if provider == 'zcode':
                        from bridge.clients.zcode.attachments import confirmed_references
                        references = confirmed_references(references)
                    reference_files = workspace.workspace(sid, 'references', {'references': references})
                    if provider == 'zcode':
                        for requested, item in zip(references, reference_files):
                            if item.get('kind') != 'file':
                                raise ValueError('当前接入只能添加单个文件，请打开文件夹后选择文件')
                            if requested.get('scope') == 'host':
                                item['asAttachment'] = True
                    if len(reference_files) + len(body.get('resolvedImages', [])) + len(body.get('resolvedFiles', [])) > 10:
                        raise ValueError('每条消息最多添加 10 个不同附件')
                except (ValueError, FileNotFoundError) as exc:
                    if _delivery_scope is not None:
                        raise DeliveryBlocked(str(exc)) from exc
                    raise
            cached = None
            with self.db_lock:
                db = None
                try:
                    db = self._receipts(adapter)
                    if action == 'revert' and self._has_blocking_receipts(
                            db, provider, adapter, sid=sid, exclude_rid=rid, statuses=('unknown', 'uncertain', 'queued')):
                        raise ValueError('请先核对 Antigravity 待确认操作或处理待发消息，再撤回对话')
                    result = {'status': 'unknown', 'id': rid, 'message': '结果待核对，请检查桌面原会话；相同请求不会重复执行'}
                    inserted = db.execute('INSERT OR IGNORE INTO requests VALUES (?,?,?)', (rid, fingerprint, json.dumps(result))).rowcount
                    if inserted:
                        db.execute('CREATE TABLE IF NOT EXISTS request_owners (id TEXT PRIMARY KEY, provider TEXT NOT NULL, sid TEXT NOT NULL)')
                        db.execute('INSERT INTO request_owners VALUES (?,?,?)', (rid, provider, sid or ''))
                    if inserted and _delivery_scope is not None:
                        db.execute('CREATE TABLE IF NOT EXISTS offline_delivery_requests (id TEXT PRIMARY KEY, scope TEXT NOT NULL, observation TEXT NOT NULL, fingerprint TEXT NOT NULL)')
                        db.execute('CREATE INDEX IF NOT EXISTS offline_delivery_scope ON offline_delivery_requests(scope)')
                        db.execute('INSERT INTO offline_delivery_requests VALUES (?,?,?,?)', (rid, *_delivery_scope))
                    if inserted and reference_files and provider == 'zcode':
                        from bridge.clients.zcode.attachments import remember_project_files
                        remember_project_files(db, sid, rid, reference_files)
                    if inserted and scope is not None:
                        db.execute('CREATE TABLE IF NOT EXISTS request_scopes (id TEXT PRIMARY KEY, provider TEXT, host TEXT, sid TEXT)')
                        db.execute('INSERT INTO request_scopes VALUES (?,?,?,?)', (rid, *scope))
                    db.commit()
                    if not inserted:
                        old = db.execute('SELECT fingerprint,result FROM requests WHERE id=?', (rid,)).fetchone()
                        if _delivery_scope is not None:
                            bound = db.execute('SELECT scope,fingerprint FROM offline_delivery_requests WHERE id=?', (rid,)).fetchone() if db.execute(
                                "SELECT 1 FROM sqlite_master WHERE type='table' AND name='offline_delivery_requests'").fetchone() else None
                            if not bound or bound[0] != _delivery_scope[0]:
                                return {'status': 'unknown', 'id': rid}
                            require_intent(bound[1], _delivery_scope[2])
                        if old[0] != fingerprint:
                            raise ValueError('相同请求 ID 不能用于不同操作')
                        cached = json.loads(old[1])
                        if (provider == 'zcode' and action == 'send' and cached.get('status') == 'unknown'
                                and type(cached.get('windowReceiptAfter')) is int):
                            checked = adapter.check_window_receipt(sid, body, cached)
                            if checked['status'] == 'accepted':
                                db.execute('UPDATE requests SET result=? WHERE id=?', (json.dumps(checked), rid))
                                db.commit()
                            return checked
                        if not progressive or cached.get('status') != 'pending':
                            return cached
                except sqlite3.OperationalError as exc:
                    if db is not None:
                        db.rollback()
                    if any(word in str(exc).lower() for word in ('locked', 'busy')):
                        raise BridgeUnavailable('接入的操作记录正被另一网关占用，请停止旧网关后重试') from None
                    raise
            try:
                dispatched = body
                if action == 'send' and reference_files:
                    dispatched = {key: value for key, value in body.items() if key != 'references'}
                    dispatched['resolvedReferences'] = reference_files
                if action == 'create':
                    project = self.directory_projects.get(body.get('projectKey'))
                    if project and project.get('provider') == provider:
                        environment = self._project_environment(provider, project['environment'])
                        self._project_directory(environment, project['cwd'], expected=project['directoryIdentity'])
                        dispatched = {**body, 'directoryProject': {**environment, **project}}
                    from bridge.features.sessions.creation_models import requested, validate
                    if requested(body):
                        try:
                            validate(body, self.creation_models(provider, body))
                        except (OSError, ValueError) as error:
                            raise ResumePreflightBlocked(str(error)) from error
                    dispatched = {key: value for key, value in dispatched.items()
                                  if key not in ('environment', 'modelCatalogIdentity')}
                work_mode = dispatched.get('workMode') if action == 'send' else None
                if work_mode is not None:
                    detail = self._adapter_call(provider, 'detail', sid, {})
                    caps = detail.get('capabilities', {})
                    if not caps.get('goal' if work_mode == 'goal' else 'plan'):
                        raise ValueError('当前客户端未提供此原生工作模式')
                    if work_mode == 'goal':
                        if len(dispatched['text']) > 4000:
                            raise ValueError('目标不能超过 4000 字')
                        result = self._adapter_call(provider, 'goal', sid, {'id': rid, 'operation': 'set', 'objective': dispatched['text']})
                    else:
                        if detail['session'].get('collaborationMode', 'default') != work_mode:
                            mode_result = self._adapter_call(provider, 'work-mode', sid, {'id': str(uuid.uuid5(uuid.UUID(rid), 'work-mode')), 'mode': work_mode})
                            if mode_result.get('status') not in ('accepted', 'ready'):
                                raise BridgeUnavailable('原生模式未确认，消息未发送')
                        result = self._adapter_call(provider, action, sid, {key: value for key, value in dispatched.items() if key != 'workMode'})
                else:
                    result = (self._resume_step(provider, adapter, sid, rid, bool(inserted)) if progressive
                              else self._adapter_call(provider, action, sid, dispatched))
            except ResumePreflightBlocked as exc:
                result = {'status': 'blocked', 'id': rid, 'message': str(exc)}
            except Exception as exc:
                # The desktop may already have accepted a command before a timeout.
                # Do not turn an uncertain outcome into a safe-to-retry failure.
                result['message'] = str(exc) if isinstance(exc, (ValueError, BridgeUnavailable)) else result['message']
            if progressive and result.get('status') != 'pending':
                self.pending_resumes[provider].pop(rid, None)
            if cached == result:
                return result
            with self.db_lock:
                db.execute('UPDATE requests SET result=? WHERE id=?', (json.dumps(result), rid))
                db.commit()
            return result

    def notification_rows(self):
        """Read live desktop state without connecting, activating or creating chats."""
        if not self.gateway_running or self.closed.is_set():
            return []
        rows = []
        with getattr(self.adapters, 'lock', nullcontext()):
            providers = tuple(self.adapters)
        for provider in providers:
            if not self.enabled(provider):
                continue
            try:
                status = self._client_status(provider)
                if status.get('connected') is not True and not (provider == 'claude' and status.get('cliAvailable') is True):
                    continue
                listing = self._read(provider, 'list')
                if listing.get('connected') is False:
                    continue
                for row in listing.get('sessions', []):
                    if isinstance(row, dict) and isinstance(row.get('id'), str) and row['id']:
                        rows.append({**row, 'host': 'desktop:' + (self.instance.id if self.instance else provider), 'provider': provider})
            except (OSError, ValueError, BridgeUnavailable):
                continue
        if self.instances is not None:
            for entry in self.instances.metadata():
                if entry['family'] == 'codex' or not entry['enabled']:
                    continue
                try:
                    rows.extend(self.resolve_instance(entry['family'], entry['id']).notification_rows())
                except (OSError, ValueError, BridgeUnavailable):
                    continue
        return rows

    def notification_detail(self, provider, sid):
        """Read desktop detail for notification scanning, preferring lightweight mode when supported."""
        adapter = self.adapters[provider] if provider in self.adapters else None
        if getattr(adapter, 'supports_lightweight_detail', False) is True:
            return self.call(provider, 'detail', sid, {'background': True})
        return self.call(provider, 'detail', sid)

    def _client_status(self, provider, *, probe=False):
        # Disabled native access must not probe a running App, CLI or SSH hosts.
        # WSL Claude remains a separate enabled endpoint, without a native probe.
        if not probe and not self.native_enabled(provider):
            discovery = getattr(self.adapters.get(provider), 'discovery', {})
            if provider == 'claude' and not discovery:
                discovery = self.config.get('discovered', {}).get(provider, {})
            return {'connected': False, 'cliAvailable': provider == 'claude' and self._wsl_claude_enabled(),
                    'automaticConnection': discovery.get('automaticConnection') if isinstance(discovery, dict) else None}
        adapter = self.adapters[provider]
        return adapter.call('status') if provider == 'deepseek' else adapter.status()

    def status(self):
        result = {}
        with getattr(self.adapters, 'lock', nullcontext()):
            providers = tuple(self.adapters)
        for provider in providers:
            try:
                # A plugin manager can finish reloading after our first read. The
                # lazy factory still verifies the saved instance before any I/O.
                if provider == 'deepseek' and self.deepseek_restore_error and not self.config.get('deepseekManualBinding'):
                    raise BridgeUnavailable(self.deepseek_restore_error)
                value = self._client_status(provider)
            except (ValueError, OSError):
                value = {'connected': False}
            result[provider] = value
        return result

    def _wsl_claude_enabled(self):
        if self.claude_wsl is None:
            return False
        with self.claude_wsl.lock:
            return any(row.get('enabled', True) for row in self.claude_wsl.entries)

    def image_preview(self, provider, sid, identifier):
        self.require_enabled(provider)
        return self.history_images.preview(provider, sid, identifier,
            lambda source: self._adapter_call(provider, 'image', sid, {'source': source}))

    def _adapter_call(self, provider, action, sid, body):
        adapter = self.adapters[provider]
        if self.instance is not None and action in WRITES | {'work-mode', 'project-trust'}:
            from bridge.clients.lifecycle import inspect_client
            from bridge.clients.profile_process import require_owned
            descriptor = self._descriptor(provider)
            native = inspect_client(descriptor)
            if not native['running']:
                raise BridgeUnavailable('请先开启此独立配置的原生应用')
            require_owned(descriptor, native)
            self.instance_owner.registry.pin_initialized_roots(self.instance.id)
            if provider == 'deepseek':
                from bridge.clients.instances import require_deepseek_account
                require_deepseek_account(self, action, sid, body or {})
        if provider != 'claude' or self.config.get('enabled', {}).get('claude', False) or not self._wsl_claude_enabled():
            return adapter.call(action, sid, body)
        remote = adapter.remote_cli.wsl
        if action == 'list':
            return remote.listing()
        if action == 'projects':
            return {'projects': [{key: value for key, value in row.items() if key not in ('origin', 'alias')}
                                 for row in remote.projects()], 'createRequiresMessage': True}
        if action == 'create':
            project = body.get('directoryProject') or next((row for row in remote.projects()
                if row['key'] == body.get('projectKey')), None)
            if not project or not project['host'].startswith('wsl-claude:'):
                raise ValueError('请选择已开启的 WSL Claude Code 项目')
            return adapter.create_cli(project, body)
        if not remote.contains(sid):
            raise ValueError('找不到已开启的 WSL Claude Code 会话')
        return remote.call(action, sid, body)

    def navigation_clients(self):
        """Configured native/WSL targets, without probing processes or connections."""
        with self.read_lock, getattr(self.adapters, 'lock', nullcontext()):
            enabled = self.config.get('enabled', {})
            targets = [provider for provider in ('codex', *self.adapters)
                       if enabled.get(provider, provider == 'codex')]
        entries = getattr(self.bridge, 'entries', None)
        return targets + (list(entries.hosts()) if entries is not None else []) + (
            [row['id'] for row in self.instances.metadata() if row['enabled'] and row['family'] != 'codex']
            if self.instances is not None else [])

    def native_enabled(self, provider):
        if self.instance is not None:
            if provider != self.instance.family:
                return False
            return any(row['id'] == self.instance.id and row['enabled']
                       for row in self.instance_owner.registry.list(provider))
        return bool(self.config.get('enabled', {}).get(provider, provider == 'codex'))

    def enabled(self, provider):
        if self.instance is not None:
            return self.native_enabled(provider)
        if isinstance(provider, str) and provider.startswith(('claude:', 'deepseek:', 'zcode:')):
            return any(row['id'] == provider and row['enabled'] for row in self.instances.metadata())
        if isinstance(provider, str) and provider.startswith(('wsl:', 'codex:')):
            entries = getattr(self.bridge, 'entries', None)
            return bool(entries and entries.enabled(provider))
        native = self.native_enabled(provider)
        return bool(native or provider == 'claude' and self._wsl_claude_enabled())

    def require_enabled(self, provider):
        if self.instance is not None:
            self.instance_owner.registry.resolve(provider, self.instance.id, require_enabled=True)
        elif isinstance(provider, str) and provider.startswith(('claude:', 'deepseek:', 'zcode:')):
            self.instances.registry.resolve(provider.split(':')[0], provider, require_enabled=True)
            return
        if provider == 'deepseek' and self.deepseek_restore_error:
            raise BridgeUnavailable(self.deepseek_restore_error)
        if not self.enabled(provider):
            raise ValueError('此应用已关闭，请在应用管理中开启')

    @staticmethod
    def _deepseek_endpoint(adapter):
        # An unchanged live endpoint may still be running the previous connector
        # source. Keep its restart action until a different host generation runs.
        try:
            value = json.loads((adapter.directory/'endpoint.json').read_text())
            return {'port': value['port'], 'pid': value['pid']}
        except (OSError, ValueError, KeyError, TypeError):
            return None

    @staticmethod
    def _deepseek_restart_pending(setup, endpoint, connected, revision=None):
        if setup.get('setupStatus') != 'restart-required':
            return False
        if setup.get('requiredBridgeRevision'):
            return not connected or revision != setup['requiredBridgeRevision']
        if connected and revision == BRIDGE_REVISION:
            return False
        if not connected or endpoint is None:
            return True
        previous = setup.get('restartEndpoint')
        if previous is not None:
            return previous == endpoint
        # A previously live connector with no readable identity cannot prove
        # it reloaded. Only an explicit restart can clear that uncertain case.
        return setup.get('restartConnected', True)

    def _discovery_preferences(self):
        from bridge.app.desktop import Desktop
        preferences = {**Desktop(self.directory.parent).preferences(),
                       **{key: value for key, value in self.config.items()
                          if key.endswith(('Home', 'Application', 'Applications'))}}
        selected = preferences.get('claudeApplication')
        previous = self.config.get('discovered', {}).get('claude', {})
        if selected and previous.get('executable') == selected and previous.get('applicationUserModelId'):
            preferences['claudeInstallation'] = {key: previous[key] for key in
                ('executable', 'packageFamilyName', 'applicationUserModelId') if previous.get(key)}
        if self.bridge:
            index = self.bridge.accounts.index
            if index.get('desktopExecutableSource') != 'scan':
                preferences['desktopExecutable'] = index.get('desktopExecutable')
                if index.get('desktopExecutableSource') == 'manual':
                    preferences['desktopExecutableSource'] = 'manual'
                previous = self.config.get('discovered', {}).get('codex', {})
                if previous.get('executable') == index.get('desktopExecutable') and previous.get('packageFamilyName'):
                    preferences['desktopInstallation'] = {key: previous[key] for key in
                        ('executable', 'packageFamilyName', 'applicationUserModelId') if previous.get(key)}
                elif sys.platform == 'win32' and not index.get('desktopExecutableSource') and index.get('desktopExecutable'):
                    from bridge.platforms.windows.discovery_ext import legacy_package_application
                    identity = legacy_package_application(index['desktopExecutable'], previous)
                    if identity:
                        preferences['desktopInstallation'] = identity
        return preferences

    def _prepare_discovered(self, provider, row):
        outcomes = self.config.setdefault('setup', {})
        with self._changing(provider):
            try:
                if provider == 'claude':
                    options = {'explicit_home': True} if row.get('dataDirectoryExplicit') else {}
                    status = self.adapters[provider].configure(row['executable'], row['dataDirectory'], **options)
                    outcomes[provider] = {'setupStatus': status.get('setupState', 'discovered'),
                                          'reason': status.get('reason', '')}
                else:
                    adapter = self.adapters.get(provider)
                    if adapter is None or str(adapter.home) != row['dataDirectory']:
                        adapter = DeepSeek(self.directory/'deepseek', row['dataDirectory'])
                        self.adapters[provider] = adapter
                    self.config['deepseekHome'] = str(adapter.home)
                    installed = adapter.discover_existing()
                    self.deepseek_restore_error = None
                    if installed.get('reused'):
                        self.config['deepseekAdapterDirectory'] = str(adapter.directory)
                    if installed.get('updateRequired'):
                        from bridge.clients.lifecycle import inspect_client
                        native = inspect_client(row)
                        if native['running'] and not native.get('mainPids'):
                            outcomes[provider] = {'setupStatus': 'failed',
                                'reason': '检测到残留 Harness 后台实例且无法核对任务状态，请在电脑端退出 Harness 后重试'}
                        else:
                            outcomes[provider] = {'setupStatus': 'restart-required', 'reason': UPDATE_REASON,
                                                  'requiredBridgeRevision': BRIDGE_REVISION}
                    elif not installed.get('installed'):
                        outcomes[provider] = {'setupStatus': 'discovered',
                                              'reason': '已发现客户端，启用后随网关启动并接入'}
            except (ValueError, OSError, subprocess.SubprocessError) as exc:
                outcomes[provider] = {'setupStatus': 'failed', 'reason': str(exc)}
                if provider == 'deepseek':
                    self.deepseek_restore_error = str(exc)

    def scan(self, setup=True, *, scan_wsl=True, inventory_only=False):
        if self.instance is not None:
            from bridge.clients.instances import scan_profile
            return scan_profile(self)
        # Discovery only: neither a GUI refresh nor a manual rescan launches apps.
        # Keep the old setup argument for callers from older desktop packages.
        from bridge.clients.discovery import (discover_clients, inventory_current, inventory_preferences,
                                              inventory_fingerprint, inventory_registration)
        with self.client_lock:
            preferences = self._discovery_preferences()
            if self.settings_unavailable:
                self.config['discovered'] = discover_clients(preferences)
                return {**self.clients(refresh=True), 'errors': []}
            custom_claude = bool(self.instances and self.instances.metadata('claude'))
            if custom_claude and not preferences.get('claudeHome'):
                preferences['claudeHome'] = self.instances.default_claude_home()
            if sys.platform == 'win32' and (scan_wsl and not inventory_only or inventory_only and not self.wsl_inventory_scanned):
                self._scan_wsl_inventory()
            if inventory_only and inventory_current(self.config, preferences):
                previous = self.config.get('discovered', {})
                if not any(row.get('pendingInstallation') for row in previous.values()):
                    return {**self.clients(refresh=True), 'errors': self.wsl_inventory_errors}
                discovered = {provider: dict(row.get('pendingInstallation') or row) for provider, row in previous.items()}
            else:
                discovered = discover_clients(preferences)
            previous_discovered = self.config.get('discovered', {})
            discovered = self._retain_running_installations(discovered, preferences)
            if custom_claude and not self.config.get('claudeHome'):
                discovered['claude']['dataDirectoryExplicit'] = False
            fingerprint = inventory_fingerprint(discovered, preferences)
            registration = inventory_registration(discovered)
            if self.bridge:
                accounts = self.bridge.accounts
                codex = discovered.get('codex', {})
                selected = accounts.index.get('desktopExecutable')
                replacement = codex.get('replacesExecutable')
                same_installation = bool(selected and selected == preferences.get('desktopExecutable') == replacement)
                if accounts.index.get('desktopExecutableSource') == 'scan' or same_installation:
                    with _closing_gate(accounts.lock, opening=True):
                        selected = accounts.index.get('desktopExecutable')
                        same_installation = bool(selected and selected == preferences.get('desktopExecutable') == replacement)
                        if accounts.index.get('desktopExecutableSource') == 'scan' or same_installation:
                            executable = codex.get('executable')
                            if executable and executable != selected:
                                accounts.index['desktopExecutable'] = executable
                                accounts.save()
            claude = discovered.get('claude', {})
            if (claude.get('applicationUserModelId') and self.config.get('claudeApplication')
                    and self.config['claudeApplication'] == claude.get('replacesExecutable')):
                self.config['claudeApplication'] = claude['executable']
            self.config['discovered'] = discovered
            self.config['discoveryRevision'] = DISCOVERY_REVISION
            self.config['discoveryPreferences'] = inventory_preferences(preferences)
            self.config['discoveryFingerprint'] = fingerprint
            self.config['discoveryPackages'] = registration
            reader = getattr(self.bridge, 'catalog_reader', None)
            if reader is not None:
                reader.follow_runtime(previous_discovered.get('codex', {}).get('runtime'),
                                      discovered.get('codex', {}).get('runtime'))
            with self.read_lock:
                self._configure_zcode()
                self._configure_antigravity()
            outcomes = self.config.setdefault('setup', {})
            for provider in ('claude', 'deepseek'):
                if provider == 'deepseek' and self.config.get('deepseekManualBinding'):
                    continue  # Discovery cannot replace an explicit plugin binding.
                row = discovered[provider]
                if inventory_only and ({key: value for key, value in row.items() if key != 'pendingInstallation'} ==
                                       {key: value for key, value in previous_discovered.get(provider, {}).items() if key != 'pendingInstallation'}):
                    continue
                if not row['installed']:
                    outcomes[provider] = {'setupStatus': 'not-installed', 'reason': '尚未安装此客户端'}
                    continue
                if inventory_only and not self.native_enabled(provider):
                    if outcomes.get(provider, {}).get('setupStatus') in (None, 'not-installed'):
                        outcomes[provider] = {'setupStatus': 'discovered', 'reason': '已发现客户端，启用后接入'}
                    continue
                self._prepare_discovered(provider, row)
            self._save_client_settings(self.config)
            self.client_cache = None
            probe_dsh = not inventory_only and discovered['deepseek']['installed'] and not self.config.get('deepseekManualBinding')
            return {**self.clients(refresh=True, probe='deepseek' if probe_dsh else None), 'errors': self.wsl_inventory_errors}

    def _retain_running_installations(self, discovered, preferences):
        """An updater's new path must not hide a still-running previous image."""
        from bridge.clients.desktop_app import process_inventory
        from bridge.clients.discovery import inventory_fingerprint
        previous = self.config.get('discovered', {})
        changed, result = {}, dict(discovered)
        for provider, old in previous.items():
            fresh = discovered.get(provider, {})
            # History or a second surface can keep the provider installed during an upgrade.
            # Watch only previously verified paths and retire each watch on rediscovery.
            current = fresh.get('installations', {})
            missing = {key: paths for key, paths in old.get('missingInstallationPaths', {}).items()
                       if key not in current}
            for key, installation in old.get('installations', {}).items():
                if key not in current:
                    missing[key] = sorted(inventory_fingerprint({key: installation}, {}))
            if missing:
                fresh = {**fresh, 'missingInstallationPaths': missing}
                result[provider] = fresh
            if not fresh.get('installed') and (old.get('installed') or old.get('installationWatchPaths')):
                # Preserve known entry points through an updater's remove/install gap.
                watch = set(inventory_fingerprint({provider: old}, {}))
                parents = {str(parent) for native in [old, *old.get('installations', {}).values()]
                           if native.get('executable') for parent in Path(native['executable']).parents}
                watch.update(set(self.config.get('discoveryFingerprint', {})) & parents)
                fresh = {**fresh, 'installationWatchPaths': sorted(watch)}
                if old.get('packageFamilyName'):
                    fresh['packageFamilyName'] = old['packageFamilyName']
                result[provider] = fresh
            old_paths = {row['executable'] for row in [old, *old.get('installations', {}).values()] if row.get('executable')}
            new_paths = {row['executable'] for row in [fresh, *fresh.get('installations', {}).values()] if row.get('executable')}
            if old_paths - new_paths:
                changed[provider] = old_paths - new_paths
                if fresh and old.get('dataDirectory') and not preferences.get(provider+'Home'):
                    # A different GUI installation does not select a new account profile.
                    result[provider] = {**fresh, 'dataDirectory': old['dataDirectory']}
                    if 'dataDirectoryExplicit' in old:
                        result[provider]['dataDirectoryExplicit'] = old['dataDirectoryExplicit']
        if not changed:
            return result
        states = process_inventory({path for paths in changed.values() for path in paths})
        for provider, paths in changed.items():
            if any(states[Path(path)]['pids'] for path in paths):
                old = {key: value for key, value in previous[provider].items() if key != 'pendingInstallation'}
                candidate = result.get(provider) or {'id': provider, 'installed': False, 'executable': '',
                                                    'dataDirectory': old.get('dataDirectory', '')}
                result[provider] = {**old, 'pendingInstallation': dict(candidate)}
        return result

    def _refresh_installation_inventory(self):
        if self.settings_unavailable or self.instance is not None or not self.config.get('discovered'):
            return False
        from bridge.clients.discovery import inventory_current
        if (not inventory_current(self.config, self._discovery_preferences()) or
                any(row.get('pendingInstallation') for row in self.config['discovered'].values())):
            self.scan(scan_wsl=False, inventory_only=True)
            return True
        return False

    def _codex_preparation_target(self, descriptor):
        """Observe registered updates even when no client list is open."""
        current = self.config.get('discovered', {}).get('codex', descriptor)
        family = current.get('packageFamilyName')
        if sys.platform == 'win32' and family:
            from bridge.platforms.windows.discovery import package_registration_fingerprint
            if (current.get('pendingInstallation') or
                    self.config.get('discoveryPackages', {}).get(family) !=
                    package_registration_fingerprint({family}).get(family)):
                self._refresh_installation_inventory()
                current = self.config['discovered']['codex']
        return current

    def start_enabled(self):
        """Start selected clients only after the gateway service has started."""
        if not self.gateway_running or self.closed.is_set():
            return
        self.scan(scan_wsl=False, inventory_only=True)
        if self.settings_unavailable:
            return
        for provider in ('codex', 'claude', 'deepseek', 'zcode', 'antigravity'):
            with self.client_lock:
                if self.instance is not None and provider != self.instance.family:
                    continue
                if provider in ('zcode', 'antigravity') and provider not in self.adapters:
                    continue
                if self.closed.is_set():
                    return
                if not self.config.get('enabled', {}).get(provider, provider == 'codex'):
                    continue
                try:
                    self.toggle_client({'provider': provider, 'enabled': True}, startup=True)
                except (ValueError, OSError, subprocess.SubprocessError) as exc:
                    setup = self.config.setdefault('setup', {})
                    previous = setup.get(provider, {}) if provider == 'deepseek' else {}
                    setup[provider] = {**previous, 'setupStatus': (
                        'restart-required' if previous.get('requiredBridgeRevision') else 'failed'), 'reason': str(exc)}
                    self._save_client_settings(self.config)
                    self.client_cache = None
        if self.instances is not None:
            for row in self.instances.metadata():
                if self.closed.is_set():
                    return
                if row['family'] != 'codex' and row['enabled']:
                    try:
                        self.resolve_instance(row['family'], row['id']).start()
                    except (ValueError, OSError):
                        continue

    def start(self):
        if self.startup_thread is None and not self.closed.is_set():
            self.startup_thread = threading.Thread(target=self.start_enabled, daemon=True)
            self.startup_thread.start()
        self._start_claude_recovery()

    def _start_claude_recovery(self):
        if (sys.platform != 'darwin' or not self.gateway_running or self.instance is not None or
                self.closed.is_set() or (self.claude_recovery_thread and self.claude_recovery_thread.is_alive())):
            return
        self.claude_recovery_thread = threading.Thread(target=self._claude_recovery_loop, daemon=True,
                                                       name='claude-recovery-watch')
        self.claude_recovery_thread.start()

    def _claude_recovery_loop(self):
        while not self.closed.wait(CLAUDE_RECOVERY_INTERVAL):
            try:
                self._claude_recovery_tick()
            except Exception:
                logging.getLogger(__name__).exception('Claude automatic recovery tick failed')

    def _claude_recovery_marker(self):
        path = self.directory/'claude'/'recovery.json'
        try:
            value = json.loads(path.read_text(encoding='utf-8'))
        except (OSError, ValueError):
            return None
        return value if isinstance(value, dict) and isinstance(value.get('pid'), int) else None

    def _record_claude_recovery(self, pid):
        try:
            private_json(self.directory/'claude'/'recovery.json', {'pid': pid, 'connectedAt': time.time()})
        except OSError:
            pass

    def _client_status_changed(self):
        self.client_cache = None
        with self.client_status_event_lock:
            if self.gateway_running and self.instance is None and not self.closed.is_set():
                try:
                    private_json(self.directory.parent/'client-status-event.json', {'revision': secrets.token_hex(12)})
                except OSError:
                    pass

    def _claude_refresh_liveness(self, adapter=None):
        """Drop a connected state left by a previous Claude main process.

        An explicit initialization calls this first so a tap inside the
        20-second heartbeat window after a restart is not a silent no-op. Any
        inspection failure keeps the current state; the watcher retries.
        """
        if sys.platform != 'darwin' or getattr(self, 'instance', None) is not None:
            return False
        adapter = adapter if adapter is not None else self.adapters.get('claude')
        if adapter is None or adapter.status().get('connected') is not True:
            return False
        marker = self._claude_recovery_marker()
        if not marker:
            return False
        from bridge.clients.lifecycle import inspect_client
        try:
            observed = inspect_client(self._descriptor('claude'))
        except (ValueError, OSError, subprocess.SubprocessError):
            return False
        pids = observed.get('mainPids') or []
        if observed.get('unknown') or len(pids) != 1 or pids[0] == marker['pid']:
            return False
        adapter.mark_disconnected()
        self._client_status_changed()
        return True

    def _claude_recovery_allowed(self, adapter):
        discovery = getattr(adapter, 'discovery', None)
        return bool(isinstance(discovery, dict) and discovery.get('installed') and
                    discovery.get('automaticConnection') == 'native-console' and
                    discovery.get('autoConnect') is True and
                    (adapter.directory/'connection.json').is_file())

    def _claude_recovery_note(self, state, key, message):
        notes = state.setdefault('notes', {})
        if notes.get(key) == message:
            return
        notes[key] = message
        logging.getLogger(__name__).info('Claude recovery %s', message)

    def _claude_recovery_tick(self, now=None, *, inspect=None, native=None, frontmost=None):
        """One recovery check. Injectable helpers keep the state machine testable."""
        now = time.monotonic() if now is None else now
        with self.claude_recovery_lock:
            state = self.claude_recovery_state
            if 'started' not in state:
                marker = self._claude_recovery_marker()
                state.update(started=now, pid=None, connected_pid=None, lost=False, attempts=0, last_attempt=0.0,
                             recorded_pid=marker['pid'] if marker else None)
            if self.closed.is_set() or not self.gateway_running or self.instance is not None:
                return
            if not self.config.get('enabled', {}).get('claude'):
                state.update(pid=None, connected_pid=None, lost=False, attempts=0)
                return
            adapter = self.adapters.get('claude')
            if adapter is None or not self._claude_recovery_allowed(adapter):
                return
            thread = adapter.setup_thread
            if (thread is not None and thread.is_alive()) or adapter.reconnecting:
                return
            if inspect is None:
                from bridge.clients.lifecycle import inspect_client
                inspect = inspect_client
            if native is None:
                from bridge.clients.claude.setup import native_action
                native = native_action
            if frontmost is None:
                from bridge.platforms.macos.desktop import frontmost_bundle
                frontmost = frontmost_bundle
            try:
                observed = inspect(self._descriptor('claude'))
            except (ValueError, OSError, subprocess.SubprocessError):
                return
            if not isinstance(observed, dict) or observed.get('unknown'):
                return
            pids = observed.get('mainPids') or []
            pid = pids[0] if len(pids) == 1 else None
            connected = adapter.status().get('connected') is True
            if connected:
                previous = state['connected_pid'] if state['connected_pid'] is not None else state['recorded_pid']
                # Only the first sight of a new process can be a stale
                # heartbeat from the old one. Once state['pid'] names the new
                # process, any connected status it reports afterwards came
                # after mark_disconnected() moved resume_after, so it is a
                # genuine new connector and must not be dropped again.
                if (previous is not None and pid is not None and previous != pid
                        and state['pid'] != pid):
                    # A new Claude main process already exists while the dead
                    # renderer's last heartbeat still looks fresh. Drop it now
                    # instead of showing "connected" for the rest of the window.
                    adapter.mark_disconnected()
                    self._client_status_changed()
                    state.update(pid=pid, connected_pid=None, lost=True, attempts=0, last_attempt=0.0)
                    self._claude_recovery_note(state, 'stale', f'invalidated stale heartbeat pid={previous} current={pid}')
                    connected = False
                else:
                    if pid is not None:
                        if state['connected_pid'] != pid:
                            self._claude_recovery_note(state, 'connected', f'connected pid={pid}')
                        state['connected_pid'] = pid
                        state['pid'] = pid
                        if state['recorded_pid'] != pid:
                            self._record_claude_recovery(pid)
                            state['recorded_pid'] = pid
                    state.update(lost=False, attempts=0, last_attempt=0.0)
                    return
            if state['connected_pid'] is not None:
                state.update(connected_pid=None, lost=True, attempts=0, last_attempt=0.0)
                adapter.mark_disconnected()
                self._client_status_changed()
                self._claude_recovery_note(state, 'stale', f'heartbeat lost pid={state["pid"]}')
            if pid is None:
                state['pid'] = None
                return
            if state['pid'] != pid:
                self._claude_recovery_note(state, 'pid', f'pid change {state["pid"]} -> {pid}')
                state.update(pid=pid, attempts=0, last_attempt=0.0)
                if state['recorded_pid'] is not None and state['recorded_pid'] != pid:
                    state['lost'] = True
            if not state['lost'] or now - state['started'] < CLAUDE_RECOVERY_GRACE:
                return
            if state['attempts'] >= CLAUDE_RECOVERY_RETRIES:
                self._claude_recovery_note(state, 'guard', f'attempts exhausted pid={pid}')
                return
            if state['last_attempt'] and now - state['last_attempt'] < CLAUDE_RECOVERY_RETRY_DELAY:
                return
            # Never pull another app out of the user's hands, and never start a
            # long wait while the desktop is locked or sleeping.
            active = frontmost()
            if active != CLAUDE_BUNDLE_ID:
                self._claude_recovery_note(state, 'guard', f'waiting frontmost={active} pid={pid}')
                return
            permission = native('check')
            if permission.get('setupState') != 'ready':
                self._claude_recovery_note(state, 'guard', f'waiting helper={permission.get("setupState")} pid={pid}')
                return
            state['attempts'] += 1
            state['last_attempt'] = now
            self._claude_recovery_note(state, 'guard', f'attempt {state["attempts"]}/{CLAUDE_RECOVERY_RETRIES} pid={pid}')
            started = time.monotonic()
            try:
                adapter.connect()
            except (ValueError, OSError, subprocess.SubprocessError):
                self._claude_recovery_note(state, 'result', f'attempt {state["attempts"]} failed in {time.monotonic() - started:.1f}s')
                logging.getLogger(__name__).warning('Claude automatic recovery could not start', exc_info=True)
            else:
                if adapter.status().get('connected') is True:
                    # The new process is now signed in; remember it so the next
                    # tick does not treat the fresh connector as a stale one.
                    state.update(pid=pid, connected_pid=pid, recorded_pid=pid, lost=False,
                                 attempts=0, last_attempt=0.0)
                    self._record_claude_recovery(pid)
                    self._claude_recovery_note(state, 'result', f'connected pid={pid} in {time.monotonic() - started:.1f}s')
                else:
                    self._claude_recovery_note(state, 'result', f'attempt {state["attempts"]} not connected in {time.monotonic() - started:.1f}s')
            self._client_status_changed()

    def _prepare_codex_runtime(self, descriptor, *, allow_cold_start=True):
        if (self.runtime_preparation_thread and self.runtime_preparation_thread.is_alive()
                and not self.runtime_preparation_cancel.is_set()):
            return
        cancelled = self.runtime_preparation_cancel = threading.Event()
        from bridge.clients.desktop_app import DesktopApp
        def stopping():
            return self.closed.is_set() or cancelled.is_set()
        def prepare():
            cold_start = allow_cold_start
            while not stopping():
                try:
                    with self.client_lock:
                        if stopping() or not self.config.get('enabled', {}).get('codex', True):
                            return
                        current = self._codex_preparation_target(descriptor)
                        if current.get('dataDirectory') != descriptor['dataDirectory']:
                            return
                    if sys.platform == 'win32' and current.get('packageFamilyName'):
                        # Only the next ordinary launch follows the new package.
                        # Check its files outside the lock shared by all clients.
                        from bridge.clients.codex.desktop_runtime import reconcile_store_runtime
                        reconcile_store_runtime(descriptor['dataDirectory'],
                                                current.get('pendingInstallation') or current, cancelled=stopping)
                    elif not current.get('executable'):
                        return
                except (ValueError, OSError, subprocess.SubprocessError) as exc:
                    logging.getLogger(__name__).warning('Codex installation check failed (%s)', type(exc).__name__)
                    current = None
                if current and current.get('executable') and not stopping():
                    app = DesktopApp(current['executable'], current['dataDirectory'])
                    self.bridge.accounts.prepare_desktop_runtime(app, cancelled=stopping, allow_cold_start=cold_start)
                # Continue observing after success, including a later ordinary
                # App launch. Only gateway startup may open a stopped App.
                cold_start = False
                if cancelled.wait(30):
                    return
        self.runtime_preparation_thread = threading.Thread(target=prepare, daemon=True, name='native-side-chat-preparation')
        self.runtime_preparation_thread.start()

    def _descriptor(self, provider, *, inventory=False):
        if getattr(self, 'instance', None) is not None:
            if provider != self.instance.family:
                raise ValueError('接入实例与平台不匹配')
            return self.instance_owner.descriptor(self, provider)
        if provider == 'zcode' and provider in self.adapters:
            adapter = self.adapters.get(provider)
            config = adapter.config if adapter is not None else self._zcode_config
            from bridge.clients.zcode.connections import selected_mode
            from bridge.clients.zcode.installation import installation
            app = installation(config.get('application', ''))
            previous = self.config.get('discovered', {}).get(provider, {})
            if not app and previous.get('pendingInstallation'):
                return {**previous, 'officialRemote': selected_mode(self.config) == 'official-remote',
                        'pipeSupported': False, 'debugFallbackPort': None}
            return {'id': provider, 'installed': bool(app), 'compatibilitySupported': False,
                    'officialRemote': selected_mode(self.config) == 'official-remote',
                    'pipeSupported': bool(self.zcode_pipe and self.zcode_pipe.supported(inventory=inventory)),
                    'application': config.get('application', ''),
                    'installationIdentity': app.get('installationIdentity') if app else None,
                    'packageType': app.get('packageType') if app else None,
                    'coldStartVerified': app.get('coldStartVerified', True) if app else False,
                    'executable': app['executable'] if app else '', 'dataDirectory': str(adapter.home if adapter
                        else config.get('dataDirectory', Path.home()/'.zcode/v2')),
                    'debugFallbackPort': None}
        if provider == 'deepseek' and self.config.get('deepseekManualBinding'):
            return {'id': provider, 'installed': False, 'executable': '',
                    'dataDirectory': str(self.adapters[provider].home)}
        row = dict(self.config.get('discovered', {}).get(provider, {}))
        if provider == 'codex' and self.bridge:
            from bridge.clients.desktop_app import DesktopApp
            accounts = self.bridge.for_host('local').accounts
            executable = self._codex_executable(accounts)
            retained = bool(row.get('pendingInstallation') and executable == row.get('executable'))
            row.update(id='codex', executable=executable, dataDirectory=str(accounts.home),
                       installed=bool(executable and (Path(executable).is_file() or retained)))
        if provider in ('claude', 'deepseek') and getattr(self, 'instances', None) is not None:
            row['excludeProfiles'] = [value['home'] for value in self.instances.metadata(provider)]
            if self.instances.error:
                row['excludeProfiles'] = ['unavailable-registry']
        if provider == 'claude' and (self.directory/'sign-in').is_dir():
            # A cancelled sign-in window can remain open until its owner quits.
            # Keep foreign --user-data-dir processes out of default lifecycle actions.
            row.setdefault('excludeProfiles', []).extend(
                str(path/'Claude') for path in (self.directory/'sign-in').glob('claude-*'))
        return row

    def _start_zcode_connection(self, descriptor, *, initialize, acknowledge_unavailable):
        from bridge.clients.lifecycle import inspect_client
        from bridge.clients.zcode.adapter import ZCodePrototype

        # Allow a new Linux/Windows renderer to mount its native services, including
        # time spent finding and launching the original process (mobile timeout: 45s).
        cold_deadline = time.monotonic() + 30 if sys.platform in ('linux', 'win32') else None
        if not descriptor.get('pipeSupported'):
            raise ValueError('当前安装的 ZCode 不支持此本机实时连接。')
        existing = self.adapters['zcode']
        config = {'application': existing.config['application'], 'dataDirectory': str(existing.home),
                  'privatePipe': True}
        adapter = existing if existing.config == config else ZCodePrototype(
            existing.directory, config, pipe=self.zcode_pipe)
        state = inspect_client(descriptor)
        if state.get('unknown') or state['running'] and len(state.get('mainPids', [])) != 1:
            raise ValueError('无法确认唯一的 ZCode 进程，请刷新后重试。')
        owner = adapter.connection_owner(descriptor['executable'])
        launched = False
        if owner:
            if not state['running'] or state['mainPids'] != [owner['pid']]:
                raise ValueError('ZCode 进程已变化，请刷新后重试。')
        else:
            if descriptor.get('packageType') == 'appimage' and not descriptor.get('coldStartVerified'):
                raise ValueError('此 AppImage 的冷启动尚未核验，请先使用已运行原 App 的官方远控连接。')
            if state['running']:
                if not initialize:
                    raise ValueError('请在应用管理中初始化连接，以接入正在运行的 ZCode。')
                self._stop_client('zcode', descriptor, state, acknowledge_unavailable=acknowledge_unavailable)
            # Recheck after a potentially slow normal quit. An update or a new
            # listener must not inherit the decision made for the previous App.
            fresh = self._descriptor('zcode')
            same_installation = ((fresh.get('application'), fresh.get('installationIdentity')) ==
                                 (descriptor.get('application'), descriptor.get('installationIdentity'))
                                 if descriptor.get('packageType') == 'appimage' else
                                 fresh['executable'] == descriptor['executable'])
            if not fresh['pipeSupported'] or not same_installation:
                raise ValueError('ZCode 安装已变化，请刷新后重试。')
            if state['running'] and adapter.connection_owner(fresh['executable']):
                raise ValueError('ZCode 进程已变化，请刷新后重试。')
            owner = self.zcode_pipe.start()
            launched = True
            fresh = self._descriptor('zcode')
            state = inspect_client(fresh)
            if state.get('unknown') or len(state.get('mainPids', [])) != 1:
                raise ValueError('无法确认唯一的 ZCode 进程，请刷新后重试。')
        if owner and state['mainPids'] != [owner['pid']]:
            raise ValueError('ZCode 进程已变化，请刷新后重试。')
        if sys.platform in ('win32', 'linux'):
            adapter.start_private_application(owner)
        else:
            adapter.connect_application(state['mainPids'][0], wait=launched,
                                        deadline=cold_deadline if launched else None)
        self.adapters['zcode'] = adapter
        self.config['zcodeConnectionMode'] = 'private-pipe'
        self.config.pop('zcodeCompatibility', None)

    def _codex_executable(self, accounts):
        from bridge.clients.desktop_app import DesktopApp
        # Windows may cache the CLI outside its Store-installed desktop bundle.
        return (accounts.index.get('desktopExecutable') or DesktopApp.discover(accounts.runtime)
                or self.config.get('discovered', {}).get('codex', {}).get('executable', ''))

    def _verified(self, provider):
        if provider == 'deepseek' and self.config.get('deepseekManualBinding'):
            return {}
        row = self.config.get('discovered', {}).get(provider, {})
        return {key: row.get(key) for key in ('executable', 'dataDirectory')}

    def _assert_idle(self, provider, state, *, native_confirmation=False):
        unknown = '无法确认客户端所有任务均已结束；可选择“仅停用手机接入”保留电脑 App，或在电脑端退出后重试'
        if provider == 'deepseek' and len(state.get('runtimePids', [])) > 1:
            raise ValueError('检测到多个 Harness 后台实例，无法确认全部任务状态；请在电脑上结束多余实例后重试')
        if state.get('unknown') or len(state.get('mainPids', [])) > 1:
            raise ValueError(unknown)
        if provider == 'codex':
            self.bridge.accounts.idle()
            self.bridge.assert_desktop_idle()
            return
        adapter = self.adapters[provider]
        if provider == 'claude' and self._claude_native_cli_busy():
            raise ValueError('有 Claude Code 任务运行或等待确认，请先结束任务再关闭客户端')
        if provider != 'zcode':
            try:
                status = adapter.call('status') if provider == 'deepseek' else adapter.status()
            except (ValueError, OSError, BridgeUnavailable):
                raise TaskStateUnavailable(unknown) from None
            if not status.get('connected'):
                raise TaskStateUnavailable('客户端尚未连接，无法确认任务状态；可选择“仅停用手机接入”，或在电脑端退出 App 后重试')
        if provider == 'deepseek':
            hosts = state.get('runtimePids', [])
            endpoint = self._deepseek_endpoint(adapter)
            if len(hosts) != 1 or not endpoint or endpoint.get('pid') != hosts[0]:
                raise ValueError(unknown)
            if status.get('bridgeRevision') not in LIFECYCLE_REVISIONS or status.get('updateReason'):
                raise ValueError('当前 Harness 接入版本无法核对任务状态，请在电脑端退出 Harness 后再连接')
        try:
            listing = (adapter.call('list', timeout=8) if native_confirmation else
                       adapter.desktop_listing() if provider == 'claude' else
                       adapter.call('lifecycle'))
        except (ValueError, OSError, BridgeUnavailable):
            if provider == 'zcode':
                raise TaskStateUnavailable('无法确认任务状态，请确认是否正常退出 ZCode。') from None
            raise TaskStateUnavailable(unknown) from None
        sessions = listing.get('sessions')
        if not isinstance(sessions, list):
            raise TaskStateUnavailable(unknown)
        # An incomplete list may still prove a task busy; check that evidence first.
        if any(isinstance(row, dict) and (row.get('requests') or
               row.get('status') in ('active', 'running', 'waiting', 'busy')) for row in sessions):
            raise ValueError('有任务运行或等待确认，请先结束任务再关闭或重启客户端')
        if (listing.get('complete') is not True or
                provider == 'deepseek' and listing.get('bridgeRevision') != status.get('bridgeRevision') or
                any(not isinstance(row, dict) or row.get('status') not in ('idle', 'stopped', 'completed') or
                    row.get('runtimeKnown') is not True for row in sessions)):
            raise TaskStateUnavailable(unknown)

    def _stop_client(self, provider, descriptor, state, *, native_confirmation=False, force=False, acknowledge_unavailable=False,
                     task_unavailable=None, before_stop=None):
        from bridge.clients.lifecycle import stop_client, stop_deepseek
        native_confirmation = native_confirmation and provider == 'claude' and sys.platform == 'win32'
        if not state['running'] and not force:
            if provider == 'claude':
                self.adapters[provider].cancel()
            return
        if provider == 'codex' and not force and before_stop is None:
            from bridge.clients.codex import desktop_runtime
            from bridge.clients.codex.quit_confirmation import QuitConfirmation, CHANGED
            guard = QuitConfirmation(self.bridge.accounts.home, self.config_path)
            if guard.receipt_path.exists() or guard.receipt_path.is_symlink():
                with desktop_runtime.initialization_lock(guard.home):
                    snapshot = guard.snapshot(descriptor)
                    guard.check_submitted(snapshot)
                    def submit():
                        if guard.snapshot(descriptor) != snapshot:
                            raise ValueError(CHANGED)
                        self.bridge.accounts.idle()
                        return guard.submitting(snapshot)
                    return self._stop_client(provider, descriptor, state, native_confirmation=native_confirmation,
                        acknowledge_unavailable=acknowledge_unavailable, before_stop=submit)
        try:
            if not force:
                with _lifecycle_phase(provider, 'task-check'):
                    self._assert_idle(provider, state, native_confirmation=native_confirmation)
        except TaskStateUnavailable as exc:
            # Only explicitly confirmed normal quit may accept unavailable task
            # evidence. Known activity, writes and ambiguous identities still block.
            if task_unavailable is not None:
                task_unavailable(exc)
            elif not (acknowledge_unavailable and provider in ('codex', 'zcode') or
                    native_confirmation and provider == 'claude' and sys.platform == 'win32'):
                raise
        if provider == 'claude':
            # Cancel the monitor before native quit, so it cannot relaunch Claude.
            self.adapters[provider].cancel(persist=False)
        try:
            with (before_stop() if before_stop is not None else nullcontext()), _lifecycle_phase(provider, 'native-stop'):
                if force:
                    from bridge.clients.lifecycle import force_stop_client
                    force_stop_client(descriptor, state=state)
                elif provider == 'zcode' and sys.platform == 'win32' and getattr(self.adapters['zcode'], 'pipe', None):
                    from bridge.platforms.windows.codex_quit import stop_private_zcode
                    pipe = self.adapters['zcode'].pipe
                    owner = pipe.owner()
                    if owner is None or stop_private_zcode(descriptor['executable'], state['mainPids'], owner, lambda: pipe.request_quit(owner)) is False:
                        stop_client(descriptor, state=state)
                elif provider == 'deepseek' and sys.platform == 'win32':
                    stop_deepseek(descriptor, self.adapters[provider], state=state)
                else:
                    stop_client(descriptor, state=state)
        except Exception:
            if provider == 'claude':
                try:
                    self.adapters[provider].reconnect()
                except Exception:
                    pass  # A recovery failure must not hide the native quit error.
            raise
        if provider == 'claude':
            self.adapters[provider].cancel()

    def _deepseek_connection(self, phase, message, *, clear=(), **values):
        setup = self.config.setdefault('setup', {}).setdefault('deepseek', {})
        previous = dict(setup)
        for key in clear:
            setup.pop(key, None)
        setup.update(connectionState=phase, connectionReason=message, **values)
        if phase not in ('starting', 'connecting'):
            for key in ('connectionStartedAt', 'connectionDeadline'):
                setup.pop(key, None)
        if previous != setup:
            self._save_client_settings(self.config)
            self.client_cache = None

    def _begin_deepseek_connection(self):
        now = time.time()
        self._deepseek_connection('starting', '正在启动 Harness 桌面应用',
                                  connectionStartedAt=now, connectionDeadline=now + (120 if sys.platform == 'win32' else 60))

    def _deepseek_launched(self, result, *, first_launch=False):
        if not result.get('running') and result.get('launched') is not True:
            raise ValueError('客户端尚未启动，请在电脑端检查后重试')
        setup = self.config['setup']['deepseek']
        if first_launch and result.get('running'):
            reason = 'Harness 已打开，请完成首次设置后点击接入'
            self._deepseek_connection('idle', reason, setupStatus='needs-first-launch', reason=reason)
            return
        phase = 'connecting' if result.get('running') else 'starting'
        reason = 'Harness 已启动，正在等待桌面连接' if result.get('running') else '正在启动 Harness 桌面应用'
        values = {'pendingFirstLaunch': first_launch}
        if not setup.get('requiredBridgeRevision'):
            values.update(setupStatus=phase, reason=reason)
        self._deepseek_connection(phase, reason, **values)

    def _start_deepseek(self, restart=False):
        try:
            return self._prepare_deepseek(restart)
        except (ValueError, OSError, subprocess.SubprocessError) as exc:
            setup = self.config.setdefault('setup', {}).get('deepseek', {})
            values = {} if setup.get('requiredBridgeRevision') else {'setupStatus': 'failed', 'reason': str(exc)}
            self._deepseek_connection('error', str(exc), **values)
            raise

    def _defer_deepseek_upgrade(self, adapter, row):
        """Upgrade on natural exit, or after two complete idle audits of the same owner."""
        from bridge.clients.deepseek.upgrade import activate, verify
        update = self.component_updates['deepseek']
        expected = adapter.pending_upgrade()
        if not expected or not self.gateway_running or self.config.get('deepseekManualBinding'):
            return
        # This startup/reconnect is itself inside _changing. Its final epoch
        # increment must not invalidate its own scheduled check.
        epoch = self.binding_epochs['deepseek'] + self.binding_changes['deepseek']

        def current():
            return (not self.closed.is_set() and self.gateway_running and not self.settings_unavailable
                    and self.binding_epochs['deepseek'] == epoch and self.adapters.get('deepseek') is adapter
                    and not self.config.get('deepseekManualBinding') and self.native_enabled('deepseek')
                    and self._descriptor('deepseek') == row and row.get('dataDirectory') == str(adapter.home))

        def stopped():
            from bridge.clients.lifecycle import inspect_client
            state = inspect_client(row)
            return (state.get('running') is False and state.get('unknown') is False
                    and not any(state.get(key) for key in ('pids', 'mainPids', 'runtimePids')))

        def watching():
            return self.deepseek_upgrade_timer is timer and current()

        def check_stopped():
            if not watching() or not stopped():
                raise ValueError('Harness 状态已变化，已保留现有接入')

        def check():
            try:
                with self.client_lock:
                    if not watching():
                        return
                    if (update.view() or {}).get('state') == 'applying':
                        if not verify(self, adapter):
                            schedule()
                        return
                # Inventory and the first signed lifecycle read can be slow.
                # Do not block unrelated clients or invalidate their read caches.
                if not stopped():
                    try:
                        activate(self, adapter, row, expected, current=watching)
                    except (OSError, ValueError, subprocess.SubprocessError, sqlite3.Error):
                        update.blocked()
                    with self.client_lock:
                        if watching():
                            schedule()
                    return
                try:
                    busy = adapter.call('status').get('connected')
                except DesktopInternalError:
                    # Even a broken catalog proves that the old host is alive.
                    busy = True
                except BridgeUnavailable:
                    busy = False
                with self.client_lock:
                    if not watching():
                        return
                    if busy:
                        update.blocked()
                        schedule()
                        return
                    with self._changing('deepseek', rebind=False):
                        adapter.update_existing(expected=expected, check_stopped=check_stopped)
                        update.clear()
                        message = 'Harness 接入已更新，下次启动时生效'
                        self._deepseek_connection('idle', message, setupStatus='discovered', reason=message,
                            clear=('requiredBridgeRevision', 'restartEndpoint', 'restartConnected', 'submittedUpdateEndpoint'))
            except (OSError, ValueError, subprocess.SubprocessError, sqlite3.Error) as exc:
                update.blocked()
                logging.getLogger(__name__).warning('Harness connector upgrade deferred (%s)', type(exc).__name__)

        timer = None
        def schedule():
            nonlocal timer
            if self.deepseek_upgrade_timer:
                self.deepseek_upgrade_timer.cancel()
            timer = self.deepseek_upgrade_timer = threading.Timer(15, check)
            timer.daemon = True
            timer.start()
        schedule()

    def _prepare_deepseek(self, restart=False):
        from bridge.clients.lifecycle import inspect_client, launch_deepseek
        if self.deepseek_restore_error:
            raise BridgeUnavailable(self.deepseek_restore_error)
        row = self._descriptor('deepseek')
        adapter = self.adapters['deepseek']
        setup = self.config.setdefault('setup', {})
        previous = setup.get('deepseek', {})
        state = inspect_client(row)
        if not state['running'] and (state.get('unknown') or state.get('pids')):
            raise ValueError('无法确认 Harness 已退出，已保留现有接入')
        if self.instance is not None and not state['running']:
            from bridge.clients.instances import prepare_deepseek_profile
            prepare_deepseek_profile(self.instance.profile, row)
        if state['running'] and not state.get('mainPids'):
            raise ValueError('检测到残留 Harness 后台实例且无法核对任务状态，请在电脑端退出 Harness 后重试')
        if not (adapter.home/'profiles/desktop/cordis.patch.yml').is_file():
            self._begin_deepseek_connection()
            result = launch_deepseek(row)
            self._deepseek_launched(result, first_launch=True)
            return
        installed = adapter.ensure_installed()
        if installed.get('reused'):
            self.config['deepseekAdapterDirectory'] = str(adapter.directory)
        try:
            status = adapter.call('status')
        except DesktopInternalError:
            status = {'updateRequired': bool(adapter.pending_upgrade())}
        except BridgeUnavailable:
            status = {}
        needs_update = bool(installed.get('updateRequired') or previous.get('requiredBridgeRevision') and
                            status.get('bridgeRevision') != BRIDGE_REVISION or status.get('updateRequired'))
        needs_reload = needs_update or previous.get('setupStatus') == 'restart-required' and not status.get('connected')
        if state['running'] and not restart and installed.get('reused'):
            self._defer_deepseek_upgrade(adapter, row)
        if state['running'] and needs_reload and not restart:
            self._deepseek_connection('idle', UPDATE_REASON, setupStatus='restart-required',
                                      reason=UPDATE_REASON, requiredBridgeRevision=BRIDGE_REVISION)
            return
        if state['running'] and restart:
            self._stop_client('deepseek', row, state)
        if needs_update or getattr(adapter, 'reused', False) and (restart or not state['running']):
            adapter.update_existing()
            setup['deepseek'] = {'setupStatus': 'restart-required', 'reason': UPDATE_REASON,
                                 'requiredBridgeRevision': BRIDGE_REVISION}
            self._save_client_settings(self.config)
        self._begin_deepseek_connection()
        result = launch_deepseek(row)
        self._deepseek_launched(result)

    def connect_deepseek(self, restart=False):
        if self.config.get('deepseekManualBinding'):
            raise ValueError('请在已绑定的第三方客户端中重新加载插件；网关不会重启它')
        if not self.gateway_running:
            return self.toggle_client({'provider': 'deepseek', 'enabled': True})
        with self.client_lock, self._changing('deepseek'):
            self._start_deepseek(restart)
            return self.clients(refresh=True)

    def recover_deepseek(self, value):
        """Private desktop control only; web app controls never dispatch here."""
        if self.config.get('deepseekManualBinding'):
            raise ValueError('手动绑定不管理第三方客户端进程，请在客户端内重启或退出')
        from bridge.clients.deepseek.recovery import DeepSeekRecovery
        with self.client_lock, self._changing('deepseek'):
            if not self.config.get('discovered', {}).get('deepseek'):
                self.scan(scan_wsl=False)
            descriptor = self._descriptor('deepseek')
            try:
                adapter = self.adapters['deepseek']
            except BridgeUnavailable:
                # Broken connector restoration must not block process identity
                # preview. Normal recovery still needs verified task evidence.
                adapter = DeepSeek(self.directory/'deepseek', descriptor['dataDirectory'])
            if self.deepseek_recovery is None:
                self.deepseek_recovery = DeepSeekRecovery()
            if value.get('action') == 'deepseek-recovery-preview':
                return self.deepseek_recovery.preview(descriptor, adapter, value.get('restart', True))
            restart = self.deepseek_recovery.confirm(descriptor, adapter, value)
            # Native exit has completed; source upgrades cannot invalidate live tasks.
            if restart:
                installed = adapter.ensure_installed()
                if installed.get('updateRequired'):
                    adapter.update_existing()
                self.adapters['deepseek'] = adapter
                self.config['deepseekHome'] = str(adapter.home)
                self.config['deepseekAdapterDirectory'] = str(adapter.directory)
                self._save_client_settings(self.config)
                self.deepseek_restore_error = None
                self.config.setdefault('setup', {})['deepseek'] = {'setupStatus': 'connecting', 'reason': '正在等待 Harness 连接'}
                self._start_deepseek()
            else:
                self.config.setdefault('setup', {})['deepseek'] = {'setupStatus': 'ready', 'reason': 'Harness 已完整退出'}
            # Preserve the user's startup choice if quitting or restarting failed.
            self.config.setdefault('enabled', {})['deepseek'] = restart
            self._save_client_settings(self.config)
            self.client_cache = None
            return self.clients(refresh=True)

    def connect_claude(self, restart=False):
        if not self.gateway_running:
            return self.toggle_client({'provider': 'claude', 'enabled': True})
        from bridge.clients.lifecycle import inspect_client, launch_client
        with self.client_lock, self._changing('claude'):
            self._claude_refresh_liveness(self.adapters['claude'])
            if not restart and self.adapters['claude'].status().get('connected') is True:
                return self.clients(refresh=True)
            descriptor = self._descriptor('claude')
            if restart:
                self._stop_client('claude', descriptor, inspect_client(descriptor))
            if sys.platform != 'win32':
                result = launch_client(descriptor, allow_native_relaunch=not restart)
                if not result.get('running'):
                    raise ValueError('客户端尚未启动，请在电脑端检查后重试')
            self.adapters['claude'].connect()
            return self.clients(refresh=True)

    def _claude_reconnect_supported(self):
        adapter = self.adapters.get('claude')
        discovery = getattr(adapter, 'discovery', None)
        return bool(isinstance(discovery, dict) and discovery.get('installed') and
                    discovery.get('automaticConnection') == 'native-console' and
                    (adapter.directory/'connection.json').is_file())

    def reconnect_claude(self):
        """Reconnect a prepared, running app; never enable, launch or restart it."""
        from bridge.clients.lifecycle import inspect_client
        with self.client_lock, self._changing('claude'):
            if not self.gateway_running:
                raise ValueError('请先启动网关，再重新连接 Claude')
            self.require_enabled('claude')
            if not self.config.get('enabled', {}).get('claude', False):
                raise ValueError('Claude Desktop 接入已关闭，请先开启原电脑接入')
            adapter = self.adapters['claude']
            if adapter.status().get('connected'):
                try:
                    adapter.check_connection()
                except BridgeUnavailable:
                    pass  # One explicit reconnect also repairs a stale heartbeat.
                else:
                    return self.clients(refresh=True)
            if not self._claude_reconnect_supported():
                raise ValueError('请先在电脑端配置 Claude 接入，再重新连接')
            state = inspect_client(self._descriptor('claude'))
            if not state['running'] or not state['mainPids']:
                raise ValueError('请先在电脑端打开 Claude，再重新连接')
            if state['unknown'] or len(state['mainPids']) != 1:
                raise ValueError('Claude 进程无法确认，请在电脑端检查后重试')
            if sys.platform == 'darwin':
                adapter.reconnect()
            else:
                adapter.connect(existing_only=True)
            self.client_cache = None
            return self.clients(refresh=True)

    def _claude_quit_snapshot(self, descriptor):
        # Reuse the recovery path's PID/start-time/command identity checks.
        # This probes processes only; no Harness endpoint or operation is used.
        from bridge.clients.deepseek.recovery import _snapshot
        try:
            return _snapshot(descriptor)
        except (ValueError, OSError, subprocess.SubprocessError):
            raise ValueError('Claude 进程已变化，请重新检查后再确认退出') from None

    def _codex_quit_operation(self, value, descriptor):
        from bridge.clients.lifecycle import inspect_client
        from bridge.clients.codex import desktop_runtime
        from bridge.clients.codex.quit_confirmation import QuitConfirmation, ConfirmationRequired, CHANGED
        if self.codex_quit is None:
            self.codex_quit = QuitConfirmation(self.bridge.accounts.home, self.config_path)
        confirmation = self.codex_quit
        with desktop_runtime.initialization_lock(confirmation.home):
            pending = confirmation.take(value['quitConfirmation']) if 'quitConfirmation' in value else None
            if value.get('cancelQuitConfirmation') is True:
                return self.clients(refresh=True)
            if pending is None:
                confirmation.pending = None
                state = inspect_client(descriptor)
                if not state['running'] and not state['unknown']:
                    return None
            snapshot = confirmation.snapshot(descriptor)
            confirmation.check_submitted(snapshot)
            if pending is not None and snapshot != pending['snapshot']:
                raise ValueError(CHANGED)

            def unavailable(error):
                if pending is not None:
                    if str(error) != pending['reason']:
                        raise ValueError('Codex 任务核验缺口已变化，请重新检查后再确认退出') from error
                    return
                if confirmation.snapshot(descriptor) != snapshot:
                    raise ValueError(CHANGED)
                self.bridge.accounts.idle()
                raise ConfirmationRequired(confirmation.prepare(snapshot, str(error))) from error

            def before_stop():
                if confirmation.snapshot(descriptor) != snapshot:
                    raise ValueError(CHANGED)
                self.bridge.accounts.idle()
                return confirmation.submitting(snapshot)

            try:
                self._stop_client('codex', descriptor, snapshot['state'],
                                  task_unavailable=unavailable, before_stop=before_stop)
            except ConfirmationRequired as required:
                return {**self.clients(refresh=True), 'quitConfirmation': required.value}
        return None

    def _claude_native_cli_busy(self):
        adapter = self.adapters['claude']
        remote = getattr(adapter, 'remote_cli', None)
        if self.claude_wsl is not None:
            remote = remote.ssh
        return adapter.cli.busy() is True or remote is not None and remote.busy() is True

    def _claude_quit_evidence(self):
        adapter = self.adapters['claude']
        try:
            if self._claude_native_cli_busy():
                return {'busy': True, 'unknown': False}
            if not adapter.status().get('connected'):
                return {'busy': False, 'unknown': True}
            listing = adapter.desktop_listing()  # Fresh Desktop evidence, never shared.
            sessions = listing.get('sessions')
            if not isinstance(sessions, list):
                return {'busy': False, 'unknown': True}
            busy = any(isinstance(row, dict) and (row.get('requests') or
                       row.get('status') in ('active', 'running', 'waiting', 'busy')) for row in sessions)
            known = listing.get('complete') is True and all(isinstance(row, dict) and
                row.get('runtimeKnown') is True and row.get('status') in ('idle', 'stopped', 'completed')
                for row in sessions)
            return {'busy': bool(busy), 'unknown': not known}
        except (ValueError, OSError, BridgeUnavailable):
            return {'busy': False, 'unknown': True}

    def quit_claude(self, value):
        """Desktop-only, explicitly confirmed native quit without force killing."""
        from bridge.clients.lifecycle import stop_client
        with self.client_lock:
            descriptor = self._descriptor('claude')
            if value.get('action') == 'claude-quit-preview':
                snapshot = self._claude_quit_snapshot(descriptor)
                state, evidence = snapshot['state'], self._claude_quit_evidence()
                allowed = (sys.platform in ('darwin', 'win32') and not state['unknown'] and
                           not snapshot['unrecognized'] and len(state['mainPids']) == 1 and not state['runtimePids'])
                token = secrets.token_hex(24)
                self.claude_quit = {'token': token, 'expires': time.monotonic()+300,
                                    'snapshot': snapshot, 'allowed': allowed, 'unknown': evidence['unknown']}
                return {'token': token, 'canQuit': allowed and not evidence['busy'],
                        'busy': evidence['busy'], 'requiresUnknownConfirmation': evidence['unknown']}
            with self._changing('claude'):
                pending = self.claude_quit
                if (not pending or not isinstance(value.get('token'), str) or
                        not secrets.compare_digest(value['token'], pending['token']) or time.monotonic() >= pending['expires']):
                    raise ValueError('Claude 退出确认已过期，请重新检查')
                if value.get('confirmed') is not True:
                    raise ValueError('请确认退出 Claude')
                if sys.platform not in ('darwin', 'win32'):
                    raise ValueError('请在电脑端退出 Claude；此系统不支持正常退出确认')
                snapshot = self._claude_quit_snapshot(descriptor)
                if snapshot != pending['snapshot']:
                    raise ValueError('Claude 进程已变化，请重新检查后再确认退出')
                evidence = self._claude_quit_evidence()
                if evidence['busy']:
                    raise ValueError('有任务运行或等待确认，请先结束任务再关闭或重启客户端')
                if not pending['allowed']:
                    raise ValueError('Claude 进程无法确认，请在电脑端检查后重试')
                if evidence['unknown'] and (not pending['unknown'] or value.get('acknowledgeUnknown') is not True):
                    raise ValueError('无法核验 Claude 任务状态，请重新检查并明确确认可能中断任务')
                self.claude_quit = None
                adapter = self.adapters['claude']
                adapter.cancel(persist=False)
                if self._claude_quit_snapshot(descriptor) != snapshot:
                    raise ValueError('Claude 进程已变化，请重新检查后再确认退出')
                # stop_client uses macOS quit / Windows CloseMainWindow. Linux
                # SIGTERM and the Harness runtime termination path are excluded.
                stop_client(descriptor, state=snapshot['state'])
                adapter.cancel()
                self.config.setdefault('enabled', {})['claude'] = False
                self._save_client_settings(self.config)
                self.client_cache = None
                return self.clients(refresh=True)

    def _zcode_official_status(self):
        if sys.platform not in ('darwin', 'win32', 'linux'):
            return {}
        from bridge.clients.local_rpc import LocalService
        return LocalService(self.directory.parent, 'zcode-official').status()

    def _select_zcode_connection(self, mode):
        """Called under the provider write gate; changing transport never exits the App."""
        from bridge.clients.zcode.connections import MODES, selected_mode
        if mode not in MODES:
            raise ValueError('ZCode 连接方式无效')
        previous = selected_mode(self.config)
        if mode == 'official-remote':
            official = self._zcode_official_status()
            if not (official.get('configured') or official.get('loginSaved') and (official.get('restoring') or official.get('loginDeferred'))):
                raise ValueError('请先在电脑网关配置并登录官方远控')
        elif not self.zcode_pipe or not self.zcode_pipe.supported():
            raise ValueError('当前安装暂不能使用本机连接')
        with self._changing('zcode', rebind=previous != mode):
            if previous != mode and previous == 'official-remote':
                self.adapters['zcode'].disconnect()
            self.config['zcodeConnectionMode'] = mode
            self.config.pop('zcodeOfficialRemote', None)
            self.config.pop('zcodeCompatibility', None)
            self._configure_zcode()
            self._save_client_settings(self.config)
            self.client_cache = None

    def clients(self, refresh=False, *, probe=None):
        with self.client_lock:
            if self.instance is not None:
                selected = self.instance_owner.registry.resolve(self.instance.family, self.instance.id,
                                                                require_enabled=False)
                self.config.setdefault('enabled', {})[self.instance.family] = selected.enabled
            pending = self.client_cache and any(row.get('connectionState') in ('starting', 'connecting')
                                               for row in self.client_cache[1]['clients'])
            if not refresh and self.client_cache and time.monotonic() - self.client_cache[0] < (1 if pending else 15):
                result = self.client_cache[1]
                return {**result, 'windowsSession': windows_session.status()} if sys.platform == 'win32' else result
            rows = []
            discovered = self.config.get('discovered', {})
            ready = False
            desktop_installed = False
            cli = getattr(self.bridge, 'cli_sessions', None)
            cli_available = bool(cli and cli.available() is True)
            reason = ''
            if self.bridge is not None and not self.native_enabled('codex') and probe != 'codex':
                # Preserve display knowledge without AccountInfo.current() spawning
                # another auth/runtime probe. Explicit enable always probes afresh.
                previous = next((row for row in (self.client_snapshot or {}).get('clients', [])
                                 if row['id'] == 'codex'), {})
                desktop_installed = previous.get('nativeInstalled') is True
                ready = (discovered.get('codex', {}).get('installed', True) is not False and
                         bool(previous.get('nativeConfigured', previous.get('configured'))))
                if ready:
                    reason = '接入配置已就绪'
            elif self.bridge is not None:
                try:
                    from bridge.clients.desktop_app import DesktopApp
                    accounts = self.bridge.for_host('local').accounts
                    current = accounts.info.current()
                    installed = self._codex_executable(accounts)
                    desktop_installed = bool(installed and Path(installed).is_file())
                    ready = bool((cli_available or desktop_installed) and current.get('status') == 'ready' and current.get('kind') in ('chatgpt', 'api'))
                    if ready and current.get('kind') == 'api':
                        ready = bool((accounts.info.identity or {}).get('key') or accounts.active_matches())
                    reason = '接入配置已就绪' if ready else ('正在检查账号配置' if current.get('status') == 'checking' else reason)
                except (AttributeError, ValueError, OSError):
                    pass
            desktop_installed = discovered.get('codex', {}).get('installed', desktop_installed)
            if not reason:
                reason = ('Codex CLI 可用，接入会话时检查账号配置' if cli_available and not desktop_installed
                          else '请在电脑端安装 Codex 并配置账号或 API')
            rows.append({'id': 'codex', 'name': 'Codex', 'installed': desktop_installed, 'configured': ready, 'connected': False,
                         'setupStatus': 'ready' if ready else 'unconfigured',
                         'enabled': self.enabled('codex'), 'reason': reason})
            rows[-1]['cliAvailable'] = cli_available
            if cli_available and not rows[-1]['installed']:
                rows[-1]['canQuitDesktop'] = False
            for provider, name in [('claude', 'Claude'), ('deepseek', 'DSH')]:
                if provider not in self.adapters:
                    continue
                connected = ready = False
                invalid = False
                status = {}
                setup = self.config.get('setup', {}).get(provider, {})
                reason = setup.get('reason') or '请在电脑端连接客户端并配置账号或 API'
                setup_status = setup.get('setupStatus', 'not-scanned')
                adapter = self.adapters.get(provider)
                try:
                    if probe == provider or self.native_enabled(provider):
                        adapter = self.adapters[provider]
                    if provider == 'deepseek' and self.deepseek_restore_error:
                        raise BridgeUnavailable(self.deepseek_restore_error)
                    status = self._client_status(provider, probe=probe == provider)
                    if provider == 'claude':
                        setup_status = status.get('setupState', setup_status)
                        reason = status.get('reason') or reason
                    connected = status.get('connected') is True if provider == 'deepseek' else bool(status.get('connected'))
                    if connected:
                        if provider == 'deepseek':
                            ready = status.get('configured') is True and not status.get('updateRequired')
                            invalid = status.get('configured') is False
                            reason = (('已恢复此前的 Harness 接入' if setup.get('setupStatus') == 'recovered' else '接入配置已就绪') if ready else '请在桌面配置账号或 API')
                        else:
                            sessions = adapter.desktop_listing().get('sessions', [])
                            if sessions:
                                catalog = self._read(provider, 'catalog', sessions[0]['id'], {'section': 'models'})
                                ready = bool(catalog.get('models'))
                                invalid = catalog.get('models') == []
                            reason = (status.get('reason') if status.get('consoleCleanupPending') else '桌面连接与模型配置可用') if ready else '请在桌面登录并配置模型、创建一个项目会话'
                except (ValueError, OSError, BridgeUnavailable):
                    reason = setup.get('reason') or '客户端连接不可用，请在电脑端检查'
                pending_restart = provider == 'deepseek' and self._deepseek_restart_pending(
                    setup, self._deepseek_endpoint(adapter) if connected else None, connected, status.get('bridgeRevision'))
                if provider == 'deepseek' and (status.get('updateRequired') or setup.get('requiredBridgeRevision') and pending_restart):
                    ready = False
                    setup_status = 'restart-required'
                    reason = ('Harness 退出后会自动更新接入，也可在任务结束后选择“重启并接入”'
                              if self.deepseek_upgrade_timer and self.deepseek_upgrade_timer.is_alive() else UPDATE_REASON)
                elif pending_restart:
                    reason = setup.get('reason') or '请结束当前任务后重启 Harness 完成接入'
                elif provider == 'deepseek' and connected:
                    # Transport readiness and account setup are separate. A live
                    # current connector also clears stale restart/failure labels.
                    setup_status = 'recovered' if ready and setup_status == 'recovered' else 'ready' if ready else 'unconfigured'
                verified = self.config.setdefault('verified', {})
                binding = self._verified(provider)
                if invalid and provider in verified and not (provider == 'deepseek' and self.config.get('deepseekManualBinding')):
                    del verified[provider]
                    if not self.settings_unavailable:
                        self._save_client_settings(self.config)
                if ready and binding.get('executable'):
                    if verified.get(provider) != binding:
                        verified[provider] = binding
                        if not self.settings_unavailable:
                            self._save_client_settings(self.config)
                remembered = bool(binding.get('executable') and verified.get(provider) == binding and
                                  discovered.get(provider, {}).get('installed'))
                configured = ready or remembered or (provider == 'claude' and status.get('cliAuthReady') is True)
                if provider == 'deepseek' and (pending_restart or status.get('updateRequired')):
                    configured = False
                if not connected and remembered and setup_status not in (
                        'failed', 'needs-retry', 'needs-unlock', 'needs-desktop', 'needs-developer-mode', 'needs-trust',
                        'needs-permission', 'needs-screen-saver', 'restart-required', 'needs-initialization', 'needs-first-launch', 'starting', 'connecting'):
                    reason = '客户端已配置，可开启桌面应用'
                if provider == 'deepseek' and setup.get('setupStatus') == 'failed' and not connected:
                    setup_status, reason = 'failed', setup.get('reason', reason)
                rows.append({'id': provider, 'name': name, 'installed': discovered.get(provider, {}).get('installed', connected),
                             'setupStatus': ('recovered' if provider == 'deepseek' and setup_status == 'recovered' else 'ready') if ready and not pending_restart else setup_status, 'configured': configured, 'connected': connected,
                             'enabled': self.enabled(provider), 'reason': reason,
                             **({'componentUpdate': {'state': 'initialization'}} if provider == 'claude'
                                and self.gateway_running and self.native_enabled(provider)
                                and status.get('componentUpdate') == {'state': 'initialization'} else {}),
                             **({'cliAvailable': status.get('cliAvailable') is True,
                                 'localCliAvailable': status.get('localCliAvailable'),
                                 'cliAuthReady': status.get('cliAuthReady') is True,
                                 'canStartDesktop': status.get('automaticConnection') == 'native-console'} if provider == 'claude' else {})})
            if 'zcode' in self.adapters:
                enabled = self.enabled('zcode')
                adapter = self.adapters['zcode'] if enabled else self.adapters.get('zcode')
                observing = (enabled and self.gateway_running and not self.closed.is_set()
                             and getattr(adapter, 'application_start', None))
                startup = adapter.observe_application_start() if observing else None
                status = startup or (adapter.inventory_status() if enabled else {})
                connected = status.get('connected') is True
                zcode = self._descriptor('zcode', inventory=not enabled and probe != 'zcode')
                from bridge.clients.zcode.connections import connection_modes
                modes = connection_modes(self.config, installed=zcode['installed'],
                                         pipe_supported=zcode['pipeSupported'],
                                         official=(self._zcode_official_status() if enabled or probe == 'zcode' else
                                                   {'configured': (self.directory.parent/'zcode-official-auth.enc').is_file()}),
                                         official_supported=sys.platform in ('darwin', 'win32', 'linux'))
                modes['connectionModes'][0]['connected'] = bool(modes['connectionMode'] == 'private-pipe' and
                                                              (connected or status.get('sessionAccess')))
                installed = zcode['installed']
                history_only = status.get('historyAvailable') and not status.get('retryable')
                rows.append({'id': 'zcode', 'name': 'ZCode', 'installed': installed,
                             'description': '管理 ZCode 桌面应用与手机接入。',
                             'enabled': enabled, 'configured': installed, 'connected': connected,
                             'setupStatus': ('ready' if connected else 'session-access' if status.get('sessionAccess') else
                                             'history-only' if history_only else 'not-connected'),
                             'reason': '原生会话已接入' if connected else status.get('reason', ''),
                             'retryable': status.get('retryable') is True,
                             'confirmTaskState': True, 'historyAvailable': status.get('historyAvailable') is True,
                             'pipeSupported': zcode['pipeSupported'], 'compatibilitySupported': zcode['compatibilitySupported'],
                             'officialRemote': zcode['officialRemote'],
                             **modes,
                             'pipeReady': bool(getattr(adapter, 'pipe', None) and (connected or status.get('sessionAccess'))),
                             'initializationMode': 'zcode-local-compatibility' if zcode['compatibilitySupported'] else 'private-pipe',
                             'canInitializeDesktop': bool(not zcode['officialRemote'] and self.gateway_running and (zcode['pipeSupported'] or zcode['compatibilitySupported'])
                                                          and zcode.get('coldStartVerified', True)
                                                          and not (connected or status.get('sessionAccess'))),
                             'compatibilityLaunch': zcode['compatibilitySupported'] and self.config.get('zcodeCompatibility') is True,
                             'capabilities': {'create': status.get('canCreate') is True, 'accounts': True,
                                              'notifications': True}})
                if startup:
                    phase = startup['connectionState']
                    rows[-1].update(connectionState=phase, setupStatus='connecting' if phase == 'connecting' else 'failed',
                                    canInitializeDesktop=phase != 'connecting')
            if 'antigravity' in self.adapters:
                enabled = self.enabled('antigravity')
                adapter = self.adapters['antigravity'] if enabled or probe == 'antigravity' else self.adapters.get('antigravity')
                status = adapter.status() if (enabled or probe == 'antigravity') else (
                    discovered.get('antigravity') or (adapter.status() if adapter else {})
                )
                installed = bool(status.get('installed') or discovered.get('antigravity', {}).get('installed'))
                connected = bool(enabled and status.get('connected') is True)
                rows.append({
                    'id': 'antigravity',
                    'name': 'Antigravity',
                    'installed': installed,
                    'description': '管理 Antigravity App、CLI 和 IDE 的聊天、模型与审批。',
                    'enabled': enabled,
                    'configured': installed,
                    'connected': connected,
                    'setupStatus': 'ready' if connected else ('history-only' if status.get('historyAvailable') else 'discovered' if installed else 'not-installed'),
                    'historyAvailable': bool(status.get('historyAvailable') or discovered.get('antigravity', {}).get('historyAvailable')),
                    'reason': status.get('reason') or ('Antigravity 已接入' if connected else '已发现 Antigravity，启用后可查看本机历史'),
                    'accountNotice': '账号与登录由原客户端管理',
                    'canQuitDesktop': False,
                    'capabilities': {'create': connected, 'accounts': True, 'management': True, 'notifications': True},
                })
            if self.instance is not None:
                rows = [row for row in rows if row['id'] == self.instance.family]
            from bridge.clients.lifecycle import inspect_clients
            descriptors = []
            for row in rows:
                if row['installed']:
                    if row['id'] == 'antigravity' or (row['id'] == 'deepseek' and self.config.get('deepseekManualBinding')):
                        continue
                    try:
                        descriptors.append(zcode if row['id'] == 'zcode' else self._descriptor(row['id']))
                    except (AttributeError, ValueError, OSError):
                        pass
            try:
                native_states = inspect_clients(descriptors) if descriptors else {}
            except (OSError, subprocess.SubprocessError):
                native_states = {}
            for row in rows:
                native = {}
                if row['id'] == 'antigravity':
                    row.update(running=row['connected'], mainRunning=False, backgroundRunning=False,
                               backgroundCount=0, canForceQuit=False, canQuitDesktop=False,
                               selectable=bool(row['installed']),
                               connectionState='connected' if row['connected'] else 'idle')
                    continue
                if row['id'] == 'deepseek' and self.config.get('deepseekManualBinding'):
                    row.update(bindingMode='manual', installed=True, running=False, mainRunning=False,
                               backgroundRunning=False, backgroundCount=0, canForceQuit=False,
                               selectable=True, connectionState='connected' if row['connected'] else 'disconnected')
                    if not row['connected']:
                        row['reason'] = self.deepseek_restore_error or '请打开已绑定的第三方客户端并加载接入插件'
                    continue
                row.update(running=False, mainRunning=False, backgroundRunning=False, backgroundCount=0)
                multi_profile = self.instance is not None or (self.instances is not None and row['id'] in ('claude', 'deepseek')
                                                              and bool(self.instances.metadata(row['id'])))
                row['canForceQuit'] = bool(not multi_profile and sys.platform in ('darwin', 'win32', 'linux') and self.gateway_running and row['installed'])
                if row['installed']:
                    try:
                        native = native_states.get(row['id'])
                        if native is None:
                            raise ValueError('客户端进程状态不可用')
                        row.update(running=native['running'], mainRunning=bool(native.get('mainPids')),
                                   backgroundRunning=bool(native.get('runtimePids')), backgroundCount=len(native.get('runtimePids', [])))
                        if (self.instance is not None and self.instance.pending_roots and row['connected']
                                and native['running'] and not native.get('unknown') and len(native.get('mainPids', [])) == 1):
                            from bridge.clients.profile_process import require_owned
                            require_owned(self._descriptor(row['id']), native)
                            self.instance = self.instance_owner.registry.pin_initialized_roots(self.instance.id)
                        if row['id'] == 'codex':
                            connection_ready = getattr(self.bridge, 'desktop_connection_ready', None)
                            row['connected'] = bool(native['running'] and callable(connection_ready)
                                                    and connection_ready() is True)
                        if row['id'] == 'deepseek' and (row['backgroundCount'] > 1 or row['backgroundRunning'] and not row['mainRunning']):
                            row.update(setupStatus='recovery-required', reason='Harness 存在残留或多个后台实例，请在桌面使用完整退出并重新接入')
                    except (ValueError, OSError, subprocess.SubprocessError):
                        pass
                if row['id'] == 'zcode':
                    row['canInitializeDesktop'] = bool(row['canInitializeDesktop'] and native and
                        native.get('unknown') is False and (not native['running'] or len(native.get('mainPids', [])) == 1))
                if row['id'] == 'codex' and self.instance is None:
                    row['quitConfirmationSupported'] = self.gateway_running and sys.platform in ('darwin', 'win32', 'linux')
                    accounts = getattr(self.bridge, 'accounts', None)
                    runtime_status = getattr(accounts, 'desktop_runtime_status', lambda: {})()
                    runtime_status = runtime_status if isinstance(runtime_status, dict) else {}
                    preparation = runtime_status.get('preparation') or {}
                    operation_status = getattr(accounts, 'desktop_operation_status', None)
                    operation = operation_status() if callable(operation_status) else getattr(accounts, 'state', {})
                    operation = operation if isinstance(operation, dict) else {}
                    preparing = (operation.get('operation') == 'desktopRuntime' and
                                 operation.get('phase') in ('preparing', 'stopping', 'applying', 'starting', 'verifying'))
                    row['canInitializeDesktop'] = bool(runtime_status.get('supported') and row['installed']
                        and row['enabled'] and self.gateway_running and not preparing)
                    row['confirmTaskState'] = bool(preparation.get('taskStateUnavailable') or
                        operation.get('operation') == 'desktopRuntime' and operation.get('taskStateUnavailable'))
                    if preparing:
                        row.update(connectionState='connecting', reason='正在初始化 Codex 连接')
                    elif row['canInitializeDesktop'] and not row['connected']:
                        row.update(setupStatus='needs-initialization', reason=preparation.get('reason') or
                                   operation.get('error') or 'Codex 尚未建立原生连接，可初始化连接。')
                        if row['running'] and preparation.get('launcherMissing') and not runtime_status.get('disabled'):
                            row.update(desktopInitializationRequired=True,
                                       reason='本次 Codex 未加载接入组件，请核对桌面任务后初始化连接。')
                    if (operation.get('operation') == 'desktopRuntime' and operation.get('phase') == 'failed'
                            and operation.get('error')):
                        row['reason'] = operation['error']
                if row['id'] == 'deepseek':
                    self._deepseek_progress(row, native_states.get('deepseek'))
                elif row['id'] == 'claude':
                    self._claude_progress(row, native_states.get('claude'))
                if (self.gateway_running and row['enabled'] and row['id'] in self.component_updates
                        and not (row['id'] == 'deepseek' and self.config.get('deepseekManualBinding'))):
                    update = self.component_updates[row['id']].view()
                    if update:
                        row['componentUpdate'] = update
                # Selection is a startup preference; readiness still requires live evidence.
                row['selectable'] = bool(row['configured'] or row['installed'] and row['setupStatus'] != 'unsupported'
                                         or row.get('cliAvailable'))
                if row['id'] == 'claude':
                    desktop_supported = row['canStartDesktop'] and self.gateway_running and row['installed'] and not row['connected']
                    native_state = native or {}
                    row['canStartDesktop'] = bool(desktop_supported and not row['running'] and native_state.get('unknown') is False)
                    row['canInitializeDesktop'] = bool(desktop_supported and row['running'] and
                                                       len(native_state.get('mainPids', [])) == 1 and native_state.get('unknown') is False)
                    row['initializationMode'] = 'background' if sys.platform == 'win32' else 'foreground'
                    row['reconnectSupported'] = self._claude_reconnect_supported()
                    row['canReconnect'] = bool(row['reconnectSupported'] and self.gateway_running and row['enabled']
                                               and not row.get('componentUpdate') and
                                               len(native_state.get('mainPids', [])) == 1 and not native_state.get('unknown', True) and
                                               row['setupStatus'] != 'connecting')
                    row['canConfirmQuit'] = bool(sys.platform in ('darwin', 'win32') and row['mainRunning'])
                    if self._wsl_claude_enabled() and not self.config.get('enabled', {}).get('claude', False):
                        row.update(canStartDesktop=False, canInitializeDesktop=False, canReconnect=False)
                if not self.gateway_running and row['enabled'] and row['setupStatus'] != 'recovery-required':
                    if row['id'] == 'claude' and sys.platform == 'darwin':
                        row['reason'] = '已选择，启动网关后在后台打开 Claude 并尝试恢复已有连接；需要初始化时会提示。'
                    else:
                        row['reason'] = ('已选择，启动网关后在后台启动并连接' if row['id'] == 'claude'
                                         else '已选择，启动网关后自动接入')
            entries = getattr(self.bridge, 'entries', None)
            if self.instance is None:
                entries = getattr(self.bridge, 'entries', None)
                codex = rows[0]
                codex['desktopRestartRecommended'] = bool(self.bridge and
                    getattr(self.bridge, 'desktop_restart_recommended', lambda: False)())
                native = {**codex, 'id': 'desktop', 'kind': 'desktop'}
                applications = entries.applications() if entries is not None else []
                rows.extend(entry for entry in applications if entry.get('kind') == 'codex-local')
                codex_entries = [native, *(entry for entry in applications if entry.get('kind') != 'codex-local')]
                codex.update(entries=codex_entries, desktopEnabled=native['enabled'],
                             nativeConfigured=native['configured'], nativeSelectable=native['selectable'],
                             nativeInstalled=native['installed'], nativeRunning=native['running'],
                             nativeConnected=native['connected'])
                for field in ('enabled', 'configured', 'selectable', 'installed', 'connected', 'running'):
                    codex[field] = any(entry.get(field) is True for entry in codex_entries)
                if codex['configured'] and not native['configured']:
                    codex.update(setupStatus='ready', reason='WSL Codex 接入可用')
                claude = next(row for row in rows if row['id'] == 'claude')
                claude['nativeEnabled'] = self.config.get('enabled', {}).get('claude', False)
                claude['entries'] = self.claude_wsl.applications() if self.claude_wsl is not None else []
                if any(row['enabled'] for row in claude['entries']):
                    claude.update(enabled=True, selectable=True, configured=True)
                rows.extend(self.instance_rows())
            result = {'clients': rows, 'computer': socket.gethostname(), 'gatewayRunning': self.gateway_running,
                      'applicationPathsSupported': self.instances is not None and not self.settings_unavailable
                          and sys.platform in ('win32', 'darwin', 'linux'),
                      'wslSupported': entries is not None and sys.platform == 'win32',
                      'inventoryAvailable': self.config.get('discoveryRevision') == DISCOVERY_REVISION and bool(discovered) and
                          (sys.platform != 'win32' or self.instance is not None or self.wsl_inventory_scanned)}
            if self.instances is not None and self.instances.error:
                result['instanceError'] = self.instances.error
            if self.settings_unavailable:
                result.update(instanceError=CLIENT_SETTINGS_UNREADABLE.format(path=self.config_path.name),
                              inventoryAvailable=bool(discovered))
            if sys.platform == 'win32':
                result['windowsSession'] = windows_session.status()
                known = {entry.get('distribution') for client in rows for entry in client.get('entries', [])}
                result['wslDistributions'] = [dict(row) for row in self.wsl_distributions
                                              if row['distribution'] not in known]
            self.client_cache = (time.monotonic(), result)
            with self.client_snapshot_lock:
                if not self.closed.is_set():
                    self.client_snapshot = _copy_read(result)
                    self.client_refresh_error = False
                    self.client_refresh_retry_at = 0
            return result

    def clients_status(self, *, refresh=False):
        """Return display status without waiting for startup or native inspection."""
        if self.closed.is_set():
            raise BridgeUnavailable('客户端连接已关闭')
        cached = None
        if self.client_lock.acquire(blocking=False):
            try:
                cached = self.client_cache
                pending = cached and any(row.get('connectionState') in ('starting', 'connecting')
                                         for row in cached[1]['clients'])
                if not refresh and cached and time.monotonic() - cached[0] < (1 if pending else 15):
                    with self.client_snapshot_lock:
                        if not self.client_refreshing and not self.client_refresh_error:
                            return {**_copy_read(cached[1]), 'pending': False}
            finally:
                self.client_lock.release()
        with self.client_snapshot_lock:
            snapshot = _copy_read(self.client_snapshot) if self.client_snapshot else {'clients': []}
            now = time.monotonic()
            start = not self.client_refreshing and now >= self.client_refresh_retry_at and not self.closed.is_set()
            if start:
                self.client_refreshing = True
            failed = self.client_refresh_error and not self.client_refreshing
        if start:
            threading.Thread(target=self._refresh_clients_status, daemon=True).start()
        return {**snapshot, 'pending': not failed, **({'refreshError': '客户端状态读取失败，请重试。'} if failed else {})}

    def _refresh_clients_status(self):
        try:
            if not self.closed.is_set():
                if not self._refresh_installation_inventory():
                    self.clients(refresh=True)
        except Exception:
            with self.client_snapshot_lock:
                self.client_refresh_error = True
                self.client_refresh_retry_at = time.monotonic() + 2
        finally:
            with self.client_snapshot_lock:
                self.client_refreshing = False
            with self.client_status_event_lock:
                if self.gateway_running and self.instance is None and not self.closed.is_set():
                    try:
                        private_json(self.directory.parent/'client-status-event.json', {'revision': secrets.token_hex(12)})
                    except OSError:
                        # The desktop can still read the result on its next poll.
                        pass

    def _claude_progress(self, row, native):
        row.update(connectionState='connected' if row['connected'] else 'idle', retryable=False)
        if row['connected'] or not self.gateway_running or not row['enabled']:
            return
        phase = row['setupStatus']
        if sys.platform == 'darwin' and phase in ('needs-screen-saver', 'needs-unlock', 'needs-desktop'):
            row['connectionState'] = 'connecting'
        elif phase in ('starting', 'connecting', 'needs-initialization'):
            row['connectionState'] = phase
            if phase == 'connecting' and native is not None and not native['running']:
                # The initialization worker launches the process asynchronously.
                # Keep its pending state (and short cache) until it reports an
                # outcome; an absent process here is not a failed launch.
                row['connectionState'] = 'starting'
            elif phase == 'needs-initialization' and native is not None and not native['running']:
                row.update(connectionState='error', reason='Claude 未运行，请重试后台启动', retryable=True)
        elif phase in ('failed', 'needs-retry'):
            row.update(connectionState='error', retryable=True)
        elif phase in ('needs-developer-mode', 'needs-trust', 'needs-permission', 'needs-unlock', 'needs-desktop'):
            row['connectionState'] = 'needs-initialization'

    def _deepseek_progress(self, row, native):
        """Describe observed startup without relaunching or touching desktop tasks."""
        setup = self.config.get('setup', {}).get('deepseek', {})
        row.update(connectionState='connected' if row['connected'] else 'idle', retryable=False)
        if row['setupStatus'] == 'recovery-required':
            row['connectionState'] = 'error'
            return
        if row['connected']:
            if row['setupStatus'] != 'restart-required':
                self._deepseek_connection('connected', row['reason'], setupStatus=row['setupStatus'], reason=row['reason'],
                    clear=('requiredBridgeRevision', 'restartEndpoint', 'restartConnected', 'pendingFirstLaunch'))
            else:
                self._deepseek_connection('connected', row['reason'])
            return
        if not self.gateway_running or not row['enabled']:
            return
        phase = setup.get('connectionState') or setup.get('setupStatus')
        reason = setup.get('connectionReason') or row['reason']
        if phase in ('starting', 'connecting'):
            deadline = setup.get('connectionDeadline')
            if not isinstance(deadline, (int, float)):
                deadline = time.time() + (120 if sys.platform == 'win32' else 60)
                self._deepseek_connection(phase, reason, connectionDeadline=deadline)
            if time.time() >= deadline:
                phase, reason = 'timeout', 'Harness 连接超时，请检查桌面应用后重试接入'
            elif native is not None and not native['running'] and phase == 'connecting':
                phase, reason = 'error', 'Harness 已退出，连接未完成，请重试启动'
            elif native is not None and native['running']:
                if setup.get('pendingFirstLaunch'):
                    reason = 'Harness 已打开，请完成首次设置后点击接入'
                    self._deepseek_connection('idle', reason, setupStatus='needs-first-launch', reason=reason)
                    row.update(setupStatus='needs-first-launch', reason=reason, retryable=True)
                    return
                phase, reason = 'connecting', 'Harness 已启动，正在等待桌面连接'
            values = {} if setup.get('requiredBridgeRevision') else {
                'setupStatus': 'failed' if phase == 'error' else phase, 'reason': reason}
            self._deepseek_connection(phase, reason, **values)
            row['setupStatus'] = setup.get('setupStatus', row['setupStatus'])
        elif phase == 'connected':
            phase = 'error'
            reason = ('Harness 连接已中断，请重试接入' if native is None or native['running']
                      else 'Harness 未运行，请重试启动')
        elif row['setupStatus'] == 'failed':
            phase = 'error'
        if phase in ('starting', 'connecting', 'error', 'timeout'):
            row.update(connectionState=phase, reason=reason, retryable=phase in ('error', 'timeout'))
        elif row['setupStatus'] in ('needs-first-launch', 'restart-required'):
            row['retryable'] = True

    def update_component(self, value):
        """Separate from enable/disable: old gateways must reject the whole intent."""
        from bridge.clients.component_update import CHANGED
        self._require_client_settings()
        provider, token = value.get('provider'), value.get('target')
        fields = {'action', 'provider', 'target'}
        policy = set(value) == fields | {'automatic'} and type(value['automatic']) is bool
        force = set(value) == fields | {'forceConfirmed'} and value['forceConfirmed'] is True
        if (value.get('action') != 'update-client-component' or not (policy or force)
                or not isinstance(provider, str) or not isinstance(token, str) or not token
                or not self.gateway_running or self.closed.is_set()):
            raise ValueError(CHANGED)
        if self.instance is None and provider.startswith('deepseek:'):
            child = self.resolve_instance('deepseek', provider)
            child.update_component({**value, 'provider': 'deepseek'})
            return self.clients(refresh=True)
        with self.client_lock:
            if (provider not in self.component_updates or not self.native_enabled(provider)
                    or self.instance is not None and self.instance.family != provider
                    or provider == 'deepseek' and self.config.get('deepseekManualBinding')):
                raise ValueError(CHANGED)
            update = self.component_updates[provider]
            if policy:
                def save():
                    previous = self.config.get('componentAutoRestart', {})
                    values = {**(previous if isinstance(previous, dict) else {}), provider: value['automatic']}
                    self._save_client_settings({**self.config, 'componentAutoRestart': values})
                    self.config['componentAutoRestart'] = values
                update.policy(token, value['automatic'], save)
            else:
                update.should_check(token)
                self._require_login_idle(provider)
                descriptor = self._descriptor(provider)
                if not descriptor.get('installed') or descriptor.get('pendingInstallation'):
                    raise ValueError(CHANGED)
                if provider == 'codex':
                    from bridge.clients.desktop_app import DesktopApp
                    app = DesktopApp(descriptor['executable'], descriptor['dataDirectory'])
                    self.bridge.accounts.prepare_desktop_runtime(app, cancelled=self.closed.is_set,
                        allow_cold_start=False, force_update=token)
                elif provider == 'zcode':
                    from bridge.clients.zcode.upgrade import activate
                    activate(self, self.adapters[provider], descriptor, force=token)
                else:
                    from bridge.clients.deepseek.upgrade import activate
                    adapter = self.adapters['deepseek']
                    activate(self, adapter, descriptor, adapter.pending_upgrade(), force=token)
                if (update.view() or {}).get('target') == token or (
                        provider == 'codex' and self.bridge.accounts.desktop_preparation.get('state') != 'ready'):
                    raise ValueError(CHANGED)
            self.client_cache = None
        return self.clients(refresh=True)

    def toggle_client(self, value, *, startup=False):
        self._require_client_settings()
        provider, enabled = value.get('provider'), value.get('enabled')
        quit_fields = {'prepareQuitConfirmation', 'quitConfirmation', 'cancelQuitConfirmation'}
        bound_quit = bool(quit_fields & set(value))
        if bound_quit:
            preparing = value.get('prepareQuitConfirmation') is True
            confirming = isinstance(value.get('quitConfirmation'), str) and bool(value['quitConfirmation'])
            cancelling = value.get('cancelQuitConfirmation') is True
            if (provider != 'codex' or enabled is not False or value.get('quitDesktop') is not True
                    or self.instance is not None or not self.gateway_running or startup
                    or sys.platform not in ('darwin', 'win32', 'linux') or value.get('forceDesktop')
                    or value.get('initializeDesktop') or preparing == confirming
                    or preparing and set(value) & {'quitConfirmation', 'cancelQuitConfirmation', 'acknowledgeUnavailable'}
                    or confirming and ('prepareQuitConfirmation' in value or
                        (cancelling and 'acknowledgeUnavailable' in value) or
                        (not cancelling and value.get('acknowledgeUnavailable') is not True))
                    or 'cancelQuitConfirmation' in value and not cancelling):
                raise ValueError('Codex 正常退出确认无效，请重新检查')
            if cancelling:
                from bridge.clients.codex.quit_confirmation import EXPIRED
                with self.client_lock:
                    if self.codex_quit is None:
                        raise ValueError(EXPIRED)
                    self.codex_quit.take(value['quitConfirmation'])
                    return self.clients(refresh=True)
        confirmations = {'requestId', 'confirmed', 'tasksConfirmed'}
        if provider == 'codex' and value.get('initializeDesktop') is True:
            allowed = {'action', 'provider', 'enabled', 'initializeDesktop', 'acknowledgeUnavailable'} | confirmations
            if (startup or self.instance is not None or not self.gateway_running or not self.enabled('codex')
                    or enabled is not True or not confirmations <= set(value) or set(value) - allowed):
                raise ValueError('Codex 初始化请求无效')
            accounts = getattr(self.bridge, 'accounts', None)
            if accounts is None:
                raise ValueError('Codex 原生连接初始化不可用')
            accounts.control({'action': 'initializeDesktopRuntime', **{
                key: value[key] for key in confirmations | {'acknowledgeUnavailable'} if key in value}})
            self.client_cache = None
            return self.clients(refresh=True)  # Do not expose account inventory over client management.
        if confirmations & set(value):
            raise ValueError('应用开关包含不支持的初始化字段')
        if self.instance is None and isinstance(provider, str) and provider.startswith(('claude:', 'deepseek:', 'zcode:')):
            family = provider.split(':')[0]
            if enabled is False and value.get('quitDesktop') is False and not value.get('forceDesktop'):
                # Revoking remote access remains available even if the native
                # folder was removed/replaced. It cannot attach or stop an App.
                self.instances.registry.configure(provider, False)
                child = self.instances.children.get(provider)
                if child is not None:
                    child.config.setdefault('enabled', {})[family] = False
                    if family == 'claude':
                        child.adapters[family].cancel()
                    child.client_cache = None
                self.client_cache = None
                return self.clients(refresh=True)
            child = self.resolve_instance(family, provider, require_enabled=False)
            child.toggle_client({**value, 'provider': family}, startup=startup)
            self.client_cache = None
            return self.clients(refresh=True)
        if self.instance is not None and provider != self.instance.family:
            raise ValueError('接入实例与平台不匹配')
        if isinstance(provider, str) and provider.startswith('wsl-claude:'):
            if self.claude_wsl is None:
                raise ValueError('当前电脑不支持 WSL 应用')
            if type(enabled) is not bool or set(value) - {'action', 'provider', 'enabled', 'quitDesktop'}:
                raise ValueError('WSL Claude Code 应用开关无效')
            if value.get('quitDesktop', False) is not False:
                raise ValueError('请在原 WSL 终端退出 Claude Code；这里只停用手机访问')
            with self.client_lock, self._changing('claude'):
                remote = self.adapters['claude'].remote_cli.wsl
                with remote.lock:
                    active = [owned for sid, owned in remote.owned.items()
                              if remote.index.get(sid, {}).get('host') == provider]
                    for owned in active if not enabled else []:
                        with owned.condition:
                            if owned.process.poll() is None and (owned.active or owned.pending):
                                raise ValueError('WSL Claude Code 有进行中的任务，请先结束任务')
                self.claude_wsl.configure(provider, enabled)
                if not enabled:
                    with remote.lock:
                        for sid, row in list(remote.index.items()):
                            if row['host'] == provider:
                                owned = remote.owned.pop(sid, None)
                                if owned is not None:
                                    owned.close()
                                remote.index.pop(sid, None)
                self.client_cache = None
            return self.clients(refresh=True)
        if isinstance(provider, str) and provider.startswith(('wsl:', 'codex:')):
            entries = getattr(self.bridge, 'entries', None)
            if entries is None or type(enabled) is not bool or set(value) - {'action', 'provider', 'enabled', 'quitDesktop'}:
                raise ValueError('Codex 入口开关无效')
            if value.get('quitDesktop', False) is not False:
                where = '原 WSL 终端' if provider.startswith('wsl:') else '原客户端'
                raise ValueError(f'请在{where}退出 Codex；应用管理只停用手机访问，不会终止原任务')
            with self.client_lock:
                entries.configure(provider, enabled)
                self.client_cache = None
                return self.clients(refresh=True)
        if provider not in ('codex', 'claude', 'deepseek', 'zcode', 'antigravity') or type(enabled) is not bool or (
                provider in ('zcode', 'antigravity') and provider not in self.adapters):
            raise ValueError('应用开关无效')
        if 'quitDesktop' in value and (type(value['quitDesktop']) is not bool or enabled):
            raise ValueError('应用开关无效')
        if 'forceDesktop' in value and (type(value['forceDesktop']) is not bool or enabled
                or value.get('quitDesktop') is not True or value.get('forceConfirmed') is not True
                or sys.platform not in ('darwin', 'win32', 'linux') or not self.gateway_running):
            raise ValueError('后台强制结束请求无效')
        initialize_zcode = provider == 'zcode' and value.get('initializeDesktop') is True
        if 'connectionMode' in value and (provider != 'zcode' or not enabled or
                value['connectionMode'] not in ('private-pipe', 'official-remote') or
                initialize_zcode and value['connectionMode'] != 'private-pipe'):
            raise ValueError('应用连接方式无效')
        if 'initializeDesktop' in value and (type(value['initializeDesktop']) is not bool
                or provider not in ('claude', 'zcode') or not enabled
                or initialize_zcode and (startup or not self.gateway_running)):
            raise ValueError('应用初始化请求无效')
        acknowledge_unavailable = value.get('acknowledgeUnavailable', False)
        if 'acknowledgeUnavailable' in value and not bound_quit and (acknowledge_unavailable is not True or
                provider not in ('codex', 'zcode') or not initialize_zcode and (enabled or value.get('quitDesktop') is not True) or
                value.get('forceDesktop') or sys.platform not in ('darwin', 'win32', 'linux') or
                sys.platform == 'linux' and provider != 'zcode' or
                not self.gateway_running or provider == 'codex' and (not self.bridge or
                not self.bridge.desktop_restart_recommended())):
            raise ValueError('桌面恢复退出确认无效，请重新检查连接状态')
        # Older clients use disabling as native quit. New clients choose explicitly.
        quit_desktop = value.get('quitDesktop', provider not in ('zcode', 'antigravity'))
        if provider == 'antigravity':
            with self.client_lock, self._changing(provider):
                if enabled:
                    self._refresh_installation_inventory()
                if not enabled and quit_desktop:
                    raise ValueError('请在电脑端退出 Antigravity；此处仅停用手机访问')
                adapter = self.adapters['antigravity']
                if enabled:
                    adapter.ensure_plugin(automatic=startup)
                else:
                    adapter.disable_plugin()
                self.config.setdefault('enabled', {})[provider] = enabled
                self._save_client_settings(self.config)
                self.client_cache = None
                return self.clients(refresh=True)
        if provider == 'deepseek' and self.config.get('deepseekManualBinding'):
            with self.client_lock, self._changing(provider):
                if not enabled and quit_desktop:
                    raise ValueError('手动绑定仅支持停用手机接入；请在第三方客户端退出应用')
                if enabled:
                    self.adapters[provider]._connection()  # Recheck the declared plugin before granting access.
                self.config.setdefault('enabled', {})[provider] = enabled
                self._save_client_settings(self.config)
                self.client_cache = None
                return self.clients(refresh=True)
        from bridge.clients.lifecycle import inspect_client, launch_client
        accounts = self.bridge.accounts if provider == 'codex' and self.bridge else None
        if provider == 'codex' and (not enabled or not startup):
            self.runtime_preparation_cancel.set()
        explicit_codex = accounts is not None and not startup
        client_gate = _closing_gate(self.client_lock, opening=enabled) if explicit_codex else self.client_lock
        provider_gate = _closing_gate(self.locks[provider], opening=enabled) if explicit_codex else nullcontext()
        account_gate = (_closing_gate(accounts.gate, opening=enabled) if explicit_codex
                        else accounts.gate if accounts else nullcontext())
        account_lock = (_closing_gate(accounts.lock, opening=enabled) if explicit_codex
                        else accounts.lock if accounts else nullcontext())
        with client_gate, provider_gate, self._changing(provider, rebind='connectionMode' not in value), account_gate, account_lock:
            if enabled:
                self._refresh_installation_inventory()
            if provider == 'zcode' and 'connectionMode' in value:
                self._select_zcode_connection(value['connectionMode'])
            if not enabled and not quit_desktop:
                # Revoke gateway access without inspecting or interrupting tasks.
                # Keep the same write gate so a queued send sees the new setting.
                if provider == 'claude' and self.adapters.get(provider) is not None:
                    self.adapters[provider].cancel()
                from bridge.clients.zcode.connections import selected_mode
                if provider == 'zcode' and selected_mode(self.config) == 'official-remote':
                    self.adapters[provider].disconnect()
                self.config.setdefault('enabled', {})[provider] = False
                if provider in self.component_updates:
                    self.component_updates[provider].clear()
                if provider == 'codex' and self.bridge is not None:
                    self.bridge.suspend_observation()
                self._save_client_settings(self.config)
                self.client_cache = None
                return self.clients()
            if accounts:
                accounts.assert_editable()
            if enabled:
                discovered = self.config.get('discovered', {}).get(provider, {})
                if (not startup and self.instance is None and provider in ('claude', 'deepseek')
                        and discovered.get('installed') and not self.native_enabled(provider)):
                    if provider == 'deepseek' and self.config.get('deepseekAdapterDirectory'):
                        self.adapters[provider].use_existing(self.config['deepseekAdapterDirectory'])
                    self._prepare_discovered(provider, discovered)
                row = next(row for row in self.clients(refresh=True, probe=provider)['clients'] if row['id'] == provider)
                if provider == 'codex':
                    row = row['entries'][0]
                if not row['selectable']:
                    raise ValueError(row['reason'])
            if not self.gateway_running:
                self.config.setdefault('enabled', {})[provider] = enabled
                self._save_client_settings(self.config)
                self.client_cache = None
                return self.clients()
            descriptor = self._descriptor(provider)
            if enabled:
                if provider == 'deepseek':
                    self._start_deepseek()
                elif provider == 'zcode' and descriptor['officialRemote']:
                    state = inspect_client(descriptor)
                    if state.get('unknown') or len(state.get('mainPids', [])) > 1:
                        raise ValueError('无法确认唯一的 ZCode 进程，请刷新后重试。')
                    launched = False
                    if not state['running']:
                        result = launch_client(descriptor)
                        if not result.get('running'):
                            raise ValueError('ZCode 尚未启动，请刷新后重试。')
                        launched = result.get('launched') is True
                    self.adapters[provider].connect_application(None, wait=launched)
                elif provider == 'zcode' and (initialize_zcode or descriptor['pipeSupported']):
                    self._start_zcode_connection(descriptor, initialize=initialize_zcode,
                                                 acknowledge_unavailable=acknowledge_unavailable)
                elif provider == 'claude':
                    if value.get('initializeDesktop') is True:
                        self._claude_refresh_liveness(self.adapters[provider])
                        self.adapters[provider].connect()
                    elif self.adapters[provider].status().get('cliAvailable') is True:
                        # CLI/SSH availability does not replace a previously
                        # prepared Desktop mailbox. Recover that signed channel
                        # without launching an App for a CLI-only selection.
                        if (self._claude_reconnect_supported()
                                and self.adapters[provider].discovery.get('autoConnect') is not False
                                and not self.adapters[provider].status().get('connected')):
                            self.adapters[provider].reconnect()
                    elif sys.platform == 'darwin':
                        result = launch_client(descriptor)
                        if not result.get('running'):
                            raise ValueError('客户端尚未启动，请在电脑端检查后重试')
                        self.adapters[provider].reconnect()
                    elif sys.platform == 'win32':
                        if self.instance is not None:
                            result = launch_client(descriptor)
                            if not result.get('running'):
                                raise ValueError('客户端尚未启动，请在电脑端检查后重试')
                            self.adapters[provider].reconnect()
                        else:
                            self.adapters[provider].reconnect(launch=True)
                    else:
                        raise ValueError('此系统不支持 Claude 桌面连接')
                elif provider == 'codex' and not descriptor['installed'] and row.get('cliAvailable'):
                    pass  # CLI-only access starts its runtime on an explicit chat operation.
                elif (startup and provider == 'codex' and accounts and sys.platform in ('darwin', 'win32', 'linux')
                      and getattr(self.bridge, 'host', 'local') == 'local'):
                    self._prepare_codex_runtime(descriptor)
                else:
                    launch_gate = nullcontext()
                    if provider == 'codex' and sys.platform in ('darwin', 'win32', 'linux'):
                        from bridge.clients.codex.desktop_runtime import initialization_lock
                        launch_gate = initialization_lock(descriptor['dataDirectory'])
                    with launch_gate:
                        result = launch_client(descriptor, **({'allow_unprepared_codex': True}
                            if provider == 'codex' and not startup else {}))
                    if provider == 'zcode' and not startup and not result.get('launched'):
                        adapter = self.adapters[provider]
                        if getattr(adapter, 'sid', None) and adapter.status().get('retryable'):
                            if not adapter.reconnect_existing():
                                raise ValueError('ZCode 未能恢复原会话，请在聊天中重试连接。')
                    if not result.get('running'):
                        raise ValueError('客户端尚未启动，请在电脑端检查后重试')
            else:
                if provider == 'claude' and self._claude_native_cli_busy():
                    raise ValueError('有 Claude Code 任务运行或等待确认，请先结束任务再关闭客户端')
                if bound_quit:
                    result = self._codex_quit_operation(value, descriptor)
                    if result is not None:
                        return result
                else:
                    self._stop_client(provider, descriptor, inspect_client(descriptor),
                                      native_confirmation=value.get('quitDesktop') is True,
                                      force=value.get('forceDesktop') is True,
                                      **({'acknowledge_unavailable': True} if acknowledge_unavailable else {}))
            # Persist only after the native lifecycle operation succeeds.
            if provider in self.component_updates and (not enabled or not startup):
                self.component_updates[provider].clear()
            self.config.setdefault('enabled', {})[provider] = enabled
            if provider == 'codex' and not enabled and self.bridge is not None:
                self.bridge.suspend_observation()
            self._save_client_settings(self.config)
            if enabled and provider == 'zcode' and not descriptor.get('officialRemote') and descriptor.get('pipeSupported'):
                from bridge.clients.zcode.upgrade import observe
                observe(self)
            if (enabled and not startup and provider == 'codex' and accounts and descriptor['installed']
                    and sys.platform in ('darwin', 'win32', 'linux') and getattr(self.bridge, 'host', 'local') == 'local'):
                self._prepare_codex_runtime(descriptor, allow_cold_start=False)
            if not enabled and hasattr(self, 'terminals'):
                identifiers = {str(uuid.uuid5(uuid.NAMESPACE_URL, p + ':' + sid)) for p, sid in self.workspace_roots if p == provider}
                with self.terminals.lock:
                    for collection in (self.terminals.sessions, self.terminals.jobs):
                        for (_, thread, _), process in collection.items():
                            if thread in identifiers:
                                process.stop()
            self.client_cache = None
            return self.clients()

    def _account_store(self, provider):
        if provider == 'deepseek' and self.config.get('deepseekManualBinding'):
            raise ValueError('手动绑定的账号和 API 请在第三方客户端中管理')
        if provider not in self.adapters:
            raise ValueError('不支持的桌面客户端')
        if provider == 'antigravity':
            from bridge.clients.antigravity.accounts import AntigravityAccounts
            adapter = self.adapters[provider]
            key = (provider, str(adapter.home))
            if key not in self.account_stores:
                self.account_stores[key] = AntigravityAccounts(
                    adapter.directory/'accounts', adapter.home, adapter.accounts,
                    quota_reader=lambda surface='app', refresh=False, a=adapter: a.account_quota(surface=surface, refresh=refresh),
                )
            return self.account_stores[key]
        if provider != 'zcode' and provider not in self.config.get('discovered', {}):
            self.scan(scan_wsl=False, inventory_only=True)
        descriptor = self._descriptor(provider)
        home = descriptor.get('dataDirectory')
        if not home or not descriptor.get('installed'):
            raise ValueError('尚未安装此客户端')
        key = (provider, home)
        if provider == 'claude':
            key += (descriptor.get('executable'), descriptor.get('packageFamilyName'),
                    bool(descriptor.get('dataDirectoryExplicit')))
        if key not in self.account_stores:
            if provider == 'zcode':
                from bridge.clients.zcode.accounts import ZCodeAccounts
                store = ZCodeAccounts(self.directory/'zcode-accounts', home,
                                      lambda: self.adapters[provider].call('account')['account'],
                                      quota_reader=lambda refresh: self.adapters[provider].call('quota', body={'refresh': refresh}))
            elif provider == 'claude':
                from bridge.clients.claude.accounts import ClaudeAccounts
                store = ClaudeAccounts(self.directory/'claude-accounts', home,
                    executable=descriptor.get('executable'), package_family=descriptor.get('packageFamilyName'),
                    explicit_home=bool(descriptor.get('dataDirectoryExplicit')),
                    **({'native_profile': self.instance.profile} if getattr(self, 'instance', None) else {}))
            else:
                from bridge.clients.deepseek.accounts import DeepSeekAccounts
                store = DeepSeekAccounts(self.directory/'deepseek-accounts', home,
                                         **({'inherit_environment': False} if getattr(self, 'instance', None) else {}))
            self.account_stores[key] = store
        return self.account_stores[key]

    def _accounts_public(self, provider, value):
        try:
            identity = self._account_model_identity(provider)
        except (OSError, ValueError, KeyError, TypeError, BridgeUnavailable):
            identity = ''
        return {**value, 'provider': provider, 'gatewayRunning': self.gateway_running,
                'canSwitch': provider not in self.account_operations,
                'canSyncLocalCli': provider == 'claude' and getattr(self, 'instance', None) is None
                    and getattr(getattr(self, 'bridge', None), 'cli_access', None) is not None,
                'cliSync': self.cli_sync_status.get(provider), 'modelCatalogIdentity': identity}

    def _launch_account_client(self, provider, descriptor):
        from bridge.clients.lifecycle import launch_client
        if self.instance is not None:
            descriptor = self._descriptor(provider)
            if provider == 'claude':
                self.adapters[provider].configure(descriptor['executable'], descriptor['dataDirectory'], explicit_home=True)
        if provider == 'zcode':
            if not launch_client(descriptor).get('running'):
                raise ValueError('ZCode 尚未启动，请在电脑端检查后重试')
        elif provider == 'deepseek':
            self._start_deepseek()
        elif provider == 'claude' and sys.platform == 'win32' and self.instance is None:
            from bridge.clients.claude.setup import background_running_app
            reconnect = self.gateway_running and self.enabled(provider)
            # Account transactions require a confirmed main process before
            # committing restored credentials; reconnect alone is asynchronous.
            background_running_app(descriptor['executable'], descriptor['dataDirectory'],
                                   initialize_console=reconnect,
                                   explicit_home=bool(descriptor.get('dataDirectoryExplicit')))
            if reconnect:
                self.adapters[provider].reconnect(launch=True)
        else:
            result = launch_client(descriptor)
            if not result.get('running'):
                raise ValueError('客户端尚未启动，请在电脑端检查后重试')
            if self.gateway_running and self.enabled(provider):
                self.adapters[provider].reconnect()

    def antigravity_quota_snapshots(self):
        # get() only sees initialized adapters. An enabled installation may
        # not have had a foreground visitor since the gateway last restarted.
        provider = 'antigravity'
        if not self.gateway_running or self.closed.is_set() or not self.enabled(provider) or provider not in self.adapters:
            return []
        try:
            adapter = self.adapters[provider]
            usage = adapter.quota_snapshots()
        except (OSError, ValueError, KeyError, BridgeUnavailable):
            return []
        return usage if (self.gateway_running and not self.closed.is_set() and self.enabled(provider)
                         and self.adapters.get(provider) is adapter) else []

    def open_login_client(self, provider):
        """Open only the installed client for this profile. No toggles, restarts or login writes."""
        from bridge.clients.lifecycle import inspect_client, launch_client
        if provider not in ('claude', 'deepseek', 'zcode', 'antigravity'):
            raise ValueError('当前接入请在原客户端登录')
        if provider == 'deepseek' and self.config.get('deepseekManualBinding'):
            raise ValueError('手动绑定的账号和 API 请在第三方客户端中管理')
        with self.client_lock, self._changing(provider, rebind=False):
            self._require_login_idle(provider)
            descriptor = self._descriptor(provider)
            if descriptor.get('id') != provider or not descriptor.get('installed'):
                raise ValueError('未找到已配置的桌面应用，请重新扫描')
            if provider == 'antigravity':
                from bridge.platforms import desktop
                from bridge.platforms.antigravity import installation, login_processes
                if self.adapters[provider].home != Path.home().resolve():
                    raise ValueError('当前接入请在原客户端登录')
                if login_processes():
                    return {'launched': False}
                installed = descriptor.get('installations') or {}
                for surface in ('app', 'ide'):
                    selected = installed.get(surface) or {}
                    found = installation(selected['application']) if selected.get('application') else None
                    if (found and found.get('surface') == surface and found.get('executable')
                            and found['executable'] == selected.get('executable')):
                        desktop(sys.platform).start(Path(found['executable']), Path.home(), {})
                        return {'launched': True}
                raise ValueError('当前接入请在原客户端登录')
            state = inspect_client(descriptor)
            if state.get('unknown'):
                raise ValueError('无法核对客户端状态，请在原客户端登录')
            if state.get('running'):
                return {'launched': False}
            result = launch_client(descriptor)
            return {'launched': bool(result.get('launched'))}

    def _require_login_idle(self, provider):
        if self.desktop_logins.pending(provider):
            raise ValueError('请先完成或取消正在进行的登录')

    def login_pending(self):
        if self.desktop_logins.pending():
            return True
        if self.instances:
            with self.instances.lock:
                return any(child.desktop_logins.pending() for child in self.instances.children.values())
        return False

    def desktop_login(self, value):
        """Local management IPC only. Public account routes cannot create or inspect attempts."""
        operation, provider = value.get('operation'), value.get('provider')
        base = {'action', 'operation', 'provider'}
        if provider not in ('deepseek', 'claude', 'antigravity') or self.closed.is_set():
            raise ValueError('登录方式未通过验证')
        if operation != 'login-start':
            if (set(value) != base | {'id'} or not isinstance(value.get('id'), str)) and not (
                    operation == 'login-status' and set(value) == base):
                raise ValueError('登录已过期，请重新登录')
            return self.desktop_logins.status(provider, value.get('id'), operation=operation)
        if set(value)-base-{'name', 'language'} or value.get('language', 'zh') not in ('zh', 'en'):
            raise ValueError('登录方式未通过验证')
        name = value.get('name', '')
        if not isinstance(name, str) or len(name) > 100 or (name and not name.isprintable()):
            raise ValueError('名称长度不能超过 100 字')
        with self.client_lock:
            store = self._account_store(provider)
            descriptor = self._descriptor(provider)
            if not descriptor.get('installed') or descriptor.get('id') != provider:
                raise ValueError('未找到已配置的桌面应用，请重新扫描')
            if provider == 'antigravity' and not store.supported():
                raise ValueError('当前接入请在原客户端登录')
            if provider in self.account_operations:
                raise ValueError('账号操作正在进行，请稍后重试')

            def authorize(attempt):
                if provider == 'deepseek':
                    from bridge.clients.deepseek.login import authorize as browser
                    locale = 'en_US' if value.get('language') == 'en' else 'zh_CN'
                    return browser(attempt, descriptor.get('version') or '', locale)
                if provider == 'claude':
                    from bridge.clients.claude.login import authorize as window
                    return window(attempt, descriptor, self.directory)
                from bridge.clients.antigravity.login import authorize as google
                return google(attempt, descriptor, self.directory)

            def save(result):
                self._require_client_settings()
                current = self._descriptor(provider)
                if (self.closed.is_set() or self._account_store(provider) is not store or
                        any(current.get(k) != descriptor.get(k) for k in (
                            'installed', 'id', 'dataDirectory', 'executable', 'installations'))):
                    raise ValueError('登录配置已变化')
                if provider == 'claude':
                    result = result()
                return store.add_login(name.strip(), result)

            return self.desktop_logins.start(provider, name, provider, authorize, save, self.client_lock)

    def client_accounts(self, provider, value):
        operation = value.get('operation', 'list')
        if provider == 'antigravity':
            adapter = self.adapters[provider]
            store = self._account_store(provider)
            if operation == 'list':
                result = store.public()
            elif operation == 'details':
                result = store.details(value.get('id'), refresh=value.get('refresh') is True)
            elif operation == 'edit':
                return store.edit(value.get('id'))
            elif operation in ('import-current', 'switch', 'rename', 'remove'):
                with self.client_lock, self._changing(provider):
                    if operation in ('import-current', 'switch'):
                        self._require_login_idle(provider)
                    if operation == 'import-current':
                        result = store.import_current(value.get('name', ''))
                    elif operation == 'switch':
                        from bridge.clients.antigravity.account_switch import switch_account
                        descriptor = self._descriptor(provider)
                        if not descriptor.get('installations') and callable(getattr(self, '_discovery_preferences', None)):
                            # 仅做无副作用的只读局部探测，不触发全量 scan 改写其他 provider 配置
                            from bridge.clients.discovery import discover_clients
                            fresh = discover_clients(self._discovery_preferences()).get(provider) or {}
                            if fresh.get('installations'):
                                descriptor = {**descriptor, 'installations': fresh['installations']}
                        result = switch_account(store, adapter, descriptor, value.get('id'))
                    elif operation == 'rename':
                        result = store.rename(value.get('id'), value.get('name'))
                    else:
                        result = store.remove(value.get('id'))
                    self.client_cache = None
            else:
                raise ValueError('此 Antigravity 配置请在原客户端管理')
            return {**result, 'provider': provider, 'gatewayRunning': self.gateway_running}
        if provider == 'deepseek' and self.config.get('deepseekManualBinding'):
            if operation != 'list':
                raise ValueError('手动绑定的账号和 API 请在第三方客户端中管理')
            if self.deepseek_restore_error:
                raise BridgeUnavailable(self.deepseek_restore_error)
            native = self.adapters[provider].call('account')
            return {**native, 'accounts': [], 'provider': provider, 'gatewayRunning': self.gateway_running,
                    'canImport': False, 'canSwitch': False, 'readOnly': True,
                    'message': '账号和 API 请在已绑定的第三方客户端中管理'}
        sync_cli = value.get('syncLocalCli') is True
        if 'syncLocalCli' in value and not isinstance(value['syncLocalCli'], bool):
            raise ValueError('本机 CLI 同步选项无效')
        if sync_cli and (provider != 'claude' or operation != 'switch'):
            raise ValueError('本机 CLI 同步仅支持 Claude Desktop 接入切换')
        store = self._account_store(provider)
        if operation == 'list':
            return self._accounts_public(provider, store.public())
        if operation == 'details':
            return self._accounts_public(provider, store.details(value.get('id'), refresh=value.get('refresh') is True))
        if operation == 'edit':
            return store.edit(value.get('id'))
        if operation == 'models-draft':
            # Desktop-only enrollment, like save-api. The shared probe only GETs
            # model metadata; it neither saves the draft nor changes the owner.
            from bridge.features.accounts.api_drafts import model_draft
            protocol = ('anthropic-messages' if provider == 'claude' else
                        value.get('apiFormat') if provider == 'zcode' else 'openai-chat-completions')
            return model_draft(value, protocol=protocol,
                               fixed_url='https://api.deepseek.com' if provider == 'deepseek' else None,
                               saved=store.api_credentials)
        if operation in ('save-api', 'rename', 'remove'):
            # Desktop IPC only: HTTP exposes list/details/switch. These mutate
            # saved copies, never the native login or a running conversation.
            with self.client_lock:
                if operation == 'save-api':
                    result = store.save_api(value)
                elif operation == 'rename':
                    result = store.rename(value.get('id'), value.get('name'))
                else:
                    result = store.remove(value.get('id'))
                return self._accounts_public(provider, result)
        if operation not in ('import-current', 'switch'):
            raise ValueError('不支持的账号操作')
        from bridge.clients.lifecycle import inspect_client
        with self.client_lock, self._changing(provider):
            self._require_login_idle(provider)
            if sync_cli:
                if not self.bridge or not getattr(self.bridge, 'cli_access', None):
                    raise ValueError('本机 Claude Code CLI 接入管理器不可用')
                from bridge.features.accounts.cli_sync import LocalCliSync
                LocalCliSync(self.bridge).preflight('claude')
                selected = next((row for row in store.public()['accounts'] if row['id'] == value.get('id')), None)
                if not selected or selected.get('kind') != 'api' or selected.get('saved') is not True:
                    raise ValueError('官方 Claude Desktop 登录不能同步到本机 CLI')
            # Harness persists one atomic credential file; saving it does not
            # require the multi-file profile snapshot used by Claude.
            if provider in ('deepseek', 'zcode') and operation == 'import-current':
                options = {'kind': value.get('kind', '')} if provider == 'deepseek' else {}
                result = store.import_current(name=value.get('name', ''), **options)
                return self._accounts_public(provider, result)
            descriptor = self._descriptor(provider)
            state = inspect_client(descriptor)
            restart = state['running'] or self.gateway_running and self.enabled(provider)
            if provider == 'zcode' and operation == 'switch' and restart:
                # A normal restart cannot verify a changed login through the old
                # test process. Leave the current login and running app untouched.
                raise ValueError('请先停用 ZCode 手机接入并退出原 App，再切换已保存账号')
            if state['running'] and not self.gateway_running:
                raise ValueError('请先退出客户端，再保存或切换账号；也可启动网关后操作')
            if operation == 'switch':
                # A missing or damaged target must not take down a working login.
                # Each store verifies the snapshot again under its write lock.
                store.validate_saved(value.get('id'))
            # Stop only after all tasks and requests are confirmed idle.
            self._stop_client(provider, descriptor, state)
            self.account_operations.add(provider)
            rollback = None
            try:
                if operation == 'import-current':
                    options = {'kind': value.get('kind', '')} if provider == 'deepseek' else {}
                    result = store.import_current(name=value.get('name', ''), **options)
                else:
                    rollback = store.restore(value.get('id'))
                    result = store.public()
                    active = result.get('activeIds', [result.get('activeId')])
                    if value.get('id') not in active:
                        raise ValueError('账号配置尚未生效，请重试')
                if restart:
                    self._launch_account_client(provider, descriptor)
                    if operation == 'switch':
                        result = store.public()
                        active = result.get('activeIds', [result.get('activeId')])
                        if value.get('id') not in active:
                            raise ValueError('账号配置尚未生效，请重试')
                if operation == 'switch' and sync_cli:
                    try:
                        imported = self.bridge.cli_access.change({'provider': 'claude', 'action': 'importDesktop',
                                                                   'desktopId': value['id']})
                        saved_id = imported.get('savedId')
                        if not saved_id:
                            raise ValueError('Claude Code CLI 接入未保存')
                        selected = self.bridge.cli_access.change({'provider': 'claude', 'action': 'switch',
                                                                   'id': saved_id, 'confirmed': True})
                        if selected.get('claude', {}).get('activeId') != saved_id:
                            raise ValueError('Claude Code CLI 未确认目标接入')
                        self.cli_sync_status[provider] = {'status': 'verified'}
                    except Exception as error:
                        self.cli_sync_status[provider] = {'status': 'failed', 'error': str(error),
                                                          'desktopStatus': 'verified'}
                elif operation == 'switch':
                    self.cli_sync_status[provider] = {'status': 'unchanged'}
            except Exception as error:
                try:
                    if rollback is not None:
                        current = inspect_client(descriptor)
                        if current['running']:
                            self._stop_client(provider, descriptor, current)
                        store.rollback(rollback)
                    if state['running']:
                        self._launch_account_client(provider, descriptor)
                except (ValueError, OSError, subprocess.SubprocessError):
                    raise ValueError('账号操作未完成，请在电脑端检查；恢复备份已保留') from error
                raise
            else:
                if rollback is not None and hasattr(store, 'commit'):
                    try:
                        store.commit(rollback)
                    except OSError:
                        pass  # Keep the private rollback snapshot if cleanup fails.
            finally:
                self.account_operations.discard(provider)
                with self.read_lock:
                    self.workspace_roots = {key: row for key, row in self.workspace_roots.items() if key[0] != provider}
                self.client_cache = None
            return self._accounts_public(provider, result)

    def workspace_bridge(self, provider, sid, *, host_files=False, path='', terminal=False, for_send=False):
        # Obtain the root from the desktop, never from a browser-supplied path.
        self.require_enabled(provider)
        if not isinstance(sid, str) or not sid or len(sid) > 512:
            raise ValueError('会话标识无效')
        with self.read_lock:
            epoch = self.binding_epochs[provider]
            if self.binding_changes[provider]:
                raise BridgeUnavailable('客户端状态已变化，请重试')
            cached = None if for_send else self.workspace_roots.get((provider, sid))
            cached = cached if cached and cached[2] == epoch and time.monotonic() - cached[0] < 10 else None
        if cached:
            row = cached[1]
        else:
            rows = self.call(provider, 'list').get('sessions', [])
            row = next((row for row in rows if row.get('id') == sid), None)
            if row is None and provider == 'antigravity':
                row = self._antigravity_session_row(sid)
            if row is None:
                raise ValueError('桌面会话不存在')
            row = dict(row)
            with self.read_lock:
                if self.binding_epochs[provider] != epoch or self.binding_changes[provider]:
                    raise BridgeUnavailable('客户端状态已变化，请重试')
                self.workspace_roots[(provider, sid)] = (time.monotonic(), row, epoch)
        from bridge.features.workspace.workspace import Workspace
        root = row.get('cwd')
        if provider == 'zcode' and root and not Path(root).is_dir():
            if host_files:
                # Keep the stale session cwd out of host navigation. Its saved
                # native record supplies the initial host directory instead.
                root = None
            elif not terminal:
                raise BridgeUnavailable('ZCode 原会话项目目录已失效，请重新选择有效项目')
        if provider == 'claude' and str(row.get('host', '')).startswith('wsl-claude:'):
            return WslClaudeWorkspace(self, sid, row)
        if terminal and (row.get('host') not in (None, 'local') or
                         (provider == 'claude' and row.get('backend') == 'cowork')):
            raise ValueError('此接入暂不支持手机终端')
        history_path = None
        if (host_files or for_send) and provider == 'claude' and row.get('backend') == 'cowork':
            # The VM cwd is never a host directory. Only the original App
            # knows which local folders are mounted into this conversation.
            root = self._cowork_root(row)
            if for_send and not root:
                raise ValueError('请先在 Cowork 中为此会话选择文件所在的文件夹')
        if host_files:
            if row.get('host') not in (None, 'local'):
                raise ValueError('此接入暂不支持宿主机文件浏览')
            if not root and not Path(path).is_absolute():
                with self.locks[provider]:
                    self.require_enabled(provider)
                    if self.binding_epochs[provider] != epoch or self.binding_changes[provider]:
                        raise BridgeUnavailable('客户端状态已变化，请重试')
                    if '_recordPath' not in row:
                        reader = getattr(self.adapters[provider], 'record_path', None)
                        row['_recordPath'] = reader(sid) if reader else None
                    history_path = row['_recordPath']
        elif not terminal and not (for_send and not root and self._can_reference_host(provider, row)):
            # Explicit host references need no cwd. resolve_references still
            # requires a real project for every relative or legacy reference.
            Workspace(root)
        return DesktopWorkspace(self, provider, sid, root, history_path=history_path, epoch=epoch)

    def antigravity_management(self, value):
        adapter = self.adapters.get('antigravity')
        if adapter is None:
            raise ValueError('尚未发现 Antigravity')
        operation = value.get('operation', 'list')
        if operation == 'list' and set(value) <= {'action', 'operation'}:
            return {**adapter.management(), 'enabled': self.enabled('antigravity')}
        surface, sid = value.get('surface'), value.get('sessionId')
        row = adapter.store.resolve_session(sid)
        if row is None or surface != row['surfaceDirKey']:
            raise ValueError('聊天与来源不匹配，请重新选择')
        if operation == 'catalog' and set(value) <= {'action', 'operation', 'surface', 'sessionId', 'refresh'}:
            return self.call('antigravity', 'catalog', sid, {'section': 'models', 'refresh': value.get('refresh') is True})
        fields = {'settings': {'model', 'modelCatalogIdentity'}, 'access': {'mode'}}.get(operation)
        required = {'action', 'operation', 'surface', 'sessionId', 'id', *(fields or ())}
        optional = {'manualModel', 'effort'} if operation == 'settings' else set()
        if fields is None or not required <= set(value) or set(value) - required - optional:
            raise ValueError('Antigravity 配置请求无效')
        return self.call('antigravity', operation, sid, {key: value[key] for key in ('id', *fields, *optional) if key in value})

    def control(self, value):
        action = value.get('action', 'status')
        if action not in ('scan', 'clients', 'status'):
            self._require_client_settings()
        if action == 'activate-zcode-desktop':
            if self.instance is not None or set(value) != {'action', 'ticket'}:
                raise ValueError('登录方式未通过验证')
            from bridge.clients.zcode.desktop_login import activate
            with self.client_lock, self._changing('zcode'):
                self._require_login_idle('zcode')
                return activate(self, value['ticket'])
        if action == 'client-profiles':
            return self.instance_control(value)
        if action == 'update-client-component':
            return self.update_component(value)
        entry = value.get('entry')
        if entry is not None:
            family = value.get('provider') or str(entry).split(':')[0]
            child = self.resolve_instance(family, entry, require_enabled=False)
            if child is not self:
                return child.control({key: item for key, item in value.items() if key != 'entry'})
            if self.instance is not None:
                value = {key: item for key, item in value.items() if key != 'entry'}
        if self.instance is not None:
            family = value.get('provider')
            if family is not None and family != self.instance.family:
                raise ValueError('接入实例与平台不匹配')
            allowed = {'accounts', 'account', 'clients', 'status', 'scan', 'toggle-client'}
            allowed.update({'claude-prerequisites', 'claude-quit-preview', 'claude-quit-confirm',
                            'connect-claude', 'restart-claude', 'cancel-claude', 'prepare-claude'}
                           if self.instance.family == 'claude' else {'connect-deepseek', 'restart-deepseek'})
            if action not in allowed:
                raise ValueError('此操作不适用于独立桌面配置')
        if action == 'preview-deepseek-plugin':
            from bridge.clients.deepseek.manual import ManualDeepSeek
            adapter = ManualDeepSeek(value.get('file', ''))
            status = adapter.call('status')
            if status.get('connected') is not True:
                raise ValueError('插件尚未连接，请在第三方客户端加载插件')
            return {'profile': adapter.binding['profile'], 'home': adapter.binding['home'],
                    'instanceId': adapter.binding['instanceId'], 'plugin': adapter.plugin,
                    'file': str(adapter.directory/'binding.json')}
        if action == 'scan-deepseek-plugins':
            from bridge.clients.deepseek.manual import discover_plugins
            return {'candidates': discover_plugins(value.get('home'))}
        if action == 'codex-profiles':
            entries = getattr(self.bridge, 'entries', None)
            if entries is None:
                raise ValueError('当前网关未提供本机 Codex 配置管理')
            operation = value.get('operation')
            if operation in ('list', 'scan') and set(value) == {'action', 'operation'}:
                return entries.local_profiles(scan=operation == 'scan')
            if operation == 'save' and set(value) == {'action', 'operation', 'home', 'label'}:
                result = entries.save_local(value['home'], value['label'])
                self.client_cache = None
                return result
            raise ValueError('Codex 配置请求无效')
        if action == 'scan-wsl':
            return self.scan_wsl()
        if action == 'start-wsl' and set(value) == {'action', 'distribution'}:
            return self.start_wsl(value['distribution'])
        if action == 'claude-prerequisites':
            result = self.adapters['claude'].prerequisites(request_permission=value.get('requestPermission') is True)
            return {**result, 'gatewayRunning': self.gateway_running}
        if action in ('claude-quit-preview', 'claude-quit-confirm'):
            return self.quit_claude(value)
        if action in ('deepseek-recovery-preview', 'deepseek-recovery-confirm'):
            return self.recover_deepseek(value)
        if action == 'accounts':
            if value.get('operation') in ('login-start', 'login-status', 'login-open', 'login-cancel'):
                return self.desktop_login(value)
            if value.get('operation') == 'open-client':
                if set(value) != {'action', 'provider', 'operation'}:
                    raise ValueError('当前接入请在原客户端登录')
                return self.open_login_client(value.get('provider'))
            return self.client_accounts(value.get('provider'), value)
        if action == 'antigravity-management':
            return self.antigravity_management(value)
        if action == 'account':
            provider = value.get('provider')
            if provider not in self.adapters:
                raise ValueError('不支持的桌面客户端')
            return self._account_models(provider, refresh=value.get('refresh') is True)
        if action == 'scan':
            return self.scan(setup=value.get('setup', True) is True, scan_wsl=value.get('inventoryOnly') is not True,
                             inventory_only=value.get('inventoryOnly') is True)
        if action in ('connect-deepseek', 'restart-deepseek'):
            return self.connect_deepseek(restart=action == 'restart-deepseek')
        if action in ('connect-claude', 'restart-claude', 'cancel-claude'):
            adapter = self.adapters['claude']
            if action == 'cancel-claude':
                with self._changing('claude'):
                    adapter.cancel()
            else:
                return self.connect_claude(restart=action == 'restart-claude')
            return self.clients(refresh=True)
        if action == 'clients':
            read = self.clients_status if self.gateway_running else self.clients
            result = read(refresh=value.get('refresh') is True)
            binding = self.config.get('deepseekManualBinding')
            if binding:
                from bridge.clients.deepseek.manual import plugin_update
                return {**result, 'deepseekPlugin': plugin_update(binding)}
            return result
        if action == 'zcode-official':
            if (set(value) != {'action', 'enabled'} or type(value['enabled']) is not bool or
                    sys.platform not in ('darwin', 'win32', 'linux') or 'zcode' not in self.adapters):
                raise ValueError('ZCode 官方远控设置无效')
            if value['enabled']:
                return self.toggle_client({'provider': 'zcode', 'enabled': True, 'connectionMode': 'official-remote'})
            with self.client_lock:
                self._select_zcode_connection('private-pipe')
            return self.clients(refresh=True)
        if action == 'zcode-compatibility':
            raise ValueError('本机兼容端口已移除，请选择本机连接或官方远控')
        if action == 'toggle-client':
            return self.toggle_client(value)
        if action == 'status':
            if self.instance is not None:
                return {'backends': self.status(), 'instance': self.instance.id}
            from bridge.clients.deepseek.manual import plugin_update
            deepseek = self.adapters.get('deepseek')
            home = deepseek.home if deepseek else Path(self.config.get('deepseekHome') or
                os.environ.get('DSH_HOME', '').strip() or Path.home()/'.dsh').expanduser().resolve()
            saved = self.config.get('deepseekManualBinding')
            return {'backends': self.status(), 'deepseekHome': str(home),
                    'deepseekBinding': {k: saved.get(k) for k in ('file', 'instanceId')} if isinstance(saved, dict) else None,
                    'deepseekPlugin': plugin_update(saved),
                    'claudeWorkspace': str(self.directory/'claude')}
        # Export reads bundled assets only. A rebind would invalidate active reads and pending resumes.
        if action == 'export-deepseek-plugin':
            from bridge.clients.deepseek.manual import export_package
            return export_package(value.get('destination', ''))
        provider = 'claude' if action == 'prepare-claude' else 'deepseek'
        with self._changing(provider):
            if action in ('bind-deepseek-plugin', 'unbind-deepseek-plugin'):
                if self.enabled('deepseek'):
                    raise ValueError('请先仅停用 DSH 手机接入，再切换或解除绑定')
                if action == 'bind-deepseek-plugin':
                    from bridge.clients.deepseek.manual import ManualDeepSeek
                    adapter = ManualDeepSeek(value.get('file', ''), value.get('instanceId'))
                    status = adapter.call('status')
                    if status.get('connected') is not True:
                        raise ValueError('插件尚未连接，请在第三方客户端加载插件')
                    # Independent gateways using this plugin share mutation receipts.
                    with closing(sqlite3.connect(adapter.receipts_path)) as db, db:
                        db.execute('CREATE TABLE IF NOT EXISTS requests (id TEXT PRIMARY KEY, fingerprint TEXT, result TEXT)')
                    adapter.receipts_path.chmod(0o600)
                    self.config['deepseekManualBinding'] = {'file': str(adapter.directory/'binding.json'),
                                                           'instanceId': adapter.binding['instanceId'],
                                                           'credentialSha256': adapter.credential}
                else:
                    self.config.pop('deepseekManualBinding', None)
                    adapter = DeepSeek(self.directory/'deepseek', self.config.get('deepseekHome'))
                self.adapters['deepseek'] = adapter
                self.deepseek_restore_error = None
                self.config.setdefault('setup', {}).pop('deepseek', None)
                self._save_client_settings(self.config)
                self.client_cache = None
                return {'bound': action == 'bind-deepseek-plugin'}
            if action == 'prepare-claude':
                return self.adapters['claude'].prepare()
            if action == 'install-deepseek':
                if self.config.get('deepseekManualBinding'):
                    raise ValueError('请先解除手动绑定，再使用官方客户端一键安装')
                home = value.get('home')
                if not isinstance(home, str) or not Path(home).expanduser().is_dir():
                    raise ValueError('请选择 Harness 数据目录')
                adapter = DeepSeek(self.directory/'deepseek', home)
                result = adapter.install()
                self.config['deepseekHome'] = str(adapter.home)
                self._save_client_settings(self.config)
                self.adapters['deepseek'] = adapter
                return result
            if action == 'remove-deepseek':
                return self.adapters['deepseek'].uninstall()
        raise ValueError('不支持的接入操作')

    def _scan_wsl_inventory(self, *, target=None):
        # One attempt per manager's first full inventory, including a failed
        # attempt. Only an explicit scan retries; registries keep saved entries.
        from bridge.platforms.windows import wsl
        if target is None:
            self.wsl_inventory_scanned = True
            self.wsl_inventory_errors = []
        else:
            self.wsl_inventory_errors = [item for item in self.wsl_inventory_errors if item['distribution'] != target]
        try:
            installed = wsl.installed_distributions()
            running = set(wsl.running_distributions(strict=True)) if installed else set()
            self.wsl_distributions = [{'distribution': name, 'running': name in running} for name in installed]
        except (OSError, UnicodeError):
            self.wsl_inventory_errors.append({'distribution':'WSL', 'error':'WSL 状态暂未确认，请刷新后重试'})
        for name, registry in (('Codex', getattr(self.bridge, 'entries', None)), ('Claude Code', self.claude_wsl)):
            if registry is None:
                continue
            try:
                result = registry.scan() if target is None else registry.scan(target=target)
                self.wsl_inventory_errors.extend(result.get('errors', []))
            except (OSError, ValueError, TimeoutError, KeyError, subprocess.SubprocessError) as error:
                self.wsl_inventory_errors.append({'distribution': 'WSL '+name, 'error': str(error)})
        self.client_cache = None

    def start_wsl(self, distribution):
        from bridge.platforms.windows import wsl
        self._require_client_settings()
        if self.claude_wsl is None or not getattr(self.bridge, 'entries', None) or not self.gateway_running:
            raise ValueError('请先启动网关')
        if not isinstance(distribution, str) or not any(row['distribution'] == distribution for row in self.wsl_distributions):
            raise ValueError('请选择已安装的 WSL 发行版')
        if not self.wsl_start_lock.acquire(blocking=False):
            raise ValueError('正在启动 WSL，请稍后重试')
        try:
            # Do not hold the client lifecycle lock across a cold OS boot.
            wsl.start(distribution)
            with self.client_lock:
                if self.closed.is_set() or not self.gateway_running:
                    raise ValueError('网关正在停止')
                self._scan_wsl_inventory(target=distribution)
                return {**self.clients(refresh=True), 'errors': [
                    item for item in self.wsl_inventory_errors if item['distribution'] == distribution]}
        finally:
            self.wsl_start_lock.release()

    def scan_wsl(self):
        entries = getattr(self.bridge, 'entries', None)
        if entries is None or self.claude_wsl is None:
            raise ValueError('当前电脑不支持 WSL 应用')
        with self.client_lock:
            self._scan_wsl_inventory()
            return {**self.clients(refresh=True), 'errors': self.wsl_inventory_errors}

    def assert_detachable(self):
        """An unregistered owner must not discard work still held by Bridge."""
        if self.login_pending():
            raise ValueError('请先完成或取消正在进行的登录')
        with self.db_lock:
            if any(json.loads(row[0]).get('status') in ('unknown', 'queued', 'pending')
                   for db in (self.db, *self.receipt_dbs.values())
                   for row in db.execute('SELECT result FROM requests')):
                raise ValueError('此接入有排队或待核对操作，请先在原客户端处理')
        terminals = getattr(self, 'terminals', None)
        if terminals is not None:
            with terminals.lock:
                if any(not job.done.is_set() for jobs in (terminals.jobs, terminals.sessions)
                       for job in jobs.values()):
                    raise ValueError('此客户端仍有网关终端或命令运行，请先关闭终端')
        if self.instance.family == 'claude' and self._claude_native_cli_busy():
            raise ValueError('有 Claude Code 任务运行或等待确认，请先结束任务')

    def close(self):
        self.closed.set()
        if self.deepseek_upgrade_timer:
            self.deepseek_upgrade_timer.cancel()
        if self.zcode_upgrade_timer:
            self.zcode_upgrade_timer.cancel()
        # Finish a status write that already passed the closed check before releasing the directory.
        with self.client_status_event_lock:
            pass
        self.desktop_logins.close()
        self.runtime_preparation_cancel.set()
        if self.instances is not None:
            self.instances.close()
        with self.model_lock:
            for timer in self.model_timers.values():
                timer.cancel()
            self.model_timers.clear()
        if self.startup_thread:
            self.startup_thread.join(timeout=5)
        if self.claude_recovery_thread:
            self.claude_recovery_thread.join(timeout=2)
        if self.runtime_preparation_thread:
            self.runtime_preparation_thread.join(timeout=5)
        if self.bridge is not None and getattr(self.bridge.accounts, 'require_client_enabled', None) is self._codex_guard:
            del self.bridge.accounts.require_client_enabled
            del self.bridge.accounts.select_desktop_application
        if hasattr(self, 'terminals'):
            self.terminals.close()
        for lock in self.locks.values():
            lock.acquire()
        for lock in self.interrupt_locks.values():
            lock.acquire()
        try:
            claude = self.adapters.get('claude')
            if claude is not None:
                claude.close()
            antigravity = self.adapters.get('antigravity')
            if antigravity is not None:
                antigravity.close()
            if self.zcode_pipe is not None:
                self.zcode_pipe.close()
            with self.db_lock:
                for db in self.receipt_dbs.values():
                    db.close()
                self.db.close()
        finally:
            for lock in reversed(list(self.interrupt_locks.values())):
                lock.release()
            for lock in self.locks.values():
                lock.release()


class DesktopWorkspace:
    """Use the existing file and terminal services with a desktop-verified root."""
    host = 'local'
    local = True

    def __init__(self, manager, provider, sid, root, history_path=None, epoch=None):
        from bridge.features.terminals.manager import TerminalManager
        self.manager, self.provider = manager, provider
        self.root = root
        self.history_path = history_path
        self.epoch = epoch
        self.identifier = str(uuid.uuid5(uuid.NAMESPACE_URL, provider + ':' + sid))
        with manager.client_lock:
            if not hasattr(manager, 'terminals'):
                manager.terminals = TerminalManager()
        self.terminals = manager.terminals
        self.store = self

    def get(self, identifier):
        if identifier != self.identifier:
            raise ValueError('会话标识不一致')
        return {'cwd': self.root}

    def workspace(self, sid, action, params):
        from bridge.features.workspace.workspace import operate
        # HTTP may resolve this object before waiting for an upload body. Check
        # again under the same gate used by disabling access before any write.
        with self.manager.locks[self.provider]:
            self.manager.require_enabled(self.provider)
            if self.epoch is not None and (self.manager.binding_epochs[self.provider] != self.epoch or self.manager.binding_changes[self.provider]):
                raise BridgeUnavailable('客户端状态已变化，请重试')
            return operate(self.root, action, params, history_path=self.history_path)

    def terminal(self, sid, owner, action, params):
        from bridge.app.service import Bridge
        with self.manager.locks[self.provider]:
            self.manager.require_enabled(self.provider)
            if self.epoch is not None and (self.manager.binding_epochs[self.provider] != self.epoch or self.manager.binding_changes[self.provider]):
                raise BridgeUnavailable('客户端状态已变化，请重试')
            return Bridge.terminal(self, self.identifier, owner, action, params)


class WslClaudeWorkspace:
    """Native Linux file boundaries with the same standalone workspace rules."""
    host = 'local'

    def __init__(self, manager, sid, row):
        self.manager, self.sid, self.row = manager, sid, row
        self.identifier = sid
        self.store = self

    def get(self, identifier):
        if identifier != self.identifier:
            raise ValueError('会话标识不一致')
        return {'cwd': self.row['cwd']}

    def workspace(self, sid, action, params):
        with self.manager.locks['claude']:
            self.manager.require_enabled('claude')
            remote = self.manager.adapters['claude'].remote_cli.wsl
            fresh = remote._get(self.sid)
            if fresh['cwd'] != self.row['cwd'] or fresh['origin'] != self.row.get('origin', fresh['origin']):
                raise ValueError('WSL Claude Code 工作目录或账号已变化')
            source = source_text('features/workspace/workspace.py')
            arguments = payload({'root': fresh['cwd'], 'action': action, 'params': params, 'history_path': fresh.get('path')})
            if action in ('download-stream', 'archive-stream'):
                source += '\nimport json,sys\ntry:\n with operate(**'+arguments+') as (metadata, stream):\n  sys.stdout.buffer.write(json.dumps(metadata).encode()+b"\\n")\n  while True:\n   chunk=stream.read(65536)\n   if not chunk: break\n   sys.stdout.buffer.write(chunk)\nexcept (ValueError, PermissionError, OSError) as error:\n sys.stdout.buffer.write(json.dumps({"error":str(error),"permission":isinstance(error,PermissionError)}).encode()+b"\\n")\n'
                return self._download(fresh['host'], source)
            source += '\nimport json\ntry:\n result={"value":operate(**'+arguments+')}\nexcept (ValueError,PermissionError) as error:\n result={"error":str(error),"permission":isinstance(error,PermissionError)}\nprint(json.dumps(result))\n'
            result = self.manager.claude_wsl.read(fresh['host'], source)
            if 'error' in result:
                if result.get('permission'):
                    raise PermissionError(result['error'])
                raise ValueError(result['error'])
            return result['value']

    @contextmanager
    def _download(self, host, source):
        from bridge.platforms.windows import wsl
        with self.manager.locks['claude']:
            self.manager.require_enabled('claude')
            row = self.manager.claude_wsl.selected(host)
            self.manager.adapters['claude'].remote_cli.wsl._get(self.sid)
            with wsl.download(row['distribution'], source, row['user']) as value:
                yield value

    def terminal(self, sid, owner, action, params):
        raise ValueError('WSL Claude Code 暂不提供手机终端')
