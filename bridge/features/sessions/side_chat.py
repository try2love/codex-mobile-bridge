"""Bridge-owned ephemeral forks. Parent threads are never resumed or executed.

One runtime owns each temporary child; closing it destroys the in-memory fork.
Views are shared by authenticated gateway clients, never persisted in Bridge.
"""
import copy
import hashlib
import json
import os
import queue
import subprocess
import tempfile
import threading
import time
import uuid
from functools import partial
from pathlib import Path

from bridge.features.sessions.create import runtime_environment
from bridge.features.sessions.model import attachment_prompt, normalize_state, normalize_request
from bridge.features.sessions.sleep import record_tool_timing
from bridge.features.sessions.tool_images import TOOL_IMAGE_CACHE, public_turns, timeline_turns
from bridge.features.workspace.uploads import Uploads
from bridge.features.workspace.workspace import Workspace
from bridge.features.accounts.models import valid_model_id
from bridge.features.sessions.timeline import Timeline


BOUNDARY = """You are in a temporary side conversation, separate from the main thread.
Inherited history is reference context only. Do not continue any task, goal, plan,
request, approval, or tool call from before this boundary. Wait for a new user
message in this side conversation. Do not interact with inherited subagents.
Answer questions and perform lightweight exploration without disrupting the main
thread. Do not modify files, Git state, settings, or permissions unless the user
explicitly requests that mutation in this side conversation. Shared files are
live, not a snapshot. Keep explicitly requested changes local to the request.
"""


class SideChatError(ValueError):
    pass


class SideRuntime:
    def __init__(self, executable, home, cwd, event, *, isolated_home=False):
        self.event = event
        self.lock = threading.RLock()
        self.pending = {}
        self.counter = 0
        self.closed = False
        options = {'creationflags': subprocess.CREATE_NO_WINDOW} if os.name == 'nt' else {}
        self.process = subprocess.Popen([str(executable), 'app-server', '--listen', 'stdio://'],
            cwd=cwd, env=runtime_environment(home, isolated_home=isolated_home), stdin=subprocess.PIPE,
            stdout=subprocess.PIPE, stderr=subprocess.DEVNULL, text=True, encoding='utf-8', **options)
        self.reader = threading.Thread(target=self._read, daemon=True)

    def start(self):
        self.reader.start()
        try:
            self.request('initialize', {'clientInfo': {'name': 'codex_mobile_side_chat', 'version': '0.1'},
                                       'capabilities': {'experimentalApi': True}})
            self.write({'method': 'initialized'})
        except Exception:
            self.close()
            raise

    def write(self, value):
        with self.lock:
            if self.closed:
                raise SideChatError('侧边聊天已失效，请关闭后新建')
            try:
                self.process.stdin.write(json.dumps(value) + '\n')
                self.process.stdin.flush()
            except (OSError, ValueError) as exc:
                raise SideChatError('侧边聊天运行时已断开') from exc

    def request(self, method, params, timeout=30):
        with self.lock:
            self.counter += 1
            identifier = self.counter
            result = queue.Queue()
            self.pending[identifier] = result
        try:
            self.write({'id': identifier, 'method': method, 'params': params})
            try:
                value = result.get(timeout=timeout)
            except queue.Empty as exc:
                raise SideChatError('侧边聊天操作结果未确认，请刷新状态，不要重复发送') from exc
            if value is None:
                raise SideChatError('侧边聊天运行时已断开')
            if 'error' in value:
                error = SideChatError('Codex 未完成侧边聊天操作，请检查模型接入和运行时版本')
                error.rpc_error = value['error']
                raise error
            return value.get('result') or {}
        finally:
            with self.lock:
                self.pending.pop(identifier, None)

    def _read(self):
        try:
            for line in self.process.stdout:
                try:
                    value = json.loads(line)
                except ValueError:
                    continue
                if not isinstance(value, dict):
                    continue
                if 'method' in value:
                    self.event(value)
                else:
                    with self.lock:
                        result = self.pending.get(value.get('id'))
                    if result is not None:
                        result.put(value)
        finally:
            with self.lock:
                for result in self.pending.values():
                    result.put(None)
            self.event({'method': 'bridge/disconnected'})

    def close(self):
        with self.lock:
            if not self.closed:
                self.closed = True
                try:
                    self.process.stdin.close()
                except OSError:
                    pass
        try:
            self.process.wait(timeout=10)
        except subprocess.TimeoutExpired as exc:
            raise SideChatError('临时侧聊正在正常退出，请稍后再次结束；尚未清除内容') from exc
        if self.reader.ident is not None:
            self.reader.join(timeout=2)
        self.process.stdout.close()


def check_runtime(executable, directory):
    """Reject older runtimes before fork: ignored fields could persist or run goals."""
    with tempfile.TemporaryDirectory(prefix='side-schema-', dir=directory) as folder:
        options = {'creationflags': subprocess.CREATE_NO_WINDOW} if os.name == 'nt' else {}
        result = subprocess.run([str(executable), 'app-server', 'generate-json-schema', '--experimental', '--out', folder],
                                stdout=subprocess.DEVNULL, stderr=subprocess.DEVNULL, timeout=30, **options)
        paths = list(Path(folder).rglob('ThreadForkParams.json'))
        properties = json.loads(paths[0].read_text()).get('properties', {}) if paths else {}
        if result.returncode or not {'ephemeral', 'excludeTurns'} <= properties.keys():
            raise SideChatError('此 Codex 运行时不支持临时侧边聊天，请更新 Codex')


class SideChat:
    def __init__(self, executable, home, parent, cwd, settings, runtime_factory=SideRuntime):
        self.parent, self.id = parent, None
        self.lock = threading.RLock()
        self.condition = threading.Condition(self.lock)
        self.sequence, self.viewers, self.touched = 0, 0, time.monotonic()
        self.timeline = Timeline()
        self.sync_timeline = Timeline()
        self.actions = threading.Lock()
        self.closed = False
        self.ready = False
        self.error = None
        self.submissions = {}
        self.file_directory = None
        self.uploads = None
        self.queue_event = threading.Event()
        self.queue_worker = None
        self.turn_permissions = {key: copy.deepcopy(settings[key]) for key in ('permissions', 'approvalPolicy', 'approvalsReviewer', 'runtimeWorkspaceRoots') if key in settings}
        self.state = {'cwd': cwd, 'latestModel': settings['model'], 'modelProvider': settings['modelProvider'],
                      'latestReasoningEffort': (settings.get('config') or {}).get('model_reasoning_effort'),
                      'turns': [], 'requests': [], 'threadRuntimeStatus': {'type': 'idle'}}
        self.runtime = runtime_factory(executable, home, cwd, self._event)
        try:
            self.runtime.start()
            result = self.runtime.request('thread/fork', {**settings, 'threadId': parent, 'cwd': cwd,
                'ephemeral': True, 'excludeTurns': True})
            child = result['thread']
            self.id = str(uuid.UUID(child['id']))
            if self.id == parent or child.get('ephemeral') is not True:
                raise SideChatError('无法确认临时分支，已取消创建')
            if result.get('modelProvider') != settings['modelProvider'] or result.get('model') != settings['model']:
                raise SideChatError('侧边聊天的模型接入与主聊天不一致，已取消创建')
            if str(result.get('cwd', child.get('cwd'))) != cwd:
                raise SideChatError('侧边聊天工作目录不一致，已取消创建')
            self.state['id'] = self.id
            self.state['latestThreadSettings'] = copy.deepcopy(self.turn_permissions)
            if result.get('sandbox'):
                self.state['currentPermissions'] = {'sandboxPolicy': result['sandbox'], **self.turn_permissions}
            # Ephemeral threads do not support goals; deferGoalContinuation and
            # goal/clear are rejected by Codex. No parent goal is resumed here.
            self.runtime.request('thread/inject_items', {'threadId': self.id, 'items': [
                {'type': 'message', 'role': 'developer', 'content': [{'type': 'input_text', 'text': BOUNDARY}]}]})
            self.ready = True
            self.queue_worker = threading.Thread(target=self._queue_loop, daemon=True)
            self.queue_worker.start()
        except Exception:
            self.close()
            raise

    def _turn(self, identifier):
        turn = next((t for t in self.state['turns'] if t['turnId'] == identifier), None)
        if turn is None:
            turn = {'turnId': identifier, 'status': 'inProgress', 'items': []}
            self.state['turns'].append(turn)
        return turn

    def _event(self, message):
        method, params = message.get('method'), message.get('params') or {}
        with self.lock:
            if self.closed:
                return
            self.changed()
            if method == 'bridge/disconnected':
                self.error = '侧边聊天已失效，请关闭后新建'
                self.state['requests'] = []
                return
            if 'id' in message:
                # No automatic approvals, credential refresh, or unknown tool dispatch.
                if params.get('threadId') != self.id or not self.ready:
                    self.runtime.write({'id': message['id'], 'error': {'code': -32601, 'message': 'Unsupported side-chat request'}})
                    return
                self.state['requests'].append(copy.deepcopy(message))
                return
            if not self.ready or params.get('threadId') != self.id:
                return
            if method == 'thread/closed':
                self.error = '侧边聊天已关闭或失效'
                self.state['requests'] = []
            elif method == 'thread/tokenUsage/updated':
                self.state['latestTokenUsageInfo'] = copy.deepcopy(params.get('tokenUsage'))
            elif method in ('turn/started', 'turn/completed'):
                source = params['turn']
                turn = self._turn(source['id'])
                if method == 'turn/started':
                    turn.pop('_sleepTimings', None)
                    pending = next((row for row in self.submissions.values() if row['status'] == 'unknown' and row.get('mode') != 'steer' and not row.get('turnId')), None)
                    if pending is not None:
                        pending['turnId'] = source['id']
                for key in ('status', 'error'):
                    if key in source:
                        turn[key] = source[key]
                if source.get('startedAt') is not None:
                    turn['turnStartedAtMs'] = source['startedAt'] * 1000
                if source.get('items'):
                    previous_times = {item.get('id'): item['timestamp'] for item in turn['items'] if item.get('timestamp') is not None}
                    turn['items'] = [copy.deepcopy({**item, 'timestamp': previous_times[item.get('id')]} if item.get('timestamp') is None and item.get('id') in previous_times else item) for item in source['items']]
                self.state['threadRuntimeStatus']['type'] = 'active' if method == 'turn/started' else 'idle'
                if method == 'turn/completed':
                    self.queue_event.set()
                    self.state['requests'] = [r for r in self.state['requests'] if r['params'].get('turnId') != source['id']]
            elif method in ('item/started', 'item/completed'):
                turn = self._turn(params['turnId'])
                record_tool_timing(turn, method, params)
                item = copy.deepcopy(params['item'])
                index = next((i for i, x in enumerate(turn['items']) if x['id'] == item['id']), None)
                if index is None:
                    if item.get('timestamp') is None and item.get('type') in ('userMessage', 'agentMessage'):
                        item['timestamp'] = (turn.get('turnStartedAtMs') if item['type'] == 'userMessage' and
                            not any(row.get('type') == 'userMessage' for row in turn['items']) else None) or int(time.time() * 1000)
                    turn['items'].append(item)
                else:
                    if item.get('timestamp') is None and turn['items'][index].get('timestamp') is not None:
                        item['timestamp'] = turn['items'][index]['timestamp']
                    turn['items'][index] = item
            elif method in ('item/agentMessage/delta', 'item/commandExecution/outputDelta'):
                turn = self._turn(params['turnId'])
                item = next((i for i in turn['items'] if i['id'] == params['itemId']), None)
                if item is not None:
                    key = 'text' if method == 'item/agentMessage/delta' else 'aggregatedOutput'
                    item[key] = item.get(key, '') + params.get('delta', '')
            elif method == 'serverRequest/resolved':
                self.state['requests'] = [r for r in self.state['requests'] if r['id'] != params.get('requestId')]
                self.queue_event.set()
            elif method == 'error' and not params.get('willRetry'):
                self.error = '侧边聊天执行失败，请检查模型接入后重试'
                self.state['threadRuntimeStatus']['type'] = 'idle'

    def changed(self):
        with self.condition:
            self.sequence += 1
            self.condition.notify_all()

    def view(self):
        return self._snapshot(public_turns)

    def timeline_view(self):
        return self._snapshot(timeline_turns)

    def _snapshot(self, project_turns):
        with self.lock:
            result = normalize_state(self.state, self.ready and not self.closed and not self.error,
                                     image_cache=TOOL_IMAGE_CACHE)
            for turn in result['turns']:
                submissions = [(key, row) for key, row in self.submissions.items() if row.get('turnId') == turn['id']]
                primary = next(((key, row) for key, row in submissions if row.get('mode') != 'steer'), None)
                if primary:
                    key, submission = primary
                    user = next((message for message in turn['messages'] if message['role'] == 'user'), None)
                    if user is None:
                        user = {'id': 'side-user-' + key, 'role': 'user', 'kind': 'userMessage'}
                        turn['messages'].insert(0, user)
                    user.update(text=submission['text'], attachments=submission.get('attachments', []))
                for key, submission in submissions:
                    if submission.get('mode') != 'steer' or submission['status'] != 'accepted':
                        continue
                    # The native steer item uses the client id when it is echoed.
                    user = next((message for message in turn['messages'] if message['id'] == key), None)
                    if user is None:
                        user = {'id': key, 'role': 'user', 'kind': 'steeringUserMessage'}
                        turn['messages'].append(user)
                    user.update(text=submission['text'], attachments=submission.get('attachments', []))
            # Never direct an unsupported sidecar request to an unrelated desktop tab.
            for request in result['requests']:
                if not request['supported'] or request['method'] in ('item/plan/requestImplementation', 'bridge/requestUserInputAsync'):
                    request['supported'] = False
                    request['params'] = {'message': '此请求暂不支持在侧边聊天处理，请停止本次回复。'}
            # Side-chat screenshots have no preview route; omit their descriptors.
            return {**result, 'sequence': self.sequence, 'turns': project_turns(result['turns'], image_previews=False), 'parentId': self.parent, 'error': self.error,
                    'submissions': [{'id': k, 'status': v['status'], 'text': v['text'], 'mode': v.get('mode', 'send'), 'workMode': v.get('workMode', 'default'), 'attachments': v.get('attachments', []), 'error': v.get('error')} for k, v in self.submissions.items()]}

    def settings(self, model, effort, catalog):
        if not valid_model_id(model):
            raise ValueError("模型 ID 格式不正确")
        if effort not in ("none", "minimal", "low", "medium", "high", "xhigh", "max", "ultra"):
            raise ValueError("请选择有效的推理强度")
        known = next((m for m in catalog.get('models', []) if m['id'] == model), None)
        if known and known.get('efforts') and effort not in known['efforts']:
            raise ValueError("这个模型不支持所选推理强度")
        with self.actions, self.lock:
            if not self.view()['connected']:
                raise SideChatError('侧边聊天已失效，请关闭后新建')
            # Shared next-turn settings. No parent mutation or provider switch.
            self.state['latestModel'] = model
            self.state['latestReasoningEffort'] = effort
            return self.view()

    def permissions(self, preset, confirmed=False):
        if preset not in ('ask', 'auto-review', 'full-access'):
            raise ValueError('权限设置无效')
        if preset == 'full-access' and confirmed is not True:
            raise ValueError('请确认完全访问权限')
        settings = {'permissions': ':danger-full-access' if preset == 'full-access' else ':workspace',
                    'approvalPolicy': 'never' if preset == 'full-access' else 'on-request',
                    'approvalsReviewer': 'auto_review' if preset == 'auto-review' else 'user'}
        with self.actions:
            if not self.view()['connected']:
                raise SideChatError('侧边聊天已失效，请关闭后新建')
            self.runtime.request('thread/settings/update', {'threadId': self.id, **settings})
            with self.lock:
                self.turn_permissions.update(settings)
                self.state['latestThreadSettings'].update(settings)
            return self.view()

    @staticmethod
    def _skills(identifiers, catalog_reader, cwd):
        if not isinstance(identifiers, list) or len(identifiers) > 8 or any(not isinstance(v, str) for v in identifiers):
            raise ValueError('最多选择 8 个 Skill')
        if not identifiers:
            return []
        if catalog_reader is None:
            raise ValueError('Skill 不可用，请刷新列表')
        rows = catalog_reader.validate_skills(cwd, sorted(set(identifiers)))
        if {row['id'] for row in rows} != set(identifiers):
            raise ValueError('Skill 不可用，请刷新列表')
        return rows

    def send(self, text, submission, attachments=None, *, mode='send', work_mode='default', skills=None, catalog_reader=None, references=None):
        uuid.UUID(str(submission))
        if not isinstance(text, str) or (not text.strip() and not attachments and not references) or len(text) > 20000:
            raise ValueError('请输入 1–20000 字的消息')
        if mode not in ('send', 'queue', 'steer') or (work_mode not in ('default', 'plan') if mode != 'steer' else work_mode is not None):
            raise ValueError('侧边聊天支持普通模式和计划模式；补充内容沿用当前任务模式')
        attachments = [] if attachments is None else attachments
        skills = [] if skills is None else skills
        references = [] if references is None else references
        if not isinstance(attachments, list) or any(not isinstance(value, str) for value in attachments):
            raise ValueError('附件列表格式不正确')
        if not isinstance(skills, list) or len(skills) > 8 or any(not isinstance(value, str) for value in skills):
            raise ValueError('最多选择 8 个 Skill')
        digest = hashlib.sha256(json.dumps([text, attachments, mode, work_mode, sorted(set(skills)), references], ensure_ascii=False).encode()).hexdigest()
        with self.actions:
            with self.lock:
                prior = self.submissions.get(submission)
                if prior:
                    if prior['digest'] != digest:
                        raise ValueError('同一消息标识不能用于不同内容')
                    return {'id': submission, 'status': prior['status']}
                if not self.view()['connected']:
                    raise SideChatError('侧边聊天已失效，请关闭后新建')
                active = self.state['threadRuntimeStatus']['type'] == 'active'
                if mode == 'steer' and (not active or self.state['requests']):
                    raise ValueError('当前没有可补充的任务，请发送新消息')
                if mode == 'send' and (active or self.state['requests']):
                    raise ValueError('请先等待回复完成，或选择完成后发送／补充当前任务')
                if sum(row['status'] == 'queued' for row in self.submissions.values()) >= 20:
                    raise ValueError('待发送消息已达上限，请先等待或取消排队')
            files = self.uploads.resolve(self.id, attachments) if self.uploads else []
            files += Workspace(self.state['cwd']).references(references) if references else []
            if not isinstance(references, list) or len(files) > 10:
                raise ValueError('每条消息最多添加 10 个不同附件')
            if attachments and not self.uploads:
                raise ValueError('附件已不可用，请重新上传')
            self._skills(skills, catalog_reader, self.state['cwd'])
            row = {'digest': digest, 'status': 'queued', 'text': text, 'mode': mode, 'workMode': work_mode,
                   'attachments': [Uploads.public(file) for file in files], 'attachmentIds': attachments,
                   'skills': skills, 'catalog': catalog_reader, 'references': references}
            with self.lock:
                self.submissions[submission] = row
            if mode == 'queue':
                self.queue_event.set()
                return {'id': submission, 'status': 'queued'}
            try:
                return self._dispatch(submission, row)
            except Exception as error:
                with self.lock:
                    if row['status'] == 'queued':
                        row['status'] = 'failed'
                        row['error'] = str(error)
                raise

    def _dispatch(self, submission, row):
        # Caller holds actions. Revalidate queued references immediately before use.
        files = self.uploads.resolve(self.id, row['attachmentIds']) if self.uploads else []
        if row.get('references'):
            files += Workspace(self.state['cwd']).references(row['references'])
        skills = self._skills(row['skills'], row['catalog'], self.state['cwd'])
        prompt = attachment_prompt(row['text'], files)
        inputs = [{'type': 'text', 'text': prompt, 'text_elements': []}]
        inputs.extend({'type': 'localImage', 'path': file['path']} for file in files if file.get('image'))
        inputs.extend({'type': 'skill', 'name': skill['name'], 'path': skill['path']} for skill in skills)
        with self.lock:
            params = {'threadId': self.id, 'clientUserMessageId': submission, 'input': inputs}
            if row['mode'] == 'steer':
                turn = next((t for t in reversed(self.state['turns']) if t.get('status') == 'inProgress'), None)
                if turn is None:
                    raise ValueError('当前没有可补充的任务，请发送新消息')
                row['turnId'] = turn['turnId']
                params['expectedTurnId'] = turn['turnId']
            else:
                params.update(self.turn_permissions)
                params.update(model=self.state['latestModel'], collaborationMode={
                    'mode': row['workMode'], 'settings': {'model': self.state['latestModel'],
                    'reasoning_effort': self.state.get('latestReasoningEffort'), 'developer_instructions': None}})
                if self.state.get('latestReasoningEffort'):
                    params['effort'] = self.state['latestReasoningEffort']
                self.state['threadRuntimeStatus']['type'] = 'active'
            row['status'] = 'unknown'
        try:
            response = self.runtime.request('turn/steer' if row['mode'] == 'steer' else 'turn/start', params)
        except SideChatError as error:
            if hasattr(error, 'rpc_error'):
                with self.lock:
                    row['status'] = 'failed'
                    row['error'] = str(error)
                    if row['mode'] != 'steer':
                        self.state['threadRuntimeStatus']['type'] = 'idle'
                raise
            return {'id': submission, 'status': 'unknown'}
        with self.lock:
            row['status'] = 'accepted'
            row['turnId'] = (response.get('turn') or {}).get('id') or row.get('turnId')
            if row['mode'] != 'steer':
                self.state['latestCollaborationMode'] = params['collaborationMode']
        return {'id': submission, 'status': 'accepted'}

    def _queue_loop(self):
        while True:
            self.queue_event.wait()
            self.queue_event.clear()
            with self.actions:
                with self.lock:
                    if self.closed:
                        return
                    if not self.view()['connected'] or self.state['threadRuntimeStatus']['type'] == 'active' or self.state['requests']:
                        continue
                    queued = next(((key, row) for key, row in self.submissions.items() if row['status'] == 'queued'), None)
                if queued:
                    try:
                        self._dispatch(*queued)
                    except Exception as error:
                        with self.lock:
                            if queued[1]['status'] == 'queued':
                                queued[1]['status'] = 'failed'
                                queued[1]['error'] = str(error)
                        # Leave later messages queued until an explicit action or event.
                    finally:
                        self.changed()

    def cancel_queued(self, submission):
        with self.actions, self.lock:
            row = self.submissions.get(submission)
            if row is None or row['status'] != 'queued':
                raise ValueError('消息已开始发送或已处理，请刷新状态')
            row['status'] = 'cancelled'
            return self.view()

    def stop(self):
        with self.actions:
            with self.lock:
                turn = next((t for t in reversed(self.state['turns']) if t.get('status') == 'inProgress'), None)
            if turn:
                self.runtime.request('turn/interrupt', {'threadId': self.id, 'turnId': turn['turnId']})
            return self.view()

    def respond(self, identifier, response):
        if not isinstance(response, dict):
            raise ValueError('确认回复格式不正确')
        with self.actions:
            with self.lock:
                request = next((r for r in self.state['requests'] if str(r['id']) == str(identifier)), None)
                if not request:
                    raise ValueError('此请求已处理或已失效')
                method, params = request['method'], request['params']
                if not normalize_request(request)['supported']:
                    raise ValueError('此请求暂不支持，请停止本次回复')
                if method in ('item/commandExecution/requestApproval', 'item/fileChange/requestApproval'):
                    decision = response.get('decision')
                    if set(response) != {'decision'} or decision not in ('accept', 'decline', 'cancel') or (params.get('availableDecisions') and decision not in params['availableDecisions']):
                        raise ValueError('请选择本次允许、拒绝或取消')
                    result = {'decision': decision}
                elif method == 'item/permissions/requestApproval':
                    if set(response) != {'decision'} or response['decision'] not in ('accept', 'decline'):
                        raise ValueError('请选择本次允许或拒绝')
                    result = {'permissions': params.get('permissions', {}) if response['decision'] == 'accept' else {}, 'scope': 'turn'}
                elif method in ('item/tool/requestUserInput', 'tool/requestUserInput'):
                    answers = response.get('answers')
                    keys = {q['id'] for q in params.get('questions', [])}
                    if set(response) != {'answers'} or not isinstance(answers, dict) or not keys or set(answers) != keys or any(not isinstance(v, list) or len(v) != 1 or not isinstance(v[0], str) or not v[0].strip() or len(v[0]) > 20000 for v in answers.values()):
                        raise ValueError('请完整回答问题')
                    result = {'answers': {k: {'answers': v} for k, v in answers.items()}}
                elif method == 'mcpServer/elicitation/request':
                    from bridge.app.service import validate_form
                    action = response.get('action')
                    if set(response) - {'action', 'content'} or action not in ('accept', 'decline', 'cancel'):
                        raise ValueError('确认操作无效')
                    if action == 'accept':
                        validate_form(response.get('content'), params.get('requestedSchema', {}))
                    result = {'action': action, 'content': response.get('content') if action == 'accept' else None}
                else:
                    raise ValueError('此请求暂不支持，请停止本次回复')
                self.runtime.write({'id': request['id'], 'result': result})
                self.state['requests'].remove(request)
                self.queue_event.set()
            return self.view()

    def close(self):
        with self.actions:
            with self.lock:
                turn = next((t for t in reversed(self.state['turns']) if t.get('status') == 'inProgress'), None)
            if turn and self.ready and not self.closed:
                self.runtime.request('turn/interrupt', {'threadId': self.id, 'turnId': turn['turnId']})
            with self.lock:
                self.closed = True
                self.ready = False
                self.queue_event.set()
            self.runtime.close()
            with self.lock:
                self.state['turns'] = []
                self.state['requests'] = []
                self.submissions.clear()
                self.changed()
            if self.file_directory:
                self.file_directory.cleanup()
                self.file_directory = None


class SideChats:
    def __init__(self, executable, home, directory, host, factory=SideChat, *, executable_getter=None, isolated_home=False):
        self.executable, self.home, self.directory, self.host = executable, home, directory, host
        self.executable_getter = executable_getter
        if factory is SideChat:
            from bridge.features.sessions.linux_permissions import enabled
            if enabled(host):
                from bridge.features.sessions.linux_side_chat import LinuxSideChat
                factory = LinuxSideChat
        if isolated_home:
            factory = partial(factory, runtime_factory=partial(SideRuntime, isolated_home=True))
        self.factory = factory
        self.lock = threading.RLock()
        self.chats = {}
        self.creations = {}
        self.checked = False
        self._checked_executable = executable

    def find(self, identifier):
        with self.lock:
            return next((chat for chat in self.chats.values() if chat.id == identifier), None)

    def operate(self, parent, action, body, snapshot=None, settings=None, catalog_reader=None):
        with self.lock:
            chat = self.chats.get(parent)
            if action == 'read':
                return chat.view() if chat else {'id': None, 'connected': False, 'turns': [], 'requests': []}
            if action == 'create':
                token = str(uuid.UUID(str(body.get('creationId', ''))))
                if token in self.creations:
                    original_parent, child = self.creations[token]
                    if original_parent != parent or not chat or chat.id != child:
                        raise ValueError('此次创建的侧边聊天已关闭，请重新打开标签后新建')
                    return chat.view()
                if chat:
                    return chat.view()
                if self.host != 'local':
                    raise ValueError('此预览暂支持网关电脑上的聊天，SSH 远程工作区尚未接入侧边聊天')
                if len(self.chats) >= 8 or len(self.creations) >= 1000:
                    raise ValueError('临时侧边聊天数量已达上限，请关闭不用的聊天；必要时重启网关')
                executable = self.executable_getter() if self.executable_getter else self.executable
                if not executable:
                    raise SideChatError('找不到桌面 App 的 Codex 运行时')
                if not self.checked or executable != self._checked_executable:
                    check_runtime(executable, self.directory)
                    self.checked = True
                    self._checked_executable = executable
                chat = self.factory(executable, self.home, parent, snapshot['cwd'], settings)
                chat.file_directory = tempfile.TemporaryDirectory(prefix='side-files-', dir=self.directory)
                chat.uploads = Uploads(chat.file_directory.name)
                self.chats[parent] = chat
                self.creations[token] = (parent, chat.id)
                return chat.view()
            if not chat or chat.id != body.get('id'):
                raise ValueError('此侧边聊天已关闭或已失效，请刷新标签')
            if action == 'close':
                chat.close()
                self.chats.pop(parent)
                return {'closed': True}
        if action == 'skills':
            return catalog_reader.get_kind('skills', chat.state['cwd'], query=body.get('query', ''), offset=body.get('offset', 0), limit=200, refresh=body.get('refresh') is True, ids=body.get('selected', []))
        if action == 'linux-permission-options':
            from bridge.features.sessions.linux_permissions import enabled
            if not enabled(self.host):
                raise ValueError('此主机未启用 Linux 权限检查')
            return chat.permission_options()
        if action == 'permissions':
            return chat.permissions(body.get('preset'), body.get('confirmed'))
        if action == 'cancel-queued':
            return chat.cancel_queued(body.get('submissionId'))
        if action in ('catalog', 'settings'):
            view = chat.view()
            catalog = catalog_reader.get_kind('models', view['cwd'], provider=view['provider'],
                **({'refresh': True} if action == 'catalog' and body.get('refresh') is True else {}))
            if action == 'catalog':
                return {**catalog, 'currentModel': view['model'], 'currentEffort': view['effort']}
            return chat.settings(body.get('model'), body.get('effort'), catalog)
        if action == 'send':
            return chat.send(body.get('text'), body.get('submissionId'), body.get('attachments', []), mode=body.get('mode', 'send'), work_mode=body.get('workMode', 'default'), skills=body.get('skills', []), catalog_reader=catalog_reader, references=body.get('references'))
        if action == 'stop':
            return chat.stop()
        if action == 'respond':
            return chat.respond(body.get('requestId'), body.get('response'))
        raise ValueError('无效侧边聊天操作')

    def attachment(self, parent, child, operation, *args):
        with self.lock:
            chat = self.chats.get(parent)
            if self.host != 'local' or not chat or chat.id != child or chat.closed:
                raise ValueError('此侧边聊天已关闭或已失效，请刷新标签')
            with chat.actions:
                return getattr(chat.uploads, operation)(child, *args)

    def close(self):
        with self.lock:
            for chat in self.chats.values():
                chat.close()
            self.chats.clear()
            self.creations.clear()
