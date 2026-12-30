"""Control the App's single stdio runtime through a private Bridge endpoint.

The upstream stream is never reinitialized or resumed by a passive follower.
Bridge snapshots use its existing internal IPC representation, not App broadcasts.
"""
import copy
import hmac
import json
import logging
import os
import secrets
import signal
import socket
import struct
import tempfile
import subprocess
import sys
import threading
import time
import uuid
from pathlib import Path

from bridge.features.sessions.model import is_reply, prediction_turn, retain_async_question_answers
from bridge.features.sessions.store import HISTORY_TURN_LIMIT

from .app_server import (AppServerError, AppServerRequestNotSent, AppServerUnavailable, AppServerUnsupported,
                         AppServerUnknownResult, response_result)
from .cli_session import CliSessions
from .composer_predictions import ComposerPredictions
from .prediction_options import configurable_sample
from .desktop_stdio import DesktopStdio, MAX_LINE, METADATA_METHODS, _forward_native_output, emit_native
from .ipc_json import iter_wire_json
from .ipc import DesktopIPC, IPCError, validate_stream_state
from .remote import AppHosts
from . import desktop_runtime as runtime


CONTROL_METHODS = frozenset(('thread/loaded/list', 'thread/turns/list', 'thread/items/list',
    'turn/start', 'turn/steer', 'turn/interrupt', 'thread/settings/update', 'thread/compact/start',
    'thread/revert', 'thread/rollback', 'thread/sample'))


REPLY_CHECK_BUDGET = 4


def _turn_page(client, thread_id, header, timeout):
    page = client.request('thread/items/list', {'threadId': thread_id,
        'turnId': header['id'], 'cursor': None, 'limit': 100, 'sortDirection': 'desc'}, timeout)
    if (not isinstance(page, dict) or page.get('threadId', thread_id) != thread_id
            or not isinstance(page.get('data'), list) or len(page['data']) > 100):
        raise AppServerUnavailable('原生聊天消息分页格式已变化')
    items = []
    for row in reversed(page['data']):
        if (not isinstance(row, dict) or row.get('threadId', thread_id) != thread_id
                or row.get('turnId') != header['id'] or not isinstance(row.get('item'), dict)):
            raise AppServerUnavailable('原生聊天历史回合归属已变化')
        items.append(row['item'])
    return {**header, 'items': items, '_itemsComplete': not page.get('nextCursor')}


class _NativeClient:
    def __init__(self, router):
        self.router = router
        self.process = object()  # Identity of this connection, never an executor.

    def request(self, method, params=None, timeout=30, replay_safe=False):
        if method == 'thread/read' and (params or {}).get('includeTurns'):
            return self.read_history(params, timeout)
        value = response_result(method, params, self.router.request_packet(method, params or {}, timeout))
        if method == 'thread/read':
            thread = value.get('thread') or {}
            if (thread.get('id') != params.get('threadId') or not thread.get('cwd') or
                    not thread.get('modelProvider') or
                    (thread.get('status') or {}).get('type') not in ('idle', 'active', 'systemError')):
                raise AppServerUnavailable('原生聊天身份或运行状态已变化')
        return value

    def read_history(self, params, timeout):
        value = self.request('thread/read', {**params, 'includeTurns': False}, timeout)
        thread = value.get('thread') or {}
        if thread.get('id') != params['threadId']:
            raise AppServerUnavailable('原生聊天身份已变化')
        if thread.get('historyMode') != 'paginated':
            return self.read_complete_history(params, timeout)
        if thread.get('path') is None and thread.get('ephemeral') is False:
            # A newly created durable thread has no stored turns before input.
            return value

        # Retain only previously observed turns confirmed by native headers.
        page = self.request('thread/turns/list', {'threadId': params['threadId'],
            'cursor': None, 'limit': HISTORY_TURN_LIMIT, 'sortDirection': 'desc', 'itemsView': 'notLoaded'}, timeout)
        turns = page.get('data')
        if (page.get('threadId', params['threadId']) != params['threadId']
                or not isinstance(turns, list) or len(turns) > HISTORY_TURN_LIMIT
                or any(not isinstance(t, dict) or t.get('threadId', params['threadId']) != params['threadId']
                       or not isinstance(t.get('id'), str) or not t['id'] for t in turns)
                or len({t['id'] for t in turns}) != len(turns)):
            raise AppServerUnavailable('原生聊天历史分页格式已变化')
        headers = turns
        more = bool(page.get('nextCursor'))
        if turns:
            turn = turns[0]
            latest = _turn_page(self, params['threadId'], turn, timeout)
            more = more or not latest['_itemsComplete']
            turns = [latest]
        return {**value, 'thread': {**thread, 'turns': turns, '_historyHeaders': headers,
            'turnsPagination': {'hasLoadedOldest': not more}}}

    def read_complete_history(self, params, timeout):
        return response_result('thread/read', params, self.router.request_packet('thread/read', params, timeout))

    def is_loaded(self, thread_id):
        cursor, seen = None, set()
        while True:
            value = self.request('thread/loaded/list', {'cursor': cursor, 'limit': 200})
            if not isinstance(value.get('data'), list):
                raise AppServerUnavailable('原生已加载聊天列表格式已变化')
            if thread_id in value['data']:
                return True
            cursor = value.get('nextCursor')
            if not cursor:
                return False
            if cursor in seen:
                raise AppServerUnavailable('原生已加载聊天列表游标重复')
            seen.add(cursor)

    def respond(self, request_id, result):
        with self.router.lock:
            request = self.router.server_requests.get(request_id)
            if request is None:
                raise AppServerRequestNotSent('原生审批已处理')
            self.router.respond(request_id, result, thread_id=request['params']['threadId'])


class HostedSessions(CliSessions):
    """Reuse native event normalization and operations, with no CLI activation."""
    def __init__(self, home, router, on_state, on_disconnect, on_prediction=lambda tid: None):
        super().__init__(home, self._mark_dirty, on_disconnect)
        self.publish_state = on_state
        self.client = _NativeClient(router)
        self.router = router
        self.app_hosts = AppHosts(home)
        self.app_metadata = {}
        self.predictions = ComposerPredictions(self, on_prediction)
        self.subscribers = {}
        self.thread_hosts = {}
        self.editing = set()
        self.event_condition = threading.Condition()
        self.dirty = set()
        self.event_closed = False
        router.observer = self
        self.event_worker = threading.Thread(target=self._process_events, daemon=True,
                                             name='desktop-observation')
        self.event_worker.start()

    def retain(self, thread_id, subscriber, host='local'):
        with self.lock:
            current_host = self.thread_hosts.get(thread_id)
            if current_host is not None and current_host != host:
                raise AppServerRequestNotSent('原生聊天主机归属已变化')
            self.thread_hosts[thread_id] = host
            subscribers = self.subscribers.setdefault(thread_id, set())
            subscribers.add(subscriber)
        try:
            return self.attach(thread_id, host=host, _subscribers=subscribers)
        except Exception:
            self.release(thread_id, subscriber, host)
            raise

    def release(self, thread_id, subscriber, host=None):
        with self.lock:
            current_host = self.thread_hosts.get(thread_id)
            if host is not None and current_host is not None and current_host != host:
                raise AppServerRequestNotSent('原生聊天主机归属已变化')
            subscribers = self.subscribers.get(thread_id, set())
            subscribers.discard(subscriber)
            if not subscribers:
                self.subscribers.pop(thread_id, None)
                self.predictions.release(thread_id)
                self.thread_hosts.pop(thread_id, None)
                # Local observation cleanup is not a native disconnect. In
                # particular a failed cold-chat follow shares its socket with
                # already connected chats and must not close that transport.
                self._invalidate(thread_id, notify=False)

    def verify_owner(self, thread_id, host='local'):
        # Reading saved history never grants control of a non-loaded thread.
        if not self.client.is_loaded(thread_id):
            raise AppServerRequestNotSent('no-client-found')
        if host == 'local':
            return None
        value = self.client.request('thread/read', {'threadId': thread_id, 'includeTurns': False})
        thread = value.get('thread') or {}
        if thread.get('id') != thread_id or not self.app_hosts.thread_belongs_to_host(thread_id, host, thread.get('cwd')):
            # A loaded but ambiguous owner must not trigger a second writer.
            raise AppServerRequestNotSent('原生聊天 SSH 主机归属无法核验')
        return thread

    def attach(self, thread_id, *, host='local', _subscribers=None):
        thread = self.verify_owner(thread_id, host)
        if thread is None:
            value = self.client.request('thread/read', {'threadId': thread_id, 'includeTurns': False})
            thread = value.get('thread') or {}
        if (thread.get('id') != thread_id or not thread.get('cwd') or not thread.get('modelProvider') or
                (thread.get('status') or {}).get('type') not in ('idle', 'active', 'systemError')):
            raise AppServerUnavailable('无法核验原桌面聊天的配置和运行状态')
        with self.router.lock, self.lock:
            if _subscribers is not None and self.subscribers.get(thread_id) is not _subscribers:
                raise AppServerRequestNotSent('原生聊天订阅已关闭')
            current_host = self.thread_hosts.get(thread_id)
            if current_host is not None and current_host != host:
                raise AppServerRequestNotSent('原生聊天主机归属已变化')
            self.thread_hosts[thread_id] = host
            if host != 'local':
                self.predictions.forget(thread_id)
            else:
                self.predictions.remember(thread)
            metadata = self.app_metadata.get(thread_id, {})
            metadata = {**metadata, 'cwd': thread['cwd'], 'modelProvider': thread['modelProvider'],
                        'model': thread.get('model') or metadata.get('model')}
            self.metadata[thread_id] = metadata
            self.joined[thread_id] = self.client.process
            self.requests[thread_id] = {key: value for key, value in self.router.server_requests.items()
                if value.get('params', {}).get('threadId') == thread_id}
        return self.refresh(thread_id)

    def _read_thread(self, thread_id):
        with self.lock:
            reader = self.read_locks.get(thread_id)
            process = self.joined.get(thread_id)
        thread = super()._read_thread(thread_id)
        headers = thread.get('_historyHeaders')
        if not headers or thread.get('id') != thread_id:
            return thread

        def may_recover():
            metadata = self.metadata.get(thread_id)
            runtime = (self.states.get(thread_id) or {}).get('threadRuntimeStatus') or {}
            return (process is not None and process is self.client.process and self.joined.get(thread_id) is process
                    and reader is not None and self.read_locks.get(thread_id) is reader
                    and metadata is not None and self._matches_metadata(thread, metadata)
                    and not self.requests.get(thread_id) and not (thread.get('status') or {}).get('activeFlags')
                    and not runtime.get('activeFlags') and thread_id not in self.editing)

        # A finished header only confirms membership and status. A retained
        # running body, or an event-only completion, can be stale.
        with self.lock:
            if not may_recover():
                return thread
            prior = {t['turnId']: t for t in (self.states.get(thread_id) or {}).get('turns', [])}
            oldest = max((i for i, header in enumerate(headers) if header['id'] in prior), default=0)
            missing = []
            unconfirmed = []
            # A hole between two observed turns can represent an entire missed
            # turn. Never page further back than the last confirmed anchor.
            for header in headers[1:oldest + 1]:
                old = prior.get(header['id'])
                if old is None or (header.get('status') == 'completed' and (
                        old.get('status') == 'inProgress' or
                        '_itemsComplete' not in old and not any(map(is_reply, old['items'])))):
                    missing.append(header)
                elif header.get('status') == 'completed' and old.get('_unconfirmedReply'):
                    unconfirmed.append(header)
            # Limit optional reads per refresh, not how long a streamed prefix
            # remains eligible. Confirm the oldest before it leaves the window.
            missing.extend(reversed(unconfirmed[-REPLY_CHECK_BUDGET:]))
        if missing:
            thread['_recovered'] = repaired = {}
            deadline, remaining = time.monotonic() + 3, MAX_LINE
            for header in missing:
                with self.lock:
                    if not may_recover():
                        break
                budget = deadline - time.monotonic()
                if budget <= 0:
                    break
                try:
                    page = _turn_page(self.client, thread_id, header, budget)
                except AppServerError:
                    # A missing optional page must not discard the valid tail
                    # or revoke an existing connection. Retry on the next read.
                    break
                with self.lock:
                    if not may_recover():
                        break
                remaining -= len(json.dumps(page, ensure_ascii=False).encode())
                if remaining < 0:
                    break
                repaired[header['id']] = page
        return thread

    def _state(self, thread, requests, metadata):
        state = CliSessions._state(thread, requests, metadata)
        if 'turnsPagination' in thread:
            state['turnsPagination'] = dict(thread['turnsPagination'])
        for original, turn in zip(thread.get('turns', []), state['turns']):
            if '_itemsComplete' in original:
                turn['_itemsComplete'] = original['_itemsComplete']
        if '_historyHeaders' in thread:
            previous = {turn['turnId']: turn for turn in
                        (self.states.get(thread['id']) or {}).get('turns', [])}
            retained = []
            size = len(json.dumps(state, ensure_ascii=False).encode())
            # Reuse only the contiguous, native-confirmed tail on this connection.
            # Saved history never supplies items, runtime status or approvals here.
            for header in thread['_historyHeaders'][1:]:
                prior = previous.get(header['id'])
                page = thread.get('_recovered', {}).get(header['id'])
                if prior is None and page is None:
                    break
                row = {**copy.deepcopy(prior or {'turnId': header['id']}),
                       'status': header.get('status'), 'error': header.get('error')}
                if page is not None:
                    row['items'] = page['items']
                    row['_itemsComplete'] = page['_itemsComplete']
                    row.pop('_unconfirmedReply', None)
                elif prior.get('status') == 'inProgress' and header.get('status') == 'completed':
                    row.pop('_itemsComplete', None)
                    row['_unconfirmedReply'] = True
                    state['turnsPagination']['hasLoadedOldest'] = False
                if header.get('startedAt') is not None:
                    row['turnStartedAtMs'] = header['startedAt'] * 1000
                if header.get('completedAt') is not None:
                    row['turnCompletedAtMs'] = header['completedAt'] * 1000
                if header.get('model'):
                    row['params'] = {'model': header['model'], 'effort': header.get('reasoningEffort')}
                size += len(json.dumps(row, ensure_ascii=False).encode()) + 1
                if size > MAX_LINE:
                    break
                retained.append(row)
            state['turns'] = list(reversed(retained)) + state['turns']
            state['turnsPagination']['hasLoadedOldest'] &= (
                len(state['turns']) == len(thread['_historyHeaders']) and
                all(turn.get('_itemsComplete') is not False for turn in state['turns']))
        retain_async_question_answers(state, self.states.get(thread['id']) or {}, replace_complete=True)
        return state

    def _check_joined_identity(self, thread_id):
        super()._check_joined_identity(thread_id)
        with self.lock:
            try:
                host = getattr(self, 'thread_hosts', {}).get(thread_id, 'local')
                state = self.states[thread_id]
                app_hosts = getattr(self, 'app_hosts', None)
                if (host != 'local' and (app_hosts is None or not app_hosts.thread_belongs_to_host(
                        thread_id, host, state.get('cwd')))):
                    raise AppServerRequestNotSent('原生聊天 SSH 主机归属已变化')
                validate_stream_state(13, self.states[thread_id])
            except (ValueError, KeyError, TypeError) as exc:
                raise AppServerRequestNotSent('原生聊天控制格式已变化，操作未发送，请更新 Bridge') from exc

    def call(self, thread_id, desktop_method, params, timeout=30):
        if desktop_method == 'thread-follower-prediction':
            return self.predictions.generate(thread_id, params) if hasattr(self, 'predictions') else {}
        if desktop_method == 'thread-follower-update-thread-settings':
            settings = params.get('threadSettings')
            if isinstance(settings, dict) and 'activePermissionProfile' in settings:
                # Legacy Desktop IPC carries its display profile too. The
                # native settings RPC accepts only the selected profile ID.
                if settings['activePermissionProfile'] != {'id': settings.get('permissions'), 'extends': None}:
                    raise AppServerUnsupported('Invalid Desktop permission profile')
                params = {**params, 'threadSettings': {key: value for key, value in settings.items()
                                                      if key != 'activePermissionProfile'}}
        if desktop_method != 'thread-follower-edit-last-user-turn':
            return super().call(thread_id, desktop_method, params, timeout)
        self._check_joined_identity(thread_id)
        thread = self.client.request('thread/read', {'threadId': thread_id, 'includeTurns': False})['thread']
        if thread['status']['type'] != 'idle' or self.requests.get(thread_id):
            raise AppServerRequestNotSent('请先停止当前任务，再编辑消息')
        paginated = thread.get('historyMode') == 'paginated'
        if paginated:
            turns = self.client.request('thread/turns/list', {'threadId': thread_id,
                'cursor': None, 'limit': 1, 'sortDirection': 'desc', 'itemsView': 'notLoaded'})['data']
        else:
            turns = self.client.request('thread/read', {'threadId': thread_id, 'includeTurns': True})['thread']['turns'][-1:]
        if (len(turns) != 1 or turns[0].get('id') != params.get('turnId') or
                turns[0].get('status') == 'inProgress' or not isinstance(params.get('message'), str)):
            raise AppServerRequestNotSent('最近一条消息已变化，请刷新后重新编辑')
        if paginated:
            rows = self.client.request('thread/items/list', {'threadId': thread_id, 'turnId': params['turnId'],
                'cursor': None, 'limit': 100, 'sortDirection': 'asc'})['data']
            if any(row.get('turnId') != params['turnId'] for row in rows):
                raise AppServerRequestNotSent('原生消息归属已变化')
            items = [row['item'] for row in rows]
        else:
            items = turns[0].get('items') or []
        users = [item for item in items if item.get('type') == 'userMessage']
        if len(users) != 1 or not isinstance(users[0].get('content'), list):
            raise AppServerRequestNotSent('无法确认原始输入，请在桌面编辑此消息')
        inputs = copy.deepcopy(users[0]['content'])
        text = next((item for item in inputs if item.get('type') == 'text'), None)
        if text is None:
            inputs.insert(0, {'type': 'text', 'text': params['message'], 'text_elements': []})
        else:
            from bridge.features.sessions.model import _desktop_wrapper_bounds
            bounds = _desktop_wrapper_bounds(text.get('text', ''))
            prefix = text['text'][:bounds[2]] if bounds else ''
            text.update(text=prefix + params['message'], text_elements=[])
        with self.lock:
            self.editing.add(thread_id)
            if hasattr(self, 'predictions'):
                self.predictions.forget(thread_id)
        reverted = False
        try:
            result = self.client.request('thread/revert' if paginated else 'thread/rollback',
                {'threadId': thread_id, **({'beforeTurnId': params['turnId']} if paginated else {'numTurns': 1})}, timeout=timeout)
            reverted = True
            updated = result.get('thread') or {}
            if (updated.get('id') != thread_id or updated.get('cwd') != thread['cwd'] or
                    updated.get('modelProvider') != thread['modelProvider']):
                raise AppServerUnavailable('编辑后的原生聊天身份无法核验')
            result = self.client.request('turn/start', {'threadId': thread_id, 'input': inputs,
                'turnTrigger': 'edit_user_message'}, timeout=timeout)
        except Exception as exc:
            # Revert already succeeded. The whole edit is a single durable
            # unknown write until verified; never replay its first half.
            if reverted:
                raise AppServerUnknownResult('历史已更新，但编辑重发结果尚未确认；请核对原会话，不会自动重发') from exc
            raise
        finally:
            with self.lock:
                self.editing.discard(thread_id)
            self._queue_refresh(thread_id)
        return result

    def app_response(self, request, response):
        result = response.get('result')
        if not isinstance(result, dict):
            return
        thread = result.get('thread') or {}
        thread_id = thread.get('id') if isinstance(thread, dict) else None
        if thread_id and request.get('method') in ('thread/start', 'thread/resume', 'thread/read'):
            with self.lock:
                changed = self.predictions.remember(thread)
            if changed:
                self.predictions.notify(thread_id)
        if thread_id and request.get('method') in ('thread/revert', 'thread/rollback'):
            with self.lock:
                self.predictions.forget(thread_id)
            self._queue_refresh(thread_id)
        if thread_id and request.get('method') in ('thread/start', 'thread/resume'):
            fields = ('model', 'reasoningEffort', 'serviceTier', 'collaborationMode')
            self.app_metadata[thread_id] = {key: copy.deepcopy(result[key]) for key in fields if key in result}
            if all(key in result for key in ('approvalPolicy', 'approvalsReviewer', 'sandbox')):
                self.app_metadata[thread_id]['permissions'] = {key: copy.deepcopy(result[key]) for key in
                    ('approvalPolicy', 'approvalsReviewer', 'sandbox', 'activePermissionProfile') if key in result}

    def native_event(self, message):
        thread_id = (message.get('params') or {}).get('threadId')
        # Apply ordered deltas to a bounded state before the next native reply.
        # Copying, validation and serialization run on the publisher instead.
        with self.lock:
            if message.get('method') == 'turn/moderationMetadata':
                self.predictions.moderate(message.get('params') or {})
                return
            if message.get('method') == 'account/updated':
                for tid in list(self.predictions.entries):
                    self.predictions.forget(tid)
                    self.predictions.notify(tid)
            if message.get('method') == 'turn/started':
                self.predictions.forget(thread_id, keep_identity=True)
            if (message.get('method') in ('thread/reverted', 'thread/rolledBack', 'thread/closed')
                    or message.get('method') == 'thread/status/changed'
                    and (message.get('params', {}).get('status') or {}).get('type') == 'notLoaded'):
                self.predictions.forget(thread_id)
            if thread_id not in self.joined:
                return
            if (message.get('method') == 'thread/status/changed' and
                    (message.get('params', {}).get('status') or {}).get('type') == 'notLoaded' and
                    (thread_id in self.editing or any(p[0] == 'app' and p[2] in ('thread/revert', 'thread/rollback')
                        and p[3].get('params', {}).get('threadId') == thread_id for p in self.router.pending.values()))):
                # Revert replaces the loaded history in the same native runtime.
                # Its transient unload precedes the verified replacement reply.
                return
            if message.get('method') in ('thread/reverted', 'thread/rolledBack'):
                self._queue_refresh(thread_id)
            if 'id' in message:
                self._server_request(message, publish=False)
            else:
                self._event(message, publish=False)
            state = self.states.get(thread_id)
            if state is not None:
                params = message.get('params') or {}
                if (message.get('method') in ('turn/started', 'turn/completed') or
                        (params.get('item') or {}).get('type') in ('userMessage', 'steeringUserMessage')):
                    # Capture accepted input before bounded item bodies are removed.
                    # Tool acknowledgements are never evidence of a user's choice.
                    retain_async_question_answers(state)
                turns = state['turns']
                if len(turns) > HISTORY_TURN_LIMIT:
                    del turns[:-HISTORY_TURN_LIMIT]
                    revisions = self.turn_revisions.get(thread_id, {})
                    self.turn_revisions[thread_id] = {turn['turnId']: revisions.get(turn['turnId'], 0)
                                                       for turn in turns}
                    state['turnsPagination'] = {'hasLoadedOldest': False}
                for turn in turns:
                    if len(turn['items']) > 100:
                        del turn['items'][:-100]
                        turn['_itemsComplete'] = False
                        state['turnsPagination'] = {'hasLoadedOldest': False}
        self._mark_dirty(thread_id)

    def _mark_dirty(self, thread_id, state=None):
        with self.event_condition:
            if not self.event_closed:
                self.dirty.add(thread_id)
                self.event_condition.notify_all()

    def _process_events(self):
        while True:
            with self.event_condition:
                self.event_condition.wait_for(lambda: self.event_closed or self.dirty)
                # Coalesce streamed text without queuing every token or snapshot.
                self.event_condition.wait_for(lambda: self.event_closed, timeout=.025)
                if self.event_closed:
                    return
                changed = self.dirty
                self.dirty = set()
            for thread_id in changed:
                try:
                    with self.lock:
                        state = self.states.get(thread_id)
                        if state is None:
                            continue
                        snapshot = copy.deepcopy(state)
                    self.publish_state(thread_id, snapshot)
                except Exception:
                    logging.getLogger(__name__).warning('Desktop observation could not synchronize')
                    self._invalidate(thread_id)

    def _disconnect(self):
        with self.event_condition:
            self.event_closed = True
            self.dirty.clear()
            self.event_condition.notify_all()
        super()._disconnect()
        if threading.current_thread() is not self.event_worker:
            self.event_worker.join(timeout=2)


class _Follower:
    def __init__(self, stream, owner, token, generation, sessions, verify=lambda: None):
        self.stream, self.owner, self.token = stream, owner, token
        self.generation, self.sessions = generation, sessions
        self.verify = verify
        self.client_id = 'bridge:' + uuid.uuid4().hex
        self.following = {}
        self.pending = {}
        self.condition = threading.Condition()
        self.write_lock = threading.Lock()
        self.closed = False
        self.authenticated = False
        self.composer_predictions = False
        self.prediction_options = False
        self.hints = set()
        self.sent_hints = {}
        self.revision = 0

    def send(self, message):
        with tempfile.SpooledTemporaryFile(max_size=DesktopIPC.READ_CHUNK) as encoded:
            for chunk in iter_wire_json(message):
                encoded.write(chunk)
                if encoded.tell() > DesktopIPC.MAX_FRAME:
                    raise ValueError('桌面快照超过原生帧长度')
            length = encoded.tell()
            encoded.seek(0)
            with self.write_lock:
                self.stream.sendall(struct.pack('<I', length))
                while chunk := encoded.read(DesktopIPC.READ_CHUNK):
                    self.stream.sendall(chunk)

    def snapshot(self, thread_id, state):
        with self.condition:
            if thread_id in self.following and not self.closed:
                # Full snapshots can be coalesced without losing text deltas.
                self.pending[thread_id] = state
                self.condition.notify()

    def prediction_changed(self, thread_id):
        with self.condition:
            if self.composer_predictions and self.following.get(thread_id) == 'local' and not self.closed:
                self.hints.add(thread_id)
                self.condition.notify()

    def _prediction_extra(self, thread_id, host_id, state, only_hint):
        if not self.composer_predictions or host_id != 'local':
            return {}
        hint = self.sessions.predictions.describe(thread_id) if only_hint or state is not None else None
        with self.condition:
            if self.following.get(thread_id) != host_id:
                return {}
            previous_turn, sent = self.sent_hints.get(thread_id, (None, None))
            # A native result can beat the coalesced turn-completed snapshot.
            # Send it with that snapshot, never with a previous turn's status.
            turn = previous_turn if only_hint else prediction_turn(state or {})
            if only_hint and previous_turn and not hint:
                self.sent_hints.pop(thread_id, None)
                return {'composerPrediction': None}
            if not turn or not hint or hint['sourceTurnId'] != turn:
                if not only_hint:
                    self.sent_hints.pop(thread_id, None)
                return {}
            token = hint['id'] if hint['status'] == 'ready' else None
            if token and (turn, token) == (previous_turn, sent):
                if only_hint:
                    return {}
                hint.pop('text')
            self.sent_hints[thread_id] = turn, token
        return {'composerPrediction': hint}

    def publish(self):
        while True:
            with self.condition:
                self.condition.wait_for(lambda: self.closed or self.pending or self.hints)
                if self.closed:
                    return
                only_hint = not self.pending
                thread_id = next(iter(self.hints if only_hint else self.pending))
                self.hints.discard(thread_id)
                state = self.pending.pop(thread_id, None)
                host_id = self.following.get(thread_id)
                if not only_hint:
                    self.revision += 1
            try:
                extra = self._prediction_extra(thread_id, host_id, state, only_hint)
            except (AttributeError, KeyError, ValueError, TypeError):
                # A malformed optional field cannot stop the session publisher.
                extra = {}
            try:
                if only_hint:
                    if extra:
                        self.send({'type': 'broadcast', 'method': 'thread-composer-prediction-changed',
                            'sourceClientId': self.owner, 'targetClientIds': [self.client_id],
                            'params': {'hostId': host_id, 'conversationId': thread_id, **extra}})
                    continue
                # This is Bridge's normalized snapshot contract, independent of
                # the App version or the retired upstream desktop stream number.
                if state is None:
                    self.send({'type': 'broadcast', 'method': 'client-status-changed', 'version': 0,
                        'sourceClientId': self.owner, 'targetClientIds': [self.client_id],
                        'params': {'hostId': host_id, 'conversationId': thread_id,
                                   'clientId': self.owner, 'status': 'disconnected'}})
                    continue
                self.send({'type': 'broadcast', 'method': 'thread-stream-state-changed', 'version': 13,
                    'sourceClientId': self.owner, 'targetClientIds': [self.client_id],
                    'params': {'hostId': host_id, 'conversationId': thread_id,
                        'change': {'type': 'snapshot', 'revision': self.revision, 'conversationState': state}, **extra}})
            except (OSError, ValueError, EOFError):
                self.close()
                return

    def handle(self, message):
        self.verify()
        method, params = message.get('method'), message.get('params') or {}
        if not self.authenticated:
            if (method != 'initialize' or message.get('type') != 'request' or
                    params.get('generation') != self.generation or
                    not isinstance(params.get('controlToken'), str) or
                    not hmac.compare_digest(params['controlToken'], self.token)):
                raise ValueError('原生桌面接入身份无效')
            self.authenticated = True
            self.composer_predictions = params.get('composerPrediction') == 1
            self.prediction_options = bool(self.composer_predictions and params.get('composerPredictionOptions') == 1
                                           and self.sessions.predictions.configurable)
            return {'clientId': self.client_id,
                    **({'componentRevision': runtime.HOST_REVISION} if params.get('componentRevision') == 1 else {}),
                    **({'composerPrediction': 1} if self.composer_predictions else {}),
                    **({'composerPredictionOptions': 1} if self.prediction_options else {})}
        if message.get('sourceClientId') != self.client_id:
            raise AppServerRequestNotSent('原生桌面接入归属不匹配')
        message_host = message.get('hostId')
        params_host = params.get('hostId')
        if message_host is not None and params_host is not None and message_host != params_host:
            raise AppServerRequestNotSent('原生桌面主机归属不匹配')
        host_id = message_host if message_host is not None else params.get('hostId', 'local')
        if not isinstance(host_id, str) or not host_id:
            raise AppServerRequestNotSent('原生桌面主机归属不匹配')
        if method == 'native-metadata':
            if host_id != 'local':
                raise AppServerRequestNotSent('原生元数据仅支持本地主机')
            native_method = params.get('method')
            if native_method not in METADATA_METHODS:
                raise AppServerRequestNotSent('原生元数据操作不受支持')
            return self.sessions.router.request_packet(native_method, params.get('params'),
                timeout=min(90, max(.01, message.get('timeoutMs', 30000) / 1000)))
        thread_id = params.get('conversationId')
        if not isinstance(thread_id, str) or not thread_id:
            raise AppServerRequestNotSent('缺少原生聊天身份')
        if method == 'thread-owner-discovery':
            self.sessions.verify_owner(thread_id, host_id)
            return {}
        if method == 'thread-stream-following-changed':
            if params.get('following') is False:
                with self.condition:
                    if self.following.get(thread_id) != host_id:
                        raise AppServerRequestNotSent('原生桌面订阅主机归属不匹配')
                    self.following.pop(thread_id, None)
                    self.pending.pop(thread_id, None)
                    self.hints.discard(thread_id)
                    self.sent_hints.pop(thread_id, None)
                self.sessions.release(thread_id, self.client_id, host_id)
                return {}
            targets = message.get('targetClientIds')
            if targets and targets != [self.owner]:
                raise AppServerRequestNotSent('原生桌面 owner 已变化')
            with self.condition:
                current_host = self.following.get(thread_id)
                if current_host is not None and current_host != host_id:
                    raise AppServerRequestNotSent('原生桌面订阅主机归属已变化')
                self.following[thread_id] = host_id
                self.sent_hints.pop(thread_id, None)
            try:
                self.sessions.retain(thread_id, self.client_id, host_id)
            except Exception:
                with self.condition:
                    self.following.pop(thread_id, None)
                raise
            return {}
        if (message.get('targetClientId') != self.owner or self.following.get(thread_id) != host_id):
            raise AppServerRequestNotSent('原生桌面 owner 尚未核验')
        timeout = min(90, max(.01, message.get('timeoutMs', 30000) / 1000))
        if method == 'thread-follower-prediction' and (not self.composer_predictions or host_id != 'local'
                or 'options' in params and not self.prediction_options):
            return {}
        if method == 'thread-follower-load-complete-history':
            self.sessions.refresh(thread_id)
            return {}
        return self.sessions.call(thread_id, method, params, timeout=timeout)

    def read(self):
        threading.Thread(target=self.publish, daemon=True).start()
        try:
            while not self.closed:
                size = struct.unpack('<I', DesktopIPC._exact(self.stream, 4))[0]
                if not 0 < size <= DesktopIPC.MAX_REQUEST:
                    raise ValueError('原生接入请求过大')
                message = json.loads(DesktopIPC._exact(self.stream, size))
                if not isinstance(message, dict):
                    raise ValueError('原生接入请求无效')
                try:
                    value = self.handle(message)
                    result = {'resultType': 'success', 'result': value}
                except (AppServerError, IPCError, ValueError, KeyError, TypeError) as exc:
                    logging.getLogger(__name__).warning('Codex hosted Desktop request rejected method=%s reason=%s',
                                                       message.get('method'), exc)
                    result = {'resultType': 'error', 'error': str(exc),
                              'notSent': isinstance(exc, AppServerRequestNotSent)}
                if message.get('type') == 'request':
                    self.send({'type': 'response', 'requestId': message['requestId'],
                               'handledByClientId': self.owner, **result})
        except (OSError, EOFError, ValueError, KeyError, TypeError):
            pass
        finally:
            self.close()

    def close(self):
        with self.condition:
            if self.closed:
                return
            self.closed = True
            following = dict(self.following)
            self.following.clear()
            self.pending.clear()
            self.condition.notify_all()
        for thread_id, host_id in following.items():
            self.sessions.release(thread_id, self.client_id, host_id)
        try:
            self.stream.shutdown(socket.SHUT_RDWR)
        except (OSError, AttributeError):
            pass
        self.stream.close()


class MetadataClient:
    def __init__(self, home):
        self.client = DesktopIPC('', codex_home=home)

    def connect(self):
        try:
            self.client.connect()
        except IPCError as exc:
            raise AppServerUnavailable(str(exc)) from exc

    def request(self, method, params, timeout=90):
        try:
            packet = self.client.request('native-metadata', {'method': method, 'params': params},
                                         timeout=timeout)['result']
        except IPCError as exc:
            if getattr(exc, 'not_sent', False):
                raise AppServerRequestNotSent(str(exc)) from exc
            raise AppServerUnknownResult(str(exc)) from exc
        return response_result(method, params, packet)

    def close(self):
        self.client.close()


def serve(config, app, host, arguments, initialize, env=None, dispatcher=None, *, input_stream=None):
    """The App-owned adapter is the sole native stdin holder on both platforms."""
    home = Path(config['home'])
    root = runtime.directory(home)
    active = root / 'active.json'
    if active.exists():
        runtime.require_inactive(runtime._read(active))
    generation = str(uuid.uuid4())
    endpoint = (r'\\.\pipe\cmb-codex-desktop-' + generation if os.name == 'nt'
                else str(runtime.socket_path(home, generation)))
    token = secrets.token_hex(32)
    record = {'version': runtime.VERSION, 'ready': False, 'home': config['home'], 'cli': config['cli'],
        'app': app, 'adapter': runtime.process_identity(os.getpid()), 'runtime': None,
        'transport': 'desktop-stdio', 'socket': endpoint, 'generation': generation, 'controlToken': token}
    if host is not None:
        record['host'] = host
    if dispatcher is not None:
        record['dispatcher'] = dispatcher
    runtime._write(active, json.dumps(record))
    stopped = threading.Event()
    previous = {sig: signal.signal(sig, lambda *_: stopped.set()) for sig in (signal.SIGTERM, signal.SIGINT)}
    output_lock, followers_lock = threading.Lock(), threading.Lock()
    followers = set()
    child = listener = None

    def emit(message):
        with output_lock:
            emit_native(sys.stdout.buffer, message)

    def write(data):
        remaining = memoryview(data)
        while remaining:
            count = child.stdin.write(remaining)
            if not count:
                raise EOFError('原生桌面连接已关闭')
            remaining = remaining[count:]

    def initialized(info):
        if Path(info.get('codexHome', '')).resolve() != home:
            raise ValueError('原生运行时配置目录已变化')
        # The bundled shell launcher execs the native image before initialize.
        # Its process generation must survive that image transition unchanged.
        current = runtime.process_identity(child.pid)
        keys = ('pid', 'parent', 'created') if os.name == 'nt' else ('pid', 'parent', 'started', 'uid', 'ruid')
        if (any(current.get(key) != record['runtime'].get(key) for key in keys) or
                os.name != 'nt' and current['birth'][0] != record['runtime']['birth'][0]):
            raise ValueError('原生运行时在初始化期间已替换')
        record['runtime'] = current
        runtime.verify_record(record)
        sessions.predictions.configurable = configurable_sample(info)
        record['ready'] = True
        runtime._write(active, json.dumps(record))

    router = DesktopStdio(write, emit, initialized, control_methods=CONTROL_METHODS)

    def publish(thread_id, state):
        validate_stream_state(13, state)
        with followers_lock:
            targets = list(followers)
        for follower in targets:
            follower.snapshot(thread_id, state)

    def disconnected(thread_id=None):
        with followers_lock:
            targets = list(followers)
        for follower in targets:
            if thread_id is None:
                follower.close()
            else:
                follower.snapshot(thread_id, None)

    def prediction_changed(thread_id):
        with followers_lock:
            targets = list(followers)
        for follower in targets:
            follower.prediction_changed(thread_id)

    sessions = HostedSessions(home, router, publish, disconnected, prediction_changed)

    def verify():
        try:
            if runtime.takeover_disabled(home):
                raise ValueError('Codex 桌面 App 接管已解除')
            if runtime._read(active) != record or not router.ready:
                raise ValueError('原生桌面接入记录已变化')
            runtime.verify_record(record)
        except (OSError, ValueError, KeyError, TypeError) as exc:
            raise AppServerRequestNotSent('原生桌面接入归属已变化，请重新连接') from exc

    def output():
        try:
            _forward_native_output(child.stdout, router, stopped)
        except (OSError, ValueError, AppServerError) as exc:
            logging.getLogger(__name__).warning('Codex native Desktop transport stopped: %s', exc)
        finally:
            stopped.set()

    def input_loop():
        from .desktop_runtime_host import DesktopInput, _forward_input
        from types import SimpleNamespace
        try:
            router.from_app(initialize)
            _forward_input(input_stream if input_stream is not None else DesktopInput(),
                           SimpleNamespace(send=router.from_app), emit, stopped)
        except (OSError, ValueError, AppServerError):
            pass
        finally:
            stopped.set()

    def accept():
        while not stopped.is_set():
            try:
                stream = listener.accept()
                if os.name == 'nt':
                    from bridge.platforms.windows import local_service
                    connection = stream
                    stream = None
                    try:
                        try:
                            local_service.require_peer(connection, server=True,
                                verify_image=lambda peer: runtime.require_gateway_image(config, peer))
                            stream = local_service.byte_stream(connection, duplicate=True)
                        finally:
                            connection.close()
                    except (OSError, EOFError, ValueError) as exc:
                        # Reject only this peer; keep accepting valid followers.
                        logging.getLogger(__name__).warning('Codex local peer rejected: %s', exc)
                        if stream is not None:
                            try:
                                stream.close()
                            except (OSError, EOFError, ValueError):
                                pass
                        continue
                else:
                    stream, _ = stream
                follower = _Follower(stream, 'desktop-runtime:' + generation, token, generation, sessions, verify)
                with followers_lock:
                    followers.difference_update([item for item in followers if item.closed])
                    if len(followers) >= 8:
                        follower.close()
                        continue
                    followers.add(follower)
                threading.Thread(target=follower.read, daemon=True).start()
            except (OSError, EOFError, ValueError):
                return

    try:
        options = {'creationflags': subprocess.CREATE_NO_WINDOW} if os.name == 'nt' else {}
        child = runtime.spawn_native(config, arguments, env=env,
            stdin=subprocess.PIPE, stdout=subprocess.PIPE, bufsize=0, **options)
        record['runtime'] = runtime.process_identity(child.pid)
        runtime.bind_supervisor(record, child)
        if record['runtime']['parent'] != record.get('supervisor', record['adapter'])['pid']:
            raise ValueError('原生运行时不属于当前桌面适配器')
        for key in ('app', 'host', 'adapter'):
            if key in record and runtime.process_identity(record[key]['pid']) != record[key]:
                raise ValueError('原生桌面启动归属已变化')
        runtime._write(active, json.dumps(record))
        if os.name == 'nt':
            from bridge.platforms.windows.local_service import listener as open_listener
            listener = open_listener(endpoint)
        else:
            runtime.private_directory(Path(endpoint).parent)
            listener = socket.socket(socket.AF_UNIX, socket.SOCK_STREAM)
            listener.bind(endpoint)
            os.chmod(endpoint, 0o600)
            listener.listen(8)
        threading.Thread(target=accept, daemon=True).start()
        threading.Thread(target=output, daemon=True).start()
        threading.Thread(target=input_loop, daemon=True).start()
        stopped.wait()
    finally:
        stopped.set()
        for sig, handler in previous.items():
            signal.signal(sig, handler)
        router.close()
        sessions._disconnect()
        if listener is not None:
            listener.close()
        if child is not None:
            child.stdin.close()
            try:
                child.wait(timeout=25)
            except subprocess.TimeoutExpired:
                return 1  # Preserve the record while this writer still exists.
        if active.exists() and runtime._read(active) == record:
            active.unlink()
        if os.name != 'nt':
            Path(endpoint).unlink(missing_ok=True)
    return child.returncode if child is not None else 1
