"""One native Desktop stdio connection, with explicitly enabled Bridge calls.

The App remains the sole initializer; native notifications/approvals reach it.
Only request IDs are translated; no execution settings or responses are replayed.
"""
import io
import json
import logging
import secrets
import threading
from concurrent.futures import Future, TimeoutError

from .configuration import current_app_server
from .ipc_json import FrameReader, JsonLine, iter_wire_json
from .app_server import (AppServerUnavailable, AppServerUnknownResult, AppServerRequestNotSent,
                         AppServerMessageTooLarge)


MAX_LINE = 64 * 1024 * 1024
METADATA_METHODS = frozenset(('thread/fork', 'thread/list', 'thread/inject_items', 'thread/name/set',
                              'thread/read', 'thread/backgroundTerminals/list', 'thread/delete'))


def _forward_native_output(stream, router, stopped):
    # Popen keeps stdin unbuffered; reading lines from its raw stdout would
    # issue one OS read per byte and stall all replies behind large histories.
    with io.BufferedReader(stream) as buffered:
        while not stopped.is_set():
            reader = FrameReader(JsonLine(buffered), None, 1024 * 1024, native_rpc=True)
            message = reader.read(allow_eof=True)
            if message is None:
                return
            router.from_native(message)


def emit_native(output, message):
    # Callers hold the output lock for the full record, including its newline.
    for chunk in iter_wire_json(message):
        output.write(chunk)
    output.write(b'\n')
    output.flush()


class DesktopStdio:
    def __init__(self, write, emit, initialized, *, control_methods=()):
        self.write, self.emit, self.initialized = write, emit, initialized
        self.lock = threading.RLock()
        self.pending = {}
        self.prefix, self.sequence = secrets.token_hex(16) + ':', 0
        self.closed = False
        self.ready = False
        self.control_methods = frozenset(control_methods)
        self.server_requests = {}
        self.observer = None

    def _send(self, value):
        data = json.dumps(value, ensure_ascii=False, separators=(',', ':')).encode('utf-8') + b'\n'
        if len(data) > MAX_LINE + 1:
            raise AppServerMessageTooLarge('原生请求超过消息大小限制')
        self.write(data)

    def _identifier(self):
        self.sequence += 1
        return self.prefix + str(self.sequence)

    def from_app(self, message):
        with self.lock:
            if self.closed:
                raise AppServerUnavailable('原生桌面连接已关闭')
            if self.control_methods and 'method' not in message and 'id' in message:
                identifier = message['id']
                if identifier not in self.server_requests:
                    return
                self.server_requests.pop(identifier, None)
            value = message
            if 'method' in message and 'id' in message:
                identifier = self._identifier()
                binding = None
                if self.observer is not None and message.get('method') == 'thread/sample':
                    try:
                        binding = self.observer.predictions.observe(message)
                    except Exception:
                        # An optional suggestion must never prevent the App's own request.
                        logging.getLogger(__name__).debug('Desktop prediction not observed')
                self.pending[identifier] = ('app', message['id'], message.get('method'), message, binding)
                value = {**message, 'id': identifier}
            try:
                self._send(value)
            except Exception:
                if value is not message:
                    self.pending.pop(value['id'], None)
                raise

    def from_native(self, message):
        # Native requests use their own ID namespace. App approval responses go
        # back unchanged and never collide with a translated outbound request.
        if 'method' in message or 'id' not in message:
            with self.lock:
                if 'method' in message and 'id' in message:
                    self.server_requests[message['id']] = message
                if message.get('method') == 'serverRequest/resolved':
                    self.server_requests.pop((message.get('params') or {}).get('requestId'), None)
                if self.observer is not None:
                    try:
                        self.observer.native_event(message)
                    except Exception:
                        # Secondary normalization cannot interrupt the App's IO.
                        logging.getLogger(__name__).warning('Desktop control observer rejected a native event')
            self.emit(message)
            return
        with self.lock:
            pending = self.pending.pop(message['id'], None)
            if pending is None:
                return  # A late Bridge reply must never appear in the App.
            if pending[0] == 'bridge':
                pending[1].set_result(message)
                return
            _, identifier, method, request, binding = pending
            if method == 'initialize':
                # Always forward the App's own response. Only a supported handshake
                # can publish an owner or authorize Bridge requests on this stream.
                self.ready = False
                if current_app_server(message.get('result')):
                    self.initialized(message['result'])
                    self.ready = True
            if self.observer is not None:
                try:
                    if binding is not None:
                        self.observer.predictions.complete(binding, message.get('result'))
                    else:
                        self.observer.app_response(request, message)
                except Exception:
                    logging.getLogger(__name__).warning('Desktop control observer rejected a native response')
        self.emit({**message, 'id': identifier})

    def request_packet(self, method, params, timeout=90, *, before_send=None):
        if method not in METADATA_METHODS | self.control_methods or not isinstance(params, dict):
            raise AppServerRequestNotSent('此连接仅支持原生聊天元数据操作')
        if method == 'thread/read' and params.get('includeTurns') is not False:
            raise AppServerRequestNotSent('原生聊天只支持元数据和分页读取')
        future = Future()
        with self.lock:
            if self.closed or not self.ready:
                raise AppServerRequestNotSent('原生桌面连接尚未就绪')
            if before_send is not None and not before_send():
                raise AppServerRequestNotSent('原生会话状态已变化')
            identifier = self._identifier()
            self.pending[identifier] = ('bridge', future)
            try:
                self._send({'id': identifier, 'method': method, 'params': params})
            except AppServerMessageTooLarge as exc:
                self.pending.pop(identifier, None)
                raise AppServerRequestNotSent(str(exc)) from exc
            except Exception:
                self.pending.pop(identifier, None)
                raise
        try:
            response = future.result(timeout=timeout)
        except TimeoutError as exc:
            raise AppServerUnknownResult('原生操作结果尚未确认，不会重复提交') from exc
        finally:
            with self.lock:
                self.pending.pop(identifier, None)
        if 'result' not in response and 'error' not in response:
            raise AppServerUnknownResult('原生操作回执无效，不会重复提交')
        return response

    def respond(self, request_id, result, *, thread_id):
        with self.lock:
            pending = self.server_requests.get(request_id)
            if (not self.ready or self.closed or pending is None or
                    pending.get('params', {}).get('threadId') != thread_id):
                raise AppServerRequestNotSent('原生审批已处理或不属于当前聊天')
            self.server_requests.pop(request_id)
            self._send({'id': request_id, 'result': result})

    def close(self):
        with self.lock:
            self.closed = True
            self.ready = False
            for pending in self.pending.values():
                if pending[0] == 'bridge':
                    pending[1].set_exception(AppServerUnknownResult('原生连接已关闭，操作结果尚未确认'))
            self.pending.clear()
            self.server_requests.clear()
