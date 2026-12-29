"""Claude Code/Cowork adapter over the Desktop renderer's signed file bridge."""
import asyncio
import base64
import json
import re
import secrets
import sys
import tempfile
import threading
import time
from pathlib import Path

import bridge.clients.claude.model as model
from bridge.clients.claude.context import context_fields
from bridge.clients.claude.history import file_stamp, page as history_page
from bridge.clients.claude.setup import inspect_installation, console_source, developer_mode_enabled, native_action, running_app, claude_data_home, background_running_app
from bridge.clients.errors import BridgeUnavailable, HistoryPageTooLarge, ResumePreflightBlocked
from bridge.features.accounts.models import supports_effort, valid_effort
from bridge.features.sessions.stream_json import JsonReader, JsonStream
from bridge.clients.file_mentions import file_mentions
from bridge.features.sessions.create import ArchiveNotSent
from bridge.clients.claude.mailbox import FileDesktop, MAX_REQUEST, CONNECTOR_REVISION, workspace_trust_rejection
from bridge.clients.claude.cli_session import ClaudeCli, project_account_identity, _skill_catalog, _skill_message, _supports_compact
from bridge.clients.claude.remote import RemoteClaudeCli
from bridge.app.lifecycle import private_json
from bridge.platforms.windows import session as windows_session
from bridge.platforms.windows.session import DesktopUnavailable

DESKTOP_WAIT_STATES = {'needs-screen-saver', 'needs-unlock', 'needs-desktop'}

# Desktop 的上下文容量只能通过原生接口拿到；本地 JSONL 只有 lastPrompt 读数。
# 详情快路径不等这次往返，只在会话运行中后台补取，并把最近一次读数按会话存盘。
CONTEXT_USAGE_MIN_INTERVAL = 8.0
CONTEXT_USAGE_ACTIVITY_WINDOW = 90.0
CONTEXT_USAGE_TIMEOUT = 8.0
CONTEXT_USAGE_MAX_ENTRIES = 512


def _rejected(result):
    return result is False or isinstance(result, dict) and any(
        result.get(key) is False for key in ('ok', 'delivered', 'dispatched', 'applied'))


def metadata_record_path(home, surface, native):
    """Locate one existing native metadata file; never guess a Cowork VM path."""
    from bridge.features.workspace.workspace import Workspace
    if not home or surface not in ('code', 'cowork') or not re.fullmatch(r'[A-Za-z0-9_-]{1,200}', native):
        return None
    workspace = Workspace(home)
    directories = ['claude-code-sessions' if surface == 'code' else 'local-agent-mode-sessions']
    matches = []
    for depth in range(1, 4 if surface == 'cowork' else 3):
        children = []
        for directory in directories:
            offset = 0
            try:
                while offset is not None:
                    listing = workspace.listing(directory, hidden=True, offset=offset)
                    children.extend(row['path'] for row in listing['entries'] if row['kind'] == 'directory')
                    offset = listing['nextOffset']
            except FileNotFoundError:
                continue
        directories = children
        if depth >= 2:
            for directory in directories:
                try:
                    info = workspace.info(directory+'/'+native+'.json')
                    if info['kind'] == 'file':
                        matches.append(info['absolutePath'])
                except FileNotFoundError:
                    continue
    return matches[0] if len(matches) == 1 else None


async def _history_detail(desktop, kind, native, options):
    result = await desktop.call(kind, 'mobileDetail', native, *([options] if options else []))
    if not isinstance(result, dict):
        raise BridgeUnavailable('Claude 历史格式无效')
    if result.get('historyPageTooLarge') is True and options and options['historyLimit'] > 1:
        raise HistoryPageTooLarge('请缩小历史分页后重试')
    if 'historyPart' not in result:
        return result
    # Each fragment is authenticated by the same desktop transport. A new
    # connection cannot resume a transfer. Never publish an incomplete reply.
    with tempfile.TemporaryFile() as stream:
        transfer = None
        number = 0
        while True:
            part = result.get('historyPart') if isinstance(result, dict) else None
            if (not isinstance(part, dict) or type(part.get('number')) is not int or part['number'] != number
                    or not isinstance(part.get('transfer'), str) or not re.fullmatch('[0-9a-f]{32}', part['transfer'])
                    or number and transfer != part['transfer'] or type(part.get('done')) is not bool
                    or not isinstance(part.get('text'), str) or not part['text'] and not part['done']):
                raise BridgeUnavailable('Claude 历史分段已变化，请刷新')
            transfer = part['transfer']
            stream.write(part['text'].encode('utf-8'))
            if part['done']:
                break
            number += 1
            result = await desktop.call(kind, 'mobileHistoryPart', native, transfer, number)
        size = stream.tell()
        stream.seek(0)
        try:
            result = JsonReader(JsonStream(stream), size).read()
            if not isinstance(result.get('session'), dict) or not isinstance(result.get('transcript'), list):
                raise ValueError()
            return result
        except (ValueError, EOFError) as exc:
            raise BridgeUnavailable('Claude 历史分段不完整，请刷新') from exc


class Claude:
    def __init__(self, directory, *, auto_connect=True, hosts=None, wsl_entries=None,
                 desktop_only=False, descriptor=None):
        self.directory = Path(directory)
        self.hosts = hosts
        self.native_descriptor = descriptor
        self.cli = ClaudeCli(self.directory.parent/'uploads', control_directory=self.directory/'cli-owned',
                             **({'profile_resolver': lambda: None} if desktop_only else {}))
        self.session_events = self.cli.session_events
        if desktop_only:
            hosts = self.hosts = None
            wsl_entries = None
        if wsl_entries is not None:
            from bridge.clients.claude.wsl import ClaudeCliRemotes
            self.remote_cli = ClaudeCliRemotes(hosts, wsl_entries)
        else:
            self.remote_cli = RemoteClaudeCli(hosts)
        self.desktop = None
        self.index = {}
        self.index_at = 0.0
        self.desktop_records = {}
        self.desktop_record_links = {}
        self.context_cache = {}
        self.context_refresh = set()
        self._load_context_usage()
        self.loop = None
        self.thread = None
        self.discovery = {}
        self.setup_lock = threading.RLock()
        self.setup_thread = None
        self.setup_mode = None
        self.setup_cancel = threading.Event()
        self.pending_calls = set()
        self.reconnecting = False
        self.connection_probe_failed = False
        discovery_path = self.directory/'discovery.json'
        if discovery_path.exists():
            try:
                value = json.loads(discovery_path.read_text(encoding='utf-8-sig'))
                if isinstance(value, dict):
                    self.discovery = value
            except (OSError, ValueError):
                pass
        if auto_connect and (self.directory/'connection.json').exists() and self.discovery.get('autoConnect') is not False:
            self.prepare()
        if auto_connect and self.discovery.get('autoConnect') is True:
            self.reconnect()

    def configure(self, executable, data_home=None, *, explicit_home=False):
        """Remember auto-discovery even with the public gateway stopped.

        Do not create a file-bridge session or modify developer settings. A
        detected installation is distinct from a verified live connection.
        """
        previous = self.discovery
        self.discovery = inspect_installation(executable)
        if previous.get('autoConnect') is True:
            self.discovery['autoConnect'] = True
        if self.desktop or self.setup_thread:
            self.discovery.update({key: previous[key] for key in ('setupState', 'reason', 'consoleCleanupPending') if key in previous})
        if data_home:
            self.discovery['dataHome'] = str(Path(data_home).expanduser().resolve())
            self.discovery['dataHomeExplicit'] = explicit_home
        self.directory.mkdir(parents=True, exist_ok=True, mode=0o700)
        private_json(self.directory/'discovery.json', self.discovery)
        return self.status()

    def prerequisites(self, *, request_permission=False):
        """Local first-use checks; never launch Claude or grant workspace trust."""
        installed = self.discovery.get('installed') is True
        accessibility = {'setupState': 'not-required'}
        if sys.platform == 'darwin' and installed:
            accessibility = native_action('request-permission' if request_permission else 'check')
        return {'installed': installed, 'platform': sys.platform,
                'supported': installed and sys.platform in ('darwin', 'win32'),
                'workspace': str(self.directory), 'accessibility': accessibility,
                'developerMode': bool(self.discovery.get('dataHome') and
                                      developer_mode_enabled(self.discovery['dataHome'])),
                'connected': self.status()['connected']}

    def prepare(self, reset=False, *, foreground=False):
        self.directory.mkdir(parents=True, exist_ok=True, mode=0o700)
        path = self.directory/'connection.json'
        if not path.exists():
            private_json(path, {'token': secrets.token_urlsafe(32)})
        token = json.loads(path.read_text())['token']
        if self.loop is None:
            self.loop = asyncio.new_event_loop()
            self.thread = threading.Thread(target=self.loop.run_forever, daemon=True)
            self.thread.start()
        if self.desktop is None or reset:
            if self.desktop:
                self._assert_reconnect_idle()
                self.desktop.close()
            async def initialize():
                self.desktop = FileDesktop(self.directory, token, self.discovery.get('dataHome'))
            asyncio.run_coroutine_threadsafe(initialize(), self.loop).result(timeout=5)
        else:
            self.desktop.set_profile(self.discovery.get('dataHome'))
        config = {'transport': 'file', 'cwd': str(self.directory), 'token': token,
                  'generation': self.desktop.generation, 'reconnect': True,
                  'inspectionMarker': secrets.token_hex(8),
                  'connectorRevision': CONNECTOR_REVISION,
                  'request': 'request.json', 'response': 'response.json'}
        source = Path(__file__).with_name('connector.js').read_text(encoding='utf-8')
        script = source.replace('__BRIDGE_CONFIG__', json.dumps(config))
        target = self.directory/'connect-desktop.js'
        target.write_text(script, encoding='utf-8'); target.chmod(0o600)
        console = self.directory/'console-connect.js'
        if sys.platform == 'win32' and foreground:
            console.write_bytes(console_source(source, config, multiline=True).encode('utf-8'))
        else:
            console.write_text(console_source(source, config), encoding='utf-8')
        console.chmod(0o600)
        return {'workspace': str(self.directory), 'scriptPath': str(target), 'script': script,
                'consolePath': str(console), 'inspectionMarker': config['inspectionMarker']}

    def _setup_state(self, state, reason, **values):
        with self.setup_lock:
            self.discovery.update(setupState=state, reason=reason, **values)

    def reconnect(self, *, launch=False):
        """Recover a signed handoff without macOS foreground initialization."""
        if sys.platform != 'win32':
            return self.connect(existing_only=True, foreground=sys.platform != 'darwin')
        old_monitor = None
        with self.setup_lock:
            if self.setup_thread and self.setup_thread.is_alive():
                if not self.setup_cancel.is_set():
                    return self.status()  # Preserve an explicit initialization in progress.
                old_monitor = self.setup_thread
        if old_monitor:
            old_monitor.join(timeout=5)
        with self.setup_lock:
            if self.setup_thread and self.setup_thread.is_alive():
                raise ValueError('请先取消正在进行的 Claude 连接')
            if not self.discovery.get('installed') or self.discovery.get('automaticConnection') != 'native-console':
                return self.status()
            reset = self.setup_cancel.is_set()
            self.setup_cancel = threading.Event()
            self.discovery['autoConnect'] = True
            if self.desktop is None or reset:
                self.prepare(reset=reset and self.desktop is not None)
            if self.status()['connected']:
                return self.status()
            if launch and sys.platform == 'win32':
                self._setup_state('starting', '正在后台启动 Claude')
                self.setup_mode = 'background'
                self.setup_thread = threading.Thread(target=self._connect_background,
                    args=(self.setup_cancel, self.discovery['executable'], self.discovery.get('dataHome')), daemon=True)
                self.setup_thread.start()
            else:
                self._setup_state('needs-initialization',
                    'Claude 完全退出或重新加载后需要初始化连接；可从手机发起，过程会使用电脑前台。')
            private_json(self.directory/'discovery.json', self.discovery)
            return self.status()

    def _background_state(self, cancel, state, reason):
        return self._attempt_state(cancel, state, reason)

    def _attempt_state(self, cancel, state, reason, *, allow_cancelled=False, **values):
        with self.setup_lock:
            if cancel is not self.setup_cancel or cancel.is_set() and not allow_cancelled:
                return False
            self._setup_state(state, reason, **values)
            return True

    def _connect_background(self, cancel, executable, data_home, *, foreground=False, cancel_path=None):
        def current():
            return cancel is self.setup_cancel and not cancel.is_set()
        def unavailable(state, reason):
            if not current():
                return
            if state != 'cancelled' and foreground and windows_session.status().get('interactive') is True:
                # Only an explicit initialization may use foreground setup, and
                # only when the background operation definitely sent no input.
                self._connect_native(False, cancel_path, cancel)
            else:
                self._background_state(cancel, state, reason)
        def finish_connection(submission, pid):
            if not current():
                return
            if submission not in ('submitted', 'uncertain'):
                self._background_state(cancel, 'connected', '桌面连接可用')
                return
            try:
                cleanup = native_action('close-background-devtools', pid=pid, executable=executable,
                                        cancel_path=cancel_path, cancelled=cancel)
                pending = cleanup.get('setupState') not in ('connected', 'submitted')
            except Exception:
                pending = True
            self._attempt_state(cancel, 'connected',
                'Claude 已连接；开发者工具未自动关闭，请手动关闭' if pending else '桌面连接可用',
                consoleCleanupPending=pending)
        native_started = False
        try:
            if not current():
                return
            if self.desktop and self.desktop.connected:
                self._background_state(cancel, 'connected', '桌面连接可用')
                return
            if not data_home:
                raise ValueError('未找到 Claude 数据目录，请重新扫描')
            runner = background_running_app
            if self.native_descriptor is not None and self.native_descriptor().get('nativeProfile'):
                raise ValueError('当前系统尚未验证此独立 Claude 配置的后台初始化')
            app = runner(executable, data_home, cancelled=cancel,
                                         launch_gate=self.setup_lock, initialize_console=True,
                                         explicit_home=bool(self.discovery.get('dataHomeExplicit')))
            if not self._background_state(cancel, 'connecting', 'Claude 已启动，正在等待已有桌面连接恢复'):
                return
            for _ in range(5):
                if not current():
                    return
                if self.desktop and self.desktop.connected:
                    self._background_state(cancel, 'connected', '桌面连接可用')
                    return
                if cancel.wait(.2):
                    return
            if not current():
                return
            if not self.discovery.get('dataHomeExplicit'):
                active_home = str(claude_data_home(executable, data_home))
                if active_home != data_home:
                    with self.setup_lock:
                        if not current():
                            return
                        self.discovery['dataHome'] = active_home
                        private_json(self.directory/'discovery.json', self.discovery)
                    data_home = active_home
            if not developer_mode_enabled(data_home):
                unavailable('needs-developer-mode', '请在 Claude 中确认开发者模式后重试初始化连接')
                return
            with self.setup_lock:
                if not current():
                    return
                prepared = self.prepare()
                cancel_path = cancel_path or self.directory/'cancel-native-connection'
                cancel_path.unlink(missing_ok=True)
            if not self._background_state(cancel, 'connecting', '正在后台初始化 Claude 连接'):
                return
            native_started = True
            result = native_action('connect-background', pid=app['pid'], executable=executable,
                                   script=prepared['consolePath'], cancel_path=cancel_path, cancelled=cancel)
            if not current():
                return
            if self.desktop and self.desktop.connected:
                finish_connection(result.get('submission'), app['pid'])
                return
            if result.get('submission') == 'none':
                unavailable(result.get('setupState', 'needs-initialization'),
                            result.get('reason', '当前 Claude 未提供可用的后台连接窗口，请显式初始化连接'))
                return
            # Submission (including an interrupted receipt) is not readiness.
            # Never invoke the foreground injector after input may have arrived.
            for _ in range(32):
                if not current():
                    return
                if self.desktop and self.desktop.connected:
                    finish_connection(result.get('submission'), app['pid'])
                    return
                if cancel.wait(.25):
                    return
            self._background_state(cancel, 'needs-retry',
                '后台初始化已提交，但尚未收到 Claude 连接回执，请检查目录信任或刷新状态后重试')
        except Exception as exc:
            reason = str(exc) if isinstance(exc, (ValueError, OSError)) else 'Claude 后台启动或初始化未完成，请重试'
            if native_started:
                self._background_state(cancel, 'needs-retry', reason)
            else:
                unavailable('failed', reason)

    def connect(self, restart=False, *, existing_only=False, foreground=True):
        """Initialize explicitly, or only recover the existing macOS mailbox."""
        old_monitor = None
        background_monitor = False
        with self.setup_lock:
            if existing_only or self.desktop or self.pending_calls:
                self._assert_reconnect_idle()
            if self.setup_cancel.is_set() and self.setup_thread:
                old_monitor = self.setup_thread
            if self.status()['connected']:
                if not restart:
                    return self.status()
                if any(row.get('status') in ('active', 'running', 'waiting') or row.get('requests')
                       for row in self.call('list').get('sessions', [])):
                    raise ValueError('Claude 有任务运行或等待确认，请先结束任务再重启')
                if self.setup_thread and self.setup_thread.is_alive():
                    self.setup_cancel.set()
                    old_monitor = self.setup_thread
            if self.setup_mode == 'background' and self.setup_thread:
                self.setup_cancel.set()
                old_monitor = self.setup_thread
                background_monitor = True
        # The monitor's final state update takes setup_lock; never join it while
        # holding that lock. This only stops our watcher, not the desktop app.
        if old_monitor:
            old_monitor.join(timeout=35 if background_monitor else 5)
        with self.setup_lock:
            if self.setup_thread and self.setup_thread.is_alive():
                if not restart and not self.setup_cancel.is_set():
                    return self.status()
                raise ValueError('请先取消正在进行的 Claude 连接')
            if not self.discovery.get('installed'):
                return self.status()
            if self.discovery.get('automaticConnection') != 'native-console':
                return self.status()
            self.setup_cancel = threading.Event()
            self.directory.mkdir(parents=True, exist_ok=True, mode=0o700)
            self.discovery['autoConnect'] = True
            private_json(self.directory/'discovery.json', self.discovery)
            cancel_path = self.directory/'cancel-native-connection'
            cancel_path.unlink(missing_ok=True)
            self._setup_state('connecting', '正在连接 Claude', consoleCleanupPending=False)
            if self.desktop is None and ((self.directory/'connection.json').exists()
                                         or sys.platform == 'darwin' and not foreground):
                self.prepare()
            if sys.platform == 'win32' and not foreground and not restart and not existing_only:
                self.setup_mode = 'background'
                self.setup_thread = threading.Thread(target=self._connect_background,
                    args=(self.setup_cancel, self.discovery['executable'], self.discovery.get('dataHome')),
                    kwargs={'foreground': False, 'cancel_path': cancel_path}, daemon=True)
            else:
                self.setup_mode = 'native'
                self.setup_thread = threading.Thread(target=self._connect_native, args=(restart, cancel_path, self.setup_cancel),
                                                     kwargs={'existing_only': existing_only, 'foreground': foreground}, daemon=True)
            self.setup_thread.start()
            return self.status()

    def _await_desktop(self, state, cancel):
        self._setup_state(state['setupState'], state.get('reason', 'Claude 连接未就绪'),
                          **{k: state[k] for k in ('helperPath',) if k in state})
        result = native_action('wait-desktop', cancelled=cancel,
                               recovered=lambda: bool(self.desktop and self.desktop.connected
                                                      and not self.connection_probe_failed))
        if result.get('setupState') in ('ready', 'connected'):
            return True
        self._setup_state(result.get('setupState', 'failed'), result.get('reason', 'Claude 连接未就绪'))
        return False

    def _assert_reconnect_idle(self):
        self.pending_calls = {call for call in self.pending_calls if not call.done()}
        if self.desktop:
            self.desktop.read()  # A late signed success may settle an earlier write.
        if (self.pending_calls or self.desktop and
                (self.desktop.lock.locked() or self.desktop.unconfirmed_mutations)):
            raise ValueError('Claude 仍有未确认的请求，请先在电脑端检查结果；如需重新建立连接，请在电脑端操作')

    def _connect_native(self, restart, cancel_path, cancel=None, *, existing_only=False, foreground=True):
        cancel = cancel if cancel is not None else self.setup_cancel
        restart_requested = restart
        asked_permission = False
        developer_prompt_pid = None
        force_console = self.connection_probe_failed
        try:
            if sys.platform == 'darwin' and not foreground:
                with self.setup_lock:
                    if cancel.is_set() or cancel is not self.setup_cancel:
                        return
                    self._assert_reconnect_idle()
                    self.reconnecting = True
                    if self.desktop and self.desktop.stopped:
                        self.desktop.resume_after = time.time()
                        self.desktop.write({'generation': self.desktop.generation, 'seq': self.desktop.seq, 'type': 'idle'})
                        self.desktop.stopped = False
            # A newly created owner publishes a new signed generation. Give the
            # existing renderer time to follow it before requesting any UI work.
            if self.desktop and not restart:
                for _ in range(5):
                    if self.desktop.connected or cancel.wait(.2): break
            if sys.platform == 'darwin' and not foreground:
                if cancel.is_set() or cancel is not self.setup_cancel:
                    return
                if self.desktop and self.desktop.connected:
                    if force_console:
                        try:
                            self.check_connection(_reconnect_probe=True)
                        except BridgeUnavailable:
                            pass
                    if not self.connection_probe_failed:
                        self._attempt_state(cancel, 'connected', '桌面连接可用')
                        return
                self._attempt_state(cancel, 'needs-initialization',
                    'Claude 未恢复已有连接；请点击“初始化连接”。初始化会使用电脑前台，请保持桌面可交互。')
                return
            while not cancel.is_set():
                # Only the current renderer revision can recover without UI.
                # Older injectors may follow the generation, but connected
                # stays false until native setup loads this runtime's source.
                if self.desktop and self.desktop.connected and not restart and not force_console:
                    self._attempt_state(cancel, 'connected', '桌面连接可用')
                    return
                if existing_only:
                    with self.setup_lock:
                        self._assert_reconnect_idle()
                permission = native_action('check', cancelled=cancel)
                if cancel.is_set() or cancel is not self.setup_cancel:
                    return
                if permission.get('setupState') != 'ready':
                    if permission.get('setupState') in DESKTOP_WAIT_STATES:
                        if sys.platform == 'win32':
                            self._attempt_state(cancel, permission['setupState'], permission.get('reason', 'Claude 连接未就绪'))
                            return
                        if self._await_desktop(permission, cancel): continue
                        return
                    self._setup_state(permission.get('setupState', 'failed'), permission.get('reason', 'Claude 连接未就绪'),
                                      **{k: permission[k] for k in ('helperPath',) if k in permission})
                    if permission.get('setupState') != 'needs-permission':
                        return
                    if not asked_permission:
                        native_action('request-permission', cancelled=cancel)
                        asked_permission = True
                    cancel.wait(3)
                    continue
                executable = self.discovery['executable']
                data_home = self.discovery.get('dataHome')
                if not data_home:
                    raise ValueError('未找到 Claude 数据目录，请重新扫描')
                descriptor = self.native_descriptor() if self.native_descriptor is not None else None
                if descriptor and (descriptor.get('nativeProfile') or descriptor.get('excludeProfiles')):
                    from bridge.clients.lifecycle import profile_running_app
                    pid = profile_running_app(descriptor, restart=restart, cancelled=cancel, allow_launch=not existing_only,
                                              allow_native_relaunch=foreground and not restart and not existing_only)
                else:
                    pid = running_app(executable, data_home, restart=restart, cancelled=cancel, allow_launch=not existing_only)
                restart = False
                if cancel.is_set() or cancel is not self.setup_cancel: return
                if not self.discovery.get('dataHomeExplicit'):
                    # On first launch Claude chooses its own profile. Resolve it
                    # again before checking developer mode in that profile.
                    active_home = str(claude_data_home(executable, data_home))
                    if active_home != data_home:
                        with self.setup_lock:
                            if cancel.is_set() or cancel is not self.setup_cancel: return
                            self.discovery['dataHome'] = active_home
                            private_json(self.directory/'discovery.json', self.discovery)
                        data_home = active_home
                if not developer_mode_enabled(data_home):
                    if developer_prompt_pid != pid:
                        result = native_action('enable-devtools', pid=pid, executable=executable, cancelled=cancel)
                        if result.get('setupState') in DESKTOP_WAIT_STATES:
                            if sys.platform == 'win32':
                                self._attempt_state(cancel, result['setupState'], result.get('reason', 'Claude 连接未就绪'))
                                return
                            if self._await_desktop(result, cancel): continue
                            return
                        developer_prompt_pid = pid
                        if result.get('setupState') not in ('needs-developer-mode', 'submitted'):
                            self._attempt_state(cancel, result.get('setupState', 'failed'), result.get('reason', '请在 Claude 中确认开发者模式'))
                            return
                    self._attempt_state(cancel, 'needs-developer-mode',
                        '请确认 Claude 的开发者模式提示，完成后重新点击初始化连接' if sys.platform == 'win32'
                        else '请确认 Claude 的开发者模式提示，完成后会继续连接')
                    if sys.platform == 'win32':
                        return
                    cancel.wait(3)
                    continue
                if not self._attempt_state(cancel, 'connecting', '正在连接 Claude，请暂时保持 Console 焦点，按 Esc 可取消'):
                    return
                with self.setup_lock:
                    if cancel.is_set(): return
                    first_owner_without_token = (sys.platform == 'win32' and foreground and
                                                 not restart_requested and not existing_only and
                                                 self.desktop is None and not (self.directory/'connection.json').exists())
                    if self.desktop or existing_only:
                        self._assert_reconnect_idle()
                        self.reconnecting = True
                        if existing_only and self.desktop and self.desktop.stopped:
                            # Old cached heartbeats cannot prove a stopped
                            # connector resumed. Require a newly generated reply.
                            self.desktop.resume_after = time.time()
                            self.desktop.write({'generation': self.desktop.generation, 'seq': self.desktop.seq, 'type': 'idle'})
                            self.desktop.stopped = False
                    prepared = self.prepare(reset=self.desktop is not None and not existing_only,
                                            foreground=foreground)
                # A first owner with a new token has no earlier renderer to
                # follow this generation before native Console setup.
                if not first_owner_without_token:
                    for _ in range(5):
                        if self.desktop.connected or cancel.wait(.2): break
                if cancel.is_set(): return
                if self.desktop.connected and not force_console: continue
                if force_console:
                    # A heartbeat did not satisfy the explicit RPC health probe.
                    # Require a post-injection signed receipt, retaining the owner
                    # generation and never replaying an unconfirmed operation.
                    self.desktop.resume_after = time.time()
                result = native_action('connect', pid=pid, executable=executable, script=prepared['consolePath'],
                                       cancel_path=cancel_path, cancelled=cancel)
                if result.get('setupState') != 'submitted':
                    if result.get('setupState') in DESKTOP_WAIT_STATES:
                        if sys.platform == 'win32':
                            self._attempt_state(cancel, result['setupState'], result.get('reason', 'Claude 连接未就绪'))
                            return
                        if self._await_desktop(result, cancel): continue
                        return
                    self._setup_state('needs-retry', result.get('reason', 'Claude 自动连接未完成，请点击连接重试'))
                    return
                deadline = time.monotonic() + (8 if sys.platform == 'win32' else 18)
                inspect_at = time.monotonic() + 2
                while not cancel.is_set() and time.monotonic() < deadline:
                    if self.desktop.connected:
                        if force_console:
                            try:
                                self.check_connection(_reconnect_probe=True)
                            except BridgeUnavailable:
                                self._attempt_state(cancel, 'needs-retry',
                                    'Claude 桌面连接暂未响应，请检查电脑端状态后重试；未重启客户端')
                                return
                        self.connection_probe_failed = False
                        # The signed renderer receipt (and required read probe)
                        # makes the mailbox usable. Closing DevTools is separate
                        # UI cleanup and must not keep normal calls blocked.
                        with self.setup_lock:
                            if not self._attempt_state(cancel, 'connected', '桌面连接可用',
                                                       consoleCleanupPending=True):
                                return
                            self.reconnecting = False
                        try:
                            cleanup = native_action('close-devtools', pid=pid, executable=executable, cancelled=cancel)
                            pending = cleanup.get('setupState') not in ('connected', 'submitted')
                        except Exception:
                            pending = True
                        self._attempt_state(cancel, 'connected', 'Claude 已连接；开发者工具未自动关闭，请手动关闭' if pending else '桌面连接可用',
                                          consoleCleanupPending=pending)
                        return
                    if time.monotonic() >= inspect_at:
                        inspection = native_action('inspect-error', pid=pid, executable=executable,
                                                   script=prepared.get('inspectionMarker'), cancelled=cancel)
                        if inspection.get('setupState') == 'owner-conflict':
                            self._attempt_state(cancel, 'owner-conflict', inspection['reason'])
                            return
                        inspect_at = time.monotonic() + 3
                    cancel.wait(.25)
                else:
                    if not cancel.is_set():
                        result = native_action('inspect-error', pid=pid, executable=executable,
                                               script=prepared.get('inspectionMarker'), cancelled=cancel)
                        if result.get('setupState') in DESKTOP_WAIT_STATES:
                            if sys.platform == 'win32':
                                self._attempt_state(cancel, result['setupState'], result.get('reason', 'Claude 连接未就绪'))
                                return
                            if self._await_desktop(result, cancel): continue
                            return
                        self._setup_state(result.get('setupState') if result.get('setupState') in ('needs-trust', 'owner-conflict') else 'failed',
                                          result.get('reason') if result.get('setupState') in ('needs-trust', 'owner-conflict')
                                          else '未收到 Claude 连接确认，请检查登录和目录信任后重试')
                    return
        except Exception as exc:
            if not cancel.is_set():
                self._attempt_state(cancel, exc.setup_state if isinstance(exc, DesktopUnavailable) else 'failed',
                                    str(exc) if isinstance(exc, ValueError) else 'Claude 自动连接未完成，请重试')
        finally:
            with self.setup_lock:
                self.reconnecting = False
            if cancel.is_set():
                self._attempt_state(cancel, 'cancelled', '已取消 Claude 连接', allow_cancelled=True)

    def cancel(self, persist=True):
        with self.setup_lock:
            self.setup_cancel.set()
            if self.directory.exists():
                (self.directory/'cancel-native-connection').touch(mode=0o600)
            if self.desktop:
                self.desktop.close()
            self._setup_state('cancelled', '已取消 Claude 连接')
            if persist and self.discovery:
                self.discovery['autoConnect'] = False
                private_json(self.directory/'discovery.json', self.discovery)
            return self.status()

    def status(self):
        connected = bool(self.desktop and self.desktop.connected and not self.setup_cancel.is_set()
                         and not self.connection_probe_failed)
        result = {**self.discovery, 'connected': connected, 'configured': connected,
                  'capabilities': self.desktop.capabilities if self.desktop else {}}
        if connected:
            result.update(setupState='connected', reason=self.discovery.get('reason') if result.get('consoleCleanupPending') else '桌面连接可用')
        elif self.discovery.get('setupState') == 'connected':
            result.update(setupState='needs-retry', reason='Claude 连接已中断，请点击连接重试')
        elif not self.discovery:
            result.update(setupState='not-scanned', reason='请扫描本机客户端')
        if (not connected and self.desktop and not self.setup_cancel.is_set()
                and result.get('setupState') in ('needs-initialization', 'needs-retry')):
            revision = getattr(self.desktop, 'live_revision', None)
            if type(revision) is int and revision < CONNECTOR_REVISION:
                result.update(setupState='needs-initialization', componentUpdate={'state': 'initialization'},
                              reason='接入组件待更新，请初始化连接')
        result.update(self.cli.status())
        result['localCliAvailable'] = result['cliAvailable']
        result['cliAvailable'] = result['cliAvailable'] or self.remote_cli.available()
        return result

    def _transcript_roots(self):
        roots = []
        try:
            profile = self.cli.profile_resolver() if self.cli else None
        except Exception:
            # 读取记录是只读快路径，任何配置异常都不该拖垮 detail；退回 Desktop 通道。
            profile = None
        if profile and profile.get('directory'):
            roots.append(Path(profile['directory']))
        home = Path.home() / '.claude'
        if home not in roots:
            roots.append(home)
        return roots

    @staticmethod
    def _safe_transcript_path(path, roots):
        """Only accept a regular JSONL directly under <profile>/projects/<dir>/."""
        path = Path(path)
        try:
            if path.is_symlink() or path.parent.is_symlink() or not path.is_file():
                return None
            resolved = path.resolve(strict=True)
        except OSError:
            return None
        for root in roots:
            try:
                projects = (root / 'projects').resolve(strict=True)
            except OSError:
                continue
            try:
                relative = resolved.relative_to(projects)
            except ValueError:
                continue
            if len(relative.parts) == 2 and relative.parts[1] == path.name:
                return path
        return None

    def _desktop_transcript(self, native):
        """Desktop 的 code 会话背后就是 Claude Code 的 JSONL，直接读它。

        Desktop 的 getTranscript 要走渲染进程的文件信箱：整段转写序列化、落盘、
        再由网关读回，实测 1–3 秒。同一份 JSONL 用反向分页读只要 1 毫秒左右。
        找不到记录（新会话还没落盘、数据目录不认识）就返回 None，调用方退回原通道。
        """
        roots = self._transcript_roots()
        cached = self.desktop_records.get(native)
        if cached is not None:
            cached = self._safe_transcript_path(cached, roots)
            if cached is None:
                self.desktop_records.pop(native, None)
                self.desktop_record_links.pop(native, None)
            else:
                self.desktop_records[native] = cached
        link = self.desktop_record_links.get(native)
        meta_path = link.get('meta') if isinstance(link, dict) else None
        cli = link.get('cli') if isinstance(link, dict) else None
        stamp = link.get('stamp') if isinstance(link, dict) else None
        if meta_path and cli and cached is not None and cached.stem == cli:
            # Claude Code 压缩（compaction）后会换 cliSessionId 并更新 Desktop 元数据。
            # 只有元数据文件没变时缓存才可信；否则重新解析并跟随新的 JSONL。
            try:
                current = Path(meta_path).stat()
                current_stamp = (current.st_ino, current.st_size, current.st_mtime_ns, current.st_ctime_ns)
            except OSError:
                current_stamp = None
            if current_stamp is not None and current_stamp == stamp:
                return cached
        try:
            meta_path = metadata_record_path(self.discovery.get('dataHome'), 'code', native)
        except (OSError, ValueError):
            meta_path = None
        if not meta_path:
            return cached
        try:
            current = Path(meta_path).stat()
            stamp = (current.st_ino, current.st_size, current.st_mtime_ns, current.st_ctime_ns)
            meta = json.loads(Path(meta_path).read_text(encoding='utf-8'))
        except (OSError, ValueError):
            return cached
        cli = meta.get('cliSessionId') if isinstance(meta, dict) else None
        if not isinstance(cli, str) or not re.fullmatch(r'[A-Za-z0-9_-]{1,200}', cli):
            return cached
        if cached is not None and cached.stem == cli:
            self.desktop_record_links[native] = {'meta': meta_path, 'stamp': stamp, 'cli': cli}
            return cached
        for root in roots:
            projects = root / 'projects'
            if not projects.is_dir() or projects.is_symlink():
                continue
            try:
                entries = sorted(projects.iterdir())
            except OSError:
                continue
            for project in entries:
                if not project.is_dir() or project.is_symlink():
                    continue
                candidate = self._safe_transcript_path(project / (cli + '.jsonl'), [root])
                if candidate is not None:
                    self.desktop_records[native] = candidate
                    self.desktop_record_links[native] = {'meta': meta_path, 'stamp': stamp, 'cli': cli}
                    return candidate
        if cached is not None:
            # 新 JSONL 可能还没落盘，先继续给旧记录，但不更新 link，下次调用再查。
            return cached
        return None

    @staticmethod
    def _local_cursor(value, sid):
        try:
            cursor = json.loads(base64.urlsafe_b64decode(value + '=' * (-len(value) % 4)))
        except (ValueError, TypeError):
            return False
        return isinstance(cursor, list) and len(cursor) == 3 and cursor[0] == sid

    @staticmethod
    def _local_cursor_native_before(path, sid, value):
        """Find the Desktop-native boundary UUID for an older local page.

        The cursor offset only means something in the exact file version that
        produced it. Replacement, rollback or compaction changes the file stamp;
        translating the stale offset would mix two different histories.
        """
        try:
            cursor = json.loads(base64.urlsafe_b64decode(value + '=' * (-len(value) % 4)))
            if not (isinstance(cursor, list) and len(cursor) == 3 and cursor[0] == sid):
                return None
            stamp = file_stamp(path)
            if cursor[1] != stamp:
                return None
            offset = cursor[2]
            if type(offset) is not int or not 0 <= offset < stamp[2]:
                return None
            with Path(path).open('rb') as stream:
                stream.seek(offset)
                line = stream.readline(32 * 1024 * 1024 + 1)
            if not line or len(line) > 32 * 1024 * 1024:
                return None
            event = json.loads(line)
            if not isinstance(event, dict):
                return None
            message = event.get('message') if isinstance(event.get('message'), dict) else event
            identifier = event.get('uuid') or message.get('id')
            return identifier if isinstance(identifier, str) and identifier else None
        except (OSError, ValueError, TypeError, UnicodeError):
            return None

    @staticmethod
    def _normalize_tool_results(events):
        """Copy native top-level toolUseResult output into the content block."""
        normalized = []
        for event in events:
            if not isinstance(event, dict) or not isinstance(event.get('toolUseResult'), dict):
                normalized.append(event)
                continue
            result = event['toolUseResult']
            detail = '\n'.join(result[key] for key in ('stdout', 'stderr', 'output', 'content')
                                if isinstance(result.get(key), str) and result[key])
            if not detail:
                normalized.append(event)
                continue
            message = event.get('message') if isinstance(event.get('message'), dict) else event
            content = message.get('content')
            if isinstance(content, str):
                blocks = [{'type': 'text', 'text': content}]
            elif isinstance(content, list):
                blocks = [dict(block) if isinstance(block, dict) else block for block in content]
            else:
                blocks = []
            tool = next((block for block in blocks
                         if isinstance(block, dict) and block.get('type') == 'tool_result'), None)
            if tool is not None:
                if not tool.get('content') or (isinstance(tool.get('content'), list) and not tool['content']):
                    tool['content'] = detail
            else:
                blocks.append({'type': 'tool_result', 'content': detail})
            if isinstance(event.get('message'), dict):
                event = {**event, 'message': {**message, 'content': blocks}}
            else:
                event = {**event, 'content': blocks}
            normalized.append(event)
        return normalized

    async def _desktop_terminal_events(self, kind, native):
        """Read only live SDK root results; never use them as display messages.

        Return None when the terminal source cannot be read so callers can tell
        an unavailable receipt source from an authoritative empty result.
        """
        if 'mobileTerminal' not in self.desktop.capabilities.get(kind, []):
            return []
        try:
            return model.rows(await self.desktop.call(kind, 'mobileTerminal', native))
        except Exception:
            # 转写正文仍可读；终端回执拿不到时不要拖垮详情请求，但不能伪装成空结果。
            return None

    def _desktop_page(self, sid, native, limit, before):
        path = self._desktop_transcript(native)
        if path is None:
            return None
        if before is not None and not self._local_cursor(before, sid):
            return None  # 旧版 Desktop 游标，交给原通道
        try:
            events, cursor, has_more = history_page(path, sid, before, limit)
            stat = path.stat()
        except ValueError:
            if before is not None:
                native_before = self._local_cursor_native_before(path, sid, before)
                if native_before is not None:
                    return {'fallbackBefore': native_before}
                raise
            return None
        except OSError:
            return None
        return {'events': events, 'cursor': cursor, 'hasMore': has_more, 'mtime': stat.st_mtime,
                'revision': [stat.st_size, stat.st_mtime_ns]}

    def _context_usage_path(self):
        return self.directory / 'context-usage.json'

    def _load_context_usage(self):
        """恢复上次运行测到的上下文容量；读数只跟会话相连，重启后仍适用。"""
        try:
            stored = json.loads(self._context_usage_path().read_text(encoding='utf-8'))
        except (OSError, ValueError):
            return
        if not isinstance(stored, dict):
            return
        for key, entry in stored.items():
            if not isinstance(key, str) or not isinstance(entry, dict):
                continue
            kind, _, native = key.partition(':')
            usage = entry.get('usage')
            if (not native or not isinstance(usage, dict)
                    or type(usage.get('usedTokens')) not in (int, float)
                    or type(usage.get('contextWindow')) not in (int, float)):
                continue
            revision = entry.get('revision')
            if not (isinstance(revision, list) and len(revision) == 2
                    and all(type(value) is int for value in revision)):
                revision = None
            self.context_cache[(kind, native)] = {
                'updated_at': entry.get('updated_at'), 'revision': revision, 'at': -1e9,
                'usage': {'usedTokens': int(usage['usedTokens']), 'contextWindow': int(usage['contextWindow'])}}

    def _save_context_usage(self):
        stored = {f'{kind}:{native}': {'updated_at': entry['updated_at'],
                                       **({'revision': entry['revision']} if entry.get('revision') is not None else {}),
                                       'usage': entry['usage']}
                  for (kind, native), entry in self.context_cache.items() if entry['usage'] is not None}
        if not stored:
            return
        try:
            private_json(self._context_usage_path(), stored)
        except OSError:
            pass

    def _cached_context_usage(self, kind, native, row=None, fast=None):
        """最近一次测到的上下文用量（含容量）；原生会话或转写变化后不再复用。"""
        entry = self.context_cache.get((kind, native))
        if not entry or entry['usage'] is None:
            return None
        if row is not None:
            updated = row.get('updatedAt')
            saved = entry.get('updated_at')
            if (type(updated) in (int, float) and updated > 0
                    and (type(saved) not in (int, float) or saved < updated)):
                return None
        if (fast is not None and entry.get('revision') is not None
                and fast.get('revision') is not None and entry['revision'] != fast['revision']):
            return None
        return dict(entry['usage'])

    def _refresh_context_usage(self, kind, native, updated_at, revision=None):
        """会话运行中后台向 Desktop 补一次上下文容量。

        详情快路径本身不等这次往返；补取在后台排队等文件桥，只在会话
        运行或刚写入转写时触发，不会把整份会话列表排成超时队列。
        """
        key = (kind, native)
        if self.loop is None or key in self.context_refresh:
            return
        desktop = self.desktop
        if desktop is None or not desktop.connected:
            return
        entry = self.context_cache.get(key)
        if entry is not None and time.monotonic() - entry['at'] < CONTEXT_USAGE_MIN_INTERVAL:
            return
        self.context_refresh.add(key)
        try:
            self.loop.create_task(self._fetch_context_usage(kind, native, updated_at, revision, key))
        except RuntimeError:
            self.context_refresh.discard(key)

    async def _fetch_context_usage(self, kind, native, updated_at, revision, key):
        usage = None
        try:
            methods = self.desktop.capabilities.get(kind, []) if self.desktop is not None else []
            for method in ('getContextUsageSummary', 'getContextUsage'):
                if method not in methods:
                    continue
                try:
                    value = await self.desktop.call(kind, method, native, timeout=CONTEXT_USAGE_TIMEOUT)
                except Exception:
                    continue
                if (isinstance(value, dict) and type(value.get('usedTokens')) in (int, float)
                        and type(value.get('contextWindow')) in (int, float)
                        and value['usedTokens'] >= 0 and value['contextWindow'] > 0):
                    usage = {'usedTokens': int(value['usedTokens']), 'contextWindow': int(value['contextWindow'])}
                    break
        except Exception:
            usage = None
        finally:
            if usage is not None:
                self.context_cache[key] = {'updated_at': updated_at, 'revision': revision,
                                           'usage': usage, 'at': time.monotonic()}
                self._save_context_usage()
            elif key in self.context_cache:
                # 临时失败或会话转入空闲不抹掉上次读数；只推迟下一次重试。
                self.context_cache[key]['at'] = time.monotonic()
            else:
                self.context_cache[key] = {'updated_at': updated_at, 'revision': revision,
                                           'usage': None, 'at': time.monotonic()}
            self.context_refresh.discard(key)
        if len(self.context_cache) > CONTEXT_USAGE_MAX_ENTRIES:
            for stale, _ in sorted(self.context_cache.items(),
                                   key=lambda item: (item[1]['usage'] is not None, item[1]['at']))[:64]:
                self.context_cache.pop(stale, None)

    async def listing(self):
        rows = []; coverage = {'code': False, 'cowork': False}
        batch = (await self.desktop.call('code', 'mobileList')
                 if 'mobileList' in self.desktop.capabilities.get('code', []) else None)
        for kind in ('code', 'cowork'):
            if 'getAll' in self.desktop.capabilities.get(kind, []):
                raw = batch[kind] if batch is not None else await self.desktop.call(kind, 'getAll')
                rows.extend({**model.session(kind, row), 'capabilities': self.session_capabilities(kind)} for row in model.rows(raw))
                coverage[kind] = True
        self.index = {row['id']: row for row in rows}
        self.index_at = time.monotonic()
        return {'connected': True, 'sessions': rows, 'coverage': coverage, 'complete': all(coverage.values())}

    def desktop_listing(self):
        """Read Desktop sessions without scanning Claude Code CLI history."""
        if self.loop is None or self.desktop is None or not self.desktop.connected or self.setup_cancel.is_set():
            raise BridgeUnavailable('Claude Desktop 未连接')
        future = self._submit_call(lambda: self.listing())
        try:
            return future.result(timeout=100)
        finally:
            if future.done():
                with self.setup_lock:
                    self.pending_calls.discard(future)

    def session_capabilities(self, kind):
        methods = self.desktop.capabilities.get(kind, [])
        return {'models': 'setModel' in methods, 'effort': 'setEffort' in methods,
                'manualModels': 'setModel' in methods, 'manualEffort': 'setEffort' in methods,
                'permissions': 'setPermissionMode' in methods, 'attachments': 'sendMessage' in methods,
                'skills': 'getSupportedCommands' in methods, 'multiSkills': False,
                'queue': kind == 'code', 'steer': kind == 'code',
                'fork': kind == 'code' and 'mobileFork' in methods,
                'rename': 'mobileRename' in methods,
                'archive': kind == 'code' and 'mobileArchive' in methods,
                'unarchive': kind == 'code' and 'mobileArchive' in methods,
                'compact': all(method in methods for method in ('getSupportedCommands', 'getSession', 'sendMessage')),
                'contextUsage': any(method in methods for method in ('getContextUsageSummary', 'getContextUsage'))}

    def cli_projects(self, include_remote=True):
        projects = []
        profile = self.cli.profile_resolver()
        if profile and self.cli._ready(profile):
            self.cli.listing()
            with self.cli.lock:
                cwds = {row['cwd'] for row in self.cli.index.values()
                        if row['origin'] == profile['origin']}
            if self.hosts is not None:
                cwds.update(row['cwd'] for row in self.hosts.projects() if row['host'] == 'local')
            for cwd in sorted(cwds):
                if Path(cwd).is_dir():
                    projects.append({'key': model.gateway_id('cli:project:'+profile['origin'], cwd),
                                     'name': Path(cwd).name+' · Claude Code', 'cwd': cwd,
                                     'surface': 'cli', 'host': 'local', 'origin': profile['origin'],
                                     'createRequiresMessage': True})
        if include_remote:
            projects.extend(self.remote_cli.projects())
        return projects

    def project_environments(self, host_id=None):
        rows = []
        if host_id in (None, 'local') and self.status()['connected'] and self.desktop:
            for kind in ('code', 'cowork'):
                if 'start' in self.desktop.capabilities.get(kind, []):
                    rows.append({'surface': kind, 'host': 'local', 'hostLabel': '此电脑',
                        'name': 'Claude Desktop · '+kind,
                        'scope': self.discovery.get('dataHome') or str(self.directory),
                        'createRequiresMessage': True})
        profile = self.cli.profile_resolver() if host_id in (None, 'local') else None
        if profile and self.cli._ready(profile):
            account_identity = project_account_identity(profile)
            rows.append({'surface': 'cli', 'host': 'local', 'hostLabel': '此电脑',
                'name': 'Claude Code · 此电脑', 'scope': profile['origin']+'|'+account_identity,
                'origin': profile['origin'], 'accountFingerprint': account_identity,
                'createRequiresMessage': True})
        if host_id != 'local':
            rows.extend(self.remote_cli.project_environments(**({'host_id': host_id} if host_id is not None else {})))
        return rows

    def create_cli(self, project, body):
        message = body.get('firstMessage', body.get('text', ''))
        if not isinstance(message, str) or not message.strip() or len(message) > 100000:
            raise ValueError('请输入首条消息，Claude 将创建会话并发送此消息')
        selection = {key: body[key] for key in ('model', 'effort', 'manualModel', 'manualEffort') if key in body}
        options = {'selection': selection} if selection else {}
        if project['host'] == 'local':
            if project.get('directoryIdentity'):
                return self.cli.create(project['cwd'], project['origin'], message, project['directoryIdentity'],
                                       project.get('accountFingerprint'), **options)
            return self.cli.create(project['cwd'], project['origin'], message, **options)
        return self.remote_cli.create(project['host'], project['alias'], project['origin'],
                                      project['cwd'], message, project.get('directoryIdentity'), **options)

    async def _start_desktop_project(self, project, options):
        try:
            value = await self.desktop.call(project['surface'], 'start', options)
        except BridgeUnavailable as exc:
            # Only a native workspace-trust rejection is a known blocked start.
            # A disconnect or timeout keeps the usual uncertain write outcome.
            if project['surface'] != 'code' or not workspace_trust_rejection(str(exc)):
                raise
            return {'status': 'blocked', 'code': 'workspace-trust-required',
                    'workspace': project['cwd'],
                    'canConfirmTrust': 'mobileProjectTrust' in self.desktop.capabilities.get('code', []),
                    'message': '请先在 Claude Desktop 的 Code 页面打开此目录并确认“信任工作区”，再返回重试。首条消息已保留。'}
        return {'status': 'ready', 'result': {'id': model.gateway_id(project['surface'], value['sessionId'])}}

    async def dispatch(self, action, sid, body):
        if action == 'project-trust':
            project = body['directoryProject']
            if (project['surface'] != 'code' or project['host'] != 'local' or
                    not self.status()['connected'] or
                    'mobileProjectTrust' not in self.desktop.capabilities.get('code', [])):
                raise BridgeUnavailable('当前客户端不支持远程确认工作区，请在原客户端确认')
            return await self.desktop.call('code', 'mobileProjectTrust', project['cwd'], body['confirmed'])
        if action == 'create' and body.get('directoryProject'):
            project = body['directoryProject']
            if project['surface'] == 'cli':
                return await asyncio.to_thread(self.create_cli, project, body)
            if not self.status()['connected'] or 'start' not in self.desktop.capabilities.get(project['surface'], []):
                raise BridgeUnavailable('Claude 桌面接入已变化，请重新选择项目')
            message = body.get('firstMessage', '')
            if not isinstance(message, str) or not message.strip() or len(message) > 100000:
                raise ValueError('请输入首条消息，Claude 将创建会话并发送此消息')
            options = {'message': message, **({'title': body['title'].strip()} if body.get('title', '').strip() else {}),
                       **{key: body[key] for key in ('model', 'effort') if key in body}}
            if project['surface'] == 'code':
                options.update(cwd=project['cwd'], useWorktree=False)
                if 'title' not in options:
                    options['generateTitleViaCli'] = True
            else:
                options['userSelectedFolders'] = [project['cwd']]
            return await self._start_desktop_project(project, options)
        if action == 'list':
            cli = await asyncio.to_thread(self.cli.listing)
            remote = await asyncio.to_thread(self.remote_cli.listing)
            if self.status()['connected']:
                desktop = await self.listing()
                return {'connected': True, 'sessions': desktop['sessions'] + cli['sessions'] + remote['sessions'],
                        'coverage': {**desktop['coverage'], 'cli': cli['connected']},
                        'complete': desktop['complete'] and cli.get('complete', True) and remote['complete']}
            return {'connected': cli['connected'] or remote['connected'], 'sessions': cli['sessions'] + remote['sessions'],
                    'coverage': {'code': False, 'cowork': False, 'cli': cli['connected']},
                    'complete': (cli['connected'] or remote['connected']) and cli.get('complete', True) and remote['complete']}
        if action == 'resume':
            if await asyncio.to_thread(self.remote_cli.contains, sid):
                return await asyncio.to_thread(self.remote_cli.call, action, sid, body)
            return await asyncio.to_thread(self.cli.call, action, sid, body)
        if sid and sid not in self.index and await asyncio.to_thread(self.remote_cli.contains, sid):
            return await asyncio.to_thread(self.remote_cli.call, action, sid, body)
        if sid and sid not in self.index and await asyncio.to_thread(self.cli.contains, sid):
            return await asyncio.to_thread(self.cli.call, action, sid, body)
        if action == 'projects' or (action == 'create' and not str(body.get('projectKey', '')).startswith(('code:', 'cowork:'))):
            cli_projects = await asyncio.to_thread(self.cli_projects, action == 'projects')
            if action == 'create':
                selected = next((row for row in cli_projects if row['key'] == body.get('projectKey')), None)
                if selected is None:
                    remote_projects = await asyncio.to_thread(self.remote_cli.projects)
                    selected = next((row for row in remote_projects if row['key'] == body.get('projectKey')), None)
                if selected:
                    return await asyncio.to_thread(self.create_cli, selected, body)
            elif not self.status()['connected']:
                return {'projects': [{key: value for key, value in row.items()
                                      if key not in ('origin', 'alias')} for row in cli_projects],
                        'createRequiresMessage': True}
        if not self.status()['connected']:
            raise BridgeUnavailable(self.status()['reason'])
        if action == 'account':
            return await self.desktop.call('code', 'mobileAccount')
        if action in ('projects', 'create'):
            rows = (await self.listing())['sessions']
            projects = {}
            for row in rows:
                kind = row['backend']
                roots = row['folders'] if kind == 'cowork' else [row['cwd']]
                if not roots or not roots[0] or 'start' not in self.desktop.capabilities.get(kind, []):
                    continue
                root = roots[0]; key = kind+':'+root
                projects[key] = {'key': key, 'cwd': root, 'folders': roots, 'surface': kind,
                                 'name': Path(root).name+' · '+kind, 'createRequiresMessage': True}
            if action == 'projects':
                public_cli = [{key: value for key, value in row.items()
                               if key not in ('origin', 'alias')} for row in cli_projects]
                return {'projects': list(projects.values()) + public_cli, 'createRequiresMessage': True}
            project = projects.get(body.get('projectKey'))
            if not project:
                raise ValueError('请选择桌面已有项目')
            message = body.get('firstMessage', body.get('text', ''))
            if not isinstance(message, str) or not message.strip() or len(message) > 100000:
                raise ValueError('请输入首条消息，Claude 将创建会话并发送此消息')
            options = {'message': message, **({'title': body['title'].strip()} if body.get('title', '').strip() else {}),
                       **{key: body[key] for key in ('model', 'effort') if key in body}}
            if project['surface'] == 'code':
                options.update(cwd=project['cwd'], useWorktree=False)
                if 'title' not in options:
                    options['generateTitleViaCli'] = True
            else:
                options['userSelectedFolders'] = project['folders']
            return await self._start_desktop_project(project, options)
        if sid not in self.index:
            await self.listing()
        saved = self.index.get(sid)
        if not saved:
            raise ValueError('找不到 Claude 会话')
        kind, native = saved['backend'], saved['nativeId']
        if action in ('record-location', 'watch-activity'):
            fresh = model.session(kind, await self.desktop.call(kind, 'getSession', native))
            if fresh['id'] != sid:
                raise BridgeUnavailable('Claude 会话身份已变化，请刷新后重试')
            if action == 'watch-activity':
                return {'status': fresh['status'], 'requests': bool(fresh.get('requests'))}
            return {'path': await asyncio.to_thread(metadata_record_path, self.discovery.get('dataHome'), kind, native)}
        if action == 'image':
            if 'mobileImage' not in self.desktop.capabilities.get(kind, []):
                raise ValueError('请更新 Claude 接入后预览历史图片')
            return await self.desktop.call(kind, 'mobileImage', native, body.get('source'))
        if action == 'rename':
            if not self.session_capabilities(kind)['rename']:
                raise ValueError('当前 Claude 接入未提供已确认的原生改名接口')
            title = body.get('title')
            if not isinstance(title, str) or not 1 <= len(title.strip()) <= 120 or re.search(r'[\x00-\x1f\x7f]', title):
                raise ValueError('标题为 1–120 字，不能包含控制字符')
            reply = await self.desktop.call(kind, 'mobileRename', native, {'title': title.strip()})
            if reply.get('status') != 'confirmed' or reply.get('result') != {'id': native, 'title': title.strip()}:
                raise BridgeUnavailable('改名结果待核对，请检查原客户端；不会重复提交')
            return {**reply, 'result': {'id': sid, 'title': title.strip()}}
        if action in ('archive-state', 'archive'):
            if kind != 'code' or not self.session_capabilities(kind)['archive']:
                raise ValueError('当前接入尚未确认原生归档和恢复能力')
            state = await self.desktop.call(kind, 'mobileArchiveState', native)
            session = model.session(kind, state['session'])
            if session['id'] != sid:
                raise BridgeUnavailable('桌面返回的归档目标标识不一致')
            result = {**session, '_archiveFlags': state['archiveFlags'], 'archiveSafe': state.get('archiveSafe') is True,
                      'capabilities': self.session_capabilities(kind)}
            if action == 'archive-state':
                return result
            if getattr(self.desktop, 'unconfirmed_mutations', None):
                raise ArchiveNotSent('Claude 有待核对的原生写入，请先在原客户端处理')
            options = {'archived': body['archived']}
            if body.get('disconnect') is True:
                options['disconnect'] = True
            reply = await self.desktop.call(kind, 'mobileArchive', native, options)
            if reply.get('archiveNotSent') is True:
                raise ArchiveNotSent(reply['message'])
            return {'status': 'accepted'}
        history_limit = body.get('historyLimit', 40)
        if action == 'detail' and (type(history_limit) is not int or not 1 <= history_limit <= 100):
            raise ValueError('历史页大小无效')
        history_before = body.get('historyBefore')
        native_before = None
        if action == 'detail' and history_before is not None:
            try:
                encoded = history_before.removeprefix('claude.')
                cursor = json.loads(base64.urlsafe_b64decode(encoded + '=' * (-len(encoded) % 4)))
                if not history_before.startswith('claude.') or cursor['sid'] != sid or cursor['kind'] != kind:
                    raise ValueError()
                native_before = cursor['uuid']
                if not isinstance(native_before, str) or not native_before:
                    raise ValueError()
            except (AttributeError, KeyError, ValueError, TypeError):
                raise ValueError('历史游标无效') from None
        methods = self.desktop.capabilities.get(kind, [])
        paged = (kind == 'code' and 'mobileHistory' in methods or
                 'mobileTranscriptWindow' in methods and ('historyLimit' in body or history_before is not None))
        if action == 'detail' and native_before is not None and not paged:
            raise ValueError('当前 Claude 接入不支持历史分页')
        fresh = body.get('fresh') is True
        # 本地快路径：转写直接读 Claude Code 的 JSONL，只向 Desktop 要实时状态。
        # 没有原生终端回执来源（旧版注入连接器）时不走快路径，避免丢掉完成回执。
        fast_source = kind == 'code' and 'mobileHistory' in methods and 'mobileTerminal' in methods
        fast = (await asyncio.to_thread(self._desktop_page, sid, native, history_limit, native_before)
                if action == 'detail' and fast_source else None)
        if fast is not None and 'fallbackBefore' in fast:
            # 本地旧页超出扫描预算时改用 Desktop 原生分页，游标换成它认识的 uuid。
            native_before = fast['fallbackBefore']
            fast = None
        detail = None
        source = None
        if fast is None:
            if action == 'detail' and 'mobileDetail' in methods:
                options = {'historyLimit': history_limit, 'historyBefore': native_before} if paged else None
                detail = await _history_detail(self.desktop, kind, native, options)
            source = detail['session'] if detail is not None else await self.desktop.call(kind, 'getSession', native)
            row = model.session(kind, source)
        else:
            # 列表每 2–5 秒轮询一次，index 里的实时状态足够新；detail 不再单独等
            # 一次 Desktop 往返（实测 1.7–2.5 秒）。索引过期或状态不可知才回退。
            cached = self.index.get(sid) if not fresh and time.monotonic() - self.index_at <= 8 else None
            if cached is not None and cached.get('runtimeKnown') and not cached.get('archived'):
                row = dict(cached)
            else:
                source = await self.desktop.call(kind, 'getSession', native)
                row = model.session(kind, source)
        if row['id'] != sid:
            raise BridgeUnavailable('桌面返回的会话标识不一致')
        if action == 'detail':
            terminal_events = []
            if fast is not None and native_before is None:
                # SDK root result 只存在于 Desktop 的实时转写，不落 JSONL；
                # 单独作为只读终端事件源合并进 turns，不参与消息投影。
                terminal_events = await self._desktop_terminal_events(kind, native)
            if fast is not None:
                raw = self._normalize_tool_results(fast['events'])
                context = context_fields(raw)
                # JSONL 只有最近一次请求的输入量，没有上下文容量；UI 需要容量
                # 才能算占比。Desktop 的 getContextUsageSummary 才有容量，
                # 由后台任务补齐并缓存，详情本身不多等一次桥接往返。
                native_usage = self._cached_context_usage(kind, native, row, fast)
                row['contextUsage'] = native_usage or context['contextUsage']
                usage_status = 'available' if native_usage is not None else context['contextUsageStatus']
                # 列表索引里 status 可能滞后；转写刚被写入同样说明会话在运行。
                recent = (type(fast.get('mtime')) in (int, float)
                          and time.time() - fast['mtime'] <= CONTEXT_USAGE_ACTIVITY_WINDOW)
                if (native_before is None and (row.get('status') == 'active' or recent)
                        and self.session_capabilities(kind)['contextUsage']):
                    self._refresh_context_usage(kind, native, row.get('updatedAt'), fast.get('revision'))
                before = fast['cursor'] if fast['hasMore'] else None
                has_more = bool(fast['hasMore'])
            else:
                raw = detail['transcript'] if detail is not None else await self.desktop.call(kind, 'getTranscript', native)
                row['contextUsage'] = detail.get('contextUsage') if detail is not None else None
                usage_status = detail.get('contextUsageStatus') if detail is not None else None
                history = detail.get('history', {}) if detail is not None else {}
                before = history.get('before')
                has_more = bool(history.get('hasMore'))
            row['contextUsageStatus'] = (usage_status if usage_status in ('available', 'unavailable', 'unsupported') else
                                         'available' if row['contextUsage'] is not None else
                                         'unavailable' if self.session_capabilities(kind)['contextUsage'] else 'unsupported')
            # Transcript request counters describe the last prompt, not the
            # current context after compaction/replacement. Keep them separate
            # when Desktop cannot provide its current context summary.
            # 与下文 model.transcript(raw) 一致，先经 model.rows(raw) 拆包响应：
            # 若跳过拆包，{'messages': [...]} 等容器字典会被当成键名遍历导致读数静默丢失，
            # 而 None 会直接抛出 TypeError（HTTP 500），而非适配器统一的“不支持的数据结构”错误。
            row['lastPromptContextUsage'] = context_fields(model.rows(raw))['contextUsage']
            capabilities = self.session_capabilities(kind)
            capabilities['compactSupported'] = capabilities['compact'] and not row['archived']
            capabilities['compact'] = (capabilities['compactSupported'] and row['runtimeKnown'] and
                                       row['status'] == 'idle' and not row['requests'])
            if row['contextUsage'] is not None:
                capabilities = {**capabilities, 'contextUsage': True}
            if before:
                payload = json.dumps({'sid': sid, 'kind': kind, 'uuid': before}, separators=(',', ':')).encode()
                before = 'claude.' + base64.urlsafe_b64encode(payload).decode().rstrip('=')
            rows = model.rows(raw)
            messages = model.transcript(raw)
            if capabilities['fork']:
                anchors = {event.get('uuid') for event in rows
                           if event.get('type') == 'assistant' and isinstance(event.get('uuid'), str)
                           and not any(event.get(key) for key in ('isSynthetic', 'isMeta', 'isSidechain', 'parent_tool_use_id', 'isCompactSummary'))}
                for message in messages:
                    if message['role'] == 'assistant' and message.get('eventId') in anchors:
                        message['forkMessageId'] = message['eventId']
            return {'connected': True, 'session': row, 'messages': messages,
                    'turns': None if terminal_events is None else model.turns(rows + terminal_events),
                    'notice': model.transcript_notice(raw),
                    **({'_nativeSuggestion': source['promptSuggestion']}
                       if source is not None and not native_before and source.get('promptSuggestion')
                       and row['runtimeKnown'] else {}),
                    'history': {'before': before, 'hasMore': has_more},
                    'capabilities': capabilities, 'maxRequestBytes': MAX_REQUEST}
        if action == 'fork':
            if not self.session_capabilities(kind)['fork']:
                raise ValueError('当前 Claude 接入未提供原生分支接口')
            value = await self.desktop.call(kind, 'mobileFork', native,
                                            {'id': body['id'], 'messageId': body['messageId']})
            child = value.get('sessionId') if isinstance(value, dict) else None
            if not isinstance(child, str) or not child or child == native:
                raise BridgeUnavailable('Claude 尚未确认分支结果，请在桌面核对')
            return {'status': 'ready', 'result': {'id': model.gateway_id(kind, child)}}
        if action == 'catalog':
            if body.get('section') == 'selection':
                return {'currentModel': row.get('model'), 'currentEffort': row.get('effort')}
            if body.get('section') == 'skills':
                commands = await self.desktop.call(kind, 'getSupportedCommands', {'sessionId': native})
                return {'skills': _skill_catalog({'commands': commands}), 'capabilities': {'skills': True}}
            value = await self.desktop.call(kind, 'mobileCatalog', native)
            if 'skills' in value:
                value['skills'] = _skill_catalog({'commands': value['skills']})
            value.update(currentModel=row.get('model'), currentEffort=row.get('effort'))
            native = self.session_capabilities(kind)
            value['capabilities'] = {**value.get('capabilities', {}), 'models': native['models'],
                                     'manualModels': native['models'], 'manualEffort': native['effort']}
            return value
        if action == 'send':
            # Cowork maps @host paths through its existing selected-folder mounts.
            # Code uses the CLI's quoted @file grammar for whitespace paths.
            references = body.get('resolvedReferences', [])
            if kind == 'cowork' and references:
                mounts = [Path(folder) for folder in row['folders'] if Path(folder).is_absolute()]
                if not all(any(Path(item['path']).is_relative_to(folder) for folder in mounts) for item in references):
                    raise ResumePreflightBlocked('请先在 Cowork 中为此会话选择文件所在的文件夹')
            text = file_mentions(body.get('text', ''), references, quote=kind != 'cowork')
            if body.get('plugins'):
                commands = await self.desktop.call(kind, 'getSupportedCommands', {'sessionId': native})
                text = _skill_message({'commands': commands}, body['plugins'], text)
            images = []
            for image in body.get('resolvedImages', []):
                match = re.fullmatch(r'data:(image/(?:png|jpeg|gif|webp));base64,([A-Za-z0-9+/=]+)', image.get('url', ''))
                if not match:
                    raise ValueError('图片附件格式无效')
                images.append({'mimeType': match[1], 'base64': match[2], **({'filename': image['name']} if isinstance(image.get('name'), str) else {})})
            args = [native, text, images or None]
            if kind == 'code':
                args += [None, None, ('now' if body.get('mode') == 'steer' else 'next') if row['status'] == 'active' else None,
                         None, body.get('id')]
            else:
                if body.get('mode') == 'steer':
                    raise ValueError('Cowork 未提供补充当前任务接口，请使用普通发送')
                args += [None, body.get('id')]
            result = await self.desktop.call(kind, 'sendMessage', *args, timeout=90)
        elif action == 'compact':
            if not self.session_capabilities(kind)['compact'] or row['status'] != 'idle' or not row['runtimeKnown'] or row['requests']:
                raise BridgeUnavailable('请等待原生会话空闲后再压缩上下文')
            commands = await self.desktop.call(kind, 'getSupportedCommands', {'sessionId': native})
            if not isinstance(commands, list) or not _supports_compact({'commands': commands}, desktop_projection=True):
                raise BridgeUnavailable('当前 Claude 会话未提供原生上下文压缩命令')
            fresh = model.session(kind, await self.desktop.call(kind, 'getSession', native))
            if (fresh['id'] != sid or fresh['cwd'] != row['cwd'] or fresh['archived'] or
                    fresh['status'] != 'idle' or not fresh['runtimeKnown'] or fresh['requests']):
                raise BridgeUnavailable('原生会话已变化，尚未提交压缩')
            args = [native, '/compact', None]
            args += [None, None, None, None, body['id']] if kind == 'code' else [None, body['id']]
            result = await self.desktop.call(kind, 'sendMessage', *args, timeout=30)
        elif action == 'stop':
            result = await self.desktop.call(kind, 'interrupt' if kind == 'code' else 'stop', native)
        elif action == 'settings':
            try:
                catalog = {'models': []} if body.get('manualModel') is True else await self.desktop.call(kind, 'mobileCatalog', native)
            except (OSError, ValueError, BridgeUnavailable):
                if not isinstance(body.get('model'), str):
                    raise
                catalog = {'models': []}
            selected = next((m for m in catalog['models'] if m['id'] == body.get('model', row.get('model'))), None)
            identifier = body.get('model', row.get('model'))
            if not isinstance(identifier, str) or not re.fullmatch(r'[^\s\x00-\x1f\x7f]{1,256}', identifier):
                raise ValueError('请输入有效的模型名称')
            if not self.session_capabilities(kind)['models']:
                raise ValueError('当前客户端未提供模型设置接口')
            known = selected is not None
            if selected is None:
                selected = {'id': identifier, 'efforts': []}
            manual_effort = body.get('manualEffort') is True
            if 'effort' in body and (body['effort'] != '' or manual_effort) and not valid_effort(body['effort']):
                raise ValueError('请输入有效的思考强度')
            if known and body.get('effort') and not supports_effort(selected, body['effort'], manual=manual_effort):
                raise ValueError('该模型不支持此思考强度')
            effort = body.get('effort') or (selected.get('defaultEffort') if kind == 'cowork' else None)
            if 'effort' in body and (not self.session_capabilities(kind)['effort'] or kind == 'cowork' and not effort):
                raise ValueError('当前客户端未提供此思考强度设置')
            offered = {item['id'] for item in catalog['models']} if known else set()
            change_model = not model.same_selection(identifier, row.get('model'), offered)
            unconfirmed = '桌面未确认模型设置，请刷新后检查'
            if change_model and _rejected(await self.desktop.call(kind, 'setModel', native, identifier)):
                raise BridgeUnavailable(unconfirmed)
            if 'effort' in body and (change_model or not body['effort'] or effort != row.get('effort')):
                if _rejected(await self.desktop.call(kind, 'setEffort', native, effort)):
                    raise BridgeUnavailable(unconfirmed)
            observed = model.session(kind, await self.desktop.call(kind, 'getSession', native))
            if (observed['id'] != sid or not model.same_selection(identifier, observed.get('model'), offered)
                    or 'effort' in body and observed.get('effort') != effort):
                raise BridgeUnavailable(unconfirmed)
            result = True
        elif action == 'access':
            options = [{'value': mode, 'label': label, 'description': description} for mode, label, description in (
                ('default', '默认权限', '由 Claude 在需要时请求确认'),
                ('acceptEdits', '允许文件编辑', '允许编辑文件，其他操作沿用 Claude 的确认规则'),
                ('plan', '计划模式', '先制定计划，操作权限由 Claude 决定'))] if self.session_capabilities(kind)['permissions'] else []
            if 'mode' in body:
                if body['mode'] not in {option['value'] for option in options}:
                    raise ValueError('请选择当前客户端提供的权限选项')
                accepted = await self.desktop.call(kind, 'setPermissionMode', native, body['mode'])
                observed = model.session(kind, await self.desktop.call(kind, 'getSession', native))
                if accepted is False or observed.get('permissionMode') != body['mode']:
                    raise BridgeUnavailable('Claude 未确认权限设置，请在桌面检查组织策略')
                row = observed
            return {'status': 'accepted', 'mode': row['permissionMode'], 'modes': [option['value'] for option in options], 'options': options}
        elif action == 'respond':
            pending = next((p for p in row['requests'] if p['id'] == body.get('requestId')), None)
            if not pending:
                # 尚未发出任何桌面写入 IPC；使用 ResumePreflightBlocked 避免账本残留 unknown 阻塞归档。
                raise ResumePreflightBlocked('请求已处理或过期')
            decision = {'accept': 'once', 'decline': 'deny'}.get(body.get('decision'))
            if decision is None:
                raise ResumePreflightBlocked('请选择本次允许或拒绝')
            args = [pending['id'], decision]
            if pending['needsInput'] and decision == 'once':
                args.append(model.respond_answers(pending.get('input'), body.get('answers'),
                                                  error_cls=ResumePreflightBlocked))
            result = await self.desktop.call(kind, 'respondToToolPermission', *args)
        else:
            raise ValueError('不支持的 Claude 操作')
        if _rejected(result):
            raise BridgeUnavailable('桌面未接受操作，请检查原会话')
        return {'status': 'accepted'}

    def watch_activity(self, sid):
        # A legacy mobileDetail can include the entire transcript even with a limit.
        return self.call('watch-activity', sid, timeout=10)

    def native_watch(self, sid):
        # A managed SSH/WSL reader already receives the same CLI frames.
        # Never start an owner or look up a remote path to create a watch.
        with self.remote_cli.lock:
            if sid not in self.remote_cli.owned:
                return None
        from bridge.features.sessions.changes import SessionWait
        return SessionWait((), self.remote_cli.session_events, sid)

    def record_path(self, sid):
        if sid in self.index:
            return self.call('record-location', sid, timeout=10).get('path')
        return str(self.cli._get(sid)['path'])

    def call(self, action, sid=None, body=None, *, timeout=100):
        if action == 'work-mode':
            mode = (body or {}).get('mode')
            if mode not in ('default', 'plan'):
                raise ValueError('工作模式无效')
            current = self._call('detail', sid, {'fresh': True}, timeout=timeout)
            row = current['session']
            if current.get('capabilities', {}).get('permissions') is not True:
                raise ValueError('当前 Claude 接入未提供原生计划模式')
            if (row.get('permissionMode') == 'plan') == (mode == 'plan'):
                return {'status': 'accepted'}
            if row.get('status') != 'idle' or row.get('requests'):
                raise ValueError('请等待当前任务结束后再切换模式')
            return self._call('access', sid, {**(body or {}), 'mode': 'plan' if mode == 'plan' else 'default'}, timeout=timeout)
        result = self._call(action, sid, body, timeout=timeout)
        if action == 'detail':
            result.setdefault('capabilities', {}).update(plan=result.get('capabilities', {}).get('permissions') is True, goal=False)
            result['session']['collaborationMode'] = 'plan' if result['session'].get('permissionMode') == 'plan' else 'default'
        return result

    def _call(self, action, sid=None, body=None, *, timeout=100):
        if action == 'create' and (body or {}).get('directoryProject', {}).get('surface') == 'cli':
            return self.create_cli(body['directoryProject'], body)
        if self.loop is None:
            if action == 'list':
                cli = self.cli.listing()
                remote = self.remote_cli.listing()
                return {'connected': cli['connected'] or remote['connected'],
                        'sessions': cli['sessions'] + remote['sessions'],
                        'coverage': {'code': False, 'cowork': False, 'cli': cli['connected']},
                        'complete': (cli['connected'] or remote['connected']) and cli.get('complete', True) and remote['complete']}
            if action == 'resume':
                if self.remote_cli.contains(sid):
                    return self.remote_cli.call(action, sid, body or {})
                return self.cli.call(action, sid, body or {})
            if sid and self.remote_cli.contains(sid):
                return self.remote_cli.call(action, sid, body or {})
            if sid and self.cli.contains(sid):
                return self.cli.call(action, sid, body or {})
            if action in ('projects', 'create'):
                cli_projects = self.cli_projects(action == 'projects')
                if action == 'projects':
                    return {'projects': [{key: value for key, value in row.items()
                                          if key not in ('origin', 'alias')} for row in cli_projects],
                            'createRequiresMessage': True}
                selected = next((row for row in cli_projects
                                 if row['key'] == (body or {}).get('projectKey')), None)
                if selected is None:
                    selected = next((row for row in self.remote_cli.projects()
                                     if row['key'] == (body or {}).get('projectKey')), None)
                if selected:
                    return self.create_cli(selected, body or {})
            raise BridgeUnavailable(self.status()['reason'])
        future = self._submit_call(lambda: self.dispatch(action, sid, body or {}))
        try:
            return future.result(timeout=timeout)
        finally:
            if future.done():
                with self.setup_lock:
                    self.pending_calls.discard(future)

    def _submit_call(self, operation, *, _reconnect_probe=False):
        with self.setup_lock:
            if self.reconnecting and not _reconnect_probe:
                raise BridgeUnavailable('Claude 正在重新连接，请稍后再试')
            # Prune on caller threads. A loop-thread done callback taking this
            # lock could deadlock prepare(), which waits for loop.initialize.
            self.pending_calls = {call for call in self.pending_calls if not call.done()}
            future = asyncio.run_coroutine_threadsafe(operation(), self.loop)
            self.pending_calls.add(future)
            return future

    def check_connection(self, *, _reconnect_probe=False):
        """Probe the current connector without resetting it or replaying work."""
        if self.loop is None or self.desktop is None:
            raise BridgeUnavailable(self.status()['reason'])
        desktop = self.desktop
        async def probe():
            if self.desktop is not desktop or self.setup_cancel.is_set():
                raise BridgeUnavailable('Claude Desktop 文件桥接已断开；操作结果可能不确定')
            capabilities = desktop.capabilities
            for surface in ('code', 'cowork'):
                for method in ('mobileList', 'getAll'):
                    if method in capabilities.get(surface, []):
                        await desktop.call(surface, method, timeout=3)
                        if self.desktop is not desktop or self.setup_cancel.is_set():
                            raise BridgeUnavailable('Claude Desktop 文件桥接已断开；操作结果可能不确定')
                        return
            raise BridgeUnavailable('Claude Desktop 文件桥接未连接或不支持此操作')
        # Only this fixed read probe may run while native reconnection owns the
        # mailbox. Normal dispatch remains blocked until recovery is verified.
        future = self._submit_call(probe, _reconnect_probe=_reconnect_probe)
        try:
            future.result(timeout=5)
            self.connection_probe_failed = False
        except Exception as exc:
            # A timed-out probe may still be writing via to_thread. Keep its
            # future and mailbox lock until that writer and its bounded RPC
            # finish, so a late read cannot overwrite the next request.
            self.connection_probe_failed = True
            raise BridgeUnavailable('Claude 桌面连接暂未响应，请检查电脑端状态后重试；未重启客户端') from exc
        finally:
            if future.done():
                with self.setup_lock:
                    self.pending_calls.discard(future)

    def close(self):
        self.cli.close()
        self.remote_cli.close()
        # Ownership handoff must preserve explicit connection intent. A user's
        # Cancel action persists autoConnect=False instead.
        self.cancel(persist=False)
        if self.setup_thread:
            self.setup_thread.join(timeout=5)
        if self.desktop:
            self.desktop.close()
        if self.loop:
            self.loop.call_soon_threadsafe(self.loop.stop)
            self.thread.join(timeout=2)
            if not self.thread.is_alive():
                self.loop.close()
