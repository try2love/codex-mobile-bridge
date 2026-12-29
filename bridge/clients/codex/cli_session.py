"""Separate local CLI account control from injected app-server sessions."""

import copy
import json
import logging
import os
import shutil
import subprocess
import threading
import time
from pathlib import Path

from bridge.features.sessions.identity import same_cwd
from bridge.features.sessions.model import codex_compaction_ready, context_usage, resumable_turn
from bridge.features.sessions.sleep import record_tool_timing
from bridge.clients.codex.app_server import (
    AppServerError, AppServerRequestNotSent, AppServerUnavailable, AppServerUnsupported, CodexAppServer)
from bridge.clients.codex.catalog import Catalog

MAX_REASONING_PARTS = 1024


def _managed_cli(home):
    """Find the current managed app-server daemon package without installing one."""
    home = Path(home)
    dedicated = home / 'packages/app-server-daemon'
    root = dedicated
    current = root / 'current'
    name = 'codex.exe' if os.name == 'nt' else 'codex'
    packaged, legacy = current / 'bin' / name, current / name
    selected = packaged if (packaged.is_file() or
                            (not legacy.is_file() and (os.name == 'nt' or root == dedicated))) else legacy
    return selected if selected.is_file() and os.access(selected, os.X_OK) else None


def _local_cli(home, configured):
    if configured and configured != 'codex':
        path = Path(configured)
        if path.is_file() and os.access(path, os.X_OK):
            return str(path)
        raise AppServerUnavailable('Configured Codex CLI is unavailable')
    binary = 'codex.exe' if os.name == 'nt' else 'codex'
    candidates = (_managed_cli(home), shutil.which('codex'), Path.home()/'.local/bin'/binary)
    for candidate in candidates:
        if candidate and Path(candidate).is_file() and os.access(candidate, os.X_OK):
            return str(candidate)
    candidate = Catalog.find_runtime()
    if candidate and Path(candidate).is_file() and os.access(candidate, os.X_OK):
        return str(candidate)
    raise AppServerUnavailable('Codex CLI executable is unavailable')


class CodexCliRuntime:
    """Account and daemon operations only; Direct Codex chat attach is retired."""

    def __init__(self, home, cli='codex', alias=None, process_factory=None, clear_sqlite_home=False):
        self.home = Path(home)
        self.clear_sqlite_home = clear_sqlite_home
        self.alias = alias
        self.remote_home = None
        self.client = CodexAppServer(
            self.home / 'app-server-control/app-server-control.sock', cli=cli,
            process_factory=process_factory,
            client_name='codex-mobile-bridge-account-control')
        self.configured_cli = cli
        self.configuration_stamp = None
        self.configuration_generation = None

    def available(self):
        if self.alias is not None:
            return False
        try:
            _local_cli(self.home, self.configured_cli)
            return True
        except AppServerUnavailable:
            return False

    def daemon_status(self):
        if self.alias is not None:
            raise ValueError('Local Codex daemon status requires a local CLI')
        socket_path = Path(self.client.socket_path)
        state = self.home / 'app-server-daemon'
        if not socket_path.exists() and not os.path.lexists(state / 'daemon.pid'):
            return 'stopped'
        if self.running_daemon_report():
            return 'running'
        if not socket_path.exists():
            from bridge.platforms.codex_daemon_env import daemon_process_absent
            if daemon_process_absent(self.home):
                return 'stopped'
        return 'unknown'

    def running_daemon_report(self):
        """Read the selected local installation's server report without starting it."""
        if self.alias is not None:
            return None
        try:
            executable = _local_cli(self.home, self.configured_cli)
            environment = os.environ.copy()
            environment['CODEX_HOME'] = str(self.home)
            if self.clear_sqlite_home:
                environment.pop('CODEX_SQLITE_HOME', None)
            options = {'creationflags': subprocess.CREATE_NO_WINDOW} if os.name == 'nt' else {}
            result = subprocess.run([executable, 'app-server', 'daemon', 'version'],
                                    env=environment, stdin=subprocess.DEVNULL,
                                    capture_output=True, text=True, encoding='utf-8', errors='replace', timeout=5, **options)
            if result.returncode == 0:
                report = json.loads(result.stdout)
                if isinstance(report, dict) and report.get('status') == 'running':
                    return report
        except (AppServerUnavailable, OSError, subprocess.TimeoutExpired, ValueError):
            pass
        return None

    def daemon_may_be_running(self):
        return self.daemon_status() != 'stopped'

    @staticmethod
    def _required_model_environment(effective, provider, account=None):
        definition = (effective.get('model_providers') or {}).get(provider) or {}
        names = {value for value in (definition.get('env_key'),
                                     *(definition.get('env_http_headers') or {}).values())
                 if isinstance(value, str) and value}
        if provider == 'openai' and (
                not effective.get('openai_base_url') and not definition.get('base_url')):
            names.add('OPENAI_BASE_URL')
        if (not definition.get('env_key') and not definition.get('experimental_bearer_token') and
                (definition.get('requires_openai_auth') or
                 provider == 'openai' and
                 not definition.get('http_headers') and not definition.get('env_http_headers'))):
            names.add('OPENAI_API_KEY')
        return names

    def close(self):
        self.client.close()


class AppServerSessions:
    def __init__(self, home, on_state, on_disconnect, *, app_server_client, alias=None):
        self.home = Path(home)
        self.alias = alias
        self.on_state = on_state
        self.on_disconnect = on_disconnect
        self.lock = threading.RLock()
        self.start_lock = threading.Lock()
        self.joined = {}
        self.attaching = set()
        self.drained_connections = set()
        self.metadata = {}
        self.states = {}
        self.turn_revisions = {}
        self.requests = {}
        self.consumed_requests = {}
        self.refreshing = set()
        self.refresh_pending = set()
        self.refresh_cancel = {}
        self.client = app_server_client

    @staticmethod
    def _provider_matches(thread, metadata):
        return thread.get('modelProvider') == metadata['modelProvider']

    def refresh(self, thread_id):
        with self.lock:
            process = self.client.process
            if process is None or self.joined.get(thread_id) is not process:
                raise AppServerUnavailable('CLI thread is not joined on this connection')
            starting = self.states.get(thread_id) or {}
            starting_model = starting.get('latestModel')
            starting_effort = starting.get('latestReasoningEffort')
            starting_turn_status = {turn.get('turnId'): turn.get('status')
                                    for turn in starting.get('turns', [])}
            starting_revisions = dict(self.turn_revisions.get(thread_id, {}))
        result = self.client.read_history(thread_id)
        thread = result.get('thread') or {}
        with self.lock:
            if self.client.process is not process or self.joined.get(thread_id) is not process:
                raise AppServerUnavailable('CLI thread connection changed during read')
            if thread.get('id') != thread_id:
                raise AppServerUnsupported('CLI thread read returned a different thread')
            invalid_reason = None
            if (thread.get('status') or {}).get('type') == 'notLoaded':
                invalid_reason = 'CLI thread unloaded'
            else:
                metadata = self.metadata.get(thread_id)
                if metadata is None:
                    raise AppServerUnavailable('CLI thread is no longer joined')
                if (not same_cwd(metadata['cwd'], thread.get('cwd'), self.alias is None and os.name == 'nt') or
                        not self._provider_matches(thread, metadata)):
                    invalid_reason = 'CLI thread provider or working directory changed'
            if invalid_reason is None:
                pending = list(self.requests.get(thread_id, {}).values())
                state = self._state(thread, pending, metadata)
                previous = self.states.get(thread_id) or {}
                previous_turns = {turn.get('turnId'): turn for turn in previous.get('turns', [])
                                  if turn.get('turnId')}
                read_turn_ids = {turn.get('turnId') for turn in state['turns']}
                revisions = self.turn_revisions.get(thread_id, {})
                updated_turns = {turn_id for turn_id, prior in previous_turns.items()
                    if turn_id not in starting_turn_status or prior.get('status') != starting_turn_status[turn_id]
                    or revisions.get(turn_id, 0) != starting_revisions.get(turn_id, 0)}
                newer_turn_event = bool(updated_turns)
                for index, turn in enumerate(state['turns']):
                    turn_id = turn.get('turnId')
                    prior = previous_turns.get(turn_id) or {}
                    if turn_id in updated_turns:
                        state['turns'][index] = copy.deepcopy(prior)
                        continue
                    if not (turn.get('params') or {}).get('model') and (prior.get('params') or {}).get('model'):
                        turn['params'] = copy.deepcopy(prior['params'])
                    # thread/read can omit the item event envelope.
                    if prior.get('_sleepTimings') and prior.get('turnStartedAtMs') == turn.get('turnStartedAtMs'):
                        turn['_sleepTimings'] = copy.deepcopy(prior['_sleepTimings'])
                for turn_id, prior in previous_turns.items():
                    if turn_id in updated_turns and turn_id not in read_turn_ids:
                        state['turns'].append(copy.deepcopy(prior))
                if newer_turn_event:
                    state['threadRuntimeStatus'] = copy.deepcopy(previous['threadRuntimeStatus'])
                if previous.get('latestModel') != starting_model:
                    state['latestModel'] = previous.get('latestModel')
                elif thread.get('model') is None and previous.get('latestModel'):
                    state['latestModel'] = previous['latestModel']
                if previous.get('latestReasoningEffort') != starting_effort:
                    state['latestReasoningEffort'] = previous.get('latestReasoningEffort')
                elif 'reasoningEffort' not in thread and 'latestReasoningEffort' in previous:
                    state['latestReasoningEffort'] = previous['latestReasoningEffort']
                for key in ('latestThreadSettings', 'currentPermissions', 'latestCollaborationMode', 'threadGoal',
                            'completedThreadGoal', 'turnPlan', 'latestTokenUsageInfo'):
                    if key in previous:
                        state[key] = copy.deepcopy(previous[key])
                if state.get('latestThreadSettings'):
                    state['latestThreadSettings']['model'] = state['latestModel']
                    state['latestThreadSettings']['effort'] = state['latestReasoningEffort']
                self.states[thread_id] = state
                self.turn_revisions[thread_id] = {turn['turnId']: revisions.get(turn['turnId'], 0)
                                                  for turn in state['turns']}
        if invalid_reason is not None:
            self._invalidate(thread_id, expected_process=process)
            raise AppServerUnavailable(invalid_reason)
        self.on_state(thread_id, copy.deepcopy(state))
        return copy.deepcopy(state)

    def call(self, thread_id, desktop_method, params, timeout=30):
        thread = self._check_joined_identity(thread_id)
        if (desktop_method in ('thread-follower-start-turn', 'thread-follower-steer-turn')
                and thread.get('canAcceptDirectInput') is not True):
            raise AppServerRequestNotSent('当前原生聊天不接受直接输入')
        if desktop_method == 'thread-follower-compact-thread':
            state = self.refresh(thread_id)
            if not codex_compaction_ready(state):
                raise AppServerUnavailable('请等待当前 Codex 任务结束后再压缩上下文')
            result = self.client.request('thread/compact/start', {'threadId': thread_id}, timeout=timeout)
            self._queue_refresh(thread_id)
            return result
        if desktop_method == 'thread-follower-start-turn':
            start = params.get('turnStart') or {}
            request = start.get('request') or {}
            context = start.get('context') or {}
            inputs = self._inputs(request.get('input', []), context)
            native = {
                'threadId': thread_id, 'input': inputs,
                'clientUserMessageId': request.get('clientUserMessageId')}
            if request.get('turnTrigger') == 'resume_interrupted_task':
                expected = params.get('resumeTurnId')
                if inputs or not isinstance(expected, str) or not expected:
                    raise AppServerUnavailable('原生任务已变化或正在等待确认，继续操作未发送')
                current = self.client.request('thread/read', {'threadId': thread_id, 'includeTurns': False},
                                              replay_safe=True)['thread']
                page = self.client.request('thread/turns/list', {'threadId': thread_id,
                    'cursor': None, 'limit': 1, 'sortDirection': 'desc', 'itemsView': 'notLoaded'}, replay_safe=True)
                latest = page.get('data')
                if not isinstance(latest, list) or len(latest) != 1 or not isinstance(latest[0], dict):
                    raise AppServerUnavailable('原生任务已变化或正在等待确认，继续操作未发送')
                with self.lock:
                    cached = self.states.get(thread_id) or {}
                    fresh = {**cached, 'threadRuntimeStatus': current.get('status'),
                        'turns': [{'turnId': latest[0].get('id'), 'status': latest[0].get('status'),
                                   'error': latest[0].get('error'), 'items': []}],
                        'requests': list(self.requests.get(thread_id, {}).values())}
                    if (current.get('id') != thread_id or current.get('canAcceptDirectInput') is not True
                            or resumable_turn(cached) != expected or
                            resumable_turn(fresh) != expected):
                        raise AppServerUnavailable('原生任务已变化或正在等待确认，继续操作未发送')
                native['turnTrigger'] = 'resume_interrupted_task'
            if request.get('collaborationMode') is not None:
                mode = request['collaborationMode']
                if not isinstance(mode, dict) or mode.get('mode') not in ('plan', 'default') or not isinstance(mode.get('settings'), dict):
                    raise AppServerUnsupported('Invalid CLI collaboration mode')
                native['collaborationMode'] = mode
            result = self.client.request('turn/start', native, timeout=timeout)
            if 'collaborationMode' in native:
                with self.lock:
                    state = self.states.get(thread_id)
                    if state is not None:
                        state['latestCollaborationMode'] = copy.deepcopy(native['collaborationMode'])
                        snapshot = copy.deepcopy(state)
                    else:
                        snapshot = None
                if snapshot is not None:
                    self.on_state(thread_id, snapshot)
            self._queue_refresh(thread_id)
            return result
        if desktop_method == 'thread-follower-update-thread-settings':
            settings = params.get('threadSettings') or {}
            model_keys = {'model', 'effort', 'serviceTier'}
            permission_keys = {'permissions', 'approvalPolicy', 'approvalsReviewer'}
            allowed = model_keys | permission_keys
            if not isinstance(settings, dict) or not settings or set(settings) - allowed:
                raise AppServerUnsupported('Unsupported CLI thread settings')
            if set(settings) & permission_keys and (set(settings) != permission_keys or
                    settings['permissions'] not in (':workspace', ':danger-full-access') or
                    settings['approvalPolicy'] not in ('on-request', 'never') or
                    settings['approvalsReviewer'] not in ('user', 'auto_review', 'guardian_subagent') or
                    (settings['permissions'] == ':danger-full-access') != (settings['approvalPolicy'] == 'never') or
                    (settings['permissions'] == ':danger-full-access' and settings['approvalsReviewer'] != 'user')):
                raise AppServerUnsupported('Invalid CLI permission settings')
            native = {'threadId': thread_id, **settings}
            self.client.request('thread/settings/update', native, timeout=timeout)
            with self.lock:
                state = self.states.get(thread_id)
                if state is not None:
                    settings_state = state.setdefault('latestThreadSettings', {})
                    settings_state.update({key: value for key, value in settings.items() if key in model_keys})
                    if 'model' in settings:
                        state['latestModel'] = settings['model']
                    if 'effort' in settings:
                        state['latestReasoningEffort'] = settings['effort']
                    snapshot = copy.deepcopy(state)
                else:
                    snapshot = None
            if snapshot is not None:
                self.on_state(thread_id, snapshot)
            self._queue_refresh(thread_id)
            return {'applied': True}
        if desktop_method == 'thread-follower-steer-turn':
            with self.lock:
                active = next((t for t in reversed(self.states[thread_id]['turns'])
                               if t.get('status') == 'inProgress'), None)
            if not active:
                raise AppServerUnavailable('No active CLI turn to steer')
            result = self.client.request('turn/steer', {
                'threadId': thread_id, 'expectedTurnId': active['turnId'],
                'input': self._inputs(params.get('input', []), (params.get('restoreMessage') or {}).get('context') or {}),
                'clientUserMessageId': params.get('clientUserMessageId')}, timeout=timeout)
            self._queue_refresh(thread_id)
            return result
        if desktop_method == 'thread-follower-interrupt-turn':
            turn_id = params.get('expectedTurnId')
            if not turn_id:
                raise AppServerUnsupported('Missing active turn id')
            return self.client.request('turn/interrupt', {'threadId': thread_id, 'turnId': turn_id}, timeout=timeout)
        approval_methods = {
            'thread-follower-command-approval-decision': 'item/commandExecution/requestApproval',
            'thread-follower-file-approval-decision': 'item/fileChange/requestApproval',
            'thread-follower-permissions-request-approval-response': 'item/permissions/requestApproval',
            'thread-follower-submit-user-input': 'item/tool/requestUserInput',
            'thread-follower-submit-mcp-server-elicitation-response': 'mcpServer/elicitation/request',
        }
        if desktop_method in approval_methods:
            request_id = params.get('requestId')
            expected = approval_methods[desktop_method]
            if desktop_method in ('thread-follower-command-approval-decision',
                                  'thread-follower-file-approval-decision'):
                if 'decision' not in params:
                    raise AppServerUnsupported('Missing CLI approval decision')
                result = {'decision': params['decision']}
            else:
                if 'response' not in params:
                    raise AppServerUnsupported('Missing CLI approval response')
                result = params['response']
            with self.lock:
                pending = self.requests.get(thread_id, {}).get(request_id)
                if not pending or pending['method'] != expected:
                    raise AppServerUnavailable('CLI approval is no longer pending')
                # Claim the native request id before writing. A send timeout or
                # disconnect has an unknown result and must not permit replay.
                self.requests[thread_id].pop(request_id)
                self.consumed_requests.setdefault(thread_id, set()).add(request_id)
                state = self.states.get(thread_id)
                if state is not None:
                    state['requests'] = list(self.requests[thread_id].values())
                    snapshot = copy.deepcopy(state)
                else:
                    snapshot = None
            if snapshot is not None:
                self.on_state(thread_id, snapshot)
            self.client.respond(request_id, result)
            self._queue_refresh(thread_id)
            return {'submitted': True}
        raise AppServerUnsupported('CLI operation is not supported by this adapter')

    def _check_joined_identity(self, thread_id):
        self._require_joined(thread_id)
        if not self.client.is_loaded(thread_id):
            self._invalidate(thread_id)
            raise AppServerUnavailable('CLI thread unloaded before the operation')
        return self._check_identity(thread_id)

    @staticmethod
    def _inputs(inputs, context):
        result = []
        for value in inputs:
            kind = value.get('type')
            if kind in ('text', 'localImage', 'skill'):
                result.append({key: value[key] for key in ('type', 'text', 'text_elements', 'path', 'name') if key in value})
            else:
                raise AppServerUnsupported('Unsupported CLI input type')
        files = context.get('fileAttachments') or []
        if files:
            for item in files:
                path = item.get('path')
                if not path or not Path(path).is_absolute():
                    raise AppServerUnsupported('Invalid CLI file attachment path')
            from bridge.features.sessions.model import attachment_prompt
            references = [{'path': item['path'], 'name': item.get('label') or Path(item['path']).name} for item in files]
            first_text = next((item for item in result if item['type'] == 'text'), None)
            if first_text is None:
                result.insert(0, {'type': 'text', 'text': attachment_prompt('', references)})
            else:
                first_text['text'] = attachment_prompt(first_text.get('text', ''), references)
        return result

    @staticmethod
    def _state(thread, requests, metadata):
        status = thread.get('status') or {'type': 'unknown'}
        turns = []
        for turn in thread.get('turns') or []:
            row = {'turnId': turn.get('id'), 'status': turn.get('status'),
                          'turnStartedAtMs': (turn.get('startedAt') or 0) * 1000,
                          'items': turn.get('items') or [], 'error': turn.get('error')}
            for field in ('itemTimingsById', 'commandExecutionStartedAtMsById', 'completedItemIds'):
                if isinstance(turn.get(field), dict):
                    row[field] = turn[field]
            if turn.get('completedAt') is not None:
                row['turnCompletedAtMs'] = turn['completedAt'] * 1000
            if turn.get('willRetry'):
                row['willRetry'] = True
            if turn.get('model'):
                row['params'] = {'model': turn['model'], 'effort': turn.get('reasoningEffort')}
            turns.append(row)
        state = {'id': thread['id'], 'title': thread.get('name') or thread.get('preview') or '未命名聊天',
                'cwd': thread.get('cwd') or metadata['cwd'],
                'modelProvider': thread.get('modelProvider') or metadata['modelProvider'],
                'latestModel': thread.get('model') or metadata['model'],
                'latestReasoningEffort': (thread['reasoningEffort'] if 'reasoningEffort' in thread
                                          else metadata.get('reasoningEffort')),
                'threadRuntimeStatus': status, 'turns': turns, 'requests': requests}
        if metadata.get('serviceTier') is not None:
            state['latestThreadSettings'] = {'serviceTier': metadata['serviceTier']}
        if metadata.get('permissions'):
            permissions = copy.deepcopy(metadata['permissions'])
            if 'sandbox' in permissions:
                permissions['sandboxPolicy'] = permissions.pop('sandbox')
            state['currentPermissions'] = permissions
        if metadata.get('collaborationMode') is not None:
            state['latestCollaborationMode'] = copy.deepcopy(metadata['collaborationMode'])
        if metadata.get('goal') is not None:
            state['threadGoal'] = copy.deepcopy(metadata['goal'])
        return state

    def _require_joined(self, thread_id):
        with self.lock:
            if self.joined.get(thread_id) is not self.client.process or self.client.process is None:
                raise AppServerUnavailable('CLI thread is not joined on this connection')

    def _check_identity(self, thread_id):
        result = self.client.request('thread/read', {'threadId': thread_id,
                                                      'includeTurns': False}, replay_safe=True)
        thread = result.get('thread') or {}
        with self.lock:
            metadata = self.metadata.get(thread_id)
        if metadata is None:
            raise AppServerUnavailable('CLI thread is no longer joined')
        if (thread.get('id') != thread_id or thread.get('status', {}).get('type') == 'notLoaded' or
                not same_cwd(metadata['cwd'], thread.get('cwd'), self.alias is None and os.name == 'nt') or
                not self._provider_matches(thread, metadata)):
            self._invalidate(thread_id)
            raise AppServerUnavailable('CLI thread identity changed before the operation')
        return thread

    @staticmethod
    def _merge_streamed_item(previous, incoming):
        """Keep deltas when a native replacement omits an already streamed field."""
        if not isinstance(previous, dict) or not isinstance(incoming, dict):
            return incoming
        if previous.get('id') != incoming.get('id') or previous.get('type') != incoming.get('type'):
            return incoming
        item = dict(incoming)
        for field in ('text', 'aggregatedOutput'):
            prior = previous.get(field)
            if isinstance(prior, str) and prior and not item.get(field):
                item[field] = prior
        if incoming.get('type') == 'reasoning' and not item.get('summary') and not item.get('content'):
            for field in ('summary', 'content'):
                prior = previous.get(field)
                if isinstance(prior, list) and not item.get(field):
                    item[field] = copy.deepcopy(prior)
        return item

    def _event(self, event, *, publish=True):
        method = event.get('method')
        params = event.get('params') or {}
        thread_id = params.get('threadId')
        with self.lock:
            joined = thread_id in self.joined
        if not joined:
            return
        if method == 'thread/closed' or (method == 'thread/status/changed' and
                (params.get('status') or {}).get('type') == 'notLoaded'):
            self._invalidate(thread_id)
            return
        with self.lock:
            state = self.states.get(thread_id)
            if state is None:
                self._queue_refresh(thread_id)
                return
            if method == 'serverRequest/resolved':
                self.requests.get(thread_id, {}).pop(params.get('requestId'), None)
                state['requests'] = list(self.requests.get(thread_id, {}).values())
            elif method == 'thread/settings/updated':
                settings = params.get('threadSettings') or {}
                state['latestThreadSettings'] = copy.deepcopy(settings)
                if all(key in settings for key in ('approvalPolicy', 'approvalsReviewer', 'sandboxPolicy')):
                    state['currentPermissions'] = {key: copy.deepcopy(settings[key]) for key in
                        ('approvalPolicy', 'approvalsReviewer', 'sandboxPolicy', 'activePermissionProfile') if key in settings}
                if settings.get('model'):
                    state['latestModel'] = settings['model']
                if settings.get('effort') is not None:
                    state['latestReasoningEffort'] = settings['effort']
                if settings.get('collaborationMode') is not None:
                    state['latestCollaborationMode'] = copy.deepcopy(settings['collaborationMode'])
            elif method == 'thread/goal/updated':
                goal = params.get('goal')
                state['threadGoal'] = copy.deepcopy(goal)
                self.metadata[thread_id]['goal'] = copy.deepcopy(goal)
                state.pop('completedThreadGoal', None)
            elif method == 'thread/goal/cleared':
                state.pop('threadGoal', None)
                state.pop('completedThreadGoal', None)
                self.metadata[thread_id]['goal'] = None
            elif method == 'turn/plan/updated':
                state['turnPlan'] = copy.deepcopy(params.get('plan') or [])
            elif method == 'thread/tokenUsage/updated':
                usage = params.get('tokenUsage')
                if context_usage({'latestTokenUsageInfo': usage}) is None:
                    return
                state['latestTokenUsageInfo'] = copy.deepcopy(usage)
            elif method == 'thread/status/changed':
                state['threadRuntimeStatus'] = params.get('status') or state['threadRuntimeStatus']
            elif method == 'error':
                # The native error notification explicitly separates automatic
                # retry from a terminal failure requiring user intervention.
                turn = next((item for item in state['turns'] if item['turnId'] == params.get('turnId')), None)
                if turn is not None and type(params.get('willRetry')) is bool:
                    turn.update(error=copy.deepcopy(params.get('error')), willRetry=params['willRetry'])
                    turn['status'] = 'inProgress' if params['willRetry'] else 'failed'
            elif method in ('turn/started', 'turn/completed'):
                turn = params.get('turn') or {}
                row = next((item for item in state['turns'] if item['turnId'] == turn.get('id')), None)
                if row is None:
                    row = {'turnId': turn.get('id'), 'items': []}
                    state['turns'].append(row)
                if method == 'turn/started':
                    row.pop('turnCompletedAtMs', None)
                    row.pop('_sleepTimings', None)
                    model = turn.get('model') or state.get('latestModel')
                    effort = turn.get('reasoningEffort') or state.get('latestReasoningEffort')
                    if model:
                        row['params'] = {'model': model, 'effort': effort}
                elif turn.get('model'):
                    row['params'] = {'model': turn['model'], 'effort': turn.get('reasoningEffort')}
                row.update(status=turn.get('status'), error=turn.get('error'))
                if turn.get('startedAt') is not None:
                    row['turnStartedAtMs'] = turn['startedAt'] * 1000
                if turn.get('completedAt') is not None:
                    row['turnCompletedAtMs'] = turn['completedAt'] * 1000
                row.pop('willRetry', None)
                state['threadRuntimeStatus'] = {'type': 'active' if method == 'turn/started' else 'idle'}
                if turn.get('items'):
                    previous_times = {item.get('id'): item['timestamp'] for item in row['items'] if item.get('timestamp') is not None}
                    previous_items = {item.get('id'): item for item in row['items'] if item.get('id') is not None}
                    items = [{**item, 'timestamp': previous_times[item.get('id')]} if item.get('timestamp') is None and item.get('id') in previous_times else item for item in turn['items']]
                    items = [self._merge_streamed_item(previous_items.get(item.get('id')), item) for item in items]
                    if method == 'turn/completed':
                        incoming_ids = {item.get('id') for item in items}
                        # Completed event items can omit user messages still present in thread/read.
                        items = [item for item in row['items'] if item.get('type') == 'userMessage'
                                 and item.get('id') not in incoming_ids] + items
                    row['items'] = items
                if method == 'turn/completed':
                    pending = self.requests.get(thread_id, {})
                    for request_id in list(pending):
                        if (pending[request_id].get('params') or {}).get('turnId') == turn.get('id'):
                            pending.pop(request_id)
                    state['requests'] = list(pending.values())
            elif method in ('item/started', 'item/completed'):
                turn = next((item for item in state['turns'] if item['turnId'] == params.get('turnId')), None)
                if turn and isinstance(params.get('item'), dict):
                    item = params['item']
                    record_tool_timing(turn, method, params)
                    items = turn['items']
                    for index, existing in enumerate(items):
                        if existing.get('id') == item.get('id'):
                            if item.get('timestamp') is None and existing.get('timestamp') is not None:
                                item = {**item, 'timestamp': existing['timestamp']}
                            item = self._merge_streamed_item(existing, item)
                            items[index] = item
                            break
                    else:
                        items.append(item)
            elif method == 'item/agentMessage/delta':
                turn = next((item for item in state['turns'] if item['turnId'] == params.get('turnId')), None)
                if turn:
                    item = next((item for item in turn['items'] if item.get('id') == params.get('itemId')), None)
                    if item is None:
                        item = {'id': params.get('itemId'), 'type': 'agentMessage', 'text': ''}
                        turn['items'].append(item)
                    if isinstance(params.get('delta'), str):
                        item['text'] = item.get('text', '') + params['delta']
            elif method == 'item/commandExecution/outputDelta':
                turn = next((item for item in state['turns'] if item['turnId'] == params.get('turnId')), None)
                if turn:
                    item = next((item for item in turn['items'] if item.get('id') == params.get('itemId')), None)
                    if item is not None and isinstance(params.get('delta'), str):
                        item['aggregatedOutput'] = item.get('aggregatedOutput', '') + params['delta']
            elif method in ('item/reasoning/textDelta', 'item/reasoning/summaryTextDelta'):
                # Third-party Responses backends stream raw chain of thought and
                # never fill `summary`; keep both streams so the phone can show
                # progress before `item/completed` replaces the item wholesale.
                turn = next((item for item in state['turns'] if item['turnId'] == params.get('turnId')), None)
                delta = params.get('delta')
                if turn and isinstance(delta, str):
                    summary = method.endswith('summaryTextDelta')
                    field = 'summary' if summary else 'content'
                    slot = params.get('summaryIndex' if summary else 'contentIndex', 0)
                    if type(slot) is not int or not 0 <= slot < MAX_REASONING_PARTS or not isinstance(params.get('itemId'), str) or not params['itemId']:
                        return  # Untrusted sparse indices must not allocate an unbounded list.
                    item = next((item for item in turn['items'] if item.get('id') == params.get('itemId')), None)
                    if item is None:
                        item = {'id': params.get('itemId'), 'type': 'reasoning', 'summary': [], 'content': []}
                        turn['items'].append(item)
                    if item.get('type') != 'reasoning':
                        return
                    parts = item.get(field)
                    if not isinstance(parts, list):
                        parts = []
                        item[field] = parts
                    while len(parts) <= slot:
                        parts.append('')
                    parts[slot] = (parts[slot] if isinstance(parts[slot], str) else '') + delta
            else:
                return
            turn_id = params.get('turnId') or (params.get('turn') or {}).get('id')
            if method != 'thread/tokenUsage/updated' and turn_id and any(turn['turnId'] == turn_id for turn in state['turns']):
                revisions = self.turn_revisions.setdefault(thread_id, {})
                revisions[turn_id] = revisions.get(turn_id, 0) + 1
            if not publish:
                return
            snapshot = copy.deepcopy(state)
        self.on_state(thread_id, snapshot)

    def _server_request(self, request, *, publish=True):
        thread_id = (request.get('params') or {}).get('threadId')
        with self.lock:
            if thread_id not in self.joined and thread_id not in self.attaching:
                return
            if request['id'] in self.consumed_requests.get(thread_id, set()):
                return
            self.requests.setdefault(thread_id, {})[request['id']] = request
            state = self.states.get(thread_id)
            if state is not None:
                state['requests'] = list(self.requests[thread_id].values())
                if not publish:
                    return
                snapshot = copy.deepcopy(state)
            else:
                snapshot = None
        if snapshot is not None:
            self.on_state(thread_id, snapshot)

    def _queue_refresh(self, thread_id):
        with self.lock:
            if thread_id in self.refreshing:
                self.refresh_pending.add(thread_id)
                return
            self.refreshing.add(thread_id)
            process = self.joined.get(thread_id)
            cancel = threading.Event()
            self.refresh_cancel[thread_id] = cancel
        def run():
            try:
                read_retry_delay = .25
                while True:
                    if cancel.is_set():
                        return
                    try:
                        self.refresh(thread_id)
                    except AppServerUnavailable:
                        with self.lock:
                            still_joined = (process is not None and not cancel.is_set() and
                                            self.joined.get(thread_id) is process and
                                            self.client.process is process)
                        if not still_joined:
                            raise
                        # The last turn event may need this replay-safe read
                        # to converge. Keep one bounded-backoff worker until
                        # it succeeds or the native join is revoked.
                        if cancel.wait(read_retry_delay):
                            return
                        read_retry_delay = min(15, read_retry_delay * 4)
                        continue
                    read_retry_delay = .25
                    with self.lock:
                        if thread_id not in self.refresh_pending:
                            break
                        self.refresh_pending.discard(thread_id)
            except AppServerUnavailable:
                # A timed-out read does not revoke the already joined writer.
                # A real proxy disconnect invokes _disconnect independently.
                pass
            except AppServerError:
                if not cancel.is_set():
                    self._invalidate(thread_id)
            finally:
                with self.lock:
                    if self.refresh_cancel.get(thread_id) is cancel:
                        self.refresh_cancel.pop(thread_id, None)
                        self.refreshing.discard(thread_id)
                        self.refresh_pending.discard(thread_id)
        threading.Thread(target=run, daemon=True).start()

    def _disconnect(self):
        with self.lock:
            for cancel in self.refresh_cancel.values():
                cancel.set()
            self.refresh_cancel.clear()
            self.refreshing.clear()
            self.joined.clear()
            self.attaching.clear()
            self.metadata.clear()
            self.states.clear()
            self.turn_revisions.clear()
            self.requests.clear()
            self.consumed_requests.clear()
            self.refresh_pending.clear()
        self.on_disconnect()

    def _invalidate(self, thread_id, expected_process=None, *, notify=True):
        with self.lock:
            if expected_process is not None and self.joined.get(thread_id) is not expected_process:
                return
            cancel = self.refresh_cancel.pop(thread_id, None)
            if cancel is not None:
                cancel.set()
            self.refreshing.discard(thread_id)
            self.refresh_pending.discard(thread_id)
            self.joined.pop(thread_id, None)
            self.attaching.discard(thread_id)
            self.metadata.pop(thread_id, None)
            self.states.pop(thread_id, None)
            self.turn_revisions.pop(thread_id, None)
            self.requests.pop(thread_id, None)
            self.consumed_requests.pop(thread_id, None)
        if notify:
            self.on_disconnect(thread_id)

    def close(self):
        self.client.close()
        self._disconnect()
