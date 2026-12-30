import copy
import json
import tempfile
import unittest
import uuid
from pathlib import Path
from unittest.mock import Mock, patch

from bridge.features.sessions.side_chat import SideChat, SideChats, SideChatError, BOUNDARY
import test_bridge as support


class RuntimeFixture:
    def __init__(self, executable, home, cwd, event):
        self.cwd, self.event = cwd, event
        self.child = str(uuid.uuid4())
        self.calls, self.responses = [], []
        self.closed = False
        self.fail_send = False

    def start(self):
        pass

    def request(self, method, params):
        self.calls.append((method, copy.deepcopy(params)))
        if method == 'thread/fork':
            return {'thread': {'id': self.child, 'ephemeral': True}, 'modelProvider': params['modelProvider'], 'model': params['model'], 'cwd': self.cwd}
        if method == 'turn/start':
            if self.fail_send:
                raise SideChatError('timeout')
            self.emit('turn/started', turn={'id': 'turn', 'status': 'inProgress'})
            self.emit('item/started', turnId='turn', item={'id': 'user', 'type': 'userMessage', 'content': params['input']})
            self.emit('item/started', turnId='turn', item={'id': 'reply', 'type': 'agentMessage', 'text': ''})
            return {'turn': {'id': 'turn'}}
        if method == 'turn/interrupt':
            self.emit('turn/completed', turn={'id': 'turn', 'status': 'interrupted'})
        return {}

    def emit(self, method, **params):
        self.event({'method': method, 'params': {'threadId': self.child, **params}})

    def write(self, value):
        self.responses.append(value)

    def close(self):
        self.closed = True


class SideChatTests(unittest.TestCase):
    def setUp(self):
        self.parent = str(uuid.uuid4())
        self.chat = SideChat('runtime', '/home', self.parent, '/project',
            {'model': 'fixture', 'modelProvider': 'custom', 'approvalPolicy': 'on-request'}, RuntimeFixture)
        self.addCleanup(self.chat.close)
        self.runtime = self.chat.runtime

    def test_native_turn_and_item_clocks_survive_live_replacements(self):
        stamp = 1794211440000
        user = {'id': 'user', 'type': 'userMessage', 'content': [{'type': 'text', 'text': 'hi'}]}
        reply = {'id': 'reply', 'type': 'agentMessage', 'text': 'answer'}
        self.runtime.emit('turn/started', turn={'id': 'clock-turn', 'status': 'inProgress', 'startedAt': stamp / 1000})
        self.runtime.emit('item/started', turnId='clock-turn', item=user)
        self.runtime.emit('item/started', turnId='clock-turn', item={**reply, 'timestamp': stamp + 1000})
        self.runtime.emit('item/completed', turnId='clock-turn', item=reply)
        self.runtime.emit('turn/completed', turn={'id': 'clock-turn', 'status': 'completed', 'items': [user, reply]})
        rows = self.chat.view()['turns'][0]['messages']
        self.assertEqual([row.get('timestamp') for row in rows], [stamp, stamp + 1000])

    def test_side_chat_forwards_compaction_start_and_completion(self):
        self.runtime.emit('turn/started', turn={'id': 't', 'status': 'inProgress'})
        item = {'id': 'c', 'type': 'contextCompaction'}
        self.runtime.emit('item/started', turnId='t', item=item)
        self.assertTrue(self.chat.view().get('contextCompacting'))
        self.runtime.emit('item/completed', turnId='t', item=item)
        self.assertFalse(self.chat.view().get('contextCompacting'))

    def test_sleep_timing_survives_completion_and_snapshot_replacement(self):
        stamp = 1794211440000
        item = {'id': 'sleep', 'type': 'sleep', 'durationMs': 60000}
        self.runtime.emit('turn/started', turn={'id': 't', 'status': 'inProgress', 'startedAt': stamp / 1000})
        self.runtime.emit('item/started', turnId='t', item=item, startedAtMs=stamp + 5000)
        sleep = self.chat.view()['turns'][0]['messages'][0]['sleep']
        self.assertEqual(sleep, {'durationMs': 60000, 'startedAt': stamp + 5000, 'running': True})
        self.runtime.emit('item/completed', turnId='t', item=item, completedAtMs=stamp + 12000)
        self.runtime.emit('turn/completed', turn={'id': 't', 'status': 'completed', 'items': [item]})
        self.assertEqual(self.chat.view()['turns'][0]['messages'][0]['sleep'], {'durationMs': 60000, 'elapsedMs': 7000})

    def test_fork_boundary_goal_and_no_parent_execution(self):
        calls = self.runtime.calls
        self.assertEqual([m for m, _ in calls], ['thread/fork', 'thread/inject_items'])
        self.assertEqual(calls[0][1]['threadId'], self.parent)
        self.assertTrue(calls[0][1]['ephemeral'])
        self.assertNotIn('deferGoalContinuation', calls[0][1])
        self.assertEqual(calls[1][1]['threadId'], self.chat.id)
        self.assertEqual(BOUNDARY, calls[1][1]['items'][0]['content'][0]['text'])
        self.assertFalse(self.chat.view()['turns'])

    def test_tool_screenshots_are_not_sent_as_base64(self):
        png = 'iVBORw0KGgoAAAANSUhEUgAAAAEAAAABCAQAAAC1HAwCAAAAC0lEQVR42mP8/x8AAwMCAO+jR7kAAAAASUVORK5CYII='
        self.assertEqual(self.chat.send('question', str(uuid.uuid4()))['status'], 'accepted')
        self.runtime.emit('item/completed', turnId='turn', item={'id': 'shot', 'type': 'mcpToolCall',
            'result': {'content': [{'type': 'image', 'mimeType': 'image/png', 'data': png}]}})
        for view in (self.chat.view(), self.chat.timeline_view()):
            self.assertNotIn(png, json.dumps(view))
            row = next(m for m in view['turns'][0]['messages'] if m['id'] == 'shot')
            self.assertFalse(row.get('attachments'))

    def test_streaming_dedupe_stop_and_close(self):
        submission = str(uuid.uuid4())
        self.assertEqual(self.chat.send('question', submission)['status'], 'accepted')
        self.runtime.emit('item/agentMessage/delta', turnId='turn', itemId='reply', delta='answer')
        view = self.chat.view()
        self.assertEqual(view['turns'][0]['messages'][1]['text'], 'answer')
        self.assertEqual(view['status'], 'active')
        self.chat.send('question', submission)
        self.assertEqual(sum(m == 'turn/start' for m, _ in self.runtime.calls), 1)
        with self.assertRaises(ValueError):
            self.chat.send('changed', submission)
        with self.assertRaises(ValueError):
            self.chat.send('another', str(uuid.uuid4()))
        self.assertEqual(self.chat.stop()['status'], 'idle')
        self.chat.close()
        self.assertTrue(self.runtime.closed)
        self.assertFalse(self.chat.view()['turns'])
        self.assertFalse(self.chat.view()['connected'])
        for method, params in self.runtime.calls[1:]:
            self.assertEqual(params['threadId'], self.chat.id)

    def test_unknown_send_never_replays(self):
        self.runtime.fail_send = True
        submission = str(uuid.uuid4())
        self.assertEqual(self.chat.send('question', submission)['status'], 'unknown')
        self.chat.send('question', submission)
        self.assertEqual(sum(m == 'turn/start' for m, _ in self.runtime.calls), 1)

    def test_approval_scoped_to_child_and_single_use(self):
        self.chat._event({'id': 70, 'method': 'item/commandExecution/requestApproval', 'params': {
            'threadId': self.parent, 'command': 'must not approve'}})
        self.assertFalse(self.chat.view()['requests'])
        self.chat._event({'id': 71, 'method': 'item/commandExecution/requestApproval', 'params': {
            'threadId': self.chat.id, 'command': 'echo test', 'availableDecisions': ['accept', 'decline']}})
        with self.assertRaises(ValueError):
            self.chat.respond(71, {'decision': 'acceptForSession'})
        self.chat.respond(71, {'decision': 'accept'})
        self.assertEqual(self.runtime.responses[-1], {'id': 71, 'result': {'decision': 'accept'}})
        with self.assertRaises(ValueError):
            self.chat.respond(71, {'decision': 'accept'})

    def test_question_and_permission_responses(self):
        self.chat._event({'id': 72, 'method': 'item/tool/requestUserInput', 'params': {
            'threadId': self.chat.id, 'questions': [{'id': 'q', 'question': 'Which?'}]}})
        with self.assertRaises(ValueError):
            self.chat.respond(72, {'answers': {'other': ['x']}})
        self.chat.respond(72, {'answers': {'q': ['choice']}})
        self.assertEqual(self.runtime.responses[-1]['result'], {'answers': {'q': {'answers': ['choice']}}})
        self.chat._event({'id': 73, 'method': 'item/permissions/requestApproval', 'params': {
            'threadId': self.chat.id, 'permissions': {'network': {'enabled': True}}}})
        self.chat.respond(73, {'decision': 'decline'})
        self.assertEqual(self.runtime.responses[-1]['result'], {'permissions': {}, 'scope': 'turn'})

    def test_desktop_only_async_question_is_not_offered_as_rpc_approval(self):
        self.chat.state['turns'] = [{'turnId': 'one', 'status': 'completed', 'items': [
            {'id': 'q', 'type': 'agentMessage', 'text': 'Question', 'questions': [{'title': 'Continue?'}]}]}]
        request = self.chat.view()['requests'][0]
        self.assertFalse(request['supported'])
        self.assertNotIn('桌面', request['params']['message'])

    def test_runtime_death_is_not_resumed(self):
        self.runtime.emit('bridge/disconnected')
        with self.assertRaises(ValueError):
            self.chat.send('no resurrection', str(uuid.uuid4()))
        self.assertFalse(self.chat.view()['connected'])
        self.assertFalse(any(m == 'thread/resume' for m, _ in self.runtime.calls))

    def test_model_mismatch_destroys_child_before_turn(self):
        runtime = self.runtime
        def factory(*args):
            other = RuntimeFixture(*args)
            original = other.request
            def request(method, params):
                result = original(method, params)
                if method == 'thread/fork': result['modelProvider'] = 'wrong'
                return result
            other.request = request
            factory.runtime = other
            return other
        with self.assertRaises(ValueError):
            SideChat('runtime', '/home', self.parent, '/project', {'model': 'x', 'modelProvider': 'y'}, factory)
        self.assertTrue(factory.runtime.closed)
        self.assertEqual(len(factory.runtime.calls), 1)

    def test_shared_views_creation_retry_and_stale_close(self):
        with tempfile.TemporaryDirectory(dir=support.ROOT/'.tmp') as directory:
            manager = SideChats('runtime', '/home', directory, 'local',
                factory=lambda *args: SideChat(*args, runtime_factory=RuntimeFixture))
            self.addCleanup(manager.close)
            create = {'creationId': str(uuid.uuid4())}
            args = ({'cwd': '/project'}, {'model': 'fixture', 'modelProvider': 'custom'})
            with patch('bridge.features.sessions.side_chat.check_runtime'):
                view = manager.operate(self.parent, 'create', create, *args)
            # A fresh browser/device has no connection identifier; it finds the same child.
            self.assertEqual(manager.operate(self.parent, 'read', {})['id'], view['id'])
            self.assertEqual(manager.operate(self.parent, 'create', create, *args)['id'], view['id'])
            manager.operate(self.parent, 'close', {'id': view['id']})
            self.assertIsNone(manager.operate(self.parent, 'read', {})['id'])
            with self.assertRaises(ValueError): manager.operate(self.parent, 'create', create, *args)
            new = manager.operate(self.parent, 'create', {'creationId': str(uuid.uuid4())}, *args)
            with self.assertRaises(ValueError): manager.operate(self.parent, 'close', {'id': view['id']})
            self.assertEqual(manager.operate(self.parent, 'read', {})['id'], new['id'])


class SideChatServiceTests(unittest.TestCase):
    setUp = support.IntegrationTests.setUp
    tearDown = support.IntegrationTests.tearDown

    def test_temporary_creation_does_not_require_shared_desktop_initialization(self):
        self.fixture.state['cwd'] = str(self.root)
        self.bridge.side_chats.factory = lambda *args: SideChat(*args, runtime_factory=RuntimeFixture)
        with patch('bridge.features.sessions.side_chat.check_runtime'), \
             patch.object(self.bridge, '_desktop_metadata_operation', side_effect=AssertionError('No native writer change')), \
             patch.object(self.bridge, 'activate', side_effect=AssertionError('Parent must not activate')):
            result = self.bridge.side_chat(support.THREAD, 'phone', 'create-temporary', {'creationId': str(uuid.uuid4())})
        self.assertTrue(result['temporary'])
        chat = self.bridge.side_chats.find(result['id'])
        self.assertIsNotNone(chat)
        self.assertEqual(chat.state['cwd'], str(self.root))
        self.assertEqual(chat.state['modelProvider'], self.fixture.state['modelProvider'])
        self.assertFalse(any(r['method'] == 'thread-follower-start-turn' for r in self.fixture.requests))

    def test_service_creation_preserves_parent_and_shared_identity(self):
        bridge = self.bridge
        # The fixture runtime also needs an explicit catalog identity; CI has no Codex installation.
        bridge.catalog_reader.executable = 'fixture-runtime'
        self.fixture.state['cwd'] = str(self.root)
        before = copy.deepcopy(self.fixture.state)
        child, creation = str(uuid.uuid4()), {'creationId': str(uuid.uuid4())}
        def create(*args, **kwargs):
            args[6](child)
            self.assertEqual(args[3], support.THREAD)
            self.assertEqual(args[5]['modelProvider'], before['modelProvider'])
            self.assertEqual(args[2], str(self.root))
            return child
        with patch('bridge.app.service.fork_attached', side_effect=create) as fork, \
             patch.object(bridge, 'activate', side_effect=AssertionError('Parent must not activate')):
            view = bridge.side_chat(support.THREAD, 'phone', 'create', creation)
            self.assertEqual(bridge.side_chat(support.THREAD, 'browser', 'create', creation), view)
            self.assertEqual(fork.call_count, 1)
        self.assertEqual(view, {'id': child, 'host': 'local', 'parentId': support.THREAD})
        self.assertFalse(bridge.side_chats.chats)
        self.assertEqual(self.fixture.state, before)
        self.assertFalse(any(r['method'] == 'thread-follower-start-turn' for r in self.fixture.requests))

    def test_unknown_native_creation_is_not_replayed_or_replaced_with_temporary_chat(self):
        from bridge.features.sessions.create import CreationError
        self.fixture.state['cwd'] = str(self.root)
        body = {'creationId': str(uuid.uuid4())}
        with patch('bridge.app.service.fork_attached', side_effect=CreationError('lost receipt')) as fork:
            with self.assertRaises(CreationError):
                self.bridge.side_chat(support.THREAD, 'phone', 'create', body)
            with self.assertRaisesRegex(CreationError, '不会重复创建'):
                self.bridge.side_chat(support.THREAD, 'phone', 'create', body)
            self.assertEqual(fork.call_count, 1)
        self.assertFalse(self.bridge.side_chats.chats)

    def test_uninitialized_creation_is_not_sent_and_same_id_works_after_initialization(self):
        from bridge.clients.codex import desktop_runtime
        from bridge.features.sessions.create import CreationUnavailable
        bridge = self.bridge
        self.fixture.state['cwd'] = str(self.root)
        bridge.catalog_reader.executable = 'fixture-runtime'
        body = {'creationId': str(uuid.uuid4())}
        child = str(uuid.uuid4())
        client = Mock()
        client.request.return_value = {'thread': {'id': child}}
        before = copy.deepcopy(self.fixture.state)
        def fork(*args, **kwargs):
            result = kwargs['runtime_operation'](lambda request: request('thread/fork', {'threadId': args[3]}))
            args[6](result['thread']['id'])
            return result['thread']['id']
        from contextlib import nullcontext
        with patch.object(desktop_runtime.sys, 'platform', 'darwin'), \
             patch.object(desktop_runtime, 'initialization_lock', return_value=nullcontext()), \
             patch.object(desktop_runtime, 'connect', side_effect=[None, client]), \
             patch('bridge.features.sessions.create._runtime_operation') as spawn, \
             patch('bridge.app.service.fork_attached', side_effect=fork):
            with self.assertRaisesRegex(CreationUnavailable, '自动完成.*账号管理'):
                bridge.side_chat(support.THREAD, 'phone', 'create', body)
            self.assertNotIn(body['creationId'], bridge.message_actions)
            client.request.assert_not_called()
            result = bridge.side_chat(support.THREAD, 'phone', 'create', body)
            self.assertEqual(result['id'], child)
            client.request.assert_called_once_with('thread/fork', {'threadId': support.THREAD})
            client.close.assert_called_once()
            spawn.assert_not_called()
        self.assertEqual(self.fixture.state, before)

    def test_native_directory_does_not_discover_or_activate_an_owner(self):
        rows = [{'id': str(uuid.uuid4()), 'title': 'Native side', 'archived': 1}]
        with patch.object(self.bridge.store, 'attached_children', return_value=rows), \
             patch.object(self.bridge, 'session', side_effect=AssertionError('passive list must not attach')):
            result = self.bridge.side_chat(support.THREAD, 'phone', 'list', {})
        self.assertEqual(result['chats'][0]['archived'], 1)
        self.assertEqual(result['parentId'], support.THREAD)


class SideChatHttpTests(unittest.TestCase):
    setUpClass = classmethod(support.HttpTests.setUpClass.__func__)
    setUp = support.HttpTests.setUp
    tearDown = support.HttpTests.tearDown
    request = support.HttpTests.request
    login = support.HttpTests.login

    def test_auth_csrf_and_closed_schema(self):
        path = '/api/sessions/'+support.THREAD+'/side-chat'
        self.assertEqual(self.request('GET', path)[0], 401)
        auth = self.login()
        calls = []
        self.server.bridge.side_chat = lambda *args: calls.append(args) or {'connected': True}
        self.assertEqual(self.request('GET', path, headers=auth)[0], 200)
        self.assertEqual(self.request('GET', path+'?view=native', headers=auth)[0], 200)
        self.assertEqual(calls[-1][2], 'list')
        for body in ({'action': 'create', 'creationId': str(uuid.uuid4())},
                     {'action': 'create-temporary', 'creationId': str(uuid.uuid4())},
                     {'action': 'close', 'id': support.THREAD}, {'action': 'stop', 'id': support.THREAD},
                     {'action': 'respond', 'id': support.THREAD, 'requestId': 1, 'response': {'decision': 'decline'}},
                     {'action': 'send', 'id': support.THREAD, 'submissionId': str(uuid.uuid4()), 'text': 'question'}):
            self.assertEqual(self.request('POST', path, body, {'Cookie': auth['Cookie']})[0], 403)
            self.assertEqual(self.request('POST', path, body, {**auth, 'Origin': 'https://evil.example'})[0], 403)
            self.assertEqual(self.request('POST', path, body, auth)[0], 200)
        self.assertEqual(self.request('POST', path, {'action': 'create', 'modelProvider': 'other'}, auth)[0], 400)
        self.assertEqual(self.request('POST', path, {'action': 'connect'}, auth)[0], 400)

    def test_temporary_child_uses_standard_routes_without_parent_fallback(self):
        from types import SimpleNamespace
        with tempfile.TemporaryDirectory(dir=support.ROOT/'.tmp') as directory:
            manager = SideChats('fixture', directory, directory, 'local',
                factory=lambda *args: SideChat(*args, runtime_factory=RuntimeFixture))
            self.addCleanup(manager.close)
            with patch('bridge.features.sessions.side_chat.check_runtime'):
                view = manager.operate(support.THREAD, 'create', {'creationId': str(uuid.uuid4())},
                    {'cwd': directory}, {'model': 'fixture', 'modelProvider': 'custom'})
            child = view['id']
            bridge = self.server.bridge
            bridge.side_chats, bridge.host, bridge.host_label = manager, 'local', '此电脑'
            bridge.store = SimpleNamespace(home=Path(directory))
            bridge.catalog_reader = Mock()
            bridge.send = Mock(side_effect=AssertionError('No parent executor'))
            auth = self.login()
            url = '/api/sessions/' + child
            self.assertEqual(self.request('GET', url + '/timeline')[0], 401)
            status, _, page = self.request('GET', url + '/timeline', headers=auth)
            self.assertEqual(status, 200)
            self.assertEqual(page['meta']['attachedParent']['id'], support.THREAD)
            self.assertTrue(page['meta']['temporary'])
            self.assertFalse(page['meta']['access']['canEditMessages'])
            submission = str(uuid.uuid4())
            self.assertEqual(self.request('POST', url + '/send', {'text':'question','id':submission}, auth)[0], 200)
            chat = manager.find(child)
            chat.runtime.emit('item/agentMessage/delta', turnId='turn', itemId='reply', delta='temporary answer')
            status, _, changed = self.request('GET', url + '/changes?after=' + str(page['sequence']) + '&epoch=' + page['epoch'], headers=auth)
            self.assertEqual(status, 200)
            self.assertTrue(any(row['text'] == 'temporary answer' for row in changed['rows']))
            self.assertTrue(all(not row['editable'] and not row['forkable'] for row in changed['rows']))
            self.assertFalse(changed['meta']['submissions'])
            status, _, receipts = self.request('GET', url + '/message-management?id=' + submission, headers=auth)
            self.assertEqual(status, 200)
            self.assertEqual(receipts['receipts'], [{'id': submission, 'status': 'accepted'}])
            self.assertEqual(receipts['queue'], [])
            self.assertEqual(receipts['draftAccountIdentity'], 'temporary:' + child)
            queued = str(uuid.uuid4())
            self.assertEqual(self.request('POST', url + '/send', {'text':'queued question','id':queued,'mode':'queue'}, auth)[0], 200)
            receipt = self.request('GET', url + '/message-management', headers=auth)[2]
            body = {'action':'withdraw','version':receipt['version'],'id':queued,'expectedAccount':'other'}
            self.assertEqual(self.request('POST', url + '/message-management', body, auth)[0], 400)
            body['expectedAccount'] = 'temporary:' + child
            self.assertEqual(self.request('POST', url + '/message-management', body, auth)[2]['queue'], [])
            self.assertTrue(self.request('POST', url + '/permissions', {'preset':'ask'}, auth)[2]['confirmed'])
            chat.runtime.emit('item/completed', turnId='turn', item={
                'type': 'fileChange', 'id': 'edit', 'status': 'completed',
                'changes': [{'path': 'side.py', 'diff': '@@ -1 +1 @@\n-before\n+after\n'}]})
            chat.runtime.emit('turn/completed', turn={'id': 'turn', 'status': 'completed'})
            self.assertNotIn('diff', chat.view()['turns'][0]['fileChanges'][0])
            status, _, recent = self.request('GET', url + '/sync?mode=recent', headers=auth)
            self.assertEqual(status, 200)
            footer = next(row for row in recent['rows'] if row.get('fileSummary'))
            self.assertNotIn('+after', json.dumps(recent))
            query = f"/sync?mode=body&key={footer['detailCursor']}&version={footer['version']}&fileIndex=0"
            with patch('bridge.features.sessions.temporary_session.artifact_paths') as scan:
                status, _, body = self.request('GET', url + query, headers=auth)
                self.assertEqual(status, 200)
                self.assertEqual(body['text'], '@@ -1 +1 @@\n-before\n+after\n')
                self.assertEqual(body['files'], [])
                scan.assert_not_called()
            for action in ('archive', 'delete', 'rename', 'organization', 'reconnect', 'message-action'):
                self.assertEqual(self.request('POST', url + '/' + action, {}, auth)[0], 400)
            bridge.send.assert_not_called()
            chat.runtime.close = Mock(side_effect=SideChatError('waiting for normal exit'))
            with self.assertRaises(SideChatError):
                manager.operate(support.THREAD, 'close', {'id':child})
            self.assertIs(manager.find(child), chat)
            self.assertEqual(self.request('GET', url + '/timeline', headers=auth)[2]['meta']['access']['runtime'], 'temporary')
            self.assertEqual(self.request('POST', url + '/send', {'text':'no replay','id':str(uuid.uuid4())}, auth)[0], 400)
            chat.runtime.close.side_effect = None
            self.server.auth.config['mode'] = 'none'
            self.assertEqual(self.request('GET', url + '/timeline', headers=auth)[0], 403)

    def test_temporary_reference_is_revalidated_before_queue_dispatch(self):
        with tempfile.TemporaryDirectory(dir=support.ROOT/'.tmp') as directory:
            chat = SideChat('fixture', directory, support.THREAD, directory,
                {'model':'fixture','modelProvider':'custom'}, RuntimeFixture)
            self.addCleanup(chat.close)
            file = Path(directory) / 'reference.txt'
            file.write_text('local reference')
            reference = {'path': file.name, 'absolutePath': str(file.resolve())}
            chat.state['threadRuntimeStatus']['type'] = 'active'
            identifier = str(uuid.uuid4())
            chat.send('question', identifier, mode='queue', references=[reference])
            file.unlink()
            with self.assertRaises((ValueError, FileNotFoundError)):
                chat._dispatch(identifier, chat.submissions[identifier])
            self.assertFalse(any(method == 'turn/start' for method, _ in chat.runtime.calls))

class SideSettingsTests(unittest.TestCase):
    def test_side_chat_uses_the_advertised_effort_for_its_next_turn(self):
        chat = SideChat('runtime', '/home', str(uuid.uuid4()), '/project',
                        {'model': 'original', 'modelProvider': 'custom'}, RuntimeFixture)
        self.addCleanup(chat.close)
        catalog = {'models': [{'id': 'chosen', 'efforts': ['future-7']}]}
        self.assertEqual(chat.settings('chosen', 'future-7', catalog)['effort'], 'future-7')
        for invalid in (None, 'high', 'bad\n'):
            with self.subTest(invalid=invalid), self.assertRaises(ValueError):
                chat.settings('chosen', invalid, catalog)
        chat.send('test', str(uuid.uuid4()))
        self.assertEqual(chat.runtime.calls[-1][1]['effort'], 'future-7')

    def test_next_turn_settings_shared_without_parent_mutation(self):
        parent = str(uuid.uuid4())
        settings = {'model': 'original', 'modelProvider': 'custom', 'config': {'model_reasoning_effort': 'low'}}
        chat = SideChat('runtime', '/home', parent, '/project', settings, RuntimeFixture)
        self.addCleanup(chat.close)
        catalog = {'models': [{'id': 'other', 'efforts': ['high', 'low']}]}
        self.assertEqual(chat.view()['effort'], 'low')
        self.assertEqual(chat.settings('other', 'high', catalog)['model'], 'other')
        self.assertEqual(chat.view()['effort'], 'high')
        self.assertEqual(settings['model'], 'original')
        with self.assertRaises(ValueError): chat.settings('other', 'ultra', catalog)
        chat.send('test', str(uuid.uuid4()))
        method, params = chat.runtime.calls[-1]
        self.assertEqual((method, params['model'], params['effort']), ('turn/start', 'other', 'high'))
        self.assertEqual(params['threadId'], chat.id)
        self.assertNotIn('modelProvider', params)
        self.assertEqual(chat.view()['provider'], 'custom')
        # Setting changes during a turn affect only the next request.
        chat.settings('other', 'low', catalog)
        self.assertEqual(params['effort'], 'high')
        chat.stop();chat.send('next', str(uuid.uuid4()))
        self.assertEqual(chat.runtime.calls[-1][1]['effort'], 'low')

    def test_unicode_provider_model_can_be_selected(self):
        parent = str(uuid.uuid4())
        settings = {'model': 'original', 'modelProvider': 'custom', 'config': {'model_reasoning_effort': 'low'}}
        chat = SideChat('runtime', '/home', parent, '/project', settings, RuntimeFixture)
        self.addCleanup(chat.close)
        model = 'xmy:日卡/deepseek-v4.1-flash'
        chat.settings(model, 'high', {'models': [{'id': model, 'efforts': ['high']}]})
        chat.send('test', str(uuid.uuid4()))
        self.assertEqual(chat.runtime.calls[-1][1]['model'], model)
        with self.assertRaisesRegex(ValueError, '模型 ID 格式不正确'):
            chat.settings('route/\tmodel', 'low', {'models': []})

    def test_catalog_is_child_scoped_and_stale_id_cannot_mutate(self):
        from unittest.mock import Mock
        directory = tempfile.TemporaryDirectory(dir=support.ROOT / '.tmp')
        self.addCleanup(directory.cleanup)
        manager = SideChats('runtime', '/home', directory.name, 'local', factory=lambda *a: SideChat(*a, runtime_factory=RuntimeFixture))
        manager.checked = True;self.addCleanup(manager.close)
        parent=str(uuid.uuid4())
        child=manager.operate(parent,'create',{'creationId':str(uuid.uuid4())},{'cwd':'/original'},{'model':'original','modelProvider':'custom'})
        catalog=Mock();catalog.get_kind.return_value={'models':[]}
        refreshed = manager.operate(parent, 'catalog', {'id': child['id'], 'refresh': True}, catalog_reader=catalog)
        self.assertEqual(refreshed['currentModel'], 'original')
        catalog.get_kind.assert_called_once_with('models', '/original', provider='custom', refresh=True)
        catalog.get_kind.reset_mock()
        manager.operate(parent,'settings',{'id':child['id'],'model':'custom-new','effort':'high'},catalog_reader=catalog)
        catalog.get_kind.assert_called_once_with('models','/original',provider='custom')
        self.assertEqual(manager.operate(parent,'read',{})['model'],'custom-new')
        with self.assertRaises(ValueError): manager.operate(parent,'settings',{'id':str(uuid.uuid4()),'model':'x','effort':'low'},catalog_reader=catalog)

class SideAttachmentTests(unittest.TestCase):
    def setUp(self):
        self.directory = tempfile.TemporaryDirectory()
        self.addCleanup(self.directory.cleanup)
        self.manager = SideChats('runtime', '/home', self.directory.name, 'local',
            factory=lambda *args: SideChat(*args, runtime_factory=RuntimeFixture))
        self.manager.checked = True
        self.addCleanup(self.manager.close)
        self.parent = str(uuid.uuid4())
        self.settings = {'model': 'fixture', 'modelProvider': 'custom'}
        self.child = self.create(self.parent)

    def create(self, parent):
        return self.manager.operate(parent, 'create', {'creationId': str(uuid.uuid4())},
            {'cwd': self.directory.name}, self.settings)['id']

    def test_attachment_only_send_preview_dedup_and_close(self):
        identifier = str(uuid.uuid4())
        data = b'\x89PNG\r\n\x1a\nfixture'
        row = self.manager.attachment(self.parent, self.child, 'put', identifier, 'image.png', data)
        self.assertNotIn('path', row)
        artifact, _ = self.manager.attachment(self.parent, self.child, 'preview', identifier)
        self.assertEqual(Path(artifact['previewPath']).read_bytes(), data)
        body = {'id': self.child, 'text': '', 'submissionId': str(uuid.uuid4()), 'attachments': [identifier]}
        self.assertEqual(self.manager.operate(self.parent, 'send', body)['status'], 'accepted')
        view = self.manager.operate(self.parent, 'read', {})
        user = view['turns'][0]['messages'][0]
        self.assertEqual(user['text'], '')
        self.assertEqual(user['attachments'][0]['id'], identifier)
        # Some app-server versions emit only assistant items for turn/start.
        chat = self.manager.chats[self.parent]
        chat.state['turns'][0]['items'] = [item for item in chat.state['turns'][0]['items'] if item['type'] != 'userMessage']
        restored = chat.view()['turns'][0]['messages'][0]
        self.assertEqual(restored['role'], 'user')
        self.assertEqual(restored['attachments'][0]['id'], identifier)
        chat = self.manager.chats[self.parent]
        inputs = chat.runtime.calls[-1][1]['input']
        self.assertEqual(inputs[1]['type'], 'localImage')
        self.assertEqual(inputs[1]['path'], artifact['localPath'])
        self.manager.operate(self.parent, 'send', body)
        self.assertEqual(sum(method == 'turn/start' for method, _ in chat.runtime.calls), 1)
        with self.assertRaises(ValueError):
            self.manager.operate(self.parent, 'send', {**body, 'text': 'changed'})
        folder = Path(chat.file_directory.name)
        self.manager.operate(self.parent, 'close', {'id': self.child})
        self.assertFalse(folder.exists())
        with self.assertRaises(ValueError):
            self.manager.attachment(self.parent, self.child, 'preview', identifier)

    def test_upload_scope_cannot_cross_parent_or_recreated_child(self):
        identifier = str(uuid.uuid4())
        self.manager.attachment(self.parent, self.child, 'put', identifier, 'notes.txt', b'hello')
        other = str(uuid.uuid4()); child = self.create(other)
        with self.assertRaises(ValueError):
            self.manager.attachment(other, self.child, 'preview', identifier)
        with self.assertRaises(ValueError):
            self.manager.operate(other, 'send', {'id': child, 'text': 'read', 'submissionId': str(uuid.uuid4()), 'attachments': [identifier]})
        self.manager.operate(self.parent, 'send', {'id': self.child, 'text': 'read', 'submissionId': str(uuid.uuid4()), 'attachments': [identifier]})
        inputs = self.manager.chats[self.parent].runtime.calls[-1][1]['input']
        self.assertEqual(len(inputs), 1)
        self.assertIn('# Files mentioned by the user:', inputs[0]['text'])
        self.assertIn('## notes.txt: ', inputs[0]['text'])
        self.assertTrue(inputs[0]['text'].endswith('## My request:\nread'))
        self.manager.operate(self.parent, 'close', {'id': self.child})
        new = self.create(self.parent)
        with self.assertRaises(ValueError):
            self.manager.operate(self.parent, 'send', {'id': new, 'text': 'read', 'submissionId': str(uuid.uuid4()), 'attachments': [identifier]})

class SideComposerTests(unittest.TestCase):
    def setUp(self):
        self.chat = SideChat('runtime', '/home', str(uuid.uuid4()), '/project',
            {'model': 'fixture', 'modelProvider': 'custom', 'permissions': ':workspace',
             'approvalPolicy': 'on-request', 'approvalsReviewer': 'user'}, RuntimeFixture)
        self.addCleanup(self.chat.close)

    def wait(self, condition):
        import time
        deadline = time.monotonic() + 3
        while time.monotonic() < deadline:
            if condition(): return
            time.sleep(.01)
        self.fail('Side-chat state did not settle')

    def test_plan_skills_and_scoped_permissions_are_real_requests(self):
        from unittest.mock import Mock
        catalog = Mock()
        catalog.validate_skills.return_value = [{'id': 'skill', 'name': 'research', 'path': '/safe/SKILL.md'}]
        state = self.chat.permissions('auto-review')
        self.assertEqual(state['permissionMode'], 'auto-review')
        method, params = self.chat.runtime.calls[-1]
        self.assertEqual(method, 'thread/settings/update')
        self.assertEqual(params['threadId'], self.chat.id)
        self.chat.send('plan this', str(uuid.uuid4()), skills=['skill'], work_mode='plan', catalog_reader=catalog)
        method, params = self.chat.runtime.calls[-1]
        self.assertEqual(method, 'turn/start')
        self.assertEqual(params['collaborationMode']['mode'], 'plan')
        self.assertEqual(params['collaborationMode']['settings']['model'], 'fixture')
        self.assertIsNone(params['collaborationMode']['settings']['developer_instructions'])
        self.assertEqual(params['approvalsReviewer'], 'auto_review')
        self.assertEqual(params['input'][1], {'type': 'skill', 'name': 'research', 'path': '/safe/SKILL.md'})
        catalog.validate_skills.assert_called_with('/project', ['skill'])
        self.assertEqual(self.chat.view()['collaborationMode'], 'plan')
        with self.assertRaises(ValueError): self.chat.permissions('full-access')
        self.chat.permissions('full-access', True)
        self.assertEqual(self.chat.view()['permissionMode'], 'full-access')

    def test_rejected_permission_never_changes_displayed_setting(self):
        error = SideChatError('blocked');error.rpc_error = {'code': -1}
        with patch.object(self.chat.runtime, 'request', side_effect=error):
            with self.assertRaises(SideChatError): self.chat.permissions('full-access', True)
        self.assertEqual(self.chat.view()['permissionMode'], 'ask')
        self.assertEqual(self.chat.turn_permissions['permissions'], ':workspace')

    def test_queue_waits_cancels_and_is_sent_once_after_completion(self):
        self.chat.send('running', str(uuid.uuid4()))
        queued, cancelled = str(uuid.uuid4()), str(uuid.uuid4())
        self.assertEqual(self.chat.send('later', queued, mode='queue', work_mode='plan')['status'], 'queued')
        self.chat.send('remove me', cancelled, mode='queue')
        self.chat.cancel_queued(cancelled)
        self.assertEqual(sum(m == 'turn/start' for m, _ in self.chat.runtime.calls), 1)
        self.chat.runtime.emit('turn/completed', turn={'id': 'turn', 'status': 'completed'})
        self.wait(lambda: self.chat.submissions[queued]['status'] == 'accepted')
        self.assertEqual(sum(m == 'turn/start' for m, _ in self.chat.runtime.calls), 2)
        self.assertEqual(self.chat.runtime.calls[-1][1]['collaborationMode']['mode'], 'plan')
        self.chat.send('later', queued, mode='queue', work_mode='plan')
        self.assertEqual(sum(m == 'turn/start' for m, _ in self.chat.runtime.calls), 2)
        self.assertEqual(self.chat.submissions[cancelled]['status'], 'cancelled')

    def test_steer_is_bound_to_current_child_turn_and_never_changes_mode(self):
        with self.assertRaises(ValueError): self.chat.send('follow', str(uuid.uuid4()), mode='steer', work_mode=None)
        self.chat.send('running', str(uuid.uuid4()), work_mode='plan')
        identifier = str(uuid.uuid4())
        self.chat.send('follow', identifier, mode='steer', work_mode=None)
        method, params = self.chat.runtime.calls[-1]
        self.assertEqual(method, 'turn/steer')
        self.assertEqual(params['expectedTurnId'], 'turn')
        self.assertEqual(params['threadId'], self.chat.id)
        self.assertNotIn('collaborationMode', params)
        self.assertTrue(any(m['text']=='follow' for m in self.chat.view()['turns'][0]['messages']))
        self.chat.send('follow', identifier, mode='steer', work_mode=None)
        self.assertEqual(sum(m == 'turn/steer' for m, _ in self.chat.runtime.calls), 1)

    def test_goal_invalid_skills_and_cancelled_queue_cannot_send(self):
        from unittest.mock import Mock
        catalog = Mock();catalog.validate_skills.return_value = []
        with self.assertRaises(ValueError): self.chat.send('goal', str(uuid.uuid4()), work_mode='goal')
        with self.assertRaises(ValueError): self.chat.send('bad skill', str(uuid.uuid4()), skills=['unknown'], catalog_reader=catalog)
        self.assertEqual(sum(m == 'turn/start' for m, _ in self.chat.runtime.calls), 0)
        self.chat.send('running', str(uuid.uuid4()))
        self.chat.send('queued', str(uuid.uuid4()), mode='queue')
        self.chat.close()
        self.assertFalse(self.chat.view()['submissions'])
        self.wait(lambda: not self.chat.queue_worker.is_alive())
        self.assertEqual(sum(m == 'turn/start' for m, _ in self.chat.runtime.calls), 1)
