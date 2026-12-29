"""Local Unix-socket / loopback IPC server for Antigravity lifecycle hooks."""
import json
import logging
import os
from pathlib import Path
import secrets
import socket
import struct
import threading
import time
import uuid

from .model import format_tool_call, gateway_id

LOG = logging.getLogger(__name__)
HEARTBEAT_TTL = 300.0
APPROVAL_TIMEOUT = 285.0
MAX_FRAME_BYTES = 4 * 1024 * 1024
_FRAME_READ_TIMEOUT = 10.0
_MAX_CLIENT_CONCURRENCY = 64
_MAX_TRACKED_SESSIONS = 512
_HOOK_NAMES = {
    'session_start': 'SessionStart', 'pre_invocation': 'PreInvocation', 'post_invocation': 'PostInvocation',
    'pre_tool_use': 'PreToolUse', 'post_tool_use': 'PostToolUse', 'stop': 'Stop',
}


def conversation_id(payload):
    if not isinstance(payload, dict) or any(key in payload for key in (
            'conversation_id', 'root_conversation_id', 'transcript_path', 'artifact_directory_path')):
        return ''
    value = payload.get('conversationId')
    return value if isinstance(value, str) else ''


def _native_identity(event, payload):
    if event not in _HOOK_NAMES or payload.get('hookEventName') != _HOOK_NAMES[event]:
        return False
    for value in (conversation_id(payload), payload.get('rootConversationId')):
        if not isinstance(value, str):
            return False
        try:
            identifier = uuid.UUID(value)
        except ValueError:
            return False
        if not identifier.int or str(identifier) != value.lower():
            return False
    return any(isinstance(payload.get(key), str) and payload[key].strip()
               for key in ('transcriptPath', 'artifactDirectoryPath'))


def _counter(payload, key):
    value = payload.get(key)
    return value if type(value) is int and 0 <= value < 2 ** 64 else None


def _read_frame(conn):
    header = b''
    while len(header) < 4:
        chunk = conn.recv(4 - len(header))
        if not chunk:
            return None
        header += chunk
    (length,) = struct.unpack('>I', header)
    if length <= 0 or length > MAX_FRAME_BYTES:
        return None
    data = bytearray()
    while len(data) < length:
        chunk = conn.recv(min(65536, length - len(data)))
        if not chunk:
            return None
        data.extend(chunk)
    return json.loads(data.decode('utf-8', errors='replace'))


def _write_frame(conn, payload):
    raw = json.dumps(payload, ensure_ascii=False).encode('utf-8')
    conn.sendall(struct.pack('>I', len(raw)) + raw)


def _verify_peer_uid(conn):
    """On Linux AF_UNIX sockets, verify the connecting process belongs to the same UID."""
    if conn.family != getattr(socket, 'AF_UNIX', None) or not hasattr(socket, 'SO_PEERCRED') or not hasattr(os, 'geteuid'):
        return True
    try:
        creds = conn.getsockopt(socket.SOL_SOCKET, socket.SO_PEERCRED, struct.calcsize('3i'))
        _, uid, _ = struct.unpack('3i', creds)
        return uid == os.geteuid()
    except OSError:
        return False


class _PendingApproval:
    def __init__(self, request_id, conversation_id, tool_name, tool_args, prompt):
        self.id = request_id
        self.conversation_id = conversation_id
        self.tool_name = tool_name
        self.tool_args = tool_args
        self.prompt = prompt
        self.event = threading.Event()
        self.decision = None
        self.reason = None
        self.stopped = False
        self.created_at = time.time()


class HookIPCServer:
    """Coordinate PreToolUse approvals, follow-up message queues, and heartbeats."""

    def __init__(self, state_dir, *, session_resolver=None, session_events=None):
        self.session_events = session_events
        self.session_resolver = session_resolver
        self.state_dir = Path(state_dir).resolve()
        self.state_dir.mkdir(parents=True, exist_ok=True, mode=0o700)
        try:
            os.chmod(self.state_dir, 0o700)
        except OSError:
            pass

        self.endpoint_file = self.state_dir / 'hook-endpoint.json'
        self.queues_file = self.state_dir / 'queues.json'
        self.permissions_file = self.state_dir / 'permissions.json'
        self.sock_path = self.state_dir / 'hook.sock'
        self.token = secrets.token_hex(32)

        self._lock = threading.Lock()
        self._heartbeats = {}
        self._surface_hints = {}
        self._pending = {}
        self._stop_requests = set()
        self._stop_meta = {}
        self._last_initial_steps = {}
        self._queues = self._load_json(self.queues_file, {})
        self._permissions = self._load_json(self.permissions_file, {})

        self._server_sock = None
        self._closed = False
        self._thread = None
        self._client_slots = threading.BoundedSemaphore(_MAX_CLIENT_CONCURRENCY)
        self._start_server()

    @staticmethod
    def _load_json(path, default):
        try:
            if path.is_file():
                data = json.loads(path.read_text(encoding='utf-8'))
                if isinstance(data, dict):
                    return data
        except (OSError, ValueError):
            pass
        return dict(default)

    def _save_json(self, path, data):
        tmp = path.with_suffix('.tmp')
        try:
            tmp.write_text(json.dumps(data, ensure_ascii=False, indent=2), encoding='utf-8')
            os.chmod(tmp, 0o600)
            tmp.replace(path)
        except OSError:
            try:
                tmp.unlink()
            except OSError:
                pass
            raise

    def _start_server(self):
        use_unix = hasattr(socket, 'AF_UNIX') and os.name != 'nt' and len(os.fsencode(self.sock_path)) < 100
        if use_unix:
            try:
                if self.sock_path.exists() or self.sock_path.is_symlink():
                    self.sock_path.unlink()
            except OSError:
                pass
            sock = socket.socket(socket.AF_UNIX, socket.SOCK_STREAM)
            sock.bind(str(self.sock_path))
            try:
                os.chmod(self.sock_path, 0o600)
            except OSError:
                pass
            sock.listen(16)
            endpoint = {'transport': 'unix', 'address': str(self.sock_path), 'token': self.token}
        else:
            sock = socket.socket(socket.AF_INET, socket.SOCK_STREAM)
            sock.bind(('127.0.0.1', 0))
            sock.listen(16)
            host, port = sock.getsockname()[:2]
            endpoint = {'transport': 'tcp', 'host': host, 'port': port, 'token': self.token}

        self._server_sock = sock
        self._save_json(self.endpoint_file, endpoint)
        self._thread = threading.Thread(target=self._accept_loop, name='antigravity-hook-ipc', daemon=True)
        self._thread.start()

    def close(self):
        with self._lock:
            self._closed = True
            pending_items = list(self._pending.values())
            self._pending.clear()
        for item in pending_items:
            item.decision = 'ask'
            item.event.set()
        if self._server_sock is not None:
            try:
                self._server_sock.close()
            except OSError:
                pass
            self._server_sock = None
        for path in (self.sock_path, self.endpoint_file):
            try:
                if path.exists():
                    path.unlink()
            except OSError:
                pass

    def _accept_loop(self):
        while not self._closed and self._server_sock is not None:
            try:
                conn, _ = self._server_sock.accept()
            except OSError:
                break
            if not self._client_slots.acquire(blocking=False):
                LOG.warning('Antigravity hook IPC rejected connection: concurrency limit reached')
                try:
                    conn.close()
                except OSError:
                    pass
                continue
            try:
                threading.Thread(
                    target=self._handle_client, args=(conn,), kwargs={'release_slot': True}, daemon=True,
                ).start()
            except Exception:
                self._client_slots.release()
                try:
                    conn.close()
                except OSError:
                    pass

    def _handle_client(self, conn, *, release_slot=False):
        try:
            with conn:
                conn.settimeout(_FRAME_READ_TIMEOUT)
                if not _verify_peer_uid(conn):
                    return
                try:
                    req = _read_frame(conn)
                except (OSError, ValueError):
                    return
                if not isinstance(req, dict) or req.get('token') != self.token:
                    return
                event = str(req.get('event') or '')
                payload = req.get('payload')
                if not isinstance(payload, dict):
                    payload = {}
                conn.settimeout(APPROVAL_TIMEOUT + 10.0)
                try:
                    resp = self.dispatch_hook_event(event, payload)
                except Exception as exc:
                    LOG.warning('Antigravity hook dispatch failed: %s', type(exc).__name__)
                    return
                try:
                    _write_frame(conn, resp)
                except OSError:
                    # A partial reply may already have reached the Hook. Other Hooks
                    # or user edits can also consume the queue; never restore a snapshot.
                    return
        finally:
            if release_slot:
                self._client_slots.release()

    def _resolve_cid(self, payload):
        return (
            self.session_resolver(payload)
            if self.session_resolver
            else conversation_id(payload)
        )

    def dispatch_hook_event(self, event, payload):
        """Process a hook event payload and return the Antigravity stdout JSON dict."""
        fallback = {'decision': 'ask'} if event == 'pre_tool_use' else {}
        if not isinstance(payload, dict) or not _native_identity(event, payload):
            return fallback
        cid = self._resolve_cid(payload)
        if not cid:
            return fallback
        invocation = event in ('pre_invocation', 'post_invocation')
        if any('_' in key for key in payload) or (invocation and (
                _counter(payload, 'invocationNum') is None or _counter(payload, 'initialNumSteps') is None)):
            with self._lock:
                if invocation and cid in self._stop_requests:
                    return {'terminationBehavior': 'terminate'}
            return fallback
        if event == 'stop' and (_counter(payload, 'executionNum') is None
                or type(payload.get('continuationActive')) is not bool
                or type(payload.get('fullyIdle')) is not bool
                or not isinstance(payload.get('terminationReason'), str)):
            return fallback
        if event == 'pre_tool_use':
            call = payload.get('toolCall')
            if not isinstance(call, dict) or not isinstance(call.get('args'), dict) or not call.get('name'):
                return fallback
            if call['name'] == 'run_command' and any(key in call['args'] for key in ('command', 'cwd')):
                return fallback
        return self._dispatch_resolved(cid, event, payload)

    def _prune_session_maps_locked(self):
        if (len(self._heartbeats) <= _MAX_TRACKED_SESSIONS
                and len(self._surface_hints) <= _MAX_TRACKED_SESSIONS
                and len(self._last_initial_steps) <= _MAX_TRACKED_SESSIONS):
            return
        now = time.monotonic()
        protected = (
            set(self._stop_requests)
            | {sid for sid, items in self._queues.items() if items}
            | {p.conversation_id for p in self._pending.values()}
        )
        expired_hb = [
            sid for sid, ts in self._heartbeats.items()
            if sid not in protected and (now - ts) > (HEARTBEAT_TTL * 2.0)
        ]
        for sid in expired_hb:
            self._heartbeats.pop(sid, None)
            self._surface_hints.pop(sid, None)
            self._last_initial_steps.pop(sid, None)
        for mapping in (self._heartbeats, self._surface_hints, self._last_initial_steps):
            if len(mapping) <= _MAX_TRACKED_SESSIONS:
                continue
            evictable = sorted(
                (k for k in mapping if k not in protected),
                key=lambda k: self._heartbeats.get(k, 0.0),
            )
            excess = len(mapping) - _MAX_TRACKED_SESSIONS
            for k in evictable[:excess]:
                mapping.pop(k, None)

    def _dispatch_resolved(self, cid, event, payload):
        if not cid:
            return {'decision': 'ask'} if event == 'pre_tool_use' else {}
        try:
            return self._handle_event(cid, event, payload)
        finally:
            # Signal after updating heartbeat/approval/queue state. A Stop may
            # immediately continue, so it never declares the turn finished.
            if self.session_events and event in ('session_start', 'pre_invocation', 'post_invocation',
                                                 'pre_tool_use', 'post_tool_use', 'stop'):
                self.session_events.publish(cid)

    def _handle_event(self, cid, event, payload):
        transcript_path = str(payload.get('transcriptPath') or '')
        if event == 'pre_invocation':
            if transcript_path:
                with self._lock:
                    self._surface_hints[cid] = transcript_path
                    self._prune_session_maps_locked()
            return self._handle_pre_invocation(cid, payload)
        initial_steps = _counter(payload, 'initialNumSteps')
        with self._lock:
            if cid not in self._stop_requests:
                self._heartbeats[cid] = time.monotonic()
                if initial_steps is not None:
                    self._last_initial_steps[cid] = max(initial_steps, self._last_initial_steps.get(cid, initial_steps))
            if transcript_path:
                self._surface_hints[cid] = transcript_path
            self._prune_session_maps_locked()

        if event == 'pre_tool_use':
            return self._handle_pre_tool_use(cid, payload)
        if event == 'post_invocation':
            return self._handle_post_invocation(cid, payload)
        if event == 'stop':
            return self._handle_stop(cid, payload)
        return {}

    def _handle_pre_invocation(self, cid, payload):
        if not cid:
            return {}
        invocation_num = _counter(payload, 'invocationNum')
        initial_steps = _counter(payload, 'initialNumSteps')
        with self._lock:
            if cid not in self._stop_requests:
                self._heartbeats[cid] = time.monotonic()
                if initial_steps is not None:
                    self._last_initial_steps[cid] = max(initial_steps, self._last_initial_steps.get(cid, initial_steps))
                self._prune_session_maps_locked()
                return {}
            meta = self._stop_meta.setdefault(cid, {'stopped_at_steps': None})
            # A terminal acknowledgement does not identify a new user turn.
            # Require the first invocation and strictly advancing native steps.
            is_first_invocation = invocation_num == 1
            advanced_turn = (
                is_first_invocation
                and initial_steps is not None
                and meta.get('stopped_at_steps') is not None
                and initial_steps > meta['stopped_at_steps']
            )
            if advanced_turn:
                self._stop_requests.discard(cid)
                self._stop_meta.pop(cid, None)
                self._heartbeats[cid] = time.monotonic()
                if initial_steps is not None:
                    self._last_initial_steps[cid] = max(initial_steps, self._last_initial_steps.get(cid, initial_steps))
                self._prune_session_maps_locked()
                return {}
            if initial_steps is not None and meta.get('stopped_at_steps') is None:
                meta['stopped_at_steps'] = initial_steps
            self._heartbeats.pop(cid, None)
            return {'terminationBehavior': 'terminate'}

    def _handle_pre_tool_use(self, cid, payload):
        if not cid:
            return {'decision': 'ask'}
        with self._lock:
            if cid in self._stop_requests:
                return {'decision': 'deny', 'reason': '手机端已停止当前操作'}
            # The resolver has bound this native conversation to its source.
            # App approvals belong to the native request shared by every client.
            # Ignore legacy routing (including auto-allow) without rewriting it.
            native = conversation_id(payload)
            if native and cid == gateway_id('app', native):
                return {'decision': 'ask'}
            mode = self._permissions.get(cid, 'desktop')
            if mode == 'auto-allow':
                return {'decision': 'allow'}
            if mode != 'mobile-ask':
                # Default 'desktop' mode: let desktop Antigravity handle permission prompts natively
                return {'decision': 'ask'}

        tool_call = payload.get('toolCall') if isinstance(payload.get('toolCall'), dict) else {}
        tool_name = str(tool_call.get('name') or 'tool')
        tool_args = tool_call.get('args') if isinstance(tool_call.get('args'), dict) else {}
        request_id = f'agy-perm-{uuid.uuid4().hex[:12]}'
        kind = 'fileChange' if 'file' in tool_name or 'write' in tool_name or 'edit' in tool_name else 'commandExecution'
        title = f'Antigravity 请求执行 {tool_name}'
        text = format_tool_call({'name': tool_name, 'args': tool_args})
        prompt = {
            'id': request_id,
            'kind': kind,
            'tool': tool_name,
            'title': title,
            'text': text,
            'needsInput': False,
            'input': {
                'summary': text,
                **({'args': tool_args} if tool_args else {}),
            },
            'questions': [],
            'permissions': {},
            'decisions': [
                {'id': 'accept', 'label': '允许本次'},
                {'id': 'decline', 'label': '拒绝'},
            ],
            'options': [
                {'id': 'accept', 'label': '允许 (Allow)'},
                {'id': 'decline', 'label': '拒绝 (Deny)'},
            ],
        }
        pending = _PendingApproval(request_id, cid, tool_name, tool_args, prompt)
        with self._lock:
            if cid in self._stop_requests:
                return {'decision': 'deny', 'reason': '手机端已停止当前操作'}
            if self._closed:
                return {'decision': 'ask'}
            self._pending[request_id] = pending

        try:
            if self.session_events:
                self.session_events.publish(cid)
            signaled = pending.event.wait(timeout=APPROVAL_TIMEOUT)
            with self._lock:
                # An explicit next turn may clear the session marker before this waiter resumes.
                if pending.stopped or cid in self._stop_requests:
                    return {'decision': 'deny', 'reason': '手机端已停止当前操作'}
                self._heartbeats[cid] = time.monotonic()
                if not signaled or pending.decision not in ('allow', 'deny'):
                    return {'decision': 'ask'}
                if pending.decision == 'allow':
                    return {'decision': 'allow'}
                return {
                    'decision': 'deny',
                    'reason': pending.reason or '手机端已拒绝此操作 (Denied from mobile bridge)',
                }
        finally:
            with self._lock:
                self._pending.pop(request_id, None)

    def _pop_queued_texts(self, cid, *, modes=None):
        items = list(self._queues.get(cid) or [])
        if not items:
            return []
        popped = []
        remaining = []
        for item in items:
            if not isinstance(item, dict):
                continue
            item_mode = str(item.get('mode') or 'queue')
            if modes is None or item_mode in modes:
                text = str(item.get('text') or '').strip()
                if text:
                    popped.append(text)
            else:
                remaining.append(item)
        next_queues = dict(self._queues)
        if remaining:
            next_queues[cid] = remaining
        else:
            next_queues.pop(cid, None)
        self._save_json(self.queues_file, next_queues)
        self._queues = next_queues
        return popped

    def _handle_post_invocation(self, cid, payload=None):
        if not cid:
            return {}
        initial_steps = _counter(payload, 'initialNumSteps')
        with self._lock:
            if cid in self._stop_requests:
                # A stopped invocation cannot re-enable tools or queued delivery.
                meta = self._stop_meta.setdefault(cid, {'stopped_at_steps': None})
                if initial_steps is not None and meta.get('stopped_at_steps') is None:
                    meta['stopped_at_steps'] = initial_steps
                self._heartbeats.pop(cid, None)
                return {'terminationBehavior': 'terminate'}
            texts = self._pop_queued_texts(cid, modes={'steer'})
        if not texts:
            return {}
        combined = '\n\n'.join(texts)
        return {
            'injectSteps': [{'userMessage': combined}],
            'terminationBehavior': 'force_continue',
        }

    def _handle_stop(self, cid, payload):
        if not cid:
            return {}
        with self._lock:
            if cid in self._stop_requests:
                self._heartbeats.pop(cid, None)
                return {}
            if (payload.get('fullyIdle') is not True or payload.get('terminationReason') != 'NO_TOOL_CALL'
                    or payload.get('continuationActive') is not False or _counter(payload, 'executionNum') != 0):
                self._heartbeats.pop(cid, None)
                return {}
            texts = self._pop_queued_texts(cid)
            if not texts:
                self._heartbeats.pop(cid, None)
                return {}
        combined = '\n\n'.join(texts)
        return {
            'decision': 'continue',
            'reason': f'手机端发来新追问，请直接继续处理并回复用户：\n\n{combined}',
        }

    def has_recent_heartbeat(self, conversation_id, ttl=HEARTBEAT_TTL):
        with self._lock:
            ts = self._heartbeats.get(conversation_id)
            if ts is None:
                return False
            if (time.monotonic() - ts) <= ttl:
                return True
            return any(p.conversation_id == conversation_id for p in self._pending.values())

    def assert_account_idle(self, *, session_label=None):
        with self._lock:
            pending_count = len(self._pending)
            queued_rows = [(sid, len(items)) for sid, items in self._queues.items() if items]
            if not pending_count and not queued_rows:
                return
            parts = []
            if pending_count:
                parts.append(f'待确认审批 {pending_count} 项')
            if queued_rows:
                shown = []
                for sid, count in queued_rows[:3]:
                    label = ''
                    if callable(session_label):
                        try:
                            label = str(session_label(sid) or '').strip()
                        except Exception:
                            label = ''
                    if label:
                        label = label[:24] + ('…' if len(label) > 24 else '')
                    else:
                        label = str(sid)[:8]
                    shown.append(f'{label}({count}条)')
                suffix = f' 等 {len(queued_rows)} 个聊天' if len(queued_rows) > 3 else ''
                parts.append('排队消息：' + '、'.join(shown) + suffix)
            raise ValueError(f'Antigravity 有待确认或排队消息（{"；".join(parts)}），请先在对应聊天中处理或取消后再切换账号')

    def pending_approvals_for(self, conversation_id):
        with self._lock:
            return [
                dict(item.prompt)
                for item in self._pending.values()
                if item.conversation_id == conversation_id
            ]

    def has_pending_approvals(self, conversation_id):
        with self._lock:
            return any(item.conversation_id == conversation_id for item in self._pending.values())

    def resolve_approval(self, conversation_id, request_id, decision_raw):
        with self._lock:
            pending = self._pending.get(request_id)
            if pending is None or pending.conversation_id != conversation_id:
                raise ValueError('该审批请求已过期或已在电脑端处理')
            normalized = str(decision_raw or '').strip().lower()
            if normalized in ('accept', 'allow', 'approve', 'approved', 'yes'):
                pending.decision = 'allow'
            else:
                pending.decision = 'deny'
            pending.event.set()

    def enqueue_follow_up(self, conversation_id, text, mode='queue'):
        cleaned = str(text or '').strip()
        if not cleaned:
            raise ValueError('消息内容不能为空')
        normalized_mode = 'steer' if str(mode or '').strip() == 'steer' else 'queue'
        entry = {
            'id': f'q-{uuid.uuid4().hex[:8]}',
            'text': cleaned,
            'mode': normalized_mode,
            'createdAt': time.time(),
        }
        with self._lock:
            bucket = list(self._queues.get(conversation_id) or [])
            bucket.append(entry)
            next_queues = {**self._queues, conversation_id: bucket}
            self._save_json(self.queues_file, next_queues)
            self._queues = next_queues
        return dict(entry)

    def queued_messages_for(self, conversation_id):
        with self._lock:
            items = list(self._queues.get(conversation_id) or [])
        out = []
        for idx, item in enumerate(items):
            if not isinstance(item, dict):
                continue
            text = str(item.get('text') or '').strip()
            if not text:
                continue
            item_mode = str(item.get('mode') or 'queue')
            title = (
                '补充当前任务（当前步骤完成后发送）'
                if item_mode == 'steer'
                else '完成后发送（已排队，当前任务结束后发送）'
            )
            out.append({
                'id': str(item.get('id') or f'queued-{idx}'),
                'role': 'user',
                'title': title,
                'text': text,
                'mode': item_mode,
            })
        return out

    def get_queued_items(self, conversation_id):
        with self._lock:
            items = list(self._queues.get(conversation_id) or [])
        out = []
        for idx, item in enumerate(items):
            if not isinstance(item, dict):
                continue
            text = str(item.get('text') or '').strip()
            if not text:
                continue
            item_mode = str(item.get('mode') or 'queue')
            out.append({
                'id': str(item.get('id') or f'q-{idx}'),
                'text': text,
                'mode': item_mode,
                'createdAt': item.get('createdAt'),
                'status': 'queued',
            })
        return out

    def pop_next_queued_item(self, conversation_id):
        with self._lock:
            items = list(self._queues.get(conversation_id) or [])
            if not items:
                return None
            first = items.pop(0)
            next_queues = dict(self._queues)
            if items:
                next_queues[conversation_id] = items
            else:
                next_queues.pop(conversation_id, None)
            self._save_json(self.queues_file, next_queues)
            self._queues = next_queues
            return first

    def reinsert_queued_item(self, conversation_id, item):
        if not item or not isinstance(item, dict):
            return
        with self._lock:
            items = list(self._queues.get(conversation_id) or [])
            item_id = str(item.get('id') or '')
            if not any(str(x.get('id') or '') == item_id for x in items if isinstance(x, dict)):
                items.insert(0, dict(item))
                next_queues = {**self._queues, conversation_id: items}
                self._save_json(self.queues_file, next_queues)
                self._queues = next_queues

    def update_queue_mode(self, conversation_id, queue_id, mode):
        normalized_mode = 'steer' if str(mode or '').strip() == 'steer' else 'queue'
        with self._lock:
            items = list(self._queues.get(conversation_id) or [])
            updated = []
            target = None
            for idx, item in enumerate(items):
                if not isinstance(item, dict):
                    continue
                item_id = str(item.get('id') or f'q-{idx}')
                if target is None and item_id == str(queue_id):
                    target = {**item, 'id': item_id, 'mode': normalized_mode}
                    updated.append(target)
                else:
                    updated.append(item)
            if target is not None:
                next_queues = {**self._queues, conversation_id: updated}
                self._save_json(self.queues_file, next_queues)
                self._queues = next_queues
                return dict(target)
        return None

    def remove_queued_item(self, conversation_id, queue_id):
        with self._lock:
            items = list(self._queues.get(conversation_id) or [])
            remaining = []
            removed = None
            for idx, item in enumerate(items):
                if not isinstance(item, dict):
                    continue
                item_id = str(item.get('id') or f'q-{idx}')
                if removed is None and item_id == str(queue_id):
                    removed = {**item, 'id': item_id}
                else:
                    remaining.append(item)
            if removed is not None:
                next_queues = dict(self._queues)
                if remaining:
                    next_queues[conversation_id] = remaining
                else:
                    next_queues.pop(conversation_id, None)
                self._save_json(self.queues_file, next_queues)
                self._queues = next_queues
                return removed
        return None

    def begin_user_turn(self, conversation_id):
        """Clear a stale stop only before an explicit, native-idle-verified send."""
        with self._lock:
            self._stop_requests.discard(conversation_id)
            self._stop_meta.pop(conversation_id, None)

    def request_stop(self, conversation_id):
        with self._lock:
            self._stop_requests.add(conversation_id)
            self._stop_meta[conversation_id] = {
                'stopped_at_steps': self._last_initial_steps.get(conversation_id),
            }
            self._heartbeats.pop(conversation_id, None)
            for item in list(self._pending.values()):
                if item.conversation_id == conversation_id:
                    item.stopped = True
                    item.decision = 'deny'
                    item.reason = '手机端已停止当前操作'
                    item.event.set()

    def permission_mode(self, conversation_id):
        with self._lock:
            mode = self._permissions.get(conversation_id, 'desktop')
        return mode if mode in ('desktop', 'mobile-ask', 'auto-allow') else 'desktop'

    def set_permission_mode(self, conversation_id, mode):
        if mode not in ('desktop', 'mobile-ask', 'auto-allow'):
            raise ValueError('不支持的审批模式')
        with self._lock:
            next_permissions = {**self._permissions, conversation_id: mode}
            self._save_json(self.permissions_file, next_permissions)
            self._permissions = next_permissions
        return mode
