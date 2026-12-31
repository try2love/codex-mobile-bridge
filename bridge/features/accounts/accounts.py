"""Desktop-only enrollment and shared, transactional account switching.

Credentials use Codex's native file store in owner-only directories. They never
appear in public status, HTTP responses, command arguments or diagnostic logs.
"""
import base64
import copy
import functools
import hashlib
import inspect
import json
import os
import queue
import re
import shutil
import sqlite3
import subprocess
import sys
import tempfile
import threading
import time
import uuid
from pathlib import Path
from contextlib import nullcontext
from urllib.parse import urlsplit

try:
    import tomllib
except ImportError:
    from bridge.vendor import wsl_tomli as tomllib

from bridge.features.accounts.account import AccountRPC, AccountError, Account
from bridge.features.accounts.api_balance import ApiBalances
from bridge.clients.desktop_app import DesktopApp
from bridge.clients.errors import TaskStateUnavailable, TaskAuditIncomplete
from bridge.features.accounts.models import model_catalog, model_ids, valid_model_id
from bridge.clients.codex.catalog import Catalog, ModelStore, MODEL_REFRESH_SECONDS
from bridge.features.accounts.info import AccountInfo
from bridge.features.accounts.operation_gate import OperationGate
from bridge.features.accounts.reset_forecast import GeminiResets, ResetForecast
from bridge.clients.codex.configuration import magpie_managed
from bridge.clients.codex.transport import connect_stream
from bridge.features.notifications.channels import read_json


def private_bytes(path, content):
    path = Path(path)
    if path.is_symlink():
        raise ValueError('账号文件不能是符号链接')
    if os.name == 'nt':
        from bridge.platforms.windows.local_service import write_private
        write_private(path, content)
        return
    path.parent.mkdir(parents=True, exist_ok=True, mode=0o700)
    fd, name = tempfile.mkstemp(prefix='.account-', dir=path.parent)
    try:
        with os.fdopen(fd, 'wb') as stream:
            stream.write(content)
            stream.flush()
            os.fsync(stream.fileno())
        os.replace(name, path)
    finally:
        Path(name).unlink(missing_ok=True)


def private_json(path, value):
    private_bytes(path, json.dumps(value, ensure_ascii=False).encode())


def token_owner(auth):
    tokens = auth.get('tokens') or {}
    try:
        encoded = tokens['id_token'].split('.')[1]
        claims = json.loads(base64.urlsafe_b64decode(encoded + '=' * (-len(encoded) % 4)))
        # These are local native-login records, not independent token validation.
        return [tokens.get('account_id'), claims.get('sub'), claims.get('email')]
    except (ValueError, KeyError, IndexError, TypeError, AttributeError):
        return None


def official_candidate(auth):
    if not isinstance(auth, dict) or not isinstance(auth.get('tokens'), dict):
        return None
    tokens, owner = auth['tokens'], token_owner(auth)
    if (not owner or not all(isinstance(v, str) and v.strip() for v in owner)
            or not all(isinstance(tokens.get(k), str) and tokens[k] for k in ('access_token', 'refresh_token'))):
        return None
    return {'kind': 'chatgpt', 'name': owner[2][:80], 'email': owner[2], 'tokenOwner': owner,
            'accountId': tokens['account_id'],
            'auth': {'auth_mode': 'chatgpt', 'OPENAI_API_KEY': None, 'tokens': tokens,
                     **({'last_refresh': auth['last_refresh']} if auth.get('last_refresh') else {})}}


def selected_login(path):
    """Read only the user-picked native login. Never scan sibling files or load project settings."""
    try:
        if path.is_absolute() and not path.is_symlink() and path.is_file() and path.suffix.lower() == '.json':
            with path.open('rb') as stream:
                data = stream.read(256*1024+1)
            if len(data) <= 256*1024:
                candidate = official_candidate(json.loads(data))
                if candidate:
                    return candidate, hashlib.sha256(data).hexdigest()
    except (OSError, ValueError, RecursionError):
        pass
    raise ValueError('请选择包含 ChatGPT 登录的 Codex auth.json 文件')


def operation(method=None, *, host=None, project=None, entry_only=False):
    """Host operations are independent; account and lifecycle changes stay exclusive."""
    if method is None:
        return functools.partial(operation, host=host, project=project, entry_only=entry_only)
    signature = inspect.signature(method) if host or project else None
    @functools.wraps(method)
    def call(self, *args, **kwargs):
        entry_gate = getattr(self, 'entry_gate', None)
        if entry_gate is not None:
            with entry_gate.host(self.host):
                if self.closed.is_set():
                    raise ValueError('Codex 入口已关闭，请重新打开接入')
                manager = None if entry_only else getattr(self, 'accounts', None)
                if manager is None:
                    return method(self, *args, **kwargs)
                with manager.gate.host(self.host):
                    manager.check_ready()
                    return method(self, *args, **kwargs)
        manager = None if entry_only else getattr(self, 'accounts', None)
        if manager is None:
            return method(self, *args, **kwargs)
        host_id = getattr(self, 'host', 'local')
        if signature:
            values = signature.bind(self, *args, **kwargs)
            values.apply_defaults()
            if host:
                host_id = values.arguments[host]
            else:
                host_id = self.project_host(values.arguments[project])
        if not isinstance(host_id, str):
            raise ValueError('运行主机无效')
        gate = manager.gate
        with gate.host(host_id) if isinstance(gate, OperationGate) else gate:
            guard = getattr(manager, 'require_client_enabled', None)
            if guard is not None:
                guard()
            manager.check_ready()
            return method(self, *args, **kwargs)
    return call


def login_challenge(method, flow):
    """Expose only the official browser link and the one-time code to the desktop."""
    device = method == 'chatgptDeviceCode'
    if not isinstance(flow, dict) or flow.get('type', 'chatgpt') != method:
        raise ValueError('登录方式未通过验证')
    url = flow.get('verificationUrl' if device else 'authUrl')
    if not isinstance(url, str) or re.search(r'[\x00-\x20\\\x7f]', url):
        raise ValueError('登录地址未通过验证')
    parsed = urlsplit(url)
    if (parsed.scheme != 'https' or parsed.hostname not in ('auth.openai.com', 'chatgpt.com', 'auth0.openai.com')
            or parsed.username is not None or parsed.port not in (None, 443)):
        raise ValueError('登录地址未通过验证')
    result = {'authUrl': url}
    if device:
        code = flow.get('userCode')
        if (not isinstance(flow.get('loginId'), str) or not flow['loginId']
                or not isinstance(code, str) or not re.fullmatch('[A-Za-z0-9-]{4,32}', code)):
            raise ValueError('登录码未通过验证')
        result['userCode'] = code
    return result


class ManagedRPC(AccountRPC):
    METHODS = AccountRPC.METHODS | {'account/login/start', 'account/login/cancel', 'config/batchWrite', 'model/list'}

    def __init__(self, *args):
        super().__init__(*args)
        self.notifications = []

    def request(self, method, params=None):
        if method not in self.METHODS:
            raise ValueError('不支持的账号操作')
        self.counter += 1
        self.process.stdin.write(json.dumps({'id': self.counter, 'method': method, 'params': params})+'\n')
        self.process.stdin.flush()
        end = time.monotonic() + 30
        while time.monotonic() < end:
            try:
                value = self.messages.get(timeout=max(.01, end-time.monotonic()))
            except queue.Empty:
                break
            if value is None:
                break
            if value.get('id') == self.counter:
                if 'error' in value:
                    raise AccountError('运行时拒绝账号或配置操作，请检查登录及工作区限制')
                return value.get('result', {})
            self.notifications.append(value)
        raise AccountError('账号服务超时或已断开')

    def login_finished(self, cancel, login_id):
        end = time.monotonic() + 600
        while time.monotonic() < end and not cancel.is_set():
            if self.notifications:
                value = self.notifications.pop(0)
            else:
                try:
                    value = self.messages.get(timeout=.25)
                except queue.Empty:
                    continue
            if value is None:
                break
            if value.get('method') == 'account/login/completed':
                params = value.get('params') or {}
                if not login_id or params.get('loginId') == login_id:
                    return params.get('success') is True
        return False


class Accounts:
    def __init__(self, bridge, *, desktop_events=False):
        self.bridge = bridge
        self.home = bridge.codex_home
        self.root = bridge.data_dir/'accounts'
        if self.root.is_symlink():
            raise ValueError('账号目录不能是符号链接')
        self.lock = threading.RLock()
        self.gate = OperationGate()
        self.api_models_locks = {}
        self.api_balances = ApiBalances()
        self.api_model_store = ModelStore(bridge.data_dir)
        self.saved_model_catalogs = {}
        self.api_model_refreshing = set()
        self.api_model_timers = {}
        self.api_model_retry_at = {}
        self.index = read_json(self.root/'index.json', {'accounts': [], 'activeId': None, 'desktopExecutable': ''})
        self.state = read_json(self.root/'switch.json', {'phase': 'idle'})
        self.shared_daemon_stop = read_json(self.root/'shared-daemon-stop.json',
                                           self.state.get('sharedDaemonStop') or {})
        if self.state.get('phase') in ('preparing', 'stopping', 'applying', 'migrating', 'starting', 'verifying', 'restoring'):
            self.state.update(phase='interrupted', error='上次切换中断，请在桌面端恢复原接入')
            if self.state.get('operation') == 'desktopRuntime':
                self.state.update(phase='failed', error='上次连接初始化中断，请重新初始化连接')
        self.enrollment = None
        self.discovery = None
        self.candidates = {}
        self.info = AccountInfo(self, desktop_events=desktop_events)
        self.reset_forecast = ResetForecast()
        self.gemini_resets = GeminiResets()
        reset_settings = read_json(self.root/'reset-dynamic.json', {})
        self.reset_dynamic_enabled = reset_settings.get('enabled') is True
        self.gemini_reset_enabled = reset_settings.get('gemini') is True
        from bridge.features.updates.codex import DesktopUpdates
        from bridge.features.accounts.monitor import AccountMonitor
        self.updates = DesktopUpdates(self)
        self.monitor = AccountMonitor(self)
        self.login_cancel = threading.Event()
        self.thread = None
        self.component_update = None  # Attached by the local client manager.
        self.desktop_preparation = {'state': 'idle'}
        self.unattached_desktop = None
        self.launch_registration = None

    @property
    def independent(self):
        return getattr(self.bridge, 'host', 'local').startswith('codex:')

    @property
    def runtime(self):
        return self.bridge.catalog_reader.executable

    def directory(self, identifier):
        if not isinstance(identifier, str) or not re.fullmatch(r'[0-9a-f]{32}', identifier):
            raise ValueError('账号标识无效')
        self.root.mkdir(parents=True, exist_ok=True, mode=0o700)
        self.root.chmod(0o700)
        return self.root/identifier

    def saved_model_catalog(self, identifier):
        with self.lock:
            home = self.directory(identifier)
            catalog = self.saved_model_catalogs.get(identifier)
            if catalog is None:
                catalog = Catalog(home, executable_getter=lambda: self.runtime,
                    observation_enabled=lambda: getattr(self.bridge, 'observation_enabled', lambda: True)())
                self.saved_model_catalogs[identifier] = catalog
            return catalog

    def row(self, identifier):
        self.directory(identifier)
        row = next((r for r in self.index['accounts'] if r['id'] == identifier), None)
        if row is None:
            raise ValueError('账号不存在，请刷新列表')
        return row

    def save(self):
        self.root.mkdir(parents=True, exist_ok=True, mode=0o700)
        private_json(self.root/'index.json', self.index)

    def phase(self, phase, **values):
        with self.lock:
            self.state.update(phase=phase, **values)
            private_json(self.root/'switch.json', self.state)

    def check_ready(self):
        if self.updates.status()['state'] == 'requesting':
            raise ValueError('正在交接桌面更新，请稍后再操作')
        if self.state.get('phase') not in ('idle', 'complete', 'failed', 'restored'):
            raise ValueError('账号正在切换或等待恢复，请稍后再操作聊天')

    def active_matches(self):
        stamp = self.index.get('activeStamp')
        if not stamp:
            return False
        try:
            config_hash = hashlib.sha256((self.home/'config.toml').read_bytes()).hexdigest()
            if config_hash != stamp['config']:
                return False
            row = self.row(self.index['activeId'])
            if row['kind'] == 'chatgpt':
                tokens = read_json(self.home/'auth.json', {}).get('tokens') or {}
                return token_owner({'tokens': tokens}) == row.get('tokenOwner') and bool(row.get('tokenOwner'))
            auth = self.home/'auth.json'
            if 'auth' in stamp:
                return stamp['auth'] == (hashlib.sha256(auth.read_bytes()).hexdigest() if auth.is_file() else None)
            return read_json(auth, {}).get('OPENAI_API_KEY') == read_json(self.directory(row['id'])/'api.json', {}).get('key')
        except (OSError, ValueError, KeyError, TypeError):
            return False

    def mark_active(self, identifier):
        self.index['activeId'] = identifier
        self.index['activeStamp'] = ({'config': hashlib.sha256((self.home/'config.toml').read_bytes()).hexdigest()}
                                     if identifier else None)
        if identifier and self.row(identifier)['kind'] == 'api':
            auth = self.home/'auth.json'
            self.index['activeStamp']['auth'] = hashlib.sha256(auth.read_bytes()).hexdigest() if auth.is_file() else None
        self.save()

    @staticmethod
    def management_revision(stamp):
        return hashlib.sha256(json.dumps(stamp).encode('utf-8')).hexdigest()

    def public(self):
        with self.lock:
            management = self.management()
            if management['external']:
                current = {'status': 'ready', 'kind': 'external', 'id': None, 'name': 'Magpie / 外部管理'}
            else:
                current = self.info.current()
            if self.state.get('operation') == 'cliAuth' and self.state.get('phase') == 'authUnknown':
                current = {'status': 'error', 'kind': 'api', 'id': None,
                           'name': '原生账号同步结果待核验'}
            verified = bool(current.get('id'))
            # Reuse AccountInfo's existing source version; do not introduce a
            # second credential scanner or an old-cloud compatibility identity.
            try:
                revision = self.management_revision(self.info.source_stamp())
            except OSError:
                revision = ''
            login = copy.deepcopy(self.info.current_login())
            if login:
                source = next((row for row in self.index['accounts'] if row['id'] == login['id']), None)
                if not source:
                    source = {**login, 'tokenOwner': ((self.info.identity or {}).get('login') or {}).get('owner')}
                login.update(self.monitor.quota_marker(source))
            return {'managementRevision': revision, 'apiBalance': True,
                    'accounts': [{**{k: row[k] for k in ('id', 'name', 'kind', 'email', 'planType', 'baseUrl', 'model') if k in row},
                                  **self.monitor.quota_marker(row),
                                  'details': copy.deepcopy(self.info.public_details(row['id']))}
                                 for row in self.index['accounts']],
                    'activeId': current.get('id'), 'activeVerified': verified, 'current': current, 'blockers': self.blockers(),
                    'externalChange': bool(self.index.get('activeId')) and not verified,
                    'sharedWithLocalCli': True, 'scope': 'profile' if self.independent else 'desktop',
                    'scopeLabel': getattr(self.bridge, 'host_label', '此电脑'), 'codexHome': str(self.home),
                    'canManageDesktop': not self.independent, 'switch': self.desktop_operation_status(),
                    'desktopRuntime': self.desktop_runtime_status(),
                    'loginAccount': login,
                    'resetDynamicEnabled':self.reset_dynamic_enabled,
                    'geminiResetEnabled':self.gemini_reset_enabled,
                    'globalReset':self.reset_forecast.status() if self.reset_dynamic_enabled else None,
                    'reminders':dict(self.monitor.preferences), 'reminderError':self.monitor.last_error,
                    'desktopUpdate':self.updates.status(), 'management': management,
                    'sshHosts': self.bridge.ssh_status() if not self.independent and hasattr(self.bridge, 'ssh_status') else [],
                    'canSwitch': not management['external']}

    def set_reset_dynamic(self, enabled):
        if type(enabled) is not bool:
            raise ValueError('重置动态设置无效')
        with self.lock:
            if enabled and not self.reset_dynamic_enabled:
                self.monitor.reset_global_watch()
            private_json(self.root/'reset-dynamic.json', {'enabled': enabled, 'gemini': self.gemini_reset_enabled})
            self.reset_dynamic_enabled = enabled

    def gemini_reset(self, value):
        if not isinstance(value, dict) or value and set(value) not in ({'check'}, {'enabled'}, {'reminder'}):
            raise ValueError('重置动态设置无效')
        with self.lock:
            if 'enabled' in value:
                enabled = value['enabled']
                if type(enabled) is not bool:
                    raise ValueError('重置动态设置无效')
                if enabled and not self.gemini_reset_enabled:
                    self.monitor.reset_global_watch(('geminiReset',))
                private_json(self.root/'reset-dynamic.json', {'enabled': self.reset_dynamic_enabled, 'gemini': enabled})
                self.gemini_reset_enabled = enabled
            if 'check' in value and value['check'] not in ('open', 'refresh'):
                raise ValueError('重置动态设置无效')
            if not self.gemini_reset_enabled:
                return {'enabled': False}
            if 'reminder' in value:
                self.monitor.configure({'geminiReset': value['reminder']})
            if 'check' in value:
                self.gemini_resets.request(refresh=value['check'] == 'refresh')
            return {**self.gemini_resets.status(), 'enabled': True,
                    'reminder': self.monitor.preferences['geminiReset']}

    def management(self):
        try:
            text = (self.home/'config.toml').read_text(encoding='utf-8')
            detected = magpie_managed(config=tomllib.loads(text))
        except FileNotFoundError:
            detected = False
        except (OSError, UnicodeError, ValueError, TypeError, AttributeError, ImportError):
            return {'mode': 'external', 'external': True, 'reason': '无法确认接入配置，已暂停覆盖配置'}
        configured = self.index.get('accessManagement', 'auto')
        return {'mode': configured, 'external': configured == 'external' or detected,
                'detected': 'magpie' if detected else None,
                'reason': '此入口由 Magpie 或外部工具管理；请在原工具中切换接入' if configured == 'external' or detected else None}

    def require_managed_writes(self):
        if self.management()['external']:
            raise ValueError('此入口由 Magpie 或外部工具管理，Bridge 不会覆盖其认证、提供商和模型目录')

    def desktop_status(self):
        result = self.public()
        with self.lock:
            result.update(desktopExecutable=None if self.independent else self.index.get('desktopExecutable') or DesktopApp.discover(self.runtime),
                          enrollment=self.enrollment, discovery=self.discovery, codexHome=str(self.home))
        return result

    def desktop_operation_status(self):
        operation = dict(self.state)
        if operation.get('operation') == 'desktopRuntime' and operation.get('phase') == 'failed':
            return self._visible_task_status(operation, 'error')
        return operation

    def _visible_task_status(self, record, field):
        # A past audit remains on disk for recovery. Only suppress its display
        # when the affected SSH source is no longer in this owner's audit set.
        if not record.get('taskStateUnavailable'):
            return record
        hosts = getattr(self.bridge, 'hosts', None)
        if not hosts:
            return record
        host_id = record.pop('auditHostId', None)
        # Older switch.json records retained only the displayed host name.
        legacy = re.fullmatch(r'读取 SSH 主机“(.+)”的会话索引(?:失败|超时)，请检查该主机的 SSH 连接后重试',
                              record.get(field) or '')
        if not host_id and not legacy:
            return record
        state = hosts.state()
        registered = state.get('codex-managed-remote-connections')
        if not isinstance(registered, list):
            return record
        enabled = hosts._enabled_hosts(state)
        if host_id:
            obsolete = host_id not in enabled
        else:
            matches = [row.get('hostId') for row in registered if isinstance(row, dict)
                       and (row.get('displayName') or row.get('alias')) == legacy[1]]
            obsolete = len(matches) == 1 and matches[0] not in enabled
        if obsolete:
            return {'phase': 'idle'} if field == 'error' else {'state': 'idle'}
        return record

    def desktop_initialization_required(self):
        """A missing launch override only describes the exact App we audited."""
        identity = self.unattached_desktop
        if not identity or not self.desktop_preparation.get('launcherMissing'):
            return False
        from bridge.clients.codex.desktop_runtime import launcher_absent
        try:
            return launcher_absent(self.home, identity)
        except (OSError, ValueError, KeyError, TypeError, AttributeError):
            return False

    def desktop_runtime_status(self):
        supported = sys.platform in ('darwin', 'win32', 'linux') and getattr(self.bridge, 'host', 'local') == 'local'
        if supported and sys.platform == 'linux':
            from bridge.platforms.linux.codex_launch import supported as supported_layout
            application = self.index.get('desktopExecutable') or DesktopApp.discover(self.runtime)
            supported = bool(application and supported_layout(application))
        result = {'supported': supported, 'configured': False, 'preparation': self._visible_task_status(dict(self.desktop_preparation), 'reason')}
        if result['preparation'].get('launcherMissing') and not self.desktop_initialization_required():
            result['preparation'].pop('launcherMissing')
        if supported:
            from bridge.clients.codex.desktop_runtime import settings, takeover_disabled
            try:
                result['disabled'] = takeover_disabled(self.home)
                result['configured'] = settings(self.home) is not None
                result['releaseSupported'] = sys.platform in ('darwin','win32')
                result['liveRestore'] = result['releaseSupported'] and result['configured']
            except (OSError, ValueError, TypeError, KeyError):
                result['error'] = '共享接入配置无法读取，请重新初始化连接'
            if sys.platform == 'darwin':
                from bridge.clients.codex.desktop_runtime import current_launch_status, ordinary_launch_status
                result['currentLaunch'] = current_launch_status(self.home)
                try:
                    if result.get('disabled'):
                        self.launch_registration = None
                    result['launchRegistration'] = (None if result.get('disabled') else
                        self.launch_registration or ordinary_launch_status(self.home))
                except (OSError, ValueError, TypeError, KeyError):
                    result['launchRegistration'] = {'state': 'failed', 'error': '普通启动登记记录无法核验'}
        return result

    @staticmethod
    def name(value):
        name = value.get('name')
        if not isinstance(name, str) or not 1 <= len(name.strip()) <= 80:
            raise ValueError('请填写 1–80 字的账号名称')
        return name.strip()

    def assert_editable(self):
        self.check_ready()
        if self.enrollment and self.enrollment.get('phase') in ('starting', 'waiting'):
            raise ValueError('请先完成或取消正在进行的登录')

    @staticmethod
    def api_url(url):
        if not isinstance(url, str):
            raise ValueError('请填写有效 API 地址')
        try:
            parsed = urlsplit(url)
            parsed.port
        except ValueError:
            raise ValueError('请填写有效 API 地址') from None
        if (parsed.scheme not in ('https', 'http') or not parsed.hostname or parsed.username or parsed.password
                or parsed.query or parsed.fragment or len(url) > 2000 or any(c.isspace() for c in url)
                or (parsed.scheme == 'http' and parsed.hostname not in ('localhost', '127.0.0.1', '::1'))):
            raise ValueError('API 地址须为 HTTPS，只有本机服务可使用 HTTP')
        return url.rstrip('/')

    def api_credentials(self, value):
        url, key = self.api_url(value.get('baseUrl', '')), value.get('apiKey', '')
        if key == '' and value.get('id'):
            old = self.row(value['id'])
            if old['kind'] == 'api':
                if url != self.api_url(old['baseUrl']):
                    raise ValueError('修改 API 地址后，请重新填写 API Key')
                key = read_json(self.directory(old['id'])/'api.json', {}).get('key', '')
        if not isinstance(key, str) or not 1 <= len(key) <= 8192 or any(c in key for c in '\r\n\x00'):
            raise ValueError('请填写有效 API Key')
        return url, key

    @staticmethod
    def source_stamp(source):
        return [hashlib.sha256((source/name).read_bytes()).hexdigest() if (source/name).is_file() else None
                for name in ('config.toml', 'auth.json')]

    def scan_auth(self, value):
        with self.lock:
            self.assert_editable()
            self.require_managed_writes()
            path = Path(value.get('source') or '')
            candidate, stamp = selected_login(path)
            identifier = uuid.uuid4().hex
            # Reread after confirmation. No access or refresh token in the pending record.
            del candidate['auth']
            candidate.update(id=identifier, loginFile=path, stamp=stamp)
            self.candidates = {identifier: candidate}
            self.discovery = {'source': path.name, 'candidates': [], 'loginFile': True}
            self.update_discovery()
            return self.desktop_status()

    def api_import_reason(self, definition, url, key):
        if any(definition.get(k) for k in ('http_headers', 'env_http_headers', 'auth', 'aws', 'query_params', 'gateway_oauth')):
            return '暂不支持导入含额外请求配置的提供商'
        if definition.get('wire_api', 'responses') != 'responses':
            return '此提供商不是 Responses API，暂不支持导入'
        try:
            self.api_credentials({'baseUrl': url, 'apiKey': key})
        except ValueError:
            return '未找到可用 API Key 或地址，请检查环境变量或手动添加'
        return None

    def scan_current(self, value):
        """Bind one desktop import to the effective connection the user saw."""
        with self.gate, self.bridge.account.lock, self.lock:
            self.assert_editable()
            self.require_managed_writes()
            stamp = self.info.source_stamp()
            previous = self.info.identity
            changed = '当前接入已变化，请刷新后重新选择'
            kind = value.get('kind')
            separate_login = kind == 'chatgpt' and previous and previous['kind'] == 'api'
            fields = {'action', 'kind', 'revision'}
            if separate_login:
                fields.add('accountKey')
            if (set(value) != fields or not previous or stamp != self.info.stamp or kind not in ('chatgpt', 'api')
                    or value['revision'] != self.management_revision(stamp)):
                raise ValueError(changed)
            if separate_login:
                login = self.info.current_login()
                if not login or not login.get('transient') or login['accountKey'] != value['accountKey']:
                    raise ValueError(changed)
            elif kind != previous['kind'] or self.info.match(previous):
                raise ValueError(changed)
            identity = self.info.read_identity(for_import=kind)
            if any(previous.get(k) != identity.get(k) for k in ('kind', 'name', 'owner', 'baseUrl', 'model', 'key')):
                raise ValueError(changed)
            if kind == 'chatgpt':
                path = self.home/'auth.json'
                owner, email = identity.get('owner'), identity['name']
                if separate_login:
                    native = identity.get('login')
                    if not native or native != previous.get('login'):
                        raise ValueError(changed)
                    owner, email = native['owner'], native['context'].get('email')
                if not owner:
                    raise ValueError('系统凭据库中的官方登录不能直接复制，请使用官方登录添加')
                candidate, digest = selected_login(path)
                if (not isinstance(email, str) or candidate['tokenOwner'] != owner or digest != stamp[1] or
                        candidate['email'].casefold() != email.casefold()):
                    raise ValueError(changed)
                del candidate['auth']
                candidate.update(loginFile=path, stamp=digest)
            else:
                candidate = {k: identity[k] for k in ('kind', 'name', 'baseUrl', 'model', 'key')}
                candidate.update(source=self.home, stamp=list(stamp[:2]))
            if stamp != self.info.source_stamp():
                raise ValueError(changed)
            identifier = uuid.uuid4().hex
            candidate.update(id=identifier, revision=value['revision'])
            self.candidates = {identifier: candidate}
            self.discovery = {'source': str(self.home), 'candidates': []}
            self.update_discovery()
            return self.desktop_status()

    def scan(self, value):
        with self.gate, self.bridge.account.lock, self.lock:
            self.assert_editable()
            path = value.get('source') or str(self.home)
            if not isinstance(path, str) or not Path(path).expanduser().is_absolute():
                raise ValueError('请填写 Codex 配置目录的完整路径')
            source = Path(path).expanduser().resolve()
            if not source.is_dir() or not any((source/name).is_file() for name in ('config.toml', 'auth.json')):
                raise ValueError('目录中没有找到 config.toml 或 auth.json')
            stamp = self.source_stamp(source)
            with ManagedRPC(source, self.runtime) as rpc:
                config = rpc.request('config/read', {'includeLayers': False}).get('config', {})
            auth = read_json(source/'auth.json', {})
            if stamp != self.source_stamp(source):
                raise ValueError('本机配置已变化，请重新扫描')
            candidates = []
            login = official_candidate(auth)
            if login:
                candidates.append(login)
            definitions = dict(config.get('model_providers') or {})
            if auth.get('OPENAI_API_KEY') or os.environ.get('OPENAI_API_KEY'):
                definitions.setdefault('openai', {'name': 'OpenAI API', 'base_url': config.get('openai_base_url') or 'https://api.openai.com/v1', 'requires_openai_auth': True})
            for provider, definition in definitions.items():
                if not isinstance(definition, dict):
                    continue
                # Native defaults without a configured endpoint are not saved API connections.
                url = definition.get('base_url') or ((config.get('openai_base_url') or 'https://api.openai.com/v1') if provider == 'openai' else '')
                if not url:
                    continue
                key = (os.environ.get(definition['env_key'], '') if definition.get('env_key')
                       else definition.get('experimental_bearer_token') or '')
                if not key and not definition.get('env_key') and (provider == 'openai' or definition.get('requires_openai_auth')):
                    key = auth.get('OPENAI_API_KEY') or os.environ.get('OPENAI_API_KEY', '')
                reason = self.api_import_reason(definition, url, key)
                variants = [(provider, config.get('model') or '')]
                variants += [(provider+' / '+name, profile.get('model') or config.get('model') or '')
                             for name, profile in (config.get('profiles') or {}).items()
                             if isinstance(profile, dict) and (profile.get('model_provider') or config.get('model_provider') or 'openai') == provider]
                for name, model in variants:
                    candidates.append({'kind': 'api', 'name': name[:80], 'baseUrl': url.rstrip('/'),
                                       'model': model, 'key': key, 'reason': reason})
            self.candidates = {}
            for candidate in candidates:
                candidate.update(id=uuid.uuid4().hex, source=source, stamp=stamp)
                self.candidates[candidate['id']] = candidate
            self.discovery = {'source': str(source), 'candidates': [],
                              'notice': ('系统凭据库中的官方登录不能直接复制，请使用官方登录添加'
                                         if not login and config.get('cli_auth_credentials_store') in ('keyring', 'auto') else None)}
            self.update_discovery()
            return self.desktop_status()

    def duplicate(self, candidate):
        for row in self.index['accounts']:
            if row['kind'] != candidate['kind']:
                continue
            if row['kind'] == 'chatgpt' and row.get('tokenOwner') == candidate.get('tokenOwner'):
                return True
            if (row['kind'] == 'api' and row['baseUrl'] == candidate['baseUrl'] and row['model'] == candidate.get('model')
                    and read_json(self.directory(row['id'])/'api.json', {}).get('key') == candidate.get('key')):
                return True
        return False

    def update_discovery(self):
        if self.discovery is not None:
            self.discovery['candidates'] = [{**{k: row[k] for k in ('id', 'kind', 'name', 'email', 'baseUrl', 'model', 'reason') if k in row},
                                             'canImport': not row.get('reason'), 'imported': self.duplicate(row)}
                                            for row in self.candidates.values()]

    def candidate(self, identifier):
        row = self.candidates.get(identifier)
        if not row or row.get('reason'):
            raise ValueError('请重新扫描并选择可导入的配置')
        if 'revision' in row:
            self.require_managed_writes()
            if row['revision'] != self.management_revision(self.info.source_stamp()):
                raise ValueError('当前接入已变化，请刷新后重新选择')
        if 'loginFile' in row:
            self.require_managed_writes()
            current, stamp = selected_login(row['loginFile'])
            if stamp != row['stamp']:
                raise ValueError('所选登录文件已变化，请重新选择')
            return {**row, 'auth': current['auth']}
        if row['stamp'] != self.source_stamp(row['source']):
            raise ValueError('本机配置已变化，请重新扫描')
        return row

    def import_account(self, value):
        with self.lock:
            self.assert_editable()
            candidate = dict(self.candidate(value.get('candidateId')))
            if value.get('name') is not None:
                candidate['name'] = self.name(value)
            if candidate['kind'] == 'api':
                candidate['model'] = value.get('model', candidate['model'])
            if not self.duplicate(candidate):
                if candidate['kind'] == 'api':
                    self.add_api({'name': candidate['name'], 'baseUrl': candidate['baseUrl'],
                                  'apiKey': candidate['key'], 'model': candidate['model']})
                else:
                    identifier = uuid.uuid4().hex
                    private_json(self.directory(identifier)/'auth.json', candidate['auth'])
                    self.index['accounts'].append({'id': identifier, **{k: candidate[k] for k in
                                                  ('kind', 'name', 'email', 'accountId', 'tokenOwner')}})
                    self.save()
            self.candidates[candidate['id']].update(model=candidate.get('model', ''))
            self.update_discovery()
            return self.desktop_status()

    def api_model_identity(self, row):
        with self.lock:
            if self.row(row['id']).get('baseUrl') != row['baseUrl']:
                raise ValueError('当前接入已变化，请重新读取模型列表')
            key = read_json(self.directory(row['id'])/'api.json', {})['key']
            return ModelStore.key('saved-api', str(self.home), row['id'], row['baseUrl'], key)

    def api_models(self, row, refresh=False, with_timestamp=False):
        with self.lock:
            self.check_ready()
            self.row(row['id'])
            model_lock = self.api_models_locks.setdefault(row['id'], threading.Lock())
        with model_lock:
            with self.lock:
                self.check_ready()
                stored = dict(self.row(row['id']))
                if any(stored.get(key) != row.get(key) for key in ('kind', 'baseUrl', 'model')):
                    raise ValueError('当前接入已变化，请重新读取模型列表')
                key = read_json(self.directory(row['id'])/'api.json', {})['key']
                identity = ModelStore.key('saved-api', str(self.home), row['id'], row['baseUrl'], key)
                def result(models, updated_at, error=None):
                    with self.lock:
                        self.check_ready()
                        if (self.row(row['id']) != stored or
                                read_json(self.directory(row['id'])/'api.json', {}).get('key') != key):
                            raise ValueError('当前接入已变化，请重新读取模型列表')
                    copied = copy.deepcopy(models)
                    return (copied, updated_at, error) if with_timestamp else copied
                try:
                    persisted = self.api_model_store.read(identity)
                except (OSError, sqlite3.DatabaseError, ValueError):
                    persisted = None
                if persisted and not refresh:
                    if (time.time()-persisted[0] >= MODEL_REFRESH_SECONDS and identity not in self.api_model_refreshing
                            and time.time() >= self.api_model_retry_at.get(identity, 0)):
                        self.api_model_refreshing.add(identity)
                        def update():
                            try:
                                self.api_models(row, refresh=True)
                            except ValueError:
                                pass
                            finally:
                                with self.lock:
                                    self.api_model_retry_at[identity] = time.time() + 60
                                    self.api_model_refreshing.discard(identity)
                        threading.Thread(target=update, daemon=True, name='saved-api-model-refresh').start()
                    elif time.time()-persisted[0] < MODEL_REFRESH_SECONDS:
                        self._schedule_api_model_refresh(row, identity, persisted[0])
                    return result(persisted[1], persisted[0])
            try:
                models = model_catalog(row['baseUrl'], key)
            except ValueError:
                if persisted:
                    return result(persisted[1], persisted[0], '模型目录刷新失败，已保留上次结果')
                raise
            with self.lock:
                self.check_ready()
                if (self.row(row['id']) != stored or
                        read_json(self.directory(row['id'])/'api.json', {}).get('key') != key):
                    raise ValueError('当前接入已变化，请重新读取模型列表')
            try:
                updated_at = self.api_model_store.write(identity, models)
                self._schedule_api_model_refresh(row, identity, updated_at, replace=True)
            except (OSError, sqlite3.DatabaseError):
                updated_at = time.time()
            return result(models, updated_at)

    def _schedule_api_model_refresh(self, row, identity, updated_at, replace=False):
        if not getattr(self.bridge, 'observation_enabled', lambda: True)():
            return
        with self.lock:
            if getattr(self.bridge, 'closed', None) is not None and self.bridge.closed.is_set():
                return
            if replace and identity in self.api_model_timers:
                self.api_model_timers.pop(identity).cancel()
            if identity in self.api_model_timers:
                return
            delay = max(1, updated_at + MODEL_REFRESH_SECONDS - time.time())
            def due():
                with self.lock:
                    self.api_model_timers.pop(identity, None)
                    if not getattr(self.bridge, 'observation_enabled', lambda: True)():
                        return
                    if getattr(self.bridge, 'closed', None) is not None and self.bridge.closed.is_set():
                        return
                try:
                    self.api_models(row, refresh=True)
                except ValueError:
                    pass
                finally:
                    with self.lock:
                        try:
                            record = self.api_model_store.read(identity)
                        except (OSError, sqlite3.DatabaseError, ValueError):
                            record = None
                        if record and any(saved['id'] == row['id'] for saved in self.index['accounts']):
                            self._schedule_api_model_refresh(row, identity, max(record[0], time.time() - MODEL_REFRESH_SECONDS + 300))
            timer = threading.Timer(delay, due)
            timer.daemon = True
            self.api_model_timers[identity] = timer
            timer.start()

    def current_model_identity(self):
        with self.lock:
            if not self.active_matches():
                return None
            row = dict(self.row(self.index['activeId']))
            if row['kind'] == 'api':
                return self.api_model_identity(row)
        return self.bridge.catalog_reader.model_identity(str(self.home), 'openai')

    def current_models(self, refresh=False):
        with self.lock:
            self.check_ready()
            if self.management()['external']:
                return None
            if not self.active_matches():
                return None
            row = dict(self.row(self.index['activeId']))
            stamp = copy.deepcopy(self.index.get('activeStamp'))
        if row['kind'] != 'api':
            result = self.bridge.catalog_reader.get_kind('models', str(self.home), refresh=refresh, provider='openai')
        else:
            result = {'models':[], 'modelSource':'api', 'fastMode':{'allowed':False}}
            try:
                result['models'], updated_at, error = self.api_models(row, refresh, with_timestamp=True)
                identity = self.api_model_identity(row)
                result['cache'] = {'state': 'stale' if error else 'fresh', 'updatedAt': updated_at,
                                   'identity': identity}
                if error:
                    result['modelError'] = error
            except ValueError as error:
                result['modelError'] = str(error)
        with self.lock:
            self.check_ready()
            if (self.index.get('activeId') != row['id'] or self.index.get('activeStamp') != stamp or
                    not self.active_matches() or self.row(row['id']) != row):
                raise ValueError('当前接入已变化，请重新读取模型列表')
            return {**result, 'modelAccessName':row['name'], 'modelAccountId':row['id']}

    def models(self, value):
        with self.lock:
            self.assert_editable()
            if value.get('candidateId'):
                candidate = self.candidate(value['candidateId'])
                if candidate['kind'] != 'api':
                    raise ValueError('请选择 API 接入')
                url, key = self.api_credentials({'baseUrl': candidate['baseUrl'], 'apiKey': candidate['key']})
            else:
                url, key = self.api_credentials(value)
        # Only the explicit desktop button calls upstream; never poll models automatically.
        models = model_ids(url, key)
        return {**self.desktop_status(), 'models': models}

    def add_api(self, value):
        with self.lock:
            self.assert_editable()
            name = self.name(value)
            url, key, model = value.get('baseUrl', ''), value.get('apiKey', ''), value.get('model', '')
            url, key = self.api_credentials(value)
            if not valid_model_id(model):
                raise ValueError('请填写有效模型 ID')
            existing = self.row(value['id']) if value.get('id') else None
            if existing and (existing['kind'] != 'api' or existing['id'] == self.info.current().get('id')):
                raise ValueError('请先切换到其他接入，再修改此 API')
            identifier = existing['id'] if existing else uuid.uuid4().hex
            row = {'id': identifier, 'kind': 'api', 'name': name, 'baseUrl': url.rstrip('/'), 'model': model}
            private_json(self.directory(identifier)/'api.json', {'key': key})
            if existing:
                existing.update(row)
            else:
                self.index['accounts'].append(row)
            self.info.entries.pop(identifier, None)
            self.save()
            return self.desktop_status()

    def login(self, value):
        with self.lock:
            self.assert_editable()
            name = self.name(value)
            method = value.get('loginMethod', 'chatgpt')
            if method not in ('chatgpt', 'chatgptDeviceCode'):
                raise ValueError('登录方式未通过验证')
            replacing = self.row(value['replaceId']) if value.get('replaceId') else None
            if replacing and (replacing['kind'] != 'chatgpt' or replacing['id'] == self.info.current().get('id')):
                raise ValueError('请先切换到其他接入，再重新登录此账号')
            identifier = uuid.uuid4().hex
            folder = self.directory(identifier)
            folder.mkdir(parents=True, mode=0o700)
            private_bytes(folder/'config.toml', b'cli_auth_credentials_store = "file"\n')
            self.enrollment = {'phase': 'starting', 'id': identifier, 'name': name, 'loginMethod': method}
            self.login_cancel = threading.Event()
            def run():
                accepted = False
                try:
                    with ManagedRPC(folder, self.runtime) as rpc:
                        flow = rpc.request('account/login/start', {'type': method})
                        challenge = login_challenge(method, flow)
                        with self.lock:
                            if not self.login_cancel.is_set():
                                self.enrollment = {**self.enrollment, 'phase': 'waiting', **challenge}
                        if self.login_cancel.is_set() or not rpc.login_finished(self.login_cancel, flow.get('loginId')):
                            if flow.get('loginId'):
                                rpc.request('account/login/cancel', {'loginId': flow['loginId']})
                            raise ValueError('登录已取消或过期，请重新登录')
                        auth = rpc.request('account/read', {'refreshToken': False}).get('account') or {}
                        if auth.get('type') != 'chatgpt' or not (folder/'auth.json').is_file():
                            raise ValueError('尚未取得官方账号凭据')
                        saved_auth = read_json(folder/'auth.json', {})
                        tokens = saved_auth.get('tokens') or {}
                        owner = token_owner(saved_auth)
                        if not tokens.get('account_id') or not owner or not owner[1]:
                            raise ValueError('尚未取得账号身份，请重新登录')
                        with self.lock:
                            if self.login_cancel.is_set():
                                raise ValueError('登录已取消')
                            if any(r is not replacing and r.get('accountId') == tokens['account_id'] and r.get('email') == auth.get('email') for r in self.index['accounts']):
                                raise ValueError('此账号已添加，请先删除旧档案再重新授权')
                            self.index['accounts'].append({'id': identifier, 'name': name, 'kind': 'chatgpt',
                                                          'accountId': tokens['account_id'], 'tokenOwner': owner, 'email': auth.get('email'),
                                                          'planType': auth.get('planType')})
                            if replacing:
                                self.index['accounts'].remove(replacing)
                            self.save()
                            if replacing:
                                catalog = self.saved_model_catalogs.pop(replacing['id'], None)
                                if catalog:
                                    catalog.stop_model_refresh()
                                shutil.rmtree(self.directory(replacing['id']), ignore_errors=True)
                            accepted = True
                            self.enrollment = {'phase': 'complete', 'name': name}
                except Exception:
                    with self.lock:
                        self.enrollment = {'phase': 'failed', 'loginMethod': method,
                                           'cancelled': self.login_cancel.is_set(),
                                           'error': '登录未完成、已取消或账号已存在，请重新添加'}
                finally:
                    if not accepted:
                        shutil.rmtree(folder, ignore_errors=True)
            threading.Thread(target=run, daemon=True).start()
            return self.desktop_status()

    def current_login_account(self):
        row = self.info.current_login()
        if not row or not row.get('transient'):
            raise ValueError('账号身份已变化，请刷新列表')
        target = Account(self.home, self.bridge.data_dir, executable=self.runtime)
        target.usage_cache = self.bridge.account.usage_cache
        target.subscription_cache = self.bridge.account.subscription_cache
        expected_owner = self.info.identity['login']['owner']
        expected_route = self.info.identity['login']['context'].get('_routeCacheKey')
        def checked_login(rpc):
            context = Account.login_context(rpc)
            if (not context or context['accountKey'] != row['accountKey'] or
                    context.get('_routeCacheKey') != expected_route or
                    token_owner(read_json(self.home/'auth.json', {})) != expected_owner):
                raise ValueError('账号身份已变化，请刷新列表')
            return context
        target.context = checked_login
        return target, expected_owner

    def saved_account(self, row):
        if row['kind'] != 'chatgpt':
            raise ValueError('仅官方 ChatGPT 账号可使用重置卡')
        identity = self.info.read_identity()
        with self.lock:
            active = self.info.match(identity)
        login = identity.get('login')
        native_login = bool(login and login.get('owner') and login['owner'] == row.get('tokenOwner'))
        home = self.home if native_login or active and active['id'] == row['id'] else self.directory(row['id'])
        if token_owner(read_json(home/'auth.json', {})) != row.get('tokenOwner'):
            raise ValueError('账号身份不匹配')
        if home != self.home:
            private_bytes(home/'config.toml', b'cli_auth_credentials_store = "file"\nmodel_provider = "openai"\n')
        target = Account(home, self.bridge.data_dir, executable=self.runtime)
        target.usage_cache = self.bridge.account.usage_cache
        target.subscription_cache = self.bridge.account.subscription_cache
        def checked_context(rpc):
            context = Account.login_context(rpc) if native_login else Account.context(rpc)
            if (not context or context.get('loginType') != 'chatgpt' or context.get('email') != row.get('email') or
                    native_login and (context['accountKey'] != login['context']['accountKey'] or
                                      context.get('_routeCacheKey') != login['context'].get('_routeCacheKey')) or
                    token_owner(read_json(home/'auth.json', {})) != row.get('tokenOwner')):
                raise ValueError('账号身份已变化')
            return context
        target.context = checked_context
        return target

    def read_account(self, value):
        from bridge.features.accounts.info import CURRENT_LOGIN_ID
        # Account switching shares this credential lock; chat operations keep their own gate.
        with self.bridge.account.lock:
            with self.lock:
                self.check_ready()
                row = None if value.get('id') == CURRENT_LOGIN_ID else dict(self.row(value.get('id')))
                if row is None:
                    target, owner = self.current_login_account()
            if row is not None:
                target, owner = self.saved_account(row), row.get('tokenOwner')
            result = target.read(refresh=value.get('refresh', True) is not False)
            with self.lock:
                self.check_ready()
                if ((row is not None and self.row(row['id']).get('tokenOwner') != owner) or
                        token_owner(read_json(target.home/'auth.json', {})) != owner):
                    raise ValueError('账号身份已变化，请刷新列表')
            return result

    def account(self, value):
        """Operate one login without changing the desktop's active connection."""
        action = value.get('operation', 'read')
        if action == 'balance':
            return self.api_balances.query(value, self._balance_credentials)
        if action not in ('read', 'consume') or set(value) - {'action', 'id', 'operation', 'refresh', 'confirmed', 'requestId', 'accountKey', 'creditId'}:
            raise ValueError('账号重置请求包含不支持的字段')
        if action == 'read':
            return self.read_account(value)
        from bridge.features.accounts.info import CURRENT_LOGIN_ID
        with self.gate, self.bridge.account.lock, self.lock:
            self.check_ready()
            if value.get('id') == CURRENT_LOGIN_ID:
                target, _ = self.current_login_account()
            else:
                target = self.saved_account(dict(self.row(value.get('id'))))
            result = target.control({**{k:v for k,v in value.items() if k not in ('action','id','operation')}, 'action':action})
            self.info.entries.get(value['id'], {}).pop('usage', None)
            return result

    def set_ssh_enabled(self, value):
        if self.independent or not isinstance(value, dict) or set(value) != {'host', 'enabled', 'identity'}:
            raise ValueError('SSH 连接设置无效')
        with self.gate, self.lock:
            self.assert_editable()
            self.bridge.set_ssh_enabled(**value)

    def _balance_credentials(self, identifier):
        with self.lock:
            self.check_ready()
            if identifier is None:
                if self.management()['external']:
                    return {}
                if self.active_matches():
                    identifier = self.index['activeId']
            if identifier is not None:
                row = self.row(identifier)
                if row['kind'] != 'api':
                    raise ValueError('请选择已保存的 API 接入')
                base, key = self.api_credentials(row)
                return {'baseUrl': base, 'apiKey': key}
        # Resolve the active profile on explicit demand, including unsaved
        # connections. Do not reuse another login's monitor snapshot.
        identity = self.info.read_identity(for_import='api')
        if identity.get('kind') != 'api':
            raise ValueError('账号身份已变化，请刷新列表')
        return {'baseUrl': identity['baseUrl'], 'apiKey': identity['key']}

    def control(self, value):
        action = value.get('action', 'list')
        if action == 'setSshEnabled':
            self.set_ssh_enabled({k: v for k, v in value.items() if k != 'action'})
            return self.desktop_status()
        if self.independent and action in ('retrySsh', 'checkDesktopUpdate', 'requestDesktopUpdate', 'scanDesktop', 'configure', 'recover', 'initializeDesktopRuntime', 'releaseDesktopRuntime'):
            raise ValueError('独立配置不管理默认 Codex Desktop')
        if action == 'initializeDesktopRuntime':
            return self.initialize_desktop_runtime(value)
        if action == 'releaseDesktopRuntime':
            return self.release_desktop_runtime(value)
        if action == 'retrySsh':
            if set(value) != {'action', 'host'}:
                raise ValueError('SSH 重试请求包含不支持的字段')
            self.bridge.retry_ssh(value['host'])
            return self.desktop_status()
        if action == 'management':
            if set(value) != {'action', 'mode'} or value['mode'] not in ('auto', 'external'):
                raise ValueError('接入管理模式无效')
            with self.gate, self.lock:
                self.assert_editable()
                self.index['accessManagement'] = value['mode']
                self.save()
            return self.desktop_status()
        if action == 'account':
            return self.account(value)
        if action == 'geminiReset':
            return self.gemini_reset({k: v for k, v in value.items() if k != 'action'})
        if action == 'quotaContinuation':
            changes = {k: v for k, v in value.items() if k != 'action'}
            return self.monitor.continuation.configure(changes) if changes else self.monitor.continuation.public()
        if action == 'reminders':
            self.monitor.configure(value.get('preferences'))
            return self.desktop_status()
        if action == 'checkDesktopUpdate':
            self.updates.check()
            return self.desktop_status()
        if action == 'requestDesktopUpdate':
            self.updates.request({k:v for k,v in value.items() if k != 'action'})
            return self.desktop_status()
        if action == 'ignoreSubmission':
            return self.ignore_submission(value)
        if action == 'details':
            self.info.request(value)
            return self.desktop_status()
        if action == 'list':
            if self.reset_dynamic_enabled and value.get('resetForecast') in (True, 'refresh'):
                self.reset_forecast.request(refresh=value.get('resetForecast') == 'refresh')
            return self.desktop_status()
        if action == 'scanAuth':
            return self.scan_auth(value)
        if action == 'scanCurrent':
            return self.scan_current(value)
        if action in ('scan', 'import', 'models'):
            return {'scan': self.scan, 'import': self.import_account, 'models': self.models}[action](value)
        if action == 'addApi':
            return self.add_api(value)
        if action == 'login':
            return self.login(value)
        if action == 'cancelLogin':
            with self.lock:
                if 'loginId' in value and value['loginId'] != (self.enrollment or {}).get('id'):
                    raise ValueError('登录已过期，请重新登录')
                self.login_cancel.set()
                if self.enrollment and self.enrollment['phase'] in ('starting', 'waiting'):
                    self.enrollment = {'phase': 'starting', 'cancelled': True}
                return self.desktop_status()
        if action == 'switch':
            return self.switch(value)
        if action == 'recover':
            return self.recover(value)
        selector = getattr(self, 'select_desktop_application', None)
        if selector and action in ('scanDesktop', 'configure'):
            # The session manager acquires the client gate before the account lock.
            if action == 'configure' and not isinstance(value.get('desktopExecutable'), str):
                raise ValueError('请填写桌面程序的完整路径')
            selector(value['desktopExecutable'] if action == 'configure' else None)
            return self.desktop_status()
        with self.lock:
            self.assert_editable()
            if action == 'scanDesktop':
                self.index['desktopExecutable'] = DesktopApp.scan(self.runtime, self.home)
                self.index['desktopExecutableSource'] = 'scan'
            elif action == 'configure':
                executable = value.get('desktopExecutable')
                if not isinstance(executable, str) or not Path(executable).is_absolute():
                    raise ValueError('请填写桌面程序的完整路径')
                app = DesktopApp(executable, self.home)
                app.validate(self.runtime)
                self.index['desktopExecutable'] = str(app.executable)
                self.index['desktopExecutableSource'] = 'manual'
            elif action in ('rename', 'delete'):
                row = self.row(value.get('id'))
                if action == 'rename':
                    row['name'] = self.name(value)
                else:
                    if row['id'] == self.info.current().get('id'):
                        raise ValueError('请先切换到其他接入，再删除此账号')
                    self.index['accounts'].remove(row)
                    self.api_models_locks.pop(row['id'], None)
                    catalog = self.saved_model_catalogs.pop(row['id'], None)
                    if catalog:
                        catalog.stop_model_refresh()
                    self.save()
                    shutil.rmtree(self.directory(row['id']), ignore_errors=True)
            else:
                raise ValueError('不支持的账号管理操作')
            self.save()
            return self.desktop_status()

    @staticmethod
    def _native_cli_connection(bridge, identifier, session):
        """Identify a native route for this audit; this is not Desktop absence."""
        if (getattr(session, 'runtime', None) != 'cli' or
                getattr(session, 'owner', None) != 'cli:' + identifier):
            return None
        cli = getattr(bridge, 'cli_sessions', None)
        if cli is None:
            return None
        with cli.lock:
            process = getattr(cli.client, 'process', None)
            info = getattr(cli.client, 'server_info', None)
            expected = cli.remote_home if cli.alias else cli.home
            token = cli.metadata.get(identifier, {}).get('connectionToken')
            if (process is None or cli.joined.get(identifier) is not process or not info or
                    not token or not expected or Path(info.get('codexHome', '')) != Path(expected)):
                return None
            if not cli.alias and Path(expected).resolve() != Path(bridge.codex_home).resolve():
                return None
            return (process, token, str(expected)) if process.poll() is None else None

    def blockers(self):
        result = []
        for bridge in [self.bridge, *self.bridge.remote_bridges.values()]:
            with bridge.lock:
                sessions = list(bridge.live.items())
            for identifier, session in sessions:
                view = session.view()
                # Saved/disconnected snapshots are history, not evidence of a live task.
                if view.get('connected') and (view.get('requests') or view.get('status') in ('active', 'running', 'waiting', 'busy')):
                    result.append({'id': identifier, 'host': getattr(bridge, 'host', 'local'),
                                   'title': view.get('title') or identifier,
                                   'reason': 'approval' if view.get('requests') else 'running'})
            for key, row in list(bridge.submissions.items()):
                if row.get('status') in ('queued', 'unknown'):
                    result.append({'id': key.split(':')[0], 'host': getattr(bridge, 'host', 'local'),
                                   'title': row.get('title') or key.split(':')[0], 'reason': row['status'],
                                   'submissionId': key.split(':')[-1]})
        return result

    def ignore_submission(self, value):
        with self.gate:
            self.check_ready()
            host = value.get('host', 'local')
            bridge = self.bridge if host == 'local' else self.bridge.for_host(host)
            bridge.ignore_submission(value.get('threadId', ''), value.get('submissionId', ''))
            return self.public()

    def idle(self, *, pending_only=False):
        blocked = self.blockers()
        if pending_only:
            blocked = [row for row in blocked if row['reason'] in ('queued', 'unknown')]
        if blocked:
            names = '、'.join(row['title'] for row in blocked[:3])
            raise ValueError('请先结束任务或处理待发送消息：'+names)

    def desktop_runtime_lifecycle(self):
        # Lock even before initialization has saved settings: another gateway
        # may be between its idle audit and the first shared configuration write.
        if sys.platform in ('darwin', 'win32', 'linux') and getattr(self.bridge, 'host', 'local') == 'local':
            from bridge.clients.codex.desktop_runtime import initialization_lock
            return initialization_lock(self.home)
        return nullcontext()

    def _saved_login(self, row):
        """Older official snapshots lack tokenOwner. ManagedRPC still checks the login."""
        try:
            raw = (self.directory(row['id'])/'auth.json').read_bytes()
            auth = json.loads(raw)
            tokens = auth.get('tokens')
            if (row['kind'] == 'chatgpt' and isinstance(tokens, dict) and tokens.get('account_id')
                    and (not row.get('accountId') or tokens['account_id'] == row['accountId'])
                    and (not row.get('tokenOwner') or token_owner(auth) == row['tokenOwner'])):
                return raw
        except (OSError, ValueError, AttributeError):
            pass
        raise ValueError('保存的账号需要重新登录')

    def switch(self, value):
        self.require_managed_writes()
        if value.get('confirmed') is not True or value.get('tasksConfirmed') is not True:
            raise ValueError('请确认所有桌面任务已结束，并同意重启 Codex 桌面应用')
        request_id = value.get('requestId')
        if not isinstance(request_id, str) or str(uuid.UUID(request_id)) != request_id:
            raise ValueError('切换请求标识无效')
        with getattr(self.bridge, 'entry_gate', None) or nullcontext(), self.gate, self.bridge.account.lock, self.desktop_runtime_lifecycle(), self.lock:
            if self.independent and self.bridge.closed.is_set():
                raise ValueError('Codex 入口已关闭，请重新打开管理页面')
            row = dict(self.row(value.get('id')))
            sync_cli = True
            ledger = read_json(self.root/'requests.json', {})
            from bridge.features.accounts.cli_sync import LocalCliSync
            sync = LocalCliSync(self.bridge)
            if self.state.get('operation') == 'cliAuth' and self.state.get('phase') == 'authUnknown':
                if self.state.get('requestId') != request_id or self.state.get('targetId') != row['id']:
                    raise ValueError('上次账号同步结果待核验，请检查同一次切换，勿重复提交')
                sync.switch_live_api(row, request_id, reconcile=True)
                return self.public()
            if request_id in ledger:
                if ledger[request_id] != row['id']:
                    raise ValueError('同一请求不能切换到不同账号')
                return self.public()
            # One local account home always verifies CLI effectiveness.
            self.assert_editable()
            if row['kind'] == 'api':
                self.api_credentials(row)
            else:
                self._saved_login(row)
            if sync.switch_live_api(row, request_id):
                return self.public()
            if self.info.current().get('id') == row['id']:
                return self.public()
            sync.prepare_profile_switch()
            shared_daemon_confirmed = value.get('sharedDaemonConfirmed') is True
            preflight = (sync.preflight('codex', shared_daemon_confirmed=True) if shared_daemon_confirmed
                         else sync.preflight('codex'))
            self.assert_editable()
            if self.info.current().get('id') == row['id']:
                return self.public()
            self.idle()
            if not preflight['desktopRunning']:
                before = sync.snapshot('codex')
                applied = None
                try:
                    applied = sync.apply('codex', row)
                    sync.verify('codex', row)
                except Exception:
                    if applied and applied.get('mutated') is True:
                        sync.restore('codex', before)
                    raise
                ledger[request_id] = row['id']
                private_json(self.root/'requests.json', ledger)
                self.state = {'phase': 'complete', 'requestId': request_id, 'targetId': row['id'],
                              'error': None, 'cliSync': {'status': 'verified'}}
                return self.public()
            executable = self.index.get('desktopExecutable') or DesktopApp.discover(self.runtime)
            if not executable:
                raise ValueError('请先在桌面端指定 Codex 桌面程序路径')
            app = DesktopApp(executable, self.home)
            app.validate(self.runtime)
            ledger[request_id] = row['id']
            private_json(self.root/'requests.json', ledger)
            self.state = {'phase': 'preparing', 'requestId': request_id, 'targetId': row['id'], 'error': None,
                          'sharedDaemonConfirmed': shared_daemon_confirmed,
                          'cliSync': {'status': 'pending' if sync_cli else 'shared-config-unverified'}}
            self.phase('preparing')
            self.thread = threading.Thread(target=self._switch, args=(row, app), daemon=True)
            self.thread.start()
            return self.public()

    def release_desktop_runtime(self, value):
        if (sys.platform not in ('darwin','win32') or getattr(self.bridge,'host','local') != 'local'
                or set(value) != {'action','confirmed'} or value.get('confirmed') is not True):
            raise ValueError('请确认解除本机 Codex 桌面 App 接管')
        from bridge.clients.codex.desktop_runtime import release_takeover
        with self.gate, self.bridge.account.lock, self.lock:
            self.assert_editable()
            result = release_takeover(self.home)
            self.launch_registration = None
            self.desktop_preparation = {'state':'disabled', **result}
            self.state = {'operation':'desktopRuntimeRelease','phase':'complete','error':None}
            self.invalidate()
            return self.public()

    def initialize_desktop_runtime(self, value):
        if sys.platform not in ('darwin', 'win32', 'linux') or getattr(self.bridge, 'host', 'local') != 'local':
            raise ValueError('此入口不支持 Codex 原生连接初始化')
        required = {'action', 'confirmed', 'tasksConfirmed', 'requestId'}
        if (set(value) - {'acknowledgeUnavailable'} != required or value.get('confirmed') is not True
                or value.get('tasksConfirmed') is not True
                or 'acknowledgeUnavailable' in value and value['acknowledgeUnavailable'] is not True):
            raise ValueError('请确认所有桌面任务已结束，并同意重启 Codex 桌面应用')
        request_id = value.get('requestId')
        try:
            valid_id = isinstance(request_id, str) and str(uuid.UUID(request_id)) == request_id
        except ValueError:
            valid_id = False
        if not valid_id:
            raise ValueError('初始化请求标识无效')
        with self.gate, self.bridge.account.lock, self.lock:
            # Preparing transport does not replace authentication or providers.
            if self.state.get('operation') == 'desktopRuntime' and self.state.get('requestId') == request_id:
                return self.public()
            self.assert_editable()
            acknowledged = value.get('acknowledgeUnavailable') is True
            if acknowledged and not (self.state.get('operation') == 'desktopRuntime'
                                     and self.state.get('phase') == 'failed'
                                     and self.state.get('taskStateUnavailable') is True
                                     or self.desktop_preparation.get('state') == 'waiting'
                                     and self.desktop_preparation.get('taskStateUnavailable') is True):
                raise ValueError('请先核验原生连接初始化的任务状态，再确认是否继续')
            self.idle(pending_only=True)
            runtime = self.runtime
            executable = self.index.get('desktopExecutable') or DesktopApp.discover(runtime)
            if not executable:
                executable = DesktopApp.scan(runtime, self.home)
            app = DesktopApp(executable, self.home)
            app.validate(runtime)
            from bridge.clients.codex.desktop_runtime import validate_runtime, launcher_settings
            validate_runtime(runtime)
            launcher_settings(app.executable)
            self.state = {'phase': 'preparing', 'operation': 'desktopRuntime', 'requestId': request_id, 'error': None}
            self.phase('preparing')
            self.thread = threading.Thread(target=self._initialize_desktop_runtime, args=(app, acknowledged),
                                           kwargs={'runtime':runtime}, daemon=True)
            self.thread.start()
            return self.public()

    @staticmethod
    def _check_component_state(state, owner):
        if ((state.get('threadGoal') or state.get('goal') or {}).get('status') == 'active'
                or state.get('backgroundTerminals')):
            raise ValueError('Codex 仍有目标或后台任务在运行')

    def _check_component_idle(self):
        # The exclusive operation gate protects in-flight writes in both modes.
        # Durable intents can outlive the writer and only veto automatic restarts.
        for source in [self.bridge, *self.bridge.remote_bridges.values()]:
            for name, field in (('goal_commands', 'state'), ('message_actions', 'status'), ('submissions', 'status')):
                if any(row.get(field) in ('queued', 'unknown', 'pending', 'sent')
                       for row in list(getattr(source, name, {}).values())):
                    raise ValueError('有待核对的聊天操作，请处理后再更新接入组件')
            with source.lock:
                live = list(source.live.values())
            for session in live:
                if not session.condition.acquire(False):
                    raise ValueError('Codex 正在同步会话')
                try:
                    if session.connected and session.has_work():
                        raise ValueError('Codex 仍有任务或待确认操作')
                finally:
                    session.condition.release()

    def prepare_desktop_runtime(self, app, *, cancelled=lambda: False, allow_cold_start=True, force_update=None):
        """Startup preparation; return True only when a passive retry is safe.

        Waiting does not change account state or hold a gate between attempts.
        Once a lifecycle write starts, a failure requires explicit recovery.
        """
        if sys.platform not in ('darwin', 'win32', 'linux') or getattr(self.bridge, 'host', 'local') != 'local':
            return False
        if self.bridge.closed.is_set() or cancelled():
            return False
        from bridge.clients.codex.desktop_runtime import takeover_disabled
        if takeover_disabled(self.home):
            if self.component_update:
                self.component_update.clear()
            self.launch_registration = None
            self.desktop_preparation = {'state':'disabled'}
            return False
        from bridge.clients.codex.desktop_runtime import repair_ordinary_launch, DesktopRuntimeBusy
        try:
            # Future launches do not touch the current writer. In particular,
            # an account operation or unknown task must not block registration.
            registration = repair_ordinary_launch(self.home, app.executable, self.runtime,
                cancelled=lambda: self.bridge.closed.is_set() or cancelled())
        except DesktopRuntimeBusy:
            registration = {'state': 'waiting'}
        except (OSError, ValueError, TypeError, KeyError, subprocess.SubprocessError) as exc:
            registration = {'state': 'failed', 'error': str(exc)}
        self.launch_registration = registration
        if not self.gate.acquire(timeout=0):
            if self.component_update:
                self.component_update.blocked()
            if force_update is not None:
                raise ValueError('Codex 正在处理其他操作，请稍后重试')
            self.desktop_preparation = {'state': 'waiting', 'reason': '等待当前操作结束后自动准备原生侧聊'}
            return True
        try:
            if self.bridge.closed.is_set() or cancelled():
                return False
            self.assert_editable()
            return self._initialize_desktop_runtime(app, automatic=True, cancelled=cancelled,
                                                    allow_cold_start=allow_cold_start, registration=registration,
                                                    force_update=force_update)
        except ValueError as exc:
            if self.component_update:
                self.component_update.blocked()
            if force_update is not None:
                raise
            self.desktop_preparation = {'state': 'waiting', 'reason': str(exc)}
            return True
        finally:
            self.gate.release()

    def _initialize_desktop_runtime(self, app, acknowledged=False, *, runtime=None, automatic=False, cancelled=lambda: False,
                                    allow_cold_start=True, registration=None, force_update=None):
        from bridge.clients.codex.desktop_runtime import configure, connect, initialization_lock, process_identity, DesktopRuntimeBusy
        from bridge.clients.codex.desktop_runtime import preparation, record_preparation, settings
        from bridge.clients.codex.app_server import AppServerUnavailable
        from bridge.clients.codex.quit_confirmation import assert_no_pending_quit
        from bridge.clients.lifecycle import inspect_client, stop_client
        if sys.platform == 'win32':
            from bridge.platforms.windows.codex_daemon_env import read_process_environment
            from bridge.platforms.windows.desktop import commands
        elif sys.platform == 'linux':
            from bridge.platforms.linux.codex_daemon_env import read_process_environment
            from bridge.platforms.linux.desktop import commands
        else:
            from bridge.platforms.macos.codex_daemon_env import read_process_environment
            from bridge.platforms.macos.desktop import commands
        descriptor = {'id': 'codex', 'installed': True, 'executable': str(app.executable), 'dataDirectory': str(self.home)}

        def ordinary_launch():
            from bridge.clients.codex.desktop_runtime import enable_ordinary_launch, record_ordinary_launch_status
            try:
                ready = enable_ordinary_launch(self.home, app.executable)
                if sys.platform == 'darwin':
                    self.launch_registration = record_ordinary_launch_status(self.home, ready=ready,
                        error=None if ready else '普通启动自动接入尚未登记')
                return {'ordinaryLaunch': ready}
            except (OSError, ValueError, subprocess.SubprocessError) as exc:
                # A launch-environment conflict must not discard a healthy
                # connection or cause another desktop restart.
                if sys.platform == 'darwin':
                    self.launch_registration = {'state': 'failed', 'error': str(exc)}
                    try:
                        self.launch_registration = record_ordinary_launch_status(self.home, error=str(exc))
                    except (OSError, ValueError, TypeError):
                        pass  # Keep the current channel usable even if the receipt cannot be saved.
                return {'ordinaryLaunch': False, 'ordinaryLaunchError': str(exc)}

        def observed():
            state = inspect_client(descriptor)
            main = state.get('mainPids', [])
            if state.get('unknown') or len(main) > 1 or state.get('running') and not main:
                raise ValueError('无法确认唯一的 Codex 桌面进程，请在电脑端检查后重试')
            identities = {pid: process_identity(pid) for pid in main}
            if any(identity['image'] != os.path.normcase(str(app.executable)) for identity in identities.values()):
                raise ValueError('Codex 桌面进程身份已变化，请重新初始化连接')
            launch_commands = commands(main) if main else {}
            missing_launcher = False
            for pid, identity in identities.items():
                record = ({'processStartTime': str(identity['created'])} if sys.platform == 'win32' else
                          {'processIdentity': {'bootId': identity['bootId'], 'startTicks': identity['birth'][0]}} if sys.platform == 'linux' else
                          {'processIdentity': {'uniqueId': identity['birth'][0], 'startSeconds': identity['started'][0],
                                               'startMicroseconds': identity['started'][1]}})
                environment, _ = read_process_environment(pid, record, app.executable,
                    ('CODEX_HOME', 'CODEX_SQLITE_HOME', 'CODEX_ELECTRON_USER_DATA_PATH', 'HOME', 'USERPROFILE', 'CODEX_CLI_PATH'))
                missing_launcher = not environment.get('CODEX_CLI_PATH')
                user_home = environment.get('USERPROFILE' if sys.platform == 'win32' else 'HOME') or Path.home()
                home = Path(environment.get('CODEX_HOME') or Path(user_home)/'.codex').resolve()
                sqlite_home = Path(environment.get('CODEX_SQLITE_HOME') or home).resolve()
                command = launch_commands.get(pid)
                if (home != self.home.resolve() or sqlite_home != home or environment.get('CODEX_ELECTRON_USER_DATA_PATH')
                        or not command or re.search(r'''(?:^|[\s"'])--user-data-dir(?:[=\s"']|$)''', command)):
                    raise ValueError('运行中的 Codex 使用其他配置目录，不能初始化此接入')
                if process_identity(pid) != identity:
                    raise ValueError('Codex 桌面进程身份已变化，请重新初始化连接')
            return state, identities, missing_launcher

        from bridge.clients.codex import desktop_runtime
        from bridge.clients.component_update import CHANGED
        update = self.component_update if automatic else None
        target = None
        try:
            with self.gate, self.bridge.account.lock, initialization_lock(self.home):
                assert_no_pending_quit(self.home)
                preparation_error = None
                if automatic:
                    from bridge.clients.codex.desktop_runtime import takeover_disabled, owns_registration
                    if takeover_disabled(self.home):
                        if update:
                            update.clear()
                        self.desktop_preparation = {'state':'disabled'}
                        return False
                    self.desktop_preparation = {'state': 'checking'}
                    # Recheck under the shared initialization lock: another
                    # gateway may have prepared this same App in the meantime.
                    configured = settings(self.home)
                    try:
                        client = connect(self.home, self.runtime)
                    except (OSError, ValueError, AppServerUnavailable):
                        client = None
                    if configured and not owns_registration(configured):
                        if update:
                            update.clear()
                        if force_update is not None:
                            if client is not None:
                                client.close()
                            raise ValueError(CHANGED)
                        # A second gateway can use an existing attachment, but a
                        # failed probe does not grant it ownership of the App.
                        if client is not None:
                            client.close()
                            self.desktop_preparation = {'state': 'ready'}
                        else:
                            self.desktop_preparation = {'state': 'waiting', 'reason': '等待已登记的网关恢复 Codex 连接'}
                        return client is None
                    prior = preparation(self.home)
                    if client is not None:
                        try:
                            ipc = getattr(client, 'client', None)
                            if prior and prior['state'] == 'pending':
                                previous = prior.get('upgradeFrom')
                                if previous and not desktop_runtime.upgraded(ipc, previous):
                                    raise ValueError('上次接入组件更新尚未生效，请检查原生连接；不会自动重复重启')
                                record_preparation(self.home, prior['requestId'], complete=True)
                            staged = (registration or {}).get('state') == 'ready'
                            if update and not staged:
                                update.blocked()
                            if update and staged:
                                target = desktop_runtime.update_target(self.home, configured, ipc)
                                if target:
                                    update.offer(target)
                                else:
                                    update.clear()
                        finally:
                            client.close()
                        if not target or not update.should_check(force_update):
                            if force_update is not None:
                                raise ValueError(CHANGED)
                            launch = {'ordinaryLaunch': True} if staged else ordinary_launch()
                            self.desktop_preparation = {'state': 'ready', **launch}
                            return False
                    elif force_update is not None:
                        raise ValueError(CHANGED)
                    elif update:
                        update.blocked()
                    if prior and prior['state'] == 'pending':
                        self.desktop_preparation = {'state': 'failed', 'reason': '上次原生连接准备结果待核对，请在账号管理中重新准备；不会自动重复重启'}
                        return False
                    if not target and configured and prior and prior['state'] == 'complete':
                        # A failed handshake can indicate an older or starting
                        # adapter. Never restart its App to pick up an upgrade.
                        from bridge.clients.codex.desktop_runtime import wait_stopped
                        try:
                            wait_stopped(self.home, timeout=0)
                        except (OSError, ValueError, KeyError, TypeError):
                            self.desktop_preparation = {'state': 'waiting', 'reason': '等待当前 Codex 连接恢复或正常退出'}
                            return True
                    runtime = self.runtime
                    app.validate(runtime)
                    from bridge.clients.codex.desktop_runtime import validate_runtime, launcher_settings
                    try:
                        validate_runtime(runtime)
                        launcher_settings(app.executable)
                    except ValueError as exc:
                        # An unsupported shared transport must not prevent an
                        # ordinary cold App launch. Existing shared settings or
                        # an uncertain launch never use this fallback.
                        if settings(self.home) is not None:
                            raise
                        preparation_error = exc
                state, identities, missing_launcher = observed()
                if not automatic and state['running'] and identities:
                    from bridge.clients.codex.desktop_runtime import restore_live_takeover, owns_registration
                    if restore_live_takeover(self.home, next(iter(identities.values())), runtime):
                        launch = ordinary_launch() if owns_registration(settings(self.home) or {}) else {}
                        self.desktop_preparation = {'state': 'ready', **launch}
                        self.phase('complete', error=None)
                        return False
                if target and list(identities.values()) != [target[1]]:
                    raise ValueError(CHANGED)
                if automatic and not state['running'] and not allow_cold_start:
                    self.desktop_preparation = {'state': 'waiting', 'reason': '等待 Codex 启动后自动恢复原生连接'}
                    return True
                if preparation_error and state['running']:
                    raise preparation_error
                try:
                    if force_update is None:
                        if target:
                            self._check_component_idle()
                        self.bridge.assert_desktop_idle(allow_stopped_app=not state['running'], desktop_only=True,
                            desktop_executable=app.executable,
                            **({'validate_state': self._check_component_state} if target else {}),
                            **({'timeout': 3} if automatic else {}))
                except (TaskStateUnavailable, TaskAuditIncomplete) as exc:
                    audit = {'taskStateUnavailable': True}
                    if getattr(exc, 'ssh_host', None):
                        audit['auditHostId'] = exc.ssh_host
                    if automatic:
                        if target:
                            update.blocked()
                        if missing_launcher and prior and prior['state'] == 'complete' and 'auditHostId' not in audit:
                            self.unattached_desktop = next(iter(identities.values()))
                            audit['launcherMissing'] = True
                        self.desktop_preparation = {'state': 'waiting', 'reason': str(exc), **audit}
                        return True
                    if not acknowledged:
                        self.phase('failed', error=str(exc), **audit)
                        return
                    # Consent covers unknown tasks, never a new queued/unknown
                    # write or a known busy owner found by the fresh audit.
                    self.idle(pending_only=True)
                except ValueError as exc:
                    if not automatic or force_update is not None:
                        raise
                    if target:
                        update.blocked()
                        self.desktop_preparation = {'state': 'ready', 'ordinaryLaunch': True}
                        return True
                    self.desktop_preparation = {'state': 'waiting', 'reason': str(exc)}
                    return True
                current, current_identities, _ = observed()
                if identities != current_identities or set(state['pids']) != set(current['pids']):
                    raise ValueError('Codex 桌面进程已变化，请重新初始化连接')
                if not preparation_error and self.runtime != runtime:
                    raise ValueError('Codex 运行时已变化，请重新准备连接')
                from bridge.clients.codex.desktop_runtime import legacy_cli_paths
                prior_cli_paths = legacy_cli_paths(self.home, app.executable) if not automatic else ()
                if automatic:
                    if self.bridge.closed.is_set() or cancelled():
                        if update:
                            update.blocked()
                        return False
                    if target:
                        desktop_runtime.check_update_target(self.home, configured, target)
                        if force_update is None:
                            self._check_component_idle()
                        if self.bridge.closed.is_set() or cancelled() or not update.begin(target, force_update):
                            self.desktop_preparation = {'state': 'ready', 'ordinaryLaunch': True}
                            return True
                    self.state = {'phase': 'preparing', 'operation': 'desktopRuntime', 'automatic': True,
                                  'requestId': str(uuid.uuid4()), 'error': None}
                    self.phase('preparing')
                    self.desktop_preparation = {'state': 'preparing'}
                # This receipt must precede stop/configure/start and live beside
                # the shared lock, not in a gateway-specific account directory.
                record_preparation(self.home, self.state['requestId'], **({'upgrade_from': target[0]} if target else {}))
                if state['running']:
                    self.phase('stopping')
                    if force_update is not None:
                        from bridge.clients.lifecycle import force_stop_client
                        force_stop_client(descriptor, state=current)
                    else:
                        stop_client(descriptor, state=current)
                    self.wait_stopped()
                if target:
                    self.bridge.suspend_observation()
                else:
                    self.invalidate()
                if observed()[0]['running']:
                    raise ValueError('Codex 桌面已被重新启动，请重新初始化连接')
                if automatic and (self.bridge.closed.is_set() or cancelled()):
                    raise ValueError('网关已停止准备，原生连接尚未完成；请在账号管理中重新准备')
                if not preparation_error:
                    self.phase('applying')
                    configure(self.home, app.executable, runtime)
                    if not automatic:
                        self.repair_native_cli_environment(prior_cli_paths)
                if automatic and (self.bridge.closed.is_set() or cancelled()):
                    raise ValueError('网关已停止准备，尚未启动 Codex；请在账号管理中重新准备')
                self.phase('starting')
                app.start()
                self.phase('verifying')
                self.wait_ready(app, native_runtime=not preparation_error)
                if target:
                    # During startup the public IPC socket can win the race
                    # against the authenticated hosted endpoint. Refresh only
                    # the follower, never quit or relaunch the native App again.
                    if not desktop_runtime.upgraded(self.bridge.ipc, target[0]) and self.bridge.ipc.endpoint_changed() is True:
                        self.bridge.suspend_observation()
                        self.bridge.ipc.connect()
                    if not desktop_runtime.upgraded(self.bridge.ipc, target[0]):
                        raise ValueError('新版接入组件尚未完成握手，请检查 Codex 连接')
                    update.clear()
                record_preparation(self.home, self.state['requestId'], complete=True)
                self.phase('complete', error=None)
                self.desktop_preparation = ({'state': 'failed', 'reason': str(preparation_error)}
                                            if preparation_error else {'state': 'ready', **ordinary_launch()})
                return False
        except Exception as exc:
            if update:
                update.failed()
            # Keep a successfully saved configuration available for an explicit
            # retry. Never force-stop or automatically start the App a second time.
            if (automatic and force_update is None and isinstance(exc, DesktopRuntimeBusy)
                    and self.desktop_preparation.get('state') != 'preparing'):
                self.desktop_preparation = {'state': 'waiting', 'reason': str(exc)}
                return True
            if not automatic or self.desktop_preparation.get('state') == 'preparing':
                self.phase('failed', error=str(exc))
            self.desktop_preparation = {'state': 'failed', 'reason': str(exc)}
            if force_update is not None:
                raise ValueError(str(exc)) from exc
            return False

    def repair_native_cli_environment(self, prior_paths):
        from bridge.clients.codex.desktop_runtime import remove_owned_cli_overrides, owned_cli_override
        path = self.home/'config.toml'
        if not path.exists():
            return
        if path.is_symlink():
            raise ValueError('原生工具配置不能是符号链接，已保留原文件')
        identity = path.stat()
        original = path.read_bytes()
        updated = remove_owned_cli_overrides(original.decode('utf-8'),
            lambda value: owned_cli_override(self.home, value, prior_paths)).encode('utf-8')
        if updated != original:
            current = path.stat()
            # Reading this file can update NTFS access time without an edit.
            fields = ('st_dev','st_ino','st_mode','st_nlink','st_uid','st_gid','st_size','st_mtime_ns','st_ctime_ns')
            if any(getattr(current,key) != getattr(identity,key) for key in fields) or path.read_bytes() != original:
                raise ValueError('原生工具配置正在变化，已保留外部修改')
            private_bytes(path, updated)

    def snapshot_files(self):
        result = {}
        for name in ('config.toml', 'auth.json'):
            file = self.home/name
            if file.is_symlink():
                raise ValueError('切换不支持符号链接形式的认证或配置文件')
            result[name] = base64.b64encode(file.read_bytes()).decode() if file.exists() else None
        return result

    def restore_files(self, snapshot):
        for name, data in snapshot.items():
            if name not in ('config.toml', 'auth.json'):
                raise ValueError('恢复文件无效')
            if data is None:
                (self.home/name).unlink(missing_ok=True)
            else:
                private_bytes(self.home/name, base64.b64decode(data))

    def prepare(self, row, before):
        self.require_managed_writes()
        folder = self.root/'prepared'
        shutil.rmtree(folder, ignore_errors=True)
        folder.mkdir(mode=0o700)
        if before['config.toml'] is not None:
            private_bytes(folder/'config.toml', base64.b64decode(before['config.toml']))
        changes = {'cli_auth_credentials_store': 'file', 'model_provider': 'openai', 'model_providers.bridge_api': None, 'openai_base_url': None}
        if row['kind'] == 'chatgpt':
            private_bytes(folder/'auth.json', self._saved_login(row))
            changes['model_providers.openai'] = None
            # Saved chats may still use this ID. Keep an official-auth alias so
            # the desktop can resume them normally without migrating projects.
            changes['model_providers.bridge_api'] = {
                'name': 'OpenAI', 'wire_api': 'responses',
                'requires_openai_auth': True, 'supports_websockets': True}
        else:
            _, secret = self.api_credentials(row)
            private_json(folder/'auth.json', {'auth_mode': 'apikey', 'OPENAI_API_KEY': secret})
            changes.update(model_provider='bridge_api', model=row['model'], service_tier=None)
            provider = {'name': 'Bridge API', 'base_url': row['baseUrl'], 'wire_api': 'responses',
                        'requires_openai_auth': True, 'supports_websockets': False}
            changes['model_providers.bridge_api'] = provider
            # The desktop may explicitly select openai, including when resuming an
            # existing chat. Both provider IDs must use the selected API endpoint.
            changes['model_providers.openai'] = None
            changes['openai_base_url'] = row['baseUrl']
        with ManagedRPC(folder, self.runtime) as rpc:
            config = rpc.request('config/read', {'includeLayers': False}).get('config', {})
            if config.get('forced_login_method'):
                changes['forced_login_method'] = 'chatgpt' if row['kind'] == 'chatgpt' else 'api'
            if config.get('profile'):
                raise ValueError('当前配置启用了 profile，请先在桌面切回默认配置')
            if row['kind'] == 'chatgpt':
                # Let the official runtime select its default model.
                changes['model'] = None
            result = rpc.request('config/batchWrite', {'edits': [{'keyPath': key, 'value': val, 'mergeStrategy': 'replace'}
                                                                for key, val in changes.items()]})
            if result.get('status') != 'ok':
                raise ValueError('接入配置被其他配置层覆盖，无法安全切换')
        if row['kind'] == 'chatgpt':
            with ManagedRPC(folder, self.runtime) as rpc:
                auth = rpc.request('account/read', {'refreshToken': False}).get('account') or {}
                if auth.get('type') != 'chatgpt' or auth.get('email') != row.get('email'):
                    raise ValueError('保存的账号需要重新登录')
        return folder

    def wait_stopped(self):
        end = time.monotonic()+8
        while time.monotonic() < end:
            try:
                stream = connect_stream(self.bridge.ipc.path, timeout=.5)
            except OSError:
                if sys.platform in ('darwin', 'linux') and getattr(self.bridge, 'host', 'local') == 'local':
                    from bridge.clients.codex.desktop_runtime import wait_stopped
                    wait_stopped(self.home)
                return
            stream.close()
            time.sleep(.25)
        raise ValueError('仍有桌面实例占用连接，请在电脑端关闭后重试')

    def wait_ready(self, app, row=None, *, native_runtime=False):
        end = time.monotonic()+35
        stage, last_error = '桌面启动', '尚未发现所选桌面进程'
        while time.monotonic() < end:
            try:
                if not app.processes():
                    time.sleep(.5)
                    continue
                stage = '桌面连接'
                self.bridge.ipc.connect()
                if native_runtime:
                    stage = '原生共享连接'
                    # Desktop IPC can be available before the shared handshake.
                    from bridge.clients.codex.desktop_runtime import connect
                    client = connect(self.home, self.runtime)
                    if client is None:
                        raise ValueError('未能确认 Codex 原生共享连接')
                    client.close()
                if row:
                    stage = '目标账号'
                    with ManagedRPC(self.home, self.runtime) as rpc:
                        config = rpc.request('config/read', {'includeLayers': False}).get('config', {})
                        provider = config.get('model_provider') or 'openai'
                        if provider != ('openai' if row['kind'] == 'chatgpt' else 'bridge_api'):
                            raise ValueError('模型提供商未生效')
                        if row['kind'] == 'chatgpt':
                            auth = rpc.request('account/read', {'refreshToken': False}).get('account') or {}
                            tokens = read_json(self.home/'auth.json', {}).get('tokens') or {}
                            if auth.get('email') != row.get('email') or token_owner({'tokens': tokens}) != row.get('tokenOwner'):
                                raise ValueError('账号身份未生效')
                        else:
                            provider_config = (config.get('model_providers') or {}).get('bridge_api') or {}
                            auth = rpc.request('account/read', {'refreshToken': False}).get('account') or {}
                            if (auth.get('type') != 'apiKey' or provider_config.get('base_url') != row['baseUrl']
                                    or config.get('openai_base_url') != row['baseUrl']
                                    or config.get('model') != row['model']):
                                raise ValueError('API 接入配置未生效')
                return
            except Exception as exc:
                last_error = str(exc) or type(exc).__name__
                time.sleep(.5)
        raise ValueError(f'未能确认桌面连接和目标账号（{stage}）：{last_error}')

    def invalidate(self):
        for bridge in [self.bridge, *self.bridge.remote_bridges.values()]:
            if getattr(bridge, 'side_chats', None):
                bridge.side_chats.close()
            bridge.ipc.close()
            bridge._disconnected()
            if hasattr(bridge.catalog_reader, 'invalidate_models'):
                bridge.catalog_reader.invalidate_models()
            elif hasattr(bridge.catalog_reader, 'cache'):
                bridge.catalog_reader.cache.clear()

    def retain_current(self, snapshot):
        current_id = self.index.get('activeId')
        if current_id and self.row(current_id)['kind'] == 'chatgpt' and snapshot['auth.json']:
            auth = json.loads(base64.b64decode(snapshot['auth.json']))
            if token_owner(auth) and token_owner(auth) == self.row(current_id).get('tokenOwner'):
                private_bytes(self.directory(current_id)/'auth.json', base64.b64decode(snapshot['auth.json']))

    def _switch(self, row, app):
        try:
            with self.bridge.account.lock, self.desktop_runtime_lifecycle():
                self._apply_switch(row, app)
        except Exception as exc:
            # A competing gateway must not turn lock contention into an App
            # exit or account mutation. The caller can explicitly retry later.
            self.phase('failed', error=str(exc))

    def _apply_switch(self, row, app):
        from bridge.features.accounts.cli_sync import LocalCliSync
        from bridge.features.sessions.cli_maintenance import CliTasksPending
        local_cli = LocalCliSync(self.bridge)
        confirmed = self.state.get('sharedDaemonConfirmed') is True
        before = None
        stopped = False
        checking_shared = False
        wrote_config = False
        try:
            before = self.snapshot_files()
            self.retain_current(before)
            folder = self.prepare(row, before)
            if confirmed:
                checking_shared = True
                local_cli.check_shared_daemon_switch(confirmed=True)
                checking_shared = False
            backup = {'files': before, 'activeId': self.index.get('activeId'), 'desktopExecutable': str(app.executable)}
            private_json(self.root/'rollback.json', backup)
            self.phase('stopping')
            self.invalidate()
            app.stop(provider='codex')
            self.wait_stopped()
            stopped = True
            # The GUI may refresh tokens or persist settings while exiting.
            after_stop = self.snapshot_files()
            changed = after_stop != before
            if changed:
                before = after_stop
                backup['files'] = before
                private_json(self.root/'rollback.json', backup)
                self.retain_current(before)
            if changed:
                folder = self.prepare(row, before)
            checking_shared = True
            local_cli.prepare_shared_daemon_switch(confirmed=confirmed)
            local_cli._codex_idle()
            checking_shared = False
            self.phase('applying')
            self.require_managed_writes()
            if self.snapshot_files() != before:
                raise ValueError('接入配置被外部工具修改，已停止覆盖')
            private_bytes(self.home/'config.toml', (folder/'config.toml').read_bytes())
            wrote_config = True
            backup['writtenConfig'] = base64.b64encode((folder/'config.toml').read_bytes()).decode('ascii')
            private_json(self.root/'rollback.json', backup)
            self.require_managed_writes()
            if self.snapshot_files() != {'config.toml': backup['writtenConfig'], 'auth.json': before['auth.json']}:
                raise ValueError('接入配置或认证被其他工具修改，已停止覆盖')
            if (folder/'auth.json').is_file():
                private_bytes(self.home/'auth.json', (folder/'auth.json').read_bytes())
            else:
                (self.home/'auth.json').unlink(missing_ok=True)
            self.phase('starting')
            app.start()
            self.phase('verifying')
            self.wait_ready(app, row)
            with self.lock:
                self.mark_active(row['id'])
                if self.state.get('cliSync', {}).get('status') == 'pending':
                    try:
                        local_cli._codex_idle()
                        local_cli.verify('codex', row)
                        self.state['cliSync'] = {'status': 'verified'}
                    except Exception as error:
                        self.state['cliSync'] = {'status': 'failed', 'error': str(error),
                                                 'sharedConfigChanged': True}
                self.phase('complete')
            (self.root/'rollback.json').unlink(missing_ok=True)
        except Exception as exc:
            # Runtime errors may contain thread identifiers, paths or login data.
            reason = None
            if checking_shared:
                reason = ('共享服务有任务或任务状态未知，请在原客户端检查后重试' if isinstance(exc, CliTasksPending)
                          else '无法确认 Codex 共享服务可以安全退出，请检查服务状态和版本')
            if stopped and before is not None:
                try:
                    self.phase('restoring')
                    if wrote_config:
                        self.require_managed_writes()
                        expected = backup['writtenConfig']
                        if self.snapshot_files()['config.toml'] != expected:
                            raise ValueError('配置已被其他工具修改，禁止覆盖恢复')
                        app.stop(provider='codex')
                        self.wait_stopped()
                        self.require_managed_writes()
                        if self.snapshot_files()['config.toml'] != expected:
                            raise ValueError('配置已被其他工具修改，禁止覆盖恢复')
                        self.restore_files(before)
                    # Before the first write another client may have refreshed
                    # its login. Reopen Desktop without rolling those files back.
                    self.invalidate()
                    if wrote_config or not app.processes():
                        app.start()
                    self.wait_ready(app)
                    if wrote_config:
                        with self.lock:
                            self.mark_active(backup['activeId'])
                    if self.state.get('cliSync', {}).get('status') == 'pending':
                        self.state['cliSync'] = {'status': 'not-applied', 'desktopStatus': 'restored'}
                    self.phase('restored', error=reason or '切换未完成，已恢复原接入；请检查桌面程序或重新登录')
                    (self.root/'rollback.json').unlink(missing_ok=True)
                except Exception:
                    if self.state.get('cliSync', {}).get('status') == 'pending':
                        self.state['cliSync'] = {'status': 'unknown', 'desktopStatus': 'unknown'}
                    self.phase('interrupted', error='自动恢复未完成，请在桌面端恢复原接入')
            else:
                message = ('桌面程序未正常退出，请检查系统权限或手动关闭后重试' if self.state.get('phase') == 'stopping'
                           else '切换未执行，请检查账号登录、配置限制和桌面程序路径')
                if self.state.get('cliSync', {}).get('status') == 'pending':
                    self.state['cliSync'] = {'status': 'not-applied', 'desktopStatus': 'failed'}
                self.phase('failed', error=reason or message)
        finally:
            shutil.rmtree(self.root/'prepared', ignore_errors=True)

    def recover(self, value):
        self.require_managed_writes()
        if value.get('confirmed') is not True:
            raise ValueError('请确认恢复原接入并重启桌面应用')
        with self.gate, self.lock:
            if self.state.get('phase') != 'interrupted':
                raise ValueError('当前不需要恢复')
            backup = read_json(self.root/'rollback.json', None)
            if not backup:
                self.phase('failed', error='未修改接入，请重新发起切换')
                return self.desktop_status()
            self.phase('restoring')
            def run():
                try:
                    with self.bridge.account.lock, self.desktop_runtime_lifecycle():
                        app = DesktopApp(backup['desktopExecutable'], self.home)
                        app.validate(self.runtime)
                        app.stop(provider='codex')
                        self.wait_stopped()
                        self.require_managed_writes()
                        if 'writtenConfig' in backup and self.snapshot_files()['config.toml'] not in (backup['writtenConfig'], backup['files']['config.toml']):
                            raise ValueError('配置已被其他工具修改，禁止覆盖恢复')
                        self.restore_files(backup['files'])
                        if backup.get('threadsApplying'):
                            # Only older previews wrote thread migrations to this
                            # recovery record. New switches never load projects.
                            from bridge.features.sessions.access import ThreadAccess
                            ThreadAccess(self.bridge).restore(backup['threads'])
                        self.invalidate()
                        app.start()
                        self.wait_ready(app)
                        with self.lock:
                            self.mark_active(backup['activeId'])
                            self.phase('restored', error=None)
                        (self.root/'rollback.json').unlink(missing_ok=True)
                except Exception:
                    self.phase('interrupted', error='恢复未完成，请检查桌面程序路径和运行状态')
            self.thread = threading.Thread(target=run, daemon=True)
            self.thread.start()
            return self.desktop_status()
