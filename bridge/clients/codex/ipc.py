"""The desktop's local, length-prefixed IPC. No agent process is launched here."""
import json
import logging
import socket
import struct
import threading
import time
import uuid
from concurrent.futures import Future, TimeoutError

from bridge.clients.codex.ipc_json import FrameReader
from bridge.clients.codex.transport import connect_stream, endpoint_identity


KNOWN_STREAM_VERSIONS = frozenset((11, 13))


class StreamCompatibilityError(ValueError):
    pass


def validate_stream_version(version):
    if type(version) is not int or version < 11:
        raise StreamCompatibilityError('Unsupported desktop stream version')


def validate_stream_state(version, state):
    validate_stream_version(version)
    # Preserve the v11 parser's partial snapshots; newer streams must prove
    # their control contract rather than gain an exemption from a known number.
    if version == 11:
        return

    def require(condition):
        if not condition:
            raise StreamCompatibilityError('Desktop stream control state changed')

    def entities(value):
        require(isinstance(value, dict))
        records, islands = value.get('entitiesByKey'), value.get('islands')
        require(isinstance(records, dict) and isinstance(islands, list))
        result = []
        for island in islands:
            require(isinstance(island, dict) and isinstance(island.get('entries'), list))
            for entry in island['entries']:
                require(isinstance(entry, dict) and isinstance(entry.get('value'), str))
                require(entry['value'] in records)
                result.append(records[entry['value']])
        return result

    # Future versions may add fields, but control-critical collections must
    # remain readable before any existing owner-bound operation can proceed.
    require(isinstance(state, dict))
    require(isinstance(state.get('id'), str) and bool(state['id']))
    require(isinstance(state.get('modelProvider'), str) and bool(state['modelProvider']))
    require(isinstance(state.get('cwd'), str) and bool(state['cwd']))
    runtime = state.get('threadRuntimeStatus')
    # An upstream failure can leave a connected desktop thread in systemError;
    # it is readable and may accept a fresh turn, but it never proves idle.
    require(isinstance(runtime, dict) and runtime.get('type') in (
        'idle', 'active', 'running', 'waiting', 'busy', 'systemError'))
    requests = state.get('requests')
    require(isinstance(requests, list))
    for request in requests:
        require(isinstance(request, dict))
        require(type(request.get('id')) in (int, str) and isinstance(request.get('method'), str))
        require(isinstance(request.get('params', {}), dict))
    history = state.get('turnHistory')
    if 'turnHistory' in state:
        require(isinstance(history, dict) and history.get('kind') == 'canonical')
        turns = entities(history.get('history'))
    else:
        turns = state.get('turns')
        require(isinstance(turns, list))
    for turn in turns:
        require(isinstance(turn, dict) and turn.get('status') in ('inProgress', 'completed', 'failed', 'interrupted'))
        items = turn.get('items', [])
        if isinstance(items, dict):
            items = entities(items) if 'entitiesByKey' in items else items.get('items')
        require(isinstance(items, list))
        for item in items:
            require(isinstance(item, dict) and isinstance(item.get('type'), str))


class IPCError(Exception):
    pass


class DesktopUnavailable(IPCError):
    """The endpoint is absent. A timeout or failed identity check never qualifies."""


class DesktopIPC:
    # The native protocol has an unsigned 32-bit little-endian frame length.
    MAX_FRAME = (1 << 32) - 1
    MAX_REQUEST = 64 * 1024 * 1024
    READ_CHUNK = 1024 * 1024
    VERSIONS = {
        "initialize": 0,
        "thread-owner-discovery": 1,
        "thread-follower-start-turn": 2,
        "thread-follower-edit-last-user-turn": 2,
        "thread-follower-update-thread-settings": 2,
        "thread-follower-load-complete-history": 1,
        "thread-follower-prediction": 1,
        "thread-follower-compact-thread": 1,
        "thread-follower-steer-turn": 1,
        "thread-follower-interrupt-turn": 4,
        "thread-follower-command-approval-decision": 1,
        "thread-follower-file-approval-decision": 1,
        "thread-follower-permissions-request-approval-response": 1,
        "thread-follower-submit-user-input": 1,
        "thread-follower-submit-mcp-server-elicitation-response": 1,
        "thread-stream-following-changed": 1,
        "native-metadata": 0,
    }

    def __init__(self, path, on_event=None, on_disconnect=None, *, codex_home=None):
        self.path = str(path)
        self.original_path = str(path)
        self.codex_home = codex_home
        self.hosted = False
        self.composer_predictions = False
        self.prediction_options = False
        self.component_revision = None
        self.hosted_generation = None
        self.remote = None
        self.on_event = on_event or (lambda event: None)
        self.on_disconnect = on_disconnect or (lambda: None)
        self.socket = None
        self.client_id = None
        self.endpoint_identity = None
        self.pending = {}
        self.lock = threading.RLock()
        self.write_lock = threading.Lock()
        self.connect_lock = threading.Lock()
        self.event_lock = threading.RLock()
        self.generation = 0

    def reconnect(self):
        """Replace only this follower's transport; never stop the native owner."""
        with self.connect_lock:
            self.close()
        self.connect()

    def endpoint_changed(self):
        """Report a replacement, without interrupting any pending operation."""
        if self.codex_home is not None:
            from bridge.clients.codex.desktop_runtime import hosted_endpoint
            try:
                hosted = hosted_endpoint(self.codex_home)
            except (OSError, ValueError, KeyError, TypeError):
                return False  # An unverified replacement cannot select a route.
            with self.lock:
                # The previous App may have exited before the replacement
                # published its endpoint. No open chat is needed to reconnect.
                if hosted and (not self.socket or not self.hosted or self.path != hosted['path'] or
                               self.hosted_generation != hosted['generation']):
                    return True
            return False
        current = endpoint_identity(self.path)
        with self.lock:
            return bool(self.socket and self.endpoint_identity is not None and
                        current is not None and current != self.endpoint_identity)

    def connect(self, *, deadline=None):
        hosted_endpoint = None
        if self.codex_home is not None:
            from bridge.clients.codex.desktop_runtime import hosted_endpoint
        self._connect(deadline, hosted_endpoint)

    @classmethod
    def probe_retained(cls, home, expected, verified):
        """Authenticate a disposable follower, never fall back to another IPC route."""
        from bridge.clients.codex.desktop_runtime import _retained_endpoint

        def endpoint(directory):
            live = _retained_endpoint(directory)
            if not live or live != expected:
                raise ValueError('原生桌面连接在握手期间已变化。')
            return live

        probe = cls('', codex_home=home)
        try:
            probe._connect(time.monotonic() + 5, endpoint, verified)
        finally:
            probe.close()

    def _connect(self, deadline, hosted_endpoint, verified=None):
        with self.connect_lock:
            hosted = None
            if self.codex_home is not None:
                try:
                    hosted = hosted_endpoint(self.codex_home)
                except (OSError, ValueError, KeyError, TypeError) as exc:
                    with self.lock:
                        current_socket = self.socket
                    self._disconnect(current_socket)
                    raise IPCError('原生桌面连接身份无法核验，请在账号管理中检查连接状态。') from exc
                if hosted is None:
                    with self.lock:
                        current_socket = self.socket
                    self._disconnect(current_socket)
                    raise IPCError('本机 Codex Desktop 未建立当前 Bridge 接入；旧 IPC 连接不再兼容。')
            with self.lock:
                current_socket = self.socket if self.client_id else None
                current_matches = (hosted is None or self.hosted and self.path == hosted['path'] and
                                   self.hosted_generation == hosted['generation'])
                if current_socket and current_matches:
                    return
            if current_socket:
                self._disconnect(current_socket)
            with self.lock:
                generation = self.generation
            if self.codex_home is not None:
                self.path = hosted['path']
            self.hosted = hosted is not None
            self.hosted_generation = hosted['generation'] if hosted else None
            try:
                identity = endpoint_identity(self.path)
                if deadline is None:
                    sock = connect_stream(self.path)
                else:
                    remaining = deadline - time.monotonic()
                    if remaining <= 0:
                        raise IPCError("桌面读取超时；尚未取得实时会话状态。")
                    sock = connect_stream(self.path, timeout=min(5, remaining))
                if hosted:
                    from bridge.clients.codex.desktop_runtime import verify_hosted_peer
                    try:
                        verify_hosted_peer(sock, hosted)
                    except (OSError, ValueError, KeyError, TypeError) as exc:
                        sock.close()
                        raise IPCError('原生桌面连接对端身份无法核验，请查看网关诊断。') from exc
            except OSError as exc:
                kind = DesktopUnavailable if isinstance(exc, (FileNotFoundError, ConnectionRefusedError)) else IPCError
                raise kind("桌面 App 未连接，请打开 Codex App。") from exc
            with self.lock:
                if generation != self.generation or deadline is not None and time.monotonic() >= deadline:
                    sock.close()
                    raise IPCError("桌面读取超时；尚未取得实时会话状态。")
                self.socket = sock
                self.endpoint_identity = identity
            threading.Thread(target=self._read_loop, args=(sock,), daemon=True).start()
            try:
                if hosted and verified:
                    verified()
                params = {"clientType": "codex-mobile-bridge"}
                if hosted:
                    params.update({key: hosted[key] for key in ('generation', 'controlToken')})
                    params['componentRevision'] = 1
                    params['composerPrediction'] = 1
                    params['composerPredictionOptions'] = 1
                result = self.request("initialize", params, timeout=5, deadline=deadline)
                if hosted and hosted_endpoint(self.codex_home) != hosted:
                    raise IPCError('原生桌面连接在握手期间已变化。')
                with self.lock:
                    if (generation != self.generation or self.socket is not sock or
                            deadline is not None and time.monotonic() >= deadline):
                        raise IPCError("桌面读取超时；尚未取得实时会话状态。")
                    self.client_id = result["result"]["clientId"]
                    self.component_revision = result['result'].get('componentRevision', 0) if hosted else None
                    self.composer_predictions = bool(hosted and result['result'].get('composerPrediction') == 1)
                    self.prediction_options = self.composer_predictions and result['result'].get('composerPredictionOptions') == 1
            except Exception:
                self.close()
                raise

    def _send(self, message):
        data = json.dumps(message, ensure_ascii=False, separators=(",", ":")).encode()
        if len(data) > self.MAX_REQUEST:
            raise IPCError("消息过大")
        with self.write_lock:
            sock = self.socket
            if not sock:
                raise IPCError("桌面连接已断开")
            try:
                sock.sendall(struct.pack("<I", len(data)) + data)
            except OSError as exc:
                raise IPCError("桌面连接已断开；请检查会话后再决定是否重发。") from exc

    def request(self, method, params, target=None, host="local", timeout=15, *, deadline=None):
        if method not in self.VERSIONS:
            raise IPCError("不支持的桌面操作")
        if self.hosted and host != 'local':
            return self._remote_request(method, params, target, host, timeout, deadline)
        self._require_current_hosted()
        if deadline is not None:
            timeout = min(timeout, max(0, deadline - time.monotonic()))
            if timeout <= 0:
                raise IPCError("桌面读取超时；尚未取得实时会话状态。")
        request_id = str(uuid.uuid4())
        future = Future()
        with self.lock:
            self.pending[request_id] = future
        version = self.VERSIONS[method]
        message = {"type": "request", "requestId": request_id,
                   "sourceClientId": self.client_id, "method": method,
                   "version": version, "params": params, "timeoutMs": int(timeout * 1000)}
        if target:
            message["targetClientId"] = target
        if host != "local":
            message["hostId"] = host
            if method.startswith("thread-follower-"):
                message["version"] += 1
        try:
            self._send(message)
            # Lifecycle audits share an absolute deadline. The ordinary mutation
            # path retains its acknowledgement grace and unknown-result handling.
            wait = timeout + 1 if deadline is None else min(timeout, max(0, deadline - time.monotonic()))
            response = future.result(timeout=wait)
            if response.get("resultType") != "success":
                error = IPCError(response.get("error", "桌面请求未完成"))
                error.not_sent = response.get('notSent') is True
                raise error
            return response
        except TimeoutError as exc:
            if method in ("initialize", "thread-owner-discovery", "thread-follower-load-complete-history"):
                raise IPCError("桌面读取超时；尚未取得实时会话状态。") from exc
            raise IPCError("桌面响应超时；操作可能已提交，请查看会话后再决定是否重发。") from exc
        finally:
            with self.lock:
                self.pending.pop(request_id, None)

    def _remote_connection(self, deadline=None):
        with self.lock:
            if self.remote is None:
                self.remote = DesktopIPC(self.original_path, self.on_event, self.on_disconnect)
            client = self.remote
        client.connect(deadline=deadline)
        return client

    def _remote_request(self, method, params, target, host, timeout, deadline):
        client = self._remote_connection(deadline)
        return client.request(method, params, target, host, timeout, deadline=deadline)

    def owner(self, session_id, host="local"):
        self.connect()
        response = self.request("thread-owner-discovery", {
            "hostId": host, "conversationId": session_id}, timeout=6)
        return response["handledByClientId"]

    def follow(self, session_id, owner, enabled=True, host="local"):
        if self.hosted and host != 'local':
            if enabled:
                client = self._remote_connection()
            else:
                with self.lock:
                    client = self.remote
                if client is None:
                    return
            return client.follow(session_id, owner, enabled, host)
        self._require_current_hosted()
        message = {"type": "broadcast", "sourceClientId": self.client_id,
                   "method": "thread-stream-following-changed", "version": 1,
                   "params": {"hostId": host, "conversationId": session_id, "following": enabled}}
        if owner:
            message["targetClientIds"] = [owner]
        self._send(message)

    def _require_current_hosted(self):
        if self.codex_home is None:
            return
        from bridge.clients.codex.desktop_runtime import hosted_endpoint
        try:
            hosted = hosted_endpoint(self.codex_home)
        except (OSError, ValueError, KeyError, TypeError) as exc:
            hosted = None
            error = IPCError('原生桌面连接身份无法核验，请在账号管理中检查连接状态。')
            error.__cause__ = exc
        else:
            error = IPCError('本机 Codex Desktop 连接已变化，请重新连接。')
        with self.lock:
            sock = self.socket
            matches = bool(sock and hosted and self.hosted and self.path == hosted['path'] and
                           self.hosted_generation == hosted['generation'])
        if matches:
            return
        self._disconnect(sock)
        raise error

    def invalidate_attached_threads(self, parent_id):
        """Refresh native metadata after a confirmed mutation, using our identity."""
        uuid.UUID(parent_id)
        self.connect()
        self._send({'type': 'broadcast', 'sourceClientId': self.client_id,
                    'method': 'query-cache-invalidate', 'version': 0,
                    'params': {'queryKey': ['attached-side-chats', 'local', parent_id], 'reset': False}})

    @staticmethod
    def _exact(sock, length):
        chunks = bytearray()
        while len(chunks) < length:
            chunk = sock.recv(min(length - len(chunks), DesktopIPC.READ_CHUNK))
            if not chunk:
                raise EOFError()
            chunks.extend(chunk)
        return chunks

    def _read_loop(self, sock):
        try:
            while True:
                length = struct.unpack("<I", self._exact(sock, 4))[0]
                if not 0 < length <= self.MAX_FRAME:
                    logging.getLogger(__name__).warning(
                        "Codex desktop IPC frame rejected: bytes=%s limit=%s", length, self.MAX_FRAME)
                    raise IPCError("桌面 IPC 帧长度不兼容")
                if length <= 64 * 1024:
                    message = json.loads(self._exact(sock, length))
                    if not isinstance(message, dict):
                        raise ValueError('Invalid JSON frame')
                else:
                    message = FrameReader(sock, length, self.READ_CHUNK).read()
                if message.get("type") == "response":
                    with self.lock:
                        if self.socket is not sock:
                            return
                        future = self.pending.get(message.get("requestId"))
                        if future and not future.done():
                            future.set_result(message)
                elif message.get("type") == "client-discovery-request":
                    with self.event_lock:
                        if self.socket is sock:
                            self._send({"type": "client-discovery-response",
                                        "requestId": message["requestId"], "response": {"canHandle": False}})
                elif message.get("type") == "broadcast":
                    with self.event_lock:
                        targets = message.get("targetClientIds")
                        if self.socket is sock and (not targets or self.client_id in targets):
                            self.on_event(message)
        except (OSError, EOFError, ValueError, IPCError):
            pass
        finally:
            self._disconnect(sock)

    def close(self):
        with self.lock:
            self.generation += 1
            sock = self.socket
        self._disconnect(sock)
        if self.remote is not None:
            self.remote.close()

    def _disconnect(self, sock):
        if sock is None:
            return
        # Interrupt sendall before taking locks a blocked writer may hold.
        # Socket identity below still prevents an old reader clearing a replacement.
        try:
            sock.shutdown(socket.SHUT_RDWR)
        except OSError:
            pass
        sock.close()
        with self.event_lock:
            with self.lock:
                disconnected = self.socket is sock
                if disconnected:
                    self.socket = None
                    self.client_id = None
                    self.component_revision = None
                    self.composer_predictions = False
                    self.prediction_options = False
                    self.endpoint_identity = None
                    for future in self.pending.values():
                        if not future.done():
                            future.set_exception(IPCError("桌面连接已断开"))
            if disconnected:
                self.on_disconnect()
