"""Private DevTools pipe transport for the isolated ZCode prototype."""

import json
import math
import os
import secrets
import select
import threading
import tempfile
from contextlib import ExitStack
import time

from bridge.features.sessions.stream_json import has_stored_text, iter_wire_json, read_record
from bridge.clients.zcode.installation import renderer_url
from bridge.clients.zcode.transport import bind_workspace_registry, expression, needs_workspace_registry, operation_timeout


# The shared adapter accepts files up to 20 MiB, including their base64 encoding.
MAX_FRAME = 64 * 1024 * 1024
KEYS = frozenset(
    (
        "action",
        "anchorSessionId",
        "binding",
        "body",
        "commandId",
        "expectedRuntime",
        "expiresAt",
        "sessionId",
        "workspace",
    )
)
ACTIONS = frozenset(
    (
        "application",
        "projects",
        "target",
        "account",
        "login-prepare",
        "login-commit",
        "login-verify",
        "quota",
        "lifecycle",
        "attach",
        "detach",
        "list",
        "create",
        "detail",
        "history",
        "receipt",
        "tasks",
        "stop-task",
        "catalog",
        "send",
        "stop",
        "respond",
        "settings",
        "access",
        "work-mode",
        "goal",
        "compact",
        "fork",
        "edit-message",
        "rename",
    )
)


def gateway_serve_arguments(profile):
    """Exact gateway roles, including the credential guard used after updates."""
    base = ['serve', '--data-dir', str(profile)]
    return [base + list(flags) for flags in (
        (), ('--connection-secrets-stdin',), ('--defer-legacy-credentials',),
        ('--connection-secrets-stdin', '--defer-legacy-credentials'),
        ('--defer-legacy-credentials', '--connection-secrets-stdin'),
    )]


def remaining(deadline):
    left = deadline - time.monotonic()
    if left <= 0:
        raise TimeoutError("ZCode pipe request timed out; check the original receipt")
    return left


def history_request(request):
    return (request.get("command") == "operation" and isinstance(request.get("native"), dict)
            and request["native"].get("action") in ("history", "detail"))


def write_packet(value, send, *, history=False):
    """Only verified history replies may span multiple private frames."""
    if history and has_stored_text(value):
        chunks = iter_wire_json(value)
    else:
        data = json.dumps(value, ensure_ascii=False, separators=(",", ":")).encode()
        if len(data) <= MAX_FRAME:
            send(data)
            return
        if not history:
            raise ValueError("ZCode private packet too large")
        chunks = (data[i:i+64*1024] for i in range(0, len(data), 64*1024))
    # A raw NUL cannot be a complete JSON document or part of its UTF-8 text.
    send(b"\0")
    pending = bytearray()
    for chunk in chunks:
        pending.extend(chunk)
        if len(pending) >= 256 * 1024:
            send(bytes(pending))
            pending.clear()
    if pending:
        send(bytes(pending))
    send(b"\0")


def read_packet(receive, *, history=False):
    raw = receive()
    if raw != b"\0" or not history:
        return json.loads(raw)
    with tempfile.TemporaryFile() as spool:
        while True:
            part = receive()
            if part == b"\0":
                break
            if not part:
                raise EOFError("Incomplete ZCode history reply")
            spool.write(part)
        length = spool.tell()
        spool.seek(0)
        return read_record(spool, length)


class QuitUnsupported(ValueError):
    pass


class PipeTransport:
    """Single-reader transaction stream. Its caller owns both file descriptors."""

    def __init__(self, to_app, from_app, application, *, stream=None):
        self.stream = stream
        self.to_app = to_app
        self.from_app = from_app
        self.window_url = renderer_url(application)
        self._lock = threading.Lock()
        self._buffer = bytearray()
        self._next_id = secrets.randbelow(1 << 30) + 1
        self._broken = False
        if stream is None:
            os.set_blocking(to_app, False)
            os.set_blocking(from_app, False)

    @property
    def broken(self):
        return self._broken

    def _write(self, data, deadline):
        if len(data) > MAX_FRAME:
            raise ValueError("ZCode pipe request too large")
        packet = memoryview(data + b"\0")
        written = 0
        try:
            while written < len(packet):
                if self.stream is not None:
                    count = self.stream.write(packet[written:], deadline)
                else:
                    if not select.select([], [self.to_app], [], remaining(deadline))[1]:
                        raise TimeoutError("ZCode pipe write timed out")
                    try:
                        count = os.write(self.to_app, packet[written:])
                    except BlockingIOError:
                        continue
                if not count:
                    raise EOFError("ZCode pipe closed")
                written += count
        except BaseException:
            if written or self.stream is not None:
                # Another command cannot safely follow an incomplete frame.
                self._broken = True
            raise

    def _read(self, deadline, *, history=False):
        searched = 0
        with ExitStack() as files:
            spool = None
            while True:
                end = self._buffer.find(0, searched)
                size = end if end >= 0 else len(self._buffer)
                if not history and size > MAX_FRAME:
                    self._broken = True
                    raise ValueError("ZCode pipe reply too large")
                if history and size > 128 * 1024 and spool is None:
                    spool = files.enter_context(tempfile.TemporaryFile())
                if end >= 0:
                    raw = self._buffer[:end]
                    del self._buffer[: end + 1]
                    if spool is None:
                        return json.loads(raw)
                    spool.write(raw)
                    length = spool.tell()
                    spool.seek(0)
                    return read_record(spool, length)
                if spool is not None:
                    spool.write(self._buffer)
                    self._buffer.clear()
                searched = len(self._buffer)
                if self.stream is not None:
                    chunk = self.stream.read(64 * 1024, deadline)
                else:
                    if not select.select([self.from_app], [], [], remaining(deadline))[0]:
                        raise TimeoutError("ZCode pipe reply timed out")
                    try:
                        chunk = os.read(self.from_app, 64 * 1024)
                    except BlockingIOError:
                        continue
                if not chunk:
                    self._broken = True
                    raise EOFError("ZCode pipe closed")
                self._buffer.extend(chunk)

    def _rpc(self, method, params, deadline, session=None, *, history=False):
        remaining(deadline)
        if self._broken or self._next_id >= (1 << 31):
            raise ValueError("ZCode pipe must be reopened and verified")
        seq = self._next_id
        self._next_id += 1
        query = {"id": seq, "method": method, "params": params}
        if session:
            query["sessionId"] = session
        self._write(json.dumps(query, ensure_ascii=False, separators=(",", ":")).encode(), deadline)
        while True:
            remaining(deadline)
            reply = self._read(deadline, history=history)
            if not isinstance(reply, dict) or reply.get("id") != seq or reply.get("sessionId") != session:
                continue
            if reply.get("error"):
                if method == "Browser.close" and reply["error"].get("code") == -32601:
                    raise QuitUnsupported("ZCode 没有提供原生退出命令")
                raise ValueError("ZCode DevTools: " + str(reply["error"].get("message"))[:400])
            return reply["result"]

    def _with_window(self, request, deadline):
        rows = self._rpc("Target.getTargets", {}, deadline)["targetInfos"]
        matches = [
            row
            for row in rows
            if row.get("type") == "page"
            and row.get("url", "").split("?")[0].split("#")[0] == self.window_url
        ]
        if not matches and request["action"] == "application":
            return {"ready": False, "stage": "window"}
        if len(matches) != 1 or not matches[0].get("targetId"):
            raise ValueError("原 ZCode 窗口尚未就绪或无法唯一定位")
        session = self._rpc(
            "Target.attachToTarget", {"targetId": matches[0]["targetId"], "flatten": True}, deadline
        )["sessionId"]
        if not isinstance(session, str) or not session:
            raise ValueError("原 ZCode 窗口没有返回调试会话")

        def page(method, params):
            if method == "Runtime.evaluate":
                guard = json.dumps(self.window_url)
                value = params["expression"]
                params = {
                    **params,
                    "expression": '(() => { if (location.href.split("?")[0].split("#")[0] !== '
                    + guard
                    + ') throw Error("原窗口地址已变化"); return '
                    + value
                    + "; })()",
                }
            if method == "Runtime.evaluate" and request["action"] in ("history", "detail"):
                return self._rpc(method, params, deadline, session, history=True)
            return self._rpc(method, params, deadline, session)

        try:
            if request["action"] in ("login-prepare", "login-commit", "login-verify"):
                return self._desktop_login(page, request)
            if needs_workspace_registry(request):
                bind_workspace_registry(page, request)
            result = page(
                "Runtime.evaluate",
                {"expression": expression(request), "awaitPromise": True, "returnByValue": True},
            )
            if result.get("exceptionDetails"):
                detail = result["exceptionDetails"]
                raise ValueError(
                    str(detail.get("exception", {}).get("description") or detail.get("text"))[:1000]
                )
            return result["result"].get("value")
        finally:
            # This releases the temporary DevTools target only, never the native
            # conversation lease. Preserve an accepted reply if cleanup fails.
            try:
                self._rpc("Target.detachFromTarget", {"sessionId": session}, time.monotonic() + 0.5)
            except (OSError, EOFError, ValueError, KeyError):
                pass

    def _desktop_login(self, page, request):
        # Keep sign-in data out of evaluated source, script URLs and exceptions.
        # Use only the original local page in the pinned, private pipe session.
        from bridge.clients.zcode.transport import renderer_source
        failed = "未能核验桌面登录，请在 ZCode 中检查当前账号"
        try:
            target = page("Runtime.evaluate", {"expression": "globalThis", "returnByValue": False})
            obj = target["result"]["objectId"]
            reply = page("Runtime.callFunctionOn", {
                "objectId": obj, "awaitPromise": True, "returnByValue": True, "silent": True,
                "functionDeclaration": "function(input){if(location.href.split('?')[0].split('#')[0]!=="
                    + json.dumps(self.window_url) + ")return;return (" + renderer_source() + ")(input)}",
                "arguments": [{"value": request}],
            })
            result = reply["result"]["value"]
            allowed = {
                "login-prepare": ("prepared", "busy", "unsupported"),
                "login-commit": ("applied", "restored", "changed", "busy", "unsupported", "unknown"),
                "login-verify": ("verified", "waiting", "changed", "unsupported"),
            }
            if not isinstance(result, dict) or result.get("state") not in allowed[request["action"]]:
                raise ValueError(failed)
            if result["state"] == "applied":
                page("Page.reload", {})
            if result["state"] == "prepared" and type(result.get("hasRuntime")) is bool:
                receipt = {"state": "prepared", "hasRuntime": result["hasRuntime"]}
                if result.get("audited") is True:
                    receipt["audited"] = True
                return receipt
            if result["state"] == "verified":
                return {"state": "verified", "canCreate": result.get("canCreate") is True}
            return {"state": result["state"]}
        except Exception:
            raise ValueError(failed) from None

    def call(self, request):
        if not isinstance(request, dict) or request.get("action") not in ACTIONS:
            raise ValueError("未知的 ZCode 原生操作")
        now = time.time()
        limit = operation_timeout(request["action"])
        expiry = request.get("expiresAt", int((now + limit) * 1000))
        if type(expiry) not in (int, float) or not math.isfinite(expiry):
            raise ValueError("ZCode request deadline invalid")
        deadline = time.monotonic() + min(limit, (expiry / 1000) - now)
        try:
            if not self._lock.acquire(timeout=remaining(deadline)):
                raise TimeoutError("ZCode pipe is busy")
            try:
                return self._with_window(
                    {**request, "expiresAt": min(expiry, int((now + limit) * 1000))}, deadline
                )
            finally:
                self._lock.release()
        except TimeoutError:
            if request["action"] == "application" and not self.broken:
                return {"ready": False, "stage": "waiting"}
            raise

    def request_quit(self):
        # Called only through the separately authorized lifecycle operation.
        deadline = time.monotonic() + 5
        if not self._lock.acquire(timeout=remaining(deadline)):
            raise TimeoutError("ZCode 管道正忙，未提交退出")
        try:
            self._rpc("Browser.close", {}, deadline)
        finally:
            self._lock.release()

    def probe(self):
        value = self.call({"action": "application"})
        if not isinstance(value, dict) or value.get("ready") is not True:
            raise ValueError("ZCode 原 App 会话服务尚未就绪")
        return value
