"""Explicit interrupted-task continuation uses an empty native turn."""
import copy
import json
import tempfile
import unittest
import uuid
from pathlib import Path
from unittest.mock import Mock, patch

from bridge.clients.codex.ipc import IPCError
from bridge.clients.codex.app_server import AppServerUnavailable
from bridge.features.sessions import model
import test_bridge as support
import test_codex_cli_session as cli_support
import test_hosted_desktop as hosted_support


class NativeContinueTests(unittest.TestCase):
    setUp = support.IntegrationTests.setUp
    tearDown = support.IntegrationTests.tearDown

    def terminal(self, status='interrupted', error=None):
        value = support.state()
        value['turns'] = [{'turnId': 'interrupted-turn', 'status': status, 'items': [], 'error': error}]
        value['latestCollaborationMode'] = {'mode': 'plan', 'settings': {'model': 'same-model',
            'reasoning_effort': 'high', 'developer_instructions': None}}
        self.fixture.state = copy.deepcopy(value)
        self.bridge.view(support.THREAD)
        session = self.bridge.session(support.THREAD)
        with session.condition:
            session.activating = session.connecting = False
            session.state = value
            session.changed()
        return session

    def resume(self, identifier=None, turn='interrupted-turn'):
        self.assertTrue(hasattr(self.bridge, 'resume_task'), 'Bridge exposes explicit native continuation')
        return self.bridge.resume_task(support.THREAD, identifier or str(uuid.uuid4()), turn)

    def test_recent_page_exposes_only_the_current_resumable_target(self):
        self.terminal()
        meta = self.bridge.timeline_read(support.THREAD, 'sync', sync_mode='recent')['meta']
        self.assertNotIn('turns', meta)
        self.assertTrue(meta['capabilities']['resumeTask'])
        self.assertEqual(meta.get('resumeTurnId'), 'interrupted-turn')
        self.resume()
        after = self.bridge.timeline_read(support.THREAD, 'sync', sync_mode='recent')['meta']
        self.assertFalse(after['capabilities']['resumeTask'])
        self.assertNotIn('resumeTurnId', after)

    def test_remote_native_adapter_receives_preflight_target(self):
        session = self.terminal()
        with patch.object(self.bridge.ipc, 'native_mode', True, create=True), \
                patch.object(type(self.bridge), 'native_host', 'ssh-fixture'), \
                patch.object(self.bridge.ipc, 'request', return_value={'result': {}}) as call:
            self.bridge._call(session, 'thread-follower-start-turn', {'resumeTurnId': 'interrupted-turn'})
        self.assertEqual(call.call_args.args[1].get('resumeTurnId'), 'interrupted-turn')

    def test_native_empty_turn_preserves_identity_mode_and_deduplicates(self):
        session = self.terminal()
        before = {key: session.state[key] for key in ('id', 'cwd', 'modelProvider', 'latestModel')}
        self.assertTrue(session.view()['capabilities'].get('resumeTask'))
        identifier = str(uuid.uuid4())
        self.assertEqual(self.resume(identifier)['status'], 'accepted')
        self.assertTrue(self.resume(identifier)['duplicate'])
        self.assertTrue(self.resume()['duplicate'], 'A stale same-turn button cannot create another operation')
        calls = [row for row in self.fixture.requests if row['method'] == 'thread-follower-start-turn']
        self.assertEqual(len(calls), 1)
        request = calls[0]['params']['turnStart']['request']
        self.assertEqual(request['input'], [])
        self.assertEqual(request['turnTrigger'], 'resume_interrupted_task')
        self.assertEqual(request['collaborationMode'], session.state['latestCollaborationMode'])
        self.assertEqual({key: session.state[key] for key in before}, before)
        self.assertEqual(calls[0]['targetClientId'], 'owner')
        self.assertNotIn('resumeTurnId', calls[0]['params'], 'Official Desktop IPC keeps its original protocol shape')

    def test_adapter_receives_original_resume_target_without_putting_it_in_native_request(self):
        self.terminal()
        with patch.object(self.bridge, '_call', return_value={}) as call:
            self.resume()
        params = call.call_args.args[2]
        self.assertEqual(params.get('resumeTurnId'), 'interrupted-turn')
        self.assertNotIn('resumeTurnId', params['turnStart']['request'])

    def test_resume_metadata_reaches_only_the_hosted_desktop_transport(self):
        session = self.terminal()
        params = {'resumeTurnId': 'interrupted-turn', 'turnStart': {'request': {
            'input': [], 'turnTrigger': 'resume_interrupted_task'}}}
        for hosted, legacy_owner, expected in ((False, False, False), (True, False, True), (True, True, False)):
            with self.subTest(hosted=hosted, legacy_owner=legacy_owner), \
                    patch.object(self.bridge.ipc, 'hosted', hosted), \
                    patch.object(self.bridge.ipc, 'legacy_owners', {'owner'} if legacy_owner else set()), \
                    patch.object(self.bridge.ipc, 'request', return_value={'result': {}}) as call:
                self.bridge._call(session, 'thread-follower-start-turn', params)
                wire = call.call_args.args[1]
                self.assertEqual('resumeTurnId' in wire, expected)
                self.assertNotIn('resumeTurnId', wire['turnStart']['request'])

    def test_observed_target_change_while_persisting_intent_blocks_dispatch(self):
        session = self.terminal()
        save = self.bridge._save_ledger
        def save_then_change():
            save()
            with session.condition:
                session.state['turns'] = [{'turnId': 'newer-completed', 'status': 'completed', 'items': []}]
                session.changed()
        with patch.object(self.bridge, '_save_ledger', side_effect=save_then_change), patch.object(self.bridge, '_call') as call:
            with self.assertRaises(ValueError):
                self.resume()
            call.assert_not_called()
        self.assertEqual(next(iter(self.bridge.submissions.values()))['status'], 'unknown')

    def test_unknown_result_is_durable_and_cannot_be_replayed_with_new_id(self):
        self.terminal()
        identifier = str(uuid.uuid4())
        with patch.object(self.bridge, '_call', side_effect=IPCError('request-timeout')) as call:
            with self.assertRaises(IPCError):
                self.resume(identifier)
            persisted = json.loads(self.bridge.ledger_path.read_text())
            self.assertEqual(persisted[support.THREAD + ':' + identifier]['status'], 'unknown')
            self.bridge.submissions = persisted
            self.assertEqual(self.resume(identifier)['status'], 'unknown')
            self.assertEqual(self.resume()['status'], 'unknown')
            self.assertEqual(call.call_count, 1)

    def test_active_approval_changed_turn_and_disconnected_never_dispatch(self):
        for change in ('active', 'approval', 'changed', 'disconnected', 'goal', 'activating', 'connecting'):
            with self.subTest(change=change):
                session = self.terminal()
                if change == 'active': session.state['threadRuntimeStatus'] = {'type': 'active'}
                if change == 'approval': session.state['requests'] = [{'id': 1, 'method': 'item/commandExecution/requestApproval'}]
                if change == 'changed': session.state['turns'][-1]['turnId'] = 'newer-turn'
                if change == 'disconnected': session.connected = False
                if change == 'goal': session.state['threadGoal'] = {'status': 'paused', 'objective': 'goal'}
                if change == 'activating': session.activating = True
                if change == 'connecting': session.connecting = True
                with patch.object(self.bridge, '_call') as call:
                    with self.assertRaises(ValueError):
                        self.resume()
                    call.assert_not_called()
                if change != 'changed':
                    self.assertFalse(session.view()['capabilities'].get('resumeTask'))

    def test_native_transient_error_rules_do_not_guess_quota_or_auth_recovery(self):
        for info, message, eligible in (
                ('serverOverloaded', 'busy', True), ('internalServerError', 'internal', True),
                ({'responseStreamDisconnected': {'httpStatusCode': 502}}, 'lost', True),
                ('other', 'model is temporarily unavailable', True),
                ('other', 'quota model is temporarily unavailable', False),
                ('usageLimitReached', 'quota exhausted', False), ('unauthorized', 'sign in', False),
                ('other', 'unrecognized error', False)):
            with self.subTest(info=info, message=message):
                session = self.terminal('failed', {'codexErrorInfo': info, 'message': message})
                self.assertEqual(session.view()['capabilities'].get('resumeTask'), eligible)
        self.assertFalse(self.terminal('completed').view()['capabilities'].get('resumeTask'))

    def test_operation_id_cannot_reuse_a_normal_submission(self):
        self.terminal()
        identifier = str(uuid.uuid4())
        self.bridge.submissions[support.THREAD + ':' + identifier] = {'text': 'ordinary', 'mode': 'send', 'status': 'unknown'}
        with self.assertRaises(ValueError):
            self.resume(identifier)

    def test_pending_normal_submission_blocks_a_new_continuation(self):
        session = self.terminal()
        for status in ('queued', 'unknown'):
            with self.subTest(status=status):
                self.bridge.submissions = {support.THREAD + ':' + str(uuid.uuid4()): {
                    'text': 'ordinary', 'mode': 'send', 'status': status}}
                with patch.object(self.bridge, '_call') as call:
                    with self.assertRaises(ValueError):
                        self.resume()
                    call.assert_not_called()
                view = session.view()
                self.bridge._submission_meta(session, view)
                self.assertFalse(view['capabilities']['resumeTask'])


class CliContinueTests(unittest.TestCase):
    def setUp(self):
        cli_support.CliSessionTests.setUp(self)
        original = self.fake.request
        self.before_latest_read = None
        def request(method, params, **kwargs):
            value = original(method, params, **kwargs)
            if method == 'thread/turns/list':
                self.assertEqual(params, {'threadId': 'thread-a', 'cursor': None, 'limit': 1,
                    'sortDirection': 'desc', 'itemsView': 'notLoaded'})
                rows = copy.deepcopy(self.fake.thread['turns'][-1:])
                if self.before_latest_read:
                    self.before_latest_read()
                return {'data': rows, 'nextCursor': None}
            return value
        self.fake.request = request

    tearDown = cli_support.CliSessionTests.tearDown

    def interrupted(self):
        self.fake.thread['turns'] = [{'id': 'stopped', 'status': 'interrupted', 'items': []}]
        self.sessions.attach('thread-a', explicit=True)
        self.sessions._queue_refresh = Mock()
        return {'resumeTurnId': 'stopped', 'turnStart': {'request': {
            'input': [], 'turnTrigger': 'resume_interrupted_task', 'clientUserMessageId': str(uuid.uuid4())}}}

    def test_native_empty_trigger_is_preserved_and_active_runtime_blocks_it(self):
        params = self.interrupted()
        self.sessions.call('thread-a', 'thread-follower-start-turn', params)
        native = next(body for method, body in self.fake.sent if method == 'turn/start')
        self.assertEqual(native['input'], [])
        self.assertEqual(native.get('turnTrigger'), 'resume_interrupted_task')
        self.assertNotIn('resumeTurnId', native)
        self.fake.thread['status'] = {'type': 'active'}
        before = len(self.fake.sent)
        with self.assertRaises(Exception):
            self.sessions.call('thread-a', 'thread-follower-start-turn', params)
        self.assertNotIn('turn/start', [method for method, _ in self.fake.sent[before:]])

    def test_fresh_native_latest_turn_must_match_original_target_and_still_be_eligible(self):
        params = self.interrupted()
        for identifier, status in (('new-completed', 'completed'), ('new-interrupted', 'interrupted'),
                                   ('new-active', 'inProgress'), ('stopped', 'completed')):
            with self.subTest(identifier=identifier, status=status):
                self.fake.thread['turns'] = [{'id': identifier, 'status': status, 'items': []}]
                before = len(self.fake.sent)
                with self.assertRaises(AppServerUnavailable):
                    self.sessions.call('thread-a', 'thread-follower-start-turn', params)
                self.assertNotIn('turn/start', [method for method, _ in self.fake.sent[before:]])

    def test_approval_arriving_during_latest_turn_read_prevents_native_write(self):
        params = self.interrupted()
        self.before_latest_read = lambda: self.sessions._server_request({'id': 'approval',
            'method': 'item/commandExecution/requestApproval', 'params': {'threadId': 'thread-a', 'turnId': 'stopped'}})
        with self.assertRaises(AppServerUnavailable):
            self.sessions.call('thread-a', 'thread-follower-start-turn', params)
        self.assertNotIn('turn/start', [method for method, _ in self.fake.sent])

    def test_resume_without_original_target_metadata_is_never_dispatched(self):
        params = self.interrupted()
        params.pop('resumeTurnId')
        with self.assertRaises(AppServerUnavailable):
            self.sessions.call('thread-a', 'thread-follower-start-turn', params)
        self.assertNotIn('turn/start', [method for method, _ in self.fake.sent])


class HostedContinueTests(unittest.TestCase):
    def setUp(self):
        area = Path(__file__).resolve().parents[1] / '.tmp/reliability-integration-20261129/session'
        area.mkdir(parents=True, exist_ok=True)
        factory = tempfile.TemporaryDirectory
        with patch.object(hosted_support.tempfile, 'TemporaryDirectory', side_effect=lambda: factory(dir=area)):
            hosted_support.HostedSessionTests.setUp(self)

    def test_hosted_desktop_uses_original_native_executor_with_empty_input(self):
        self.turns[0]['status'] = 'interrupted'
        self.sessions.attach('t')
        self.sessions._queue_refresh = Mock()
        result = self.sessions.call('t', 'thread-follower-start-turn', {'resumeTurnId': 'turn', 'turnStart': {'request': {
            'input': [], 'turnTrigger': 'resume_interrupted_task', 'clientUserMessageId': str(uuid.uuid4())}}})
        self.assertIn('turn', result)
        native = next(row['params'] for row in self.writes if row.get('method') == 'turn/start')
        self.assertEqual(native['input'], [])
        self.assertEqual(native['turnTrigger'], 'resume_interrupted_task')
        self.assertNotIn('resumeTurnId', native)
        self.assertNotIn('cwd', native)
        self.assertNotIn('modelProvider', native)
        self.assertNotIn('thread/resume', [row.get('method') for row in self.writes])

    def test_hosted_fresh_latest_turn_change_never_starts_another_task(self):
        self.turns[0]['status'] = 'interrupted'
        self.sessions.attach('t')
        self.sessions._queue_refresh = Mock()
        params = {'resumeTurnId': 'turn', 'turnStart': {'request': {
            'input': [], 'turnTrigger': 'resume_interrupted_task'}}}
        for status in ('completed', 'interrupted', 'inProgress'):
            with self.subTest(status=status):
                self.turns[:] = [{'id': 'newer-turn', 'status': status, 'items': []}]
                with self.assertRaises(AppServerUnavailable):
                    self.sessions.call('t', 'thread-follower-start-turn', params)
        self.assertNotIn('turn/start', [row.get('method') for row in self.writes])

    def test_hosted_pending_request_during_header_read_never_starts_a_turn(self):
        self.turns[0]['status'] = 'interrupted'
        self.sessions.attach('t')
        original = self.sessions.client.request
        def request(method, *args, **kwargs):
            result = original(method, *args, **kwargs)
            if method == 'thread/turns/list':
                self.sessions.native_event({'id': 'approval', 'method': 'item/commandExecution/requestApproval',
                    'params': {'threadId': 't', 'turnId': 'turn'}})
            return result
        with patch.object(self.sessions.client, 'request', side_effect=request):
            with self.assertRaises(AppServerUnavailable):
                self.sessions.call('t', 'thread-follower-start-turn', {'resumeTurnId': 'turn',
                    'turnStart': {'request': {'input': [], 'turnTrigger': 'resume_interrupted_task'}}})
        self.assertNotIn('turn/start', [row.get('method') for row in self.writes])


class ContinueHttpTests(unittest.TestCase):
    def test_continuation_requires_login_csrf_and_exact_operation_body(self):
        fixture = support.HttpTests()
        fixture.setUpClass(); fixture.setUp(); self.addCleanup(fixture.tearDown)
        calls = []
        fixture.server.bridge.resume_task = lambda *args: calls.append(args) or {'status': 'accepted'}
        path = '/api/sessions/' + support.THREAD + '/continue-task'
        body = {'id': str(uuid.uuid4()), 'turnId': 'interrupted-turn'}
        self.assertEqual(fixture.request('POST', path, body)[0], 401)
        auth = fixture.login()
        self.assertEqual(fixture.request('POST', path, body, {'Cookie': auth['Cookie']})[0], 403)
        self.assertEqual(fixture.request('POST', path, {**body, 'text': 'continue'}, auth)[0], 400)
        self.assertEqual(fixture.request('POST', path, body, auth)[0], 200)
        self.assertEqual(calls, [(support.THREAD, body['id'], body['turnId'])])


if __name__ == '__main__':
    unittest.main()
