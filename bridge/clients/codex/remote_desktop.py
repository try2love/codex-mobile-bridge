"""Desktop IPC with explicit same-daemon SSH recovery, never a new executor."""
import base64
import copy
import logging
import shlex
import subprocess
import threading
import time
import uuid
import zlib
from pathlib import PurePosixPath

from bridge.clients.codex.app_server import (CodexAppServer, AppServerError,
    AppServerUnavailable, AppServerUnknownResult, AppServerRequestNotSent)
from bridge.clients.codex.cli_session import CliSessions
from bridge.clients.codex.desktop_host import HostedSessions, _NativeClient, HISTORY_TURN_LIMIT
from bridge.clients.codex.ipc import DesktopIPC, IPCError, validate_stream_state
from bridge.clients.codex.remote import ssh_command
from bridge.features.sessions.create import CreationError
from bridge.resources import source_text


def proxy_command(alias, home=None):
    modules = (
        ('bridge.platforms.linux.codex_daemon_env', 'platforms/linux/codex_daemon_env.py'),
        ('bridge.platforms.linux.codex_cli_control', 'platforms/linux/codex_cli_control.py'),
        ('bridge.platforms.linux.codex_socket_proxy', 'platforms/linux/codex_socket_proxy.py'))
    source = 'import types,sys\n'
    source += 'for name in ("bridge","bridge.platforms","bridge.platforms.linux"):\n'
    source += ' m=types.ModuleType(name);m.__path__=[];sys.modules[name]=m\n'
    for name, path in modules:
        source += 'm=types.ModuleType(' + repr(name) + ');sys.modules[m.__name__]=m\n'
        source += 'exec(compile(' + repr(source_text(path)) + ',' + repr(path) + ',"exec"),m.__dict__)\n'
    source += 'm.relay()\n'
    encoded = base64.b64encode(zlib.compress(source.encode())).decode()
    script = 'import base64,zlib;exec(zlib.decompress(base64.b64decode(' + repr(encoded) + ')))'
    command = ssh_command(alias)
    inner = 'exec python3 -c ' + shlex.quote(script)
    if home is not None:
        if not PurePosixPath(str(home)).is_absolute():
            raise ValueError('An absolute remote home is required')
        inner = 'export CODEX_HOME=' + shlex.quote(str(home)) + '; ' + inner
    command[-1] = 'exec "$SHELL" -lc ' + shlex.quote(inner)
    return command


class _RemoteClient(CodexAppServer):
    read_history = _NativeClient.read_history

    def request(self, method, params=None, timeout=15, replay_safe=False):
        if method == 'thread/read' and (params or {}).get('includeTurns'):
            return self.read_history(params, timeout)
        return super().request(method, params, timeout, replay_safe)

    def read_complete_history(self, params, timeout):
        return super().request('thread/read', params, timeout, replay_safe=True)


class RemoteDesktopSessions(HostedSessions):
    """Reuse Desktop normalization without the CLI start/config recovery paths."""
    attach = CliSessions.attach
    _disconnect = CliSessions._disconnect

    def __init__(self, home, alias, store, on_state, on_disconnect):
        CliSessions.__init__(self, home, self._publish_later, on_disconnect, alias=alias)
        self.publish_state = on_state
        self.event_condition = threading.Condition()
        self.dirty = {}
        self.event_closed = False
        self.event_stop = threading.Event()
        self.store = store
        self.editing = set()
        self.lifecycle = None
        self.client = _RemoteClient('/existing-native-control', command=proxy_command(alias),
            check_socket=False, client_name='codex-mobile-bridge-remote-desktop',
            on_event=self._event, on_server_request=self._server_request, on_disconnect=self._disconnect)
        self.event_worker = threading.Thread(target=self._publish_loop, args=(self.event_stop,), daemon=True,
                                             name='ssh-desktop-observation')
        self.event_worker.start()

    def _publish_later(self, thread_id, state):
        with self.event_condition:
            if not self.event_closed:
                self.dirty[thread_id] = self.client.process
                self.event_condition.notify_all()

    def _publish_loop(self, stop):
        while True:
            with self.event_condition:
                self.event_condition.wait_for(lambda: self.dirty or stop.is_set())
                self.event_condition.wait_for(stop.is_set, timeout=.025)
                if stop.is_set():
                    return
                dirty, self.dirty = self.dirty, {}
            for thread_id, process in dirty.items():
                with self.lock:
                    if (process is None or process is not self.client.process or
                            self.joined.get(thread_id) is not process or
                            self.metadata.get(thread_id, {}).get('cleanupOnly')):
                        continue
                    state = copy.deepcopy(self.states.get(thread_id))
                if state is not None:
                    try:
                        self.publish_state(thread_id, state, process=process)
                    except (OSError, ValueError, KeyError, TypeError):
                        logging.getLogger(__name__).warning('Remote Desktop snapshot rejected')
                        self._invalidate(thread_id, process)

    def _event(self, message, *, publish=True):
        thread_id = (message.get('params') or {}).get('threadId')
        if (message.get('method') == 'thread/status/changed' and
                (message.get('params', {}).get('status') or {}).get('type') == 'notLoaded' and
                thread_id in self.editing):
            return
        CliSessions._event(self, message, publish=False)
        if message.get('method') in ('thread/reverted', 'thread/rolledBack'):
            self._queue_refresh(thread_id)
        with self.lock:
            state = self.states.get(thread_id)
            if state is None:
                return
            if len(state['turns']) > HISTORY_TURN_LIMIT:
                del state['turns'][:-HISTORY_TURN_LIMIT]
                revisions = self.turn_revisions.get(thread_id, {})
                self.turn_revisions[thread_id] = {turn['turnId']: revisions.get(turn['turnId'], 0)
                                                for turn in state['turns']}
                state['turnsPagination'] = {'hasLoadedOldest': False}
            for turn in state['turns']:
                if len(turn['items']) > 100:
                    del turn['items'][:-100]
                    turn['_itemsComplete'] = False
                    state['turnsPagination'] = {'hasLoadedOldest': False}
        if publish:
            self._publish_later(thread_id, state)

    def close(self):
        with self.event_condition:
            self.event_closed = True
            self.event_stop.set()
            self.dirty.clear()
            self.event_condition.notify_all()
        CliSessions.close(self)
        if threading.current_thread() is not self.event_worker:
            self.event_worker.join(timeout=2)

    def _runtime_home(self, info):
        value = info.get('codexHome')
        if not isinstance(value, str) or '\0' in value or not PurePosixPath(value).is_absolute():
            raise AppServerUnavailable('远程 Codex 配置目录无法核验')
        actual = PurePosixPath(value)
        if self.remote_home is not None and self.remote_home != actual:
            raise AppServerUnavailable('远程 Codex 配置目录已变化')
        if self.remote_home is None:
            self.remote_home = actual
            self.client.command = proxy_command(self.alias, actual)
        return actual

    def _connect_explicit(self, *, allow_start=True):
        # The target worker verifies and pins the native peer. No start fallback.
        with self.event_condition:
            if self.event_closed:
                self.event_closed = False
                self.event_stop = threading.Event()
                self.event_worker = threading.Thread(target=self._publish_loop, args=(self.event_stop,), daemon=True,
                                                     name='ssh-desktop-observation')
                self.event_worker.start()
        info = self.client.connect()
        if info.get('platformOs') != 'linux':
            raise AppServerUnavailable('此远程桌面运行时尚未支持原生接续')
        self._runtime_home(info)
        return info

    def persisted_identity(self, thread):
        saved = self.store.get(thread['id'])
        if (saved.get('origin') != 'desktop' or not saved.get('model_provider') or
                saved.get('model_provider') != thread.get('modelProvider') or
                not saved.get('cwd') or saved['cwd'] != thread.get('cwd')):
            raise AppServerRequestNotSent('远程桌面会话身份已变化，未接续')
        if (saved.get('rollout_path') and thread.get('path') and
                PurePosixPath(saved['rollout_path']) != PurePosixPath(thread['path'])):
            raise AppServerRequestNotSent('远程桌面聊天的保存位置已变化，未接续')
        return {'id': thread['id'], 'cwd': saved['cwd'], 'modelProvider': saved['model_provider']}

    def _attach_explicit(self, thread_id, **kwargs):
        if any(value is not None for value in kwargs.values()):
            raise AppServerRequestNotSent('远程桌面接续不接受配置覆盖')
        self._connect_explicit(allow_start=False)
        with self.lock:
            joined = thread_id in self.joined
        if joined:
            self._require_joined(thread_id)
            return self.refresh(thread_id)
        process = self.client.process
        if not self.client.is_loaded(thread_id):
            raise AppServerRequestNotSent('请先在电脑 Codex 打开此远程聊天，再重新连接')
        thread = self.client.request('thread/read', {'threadId': thread_id, 'includeTurns': False}, replay_safe=True)['thread']
        if (thread.get('id') != thread_id or (thread.get('status') or {}).get('type') not in ('idle', 'active', 'systemError') or
                thread.get('canAcceptDirectInput') is False):
            raise AppServerRequestNotSent('原远程桌面会话未就绪，未接续')
        self.persisted_identity(thread)
        if self.client.process is not process:
            raise AppServerRequestNotSent('远程 Codex 连接已变化，未接续')
        with self.lock:
            self.attaching.add(thread_id)
        params = {'threadId': thread_id, 'excludeTurns': True}
        if thread.get('path'):
            params['path'] = thread['path']
        try:
            resumed = self.client.request('thread/resume', params)
        except Exception as exc:
            with self.lock:
                self.attaching.discard(thread_id)
                self.requests.pop(thread_id, None)
                if isinstance(exc, AppServerUnknownResult) and self.client.process is process:
                    self.joined[thread_id] = process
                    self.metadata[thread_id] = {'cleanupOnly': True, 'cwd': thread['cwd'],
                                               'modelProvider': thread['modelProvider']}
            raise
        after = resumed.get('thread') or {}
        if (self.client.process is not process or after.get('id') != thread_id or
                any(after.get(key) != thread.get(key) for key in ('cwd', 'modelProvider')) or
                resumed.get('modelProvider') != thread['modelProvider'] or
                resumed.get('cwd') != thread['cwd'] or
                thread.get('sessionId') is not None and after.get('sessionId') != thread['sessionId'] or
                thread.get('model') is not None and resumed.get('model') != thread['model']):
            self._cleanup_failed_join(thread_id, thread, process)
            raise AppServerUnavailable('远程桌面接续后的身份未确认，未授予控制权')
        with self.lock:
            self.attaching.discard(thread_id)
            self.joined[thread_id] = process
            self.metadata[thread_id] = {'connectionToken': str(uuid.uuid4()),
                'cwd': thread['cwd'], 'modelProvider': thread['modelProvider'],
                'model': resumed.get('model'), 'reasoningEffort': resumed.get('reasoningEffort'),
                'serviceTier': resumed.get('serviceTier'), 'collaborationMode': resumed.get('collaborationMode'),
                'permissions': {key: copy.deepcopy(resumed[key]) for key in
                    ('approvalPolicy', 'approvalsReviewer', 'sandbox', 'activePermissionProfile') if key in resumed}}
        try:
            return self.refresh(thread_id)
        except Exception:
            self._cleanup_failed_join(thread_id, thread, process)
            raise

    def release(self, thread_id):
        with self.lock:
            process = self.joined.get(thread_id)
        if process is None:
            return
        if process is self.client.process:
            result = self.client.request('thread/unsubscribe', {'threadId': thread_id})
            if result.get('status') not in ('unsubscribed', 'notSubscribed', 'notLoaded'):
                raise AppServerUnknownResult('远程订阅释放结果未确认')
        self._invalidate(thread_id, process, notify=False)


class RemoteDesktopIPC:
    """Keep the public host identity while translating one verified native route."""
    hosted_generation = None
    codex_home = None

    def __init__(self, path, home, host, alias, store, on_event, on_disconnect, open_desktop=None):
        self.path = self.original_path = str(path)
        self.host, self.on_event, self.on_disconnect = host, on_event, on_disconnect
        self.open_desktop = open_desktop
        self.lock = threading.RLock()
        self.connect_lock = threading.RLock()
        self.open_lock = threading.Lock()
        self.opened_at = {}
        self.legacy = DesktopIPC(path, on_event, on_disconnect, codex_home=home)
        self.native = RemoteDesktopSessions(home, alias, store, self._state, self._disconnected)
        self.native_mode = False
        self.generation = None
        self.revision = 0
        self.following = set()
        self.thread_owners = {}

    @property
    def hosted(self):
        return not self.native_mode and self.legacy.hosted

    @property
    def legacy_owners(self):
        return self.legacy.legacy_owners

    @property
    def client_id(self):
        return self.generation if self.native_mode and self.native.client.server_info else self.legacy.client_id

    @property
    def socket(self):
        return self.native.client.transport if self.native_mode else self.legacy.socket

    def connect(self, *, deadline=None, allow_native_fallback=True):
        with self.connect_lock:
            if not self.native_mode:
                try:
                    return self.legacy.connect(deadline=deadline)
                except IPCError:
                    self.legacy.close()
                    if not allow_native_fallback:
                        return None
                    self.native_mode = True
            try:
                old = self.native.client.process
                self.native._connect_explicit(allow_start=False)
                if old is not self.native.client.process or self.generation is None:
                    self.generation = 'remote-desktop:' + uuid.uuid4().hex
            except (AppServerError, OSError, ValueError) as exc:
                message = ('已发现 Windows Codex hosted 接入，但未能确认目标 SSH 聊天的原生 owner。'
                           '请确认该聊天仍由电脑端 Codex 打开。' if self.legacy.hosted else
                           '远程 Codex 原生连接不可用，请检查电脑中的远程连接')
                raise IPCError(message) from exc

    def endpoint_changed(self):
        return False if self.native_mode else self.legacy.endpoint_changed()

    def reconnect(self, *, allow_native_fallback=True):
        with self.connect_lock:
            self.close()
            self.native_mode = False
            self.thread_owners.clear()
            self.connect(allow_native_fallback=allow_native_fallback)

    def activate(self, thread_id):
        reselecting_hosted = self.native_mode
        if self.native_mode and not self.native.joined and not (self.following - {thread_id}):
            self.reconnect(allow_native_fallback=self.open_desktop is None)
        else:
            self.connect(allow_native_fallback=self.open_desktop is None)
        if not self.native_mode:
            owner = None
            if self.legacy.hosted:
                try:
                    owner = self.legacy.owner(thread_id, host=self.host,
                        legacy_discovery=reselecting_hosted)
                except IPCError as exc:
                    if str(exc) not in ('no-client-found', '桌面 App 未连接，请打开 Codex App。'):
                        raise
            if owner is None and self.open_desktop is not None:
                owner = self._open_and_find_owner(thread_id)
            if owner is None and self.legacy.hosted and self.open_desktop is None:
                try:
                    owner = self.legacy.owner(thread_id, host=self.host, legacy_discovery=True)
                except IPCError as fallback:
                    if str(fallback) not in ('no-client-found', '桌面 App 未连接，请打开 Codex App。'):
                        raise
            if owner is not None:
                self.thread_owners[thread_id] = (owner, owner in self.legacy.legacy_owners)
                self.legacy.follow(thread_id, owner, host=self.host)
                return True
            if self.open_desktop is not None:
                raise IPCError('已请求电脑端打开此远程聊天，但尚未确认加载；操作未发送，请稍后重新连接')
            if not self.legacy.hosted:
                return False
            self.thread_owners.pop(thread_id, None)
            self.native_mode = True
        self.connect()
        try:
            with self.lock:
                self.following.add(thread_id)
            state = self.native.attach(thread_id, explicit=True)
            self._state(thread_id, state, process=self.native.client.process)
            return True
        except (AppServerError, OSError, ValueError, KeyError) as exc:
            error = IPCError(str(exc))
            error.not_sent = isinstance(exc, AppServerRequestNotSent)
            raise error from exc

    def _open_and_find_owner(self, thread_id):
        """Open a cold SSH chat in the Windows App, then recheck hosted ownership."""
        if self.open_desktop is None:
            return None
        with self.open_lock:
            now = time.monotonic()
            if now - self.opened_at.get(thread_id, 0) >= 20:
                try:
                    self.open_desktop(thread_id, self.host)
                except (OSError, subprocess.SubprocessError, CreationError) as exc:
                    raise IPCError('无法在电脑 Codex 中加载此远程聊天；操作未发送，请检查 Codex 是否已安装并运行。') from exc
                self.opened_at[thread_id] = now
            deadline = now + 20
            while time.monotonic() < deadline:
                try:
                    if not self.legacy.client_id:
                        try:
                            self.legacy.connect(deadline=min(deadline, time.monotonic() + 5))
                        except IPCError:
                            time.sleep(.25)
                            continue
                    if self.legacy.endpoint_changed():
                        self.legacy.reconnect()
                    return self.legacy.owner(thread_id, host=self.host, legacy_discovery=False)
                except IPCError as exc:
                    if str(exc) not in ('no-client-found', '桌面 App 未连接，请打开 Codex App。'):
                        raise
                    time.sleep(.25)
        return None

    def owner(self, thread_id, host='local', **kwargs):
        self._host(host)
        if not self.native_mode:
            owner = self.legacy.owner(thread_id, host, **kwargs)
            self.thread_owners[thread_id] = (owner, owner in self.legacy.legacy_owners)
            return owner
        if thread_id not in self.native.joined:
            # IDE owner probing must retain its explicit CLI recovery path.
            # Desktop passive following does not call owner on this adapter.
            raise IPCError('no-client-found')
        return self.generation

    def follow(self, thread_id, owner, enabled=True, host='local'):
        self._host(host)
        if not self.native_mode:
            return self.legacy.follow(thread_id, owner, enabled, host)
        try:
            if not enabled:
                with self.lock:
                    self.following.discard(thread_id)
                self.native.release(thread_id)
                return
            if thread_id not in self.native.joined:
                raise IPCError('远程桌面会话尚未接续，请点击重新连接')
            self.native._require_joined(thread_id)
            with self.lock:
                self.following.add(thread_id)
            state = self.native.refresh(thread_id)
            self._state(thread_id, state, process=self.native.client.process)
        except AppServerError as exc:
            raise IPCError(str(exc)) from exc

    def request(self, method, params, target=None, host='local', timeout=15, **kwargs):
        self._host(host)
        if not self.native_mode:
            return self.legacy.request(method, params, target, host, timeout, **kwargs)
        thread_id = params.get('conversationId')
        if target != self.generation or thread_id not in self.following:
            error = IPCError('原生桌面 owner 尚未核验')
            error.not_sent = True
            raise error
        try:
            if method == 'thread-follower-load-complete-history':
                self.native._check_joined_identity(thread_id)
                self.native.refresh(thread_id)
                result = {'loaded': True}
            else:
                result = self.native.call(thread_id, method,
                    {k: v for k, v in params.items() if k != 'conversationId'}, timeout)
            return {'result': result, 'resultType': 'success'}
        except AppServerError as exc:
            error = IPCError(str(exc))
            error.not_sent = isinstance(exc, AppServerRequestNotSent)
            raise error from exc

    def _host(self, host):
        if host != self.host:
            raise IPCError('远程桌面主机归属不匹配')

    def _state(self, thread_id, state, *, process=None):
        validate_stream_state(13, state)
        with self.lock:
            if (thread_id not in self.following or self.generation is None or
                    process is not None and process is not self.native.client.process):
                return
            self.revision += 1
            message = {'type': 'broadcast', 'method': 'thread-stream-state-changed', 'version': 13,
                'sourceClientId': self.generation, 'params': {'hostId': self.host, 'conversationId': thread_id,
                    'change': {'type': 'snapshot', 'revision': self.revision, 'conversationState': state}}}
        self.on_event(message)

    def _disconnected(self, thread_id=None):
        owner = self.generation
        with self.lock:
            if self.generation == owner:
                if thread_id is None:
                    self.following.clear()
                    self.generation = None
                else:
                    self.following.discard(thread_id)
        # Native unsubscribe can emit a close event before its RPC response.
        # Never block the protocol reader on Bridge's session/retirement locks.
        def notify():
            if owner is not None:
                self.on_event({'method': 'client-status-changed', 'params': {'hostId': self.host,
                    **({'conversationId': thread_id} if thread_id else {}),
                    'clientId': owner, 'status': 'disconnected'}})
        threading.Thread(target=notify, daemon=True, name='ssh-desktop-disconnect').start()

    def close(self):
        self.legacy.close()
        self.native.close()
        with self.lock:
            self.following.clear()
            self.generation = None
        with self.open_lock:
            self.opened_at.clear()
