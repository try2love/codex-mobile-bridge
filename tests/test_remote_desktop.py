"""SSH Desktop recovery keeps native identity and never passively resumes."""
import copy
import json
from pathlib import Path
import tempfile
import threading
import time
import unittest
from unittest.mock import Mock, patch

from bridge.clients.codex.app_server import AppServerUnknownResult, AppServerRequestNotSent
from bridge.clients.codex.ipc import DesktopUnavailable, IPCError
from bridge.clients.codex.remote import RemoteStore
from bridge.clients.codex.remote_desktop import RemoteDesktopIPC, RemoteDesktopSessions, _RemoteClient
from test_codex_cli_session import FakeClient
from bridge.app.service import Bridge, LiveSession


HOST = 'remote-ssh-discovered:fixture'
SID = '00000000-0000-4000-8000-000000000001'


class Native(FakeClient):
    def __init__(self):
        super().__init__(Path('/fixture/.codex'))
        self.thread['id'] = SID
        self.thread['canAcceptDirectInput'] = True
        self.thread['path'] = '/fixture/.codex/sessions/one.jsonl'
        self.server_info['platformOs'] = 'linux'
        self.server_info['codexHome'] = '/fixture/.codex'
        self.transport = object()
        self.thread['model'] = 'original-model'
        self.pending = {}
        self.lock = threading.RLock()

    def connect(self, timeout=5):
        if self.process is None:
            self.process = object()
        return self.server_info


class RemoteDesktopTests(unittest.TestCase):
    def setUp(self):
        self.events = []
        self.disconnect = Mock()
        self.store = Mock()
        self.store.get.return_value = {'origin': 'desktop', 'cwd': '/original/project',
                                       'model_provider': 'original-provider'}
        self.ipc = RemoteDesktopIPC('/missing.sock', Path.cwd(), HOST, 'fixture',
                                    self.store, self.events.append, self.disconnect)
        self.client = Native()
        self.ipc.native.client = self.client
        self.ipc.native.lifecycle = None
        self.ipc.legacy.connect = Mock(side_effect=DesktopUnavailable('desktop absent'))
        self.ipc.legacy.close = Mock()
        self.ipc.native._queue_refresh = Mock()

    def tearDown(self):
        self.ipc.close()

    def test_passive_follow_never_resumes_or_starts(self):
        self.ipc.native._start_daemon = Mock(side_effect=AssertionError('must not start'))
        self.ipc.connect()
        with self.assertRaisesRegex(IPCError, '重新连接'):
            self.ipc.follow(SID, None, host=HOST)
        self.assertFalse(any(m == 'thread/resume' for m, _ in self.client.sent))
        self.assertEqual(self.events, [])

    def test_compact_preflight_reads_the_joined_remote_owner_without_restarting(self):
        self.assertTrue(self.ipc.activate(SID))
        self.client.sent.clear()
        with self.assertRaises(IPCError):
            self.ipc.preflight_compact(SID, 'stale')
        self.client.thread['status'] = {'type': 'active'}
        with self.assertRaises(ValueError):
            self.ipc.preflight_compact(SID, self.ipc.client_id)
        self.client.thread['status'] = {'type': 'systemError'}
        self.client.thread['turns'] = [{'id': 't', 'status': 'failed', 'completedAt': 123}]
        self.ipc.preflight_compact(SID, self.ipc.client_id)
        self.assertEqual({m for m, _ in self.client.sent}, {'thread/read'})
        self.assertEqual([p['threadId'] for _, p in self.client.sent if p.get('includeTurns')], [SID, SID])

    def test_explicit_reconnect_preserves_identity_and_desktop_controls(self):
        self.assertTrue(self.ipc.activate(SID))
        snapshot = self.events[-1]
        self.assertEqual(snapshot['params']['hostId'], HOST)
        state = snapshot['params']['change']['conversationState']
        self.assertEqual((state['id'], state['cwd'], state['modelProvider']),
                         (SID, '/original/project', 'original-provider'))
        self.ipc.request('thread-follower-start-turn', {'conversationId': SID,
            'turnStart': {'request': {'input': [{'type': 'text', 'text': 'fixture'}]}}},
            target=self.ipc.client_id, host=HOST)
        self.assertEqual(len([m for m, _ in self.client.sent if m == 'thread/resume']), 1)
        self.assertEqual(len([m for m, _ in self.client.sent if m == 'turn/start']), 1)
        resume = next(p for m, p in self.client.sent if m == 'thread/resume')
        self.assertNotIn('modelProvider', resume)
        self.assertNotIn('cwd', resume)
        self.assertNotIn('config', resume)

    def test_unloaded_or_different_provider_never_resumes(self):
        self.client.loaded = False
        with self.assertRaises(IPCError):
            self.ipc.activate(SID)
        self.client.loaded = True
        self.store.get.return_value['model_provider'] = 'other'
        with self.assertRaises(IPCError):
            self.ipc.activate(SID)
        self.assertFalse(any(m == 'thread/resume' for m, _ in self.client.sent))

    def test_lost_resume_ack_cannot_be_repeated_or_promoted_by_passive_read(self):
        original = self.client.request
        def request(method, params, **kwargs):
            if method == 'thread/resume':
                self.client.sent.append((method, params))
                raise AppServerUnknownResult('resume receipt lost')
            return original(method, params, **kwargs)
        self.client.request = request
        with self.assertRaises(IPCError):
            self.ipc.activate(SID)
        with self.assertRaises(IPCError):
            self.ipc.follow(SID, None, host=HOST)
        with self.assertRaises(IPCError):
            self.ipc.activate(SID)
        self.assertEqual(len([m for m, _ in self.client.sent if m == 'thread/resume']), 1)
        self.assertEqual(self.events, [])

    def test_legacy_connection_still_owns_its_chat(self):
        self.ipc.legacy.connect.side_effect = None
        self.ipc.legacy.follow = Mock()
        self.ipc.native.client.connect = Mock(side_effect=AssertionError('native fallback'))
        self.ipc.connect()
        self.assertFalse(self.ipc.activate(SID))
        self.ipc.follow(SID, 'legacy-owner', host=HOST)
        self.ipc.legacy.follow.assert_called_once_with(SID, 'legacy-owner', True, HOST)

    def test_verified_windows_owner_is_not_switched_to_remote_executor(self):
        self.ipc.legacy.hosted = True
        self.ipc.legacy.connect.side_effect = None
        self.ipc.legacy.owner = Mock(return_value='windows-hosted-owner')
        self.ipc.legacy.follow = Mock()
        self.assertTrue(self.ipc.activate(SID))
        self.ipc.legacy.follow.assert_called_once_with(SID, 'windows-hosted-owner', True, HOST)
        self.assertEqual(self.ipc.thread_owners[SID], 'windows-hosted-owner')
        self.ipc.legacy.owner.side_effect = IPCError('no-client-found')
        with self.assertRaisesRegex(IPCError, '未切换执行端'):
            self.ipc.activate('other-thread')
        self.assertFalse(self.ipc.native_mode)
        self.assertFalse(any(method == 'thread/resume' for method, _ in self.client.sent))

    def test_uncertain_endpoint_or_host_never_selects_a_second_writer(self):
        self.ipc.legacy.connect.side_effect = IPCError('timeout')
        with self.assertRaisesRegex(IPCError, 'timeout'):
            self.ipc.activate(SID)
        self.ipc.legacy.connect.side_effect = None
        self.ipc.legacy.hosted = True
        self.ipc.legacy.owner = Mock(side_effect=IPCError('ambiguous'))
        with self.assertRaisesRegex(IPCError, 'ambiguous'):
            self.ipc.activate(SID)
        self.assertFalse(self.ipc.native_mode)
        self.assertFalse(self.client.sent)

    def test_passive_probe_then_explicit_open_rechecks_desktop_without_a_second_ssh_handshake(self):
        self.ipc.connect()
        process = self.client.process
        self.ipc.legacy.connect.reset_mock()
        with self.assertRaises(IPCError):
            self.ipc.follow(SID, None, host=HOST)
        self.assertTrue(self.ipc.activate(SID))
        self.ipc.legacy.connect.assert_called_once()
        self.assertIs(self.client.process, process)
        self.assertEqual([method for method, _ in self.client.sent].count('thread/resume'), 1)

    def test_explicit_retry_reselects_windows_route_after_remote_fallback(self):
        self.ipc.native_mode = True
        self.ipc.close = Mock()
        self.ipc.legacy.hosted = True
        self.ipc.legacy.connect = Mock()
        self.ipc.legacy.owner = Mock(return_value='windows-hosted-owner')
        self.ipc.legacy.follow = Mock()
        self.assertTrue(self.ipc.activate(SID))
        self.assertFalse(self.ipc.native_mode)
        self.ipc.legacy.owner.assert_called_once_with(SID, host=HOST, legacy_discovery=True)
        self.ipc.legacy.follow.assert_called_once_with(SID, 'windows-hosted-owner', True, HOST)
        self.assertFalse(any(method == 'thread/resume' for method, _ in self.client.sent))

    def test_uncertain_desktop_retry_never_promotes_warm_native_connection(self):
        self.ipc.connect()
        self.ipc.legacy.connect.side_effect = IPCError('timeout')
        with self.assertRaisesRegex(IPCError, 'timeout'):
            self.ipc.activate(SID)
        self.assertEqual(self.client.sent, [])
        self.assertEqual(self.events, [])

    def test_explicit_reconnect_reselects_the_windows_desktop_route(self):
        self.ipc.native_mode = True
        self.ipc.thread_owners[SID] = 'old-owner'
        self.ipc.close = Mock()
        self.ipc.legacy.connect = Mock()
        self.ipc.reconnect()
        self.assertFalse(self.ipc.native_mode)
        self.assertEqual(self.ipc.thread_owners, {})
        self.ipc.legacy.connect.assert_called_once_with(deadline=None)

    def test_consumed_approval_is_not_sent_twice(self):
        self.ipc.activate(SID)
        self.ipc.native._server_request({'id': 42, 'method': 'item/commandExecution/requestApproval',
            'params': {'threadId': SID, 'turnId': 'turn-1'}})
        args = ('thread-follower-command-approval-decision',
                {'conversationId': SID, 'requestId': 42, 'decision': 'cancel'})
        self.ipc.request(*args, target=self.ipc.client_id, host=HOST)
        with self.assertRaises(IPCError):
            self.ipc.request(*args, target=self.ipc.client_id, host=HOST)
        self.assertEqual(self.client.replies, [(42, {'decision': 'cancel'})])

    def test_other_host_cannot_send(self):
        self.ipc.activate(SID)
        with self.assertRaises(IPCError):
            self.ipc.request('thread-follower-interrupt-turn', {'conversationId': SID,
                'expectedTurnId': 'turn-1'}, target=self.ipc.client_id, host='another')
        self.assertFalse(any(m == 'turn/interrupt' for m, _ in self.client.sent))

    def test_ide_owner_absence_retains_cli_recovery(self):
        self.ipc.connect()
        with self.assertRaisesRegex(IPCError, 'no-client-found'):
            self.ipc.owner(SID, host=HOST)

    def test_home_binding_keeps_verified_proxy_instead_of_cli_path_lookup(self):
        self.ipc.connect()
        self.assertIn('python3', self.client.command[-1])
        self.assertIn('CODEX_HOME=', self.client.command[-1])
        self.assertNotIn('command -v codex', self.client.command[-1])

    def test_hosted_windows_failure_names_the_unverified_ssh_thread(self):
        self.ipc.legacy.hosted = True
        self.ipc.native._connect_explicit = Mock(side_effect=AppServerUnknownResult('unavailable'))
        with self.assertRaisesRegex(IPCError, '未能确认此 SSH 会话'):
            self.ipc.connect()

    def test_changed_native_session_is_rejected_and_unsubscribed(self):
        self.client.thread['sessionId'] = 'original-writer'
        original = self.client.request
        def request(method, params, **kwargs):
            result = original(method, params, **kwargs)
            if method == 'thread/resume':
                result['thread']['sessionId'] = 'new-writer'
            return result
        self.client.request = request
        with self.assertRaises(IPCError):
            self.ipc.activate(SID)
        self.assertFalse(any(e.get('method') == 'thread-stream-state-changed' for e in self.events))
        self.assertIn(('thread/unsubscribe', {'threadId': SID}), self.client.sent)

    def test_release_only_unsubscribes_target_and_does_not_interrupt(self):
        self.ipc.activate(SID)
        process = self.client.process
        self.ipc.native.joined['other'] = process
        self.ipc.follow(SID, self.ipc.client_id, False, HOST)
        self.assertNotIn(SID, self.ipc.native.joined)
        self.assertIs(self.ipc.native.joined['other'], process)
        self.assertIn(('thread/unsubscribe', {'threadId': SID}), self.client.sent)
        self.assertFalse(any(m in ('turn/interrupt', 'thread/archive') for m, _ in self.client.sent))

    def test_native_generation_change_clears_old_subscription_before_rejoin(self):
        self.ipc.activate(SID)
        old_owner = self.ipc.client_id
        self.client.process = None
        self.client.server_info = None
        self.ipc.native._disconnect()
        fresh = Native()
        self.ipc.native.client = fresh
        self.ipc.activate(SID)
        self.assertNotEqual(old_owner, self.ipc.client_id)
        with self.assertRaises(IPCError):
            self.ipc.request('thread-follower-interrupt-turn', {'conversationId': SID},
                             target=old_owner, host=HOST)

    def test_blocked_old_publisher_exits_after_connection_reopens(self):
        self.ipc.activate(SID)
        entered, release = threading.Event(), threading.Event()
        def blocked(*args, **kwargs):
            entered.set()
            release.wait(5)
        native = self.ipc.native
        native.publish_state = blocked
        native._publish_later(SID, native.states[SID])
        self.assertTrue(entered.wait(2))
        old_worker = native.event_worker
        try:
            with patch.object(old_worker, 'join'):
                self.ipc.close()
            native.client = Native()
            self.ipc.connect()
            self.assertIsNot(old_worker, native.event_worker)
        finally:
            release.set()
        old_worker.join(timeout=2)
        self.assertFalse(old_worker.is_alive())

    def test_hosted_follow_pins_the_discovered_owner_before_sending(self):
        self.ipc.legacy.hosted = True
        self.ipc.legacy.connect.side_effect = None
        self.ipc.legacy.owner = Mock(return_value='owner')

        def publish(*args):
            for sender in ('wrong', 'owner'):
                self.ipc.legacy.on_event({'method': 'thread-stream-state-changed', 'sourceClientId': sender,
                                          'params': {'hostId': HOST, 'conversationId': SID}})
        self.ipc.legacy.follow = Mock(side_effect=publish)
        self.ipc.activate(SID)
        self.assertEqual([event['sourceClientId'] for event in self.events], ['owner'])
        self.ipc.legacy.request = Mock()
        with self.assertRaises(IPCError):
            self.ipc.request('thread-follower-stop-turn', {'conversationId': SID}, 'wrong', HOST)
        self.ipc.legacy.request.assert_not_called()

    def test_remote_explicit_follow_waits_for_the_hosted_snapshot(self):
        self.ipc.activate(SID)
        event = {**self.events[-1], 'sourceClientId': 'owner'}
        with tempfile.TemporaryDirectory(dir='.tmp') as folder:
            bridge = Bridge(Path(folder), Path(folder)/'bridge', host=HOST, alias='fixture', cli_sessions=Mock())
            session = bridge.live[SID] = LiveSession(SID)
            session.saved_cwd = '/original/project'
            session.saved_provider = 'original-provider'
            bridge.session = Mock(return_value=session)
            bridge._attach = Mock()
            bridge.ipc = Mock(hosted=True)
            bridge.ipc.endpoint_changed.return_value = False
            bridge.ipc.activate.return_value = True

            def publish(predicate, timeout):
                self.assertFalse(predicate())
                bridge._event(event)
                return predicate()
            try:
                with patch.object(session.condition, 'wait_for', side_effect=publish):
                    self.assertIs(bridge.activate(SID), session)
                self.assertTrue(session.connected)
                self.assertEqual(session.owner, 'owner')
                bridge.ipc.activate.assert_called_once_with(SID)
                bridge.cli_sessions.attach.assert_not_called()
            finally:
                bridge.close()


class RemoteBridgeTests(unittest.TestCase):
    def test_service_accepts_remote_snapshot_after_failed_passive_follow(self):
        with tempfile.TemporaryDirectory() as folder:
            bridge = Bridge(Path(folder), Path(folder)/'bridge', host=HOST, alias='fixture',
                            cli_sessions=Mock())
            bridge.store = RemoteStore('fixture')
            bridge.store.get = Mock(return_value={'id': SID, 'origin': 'desktop', 'cwd': '/original/project',
                                                  'model_provider': 'original-provider'})
            session = LiveSession(SID)
            bridge.live[SID] = session
            bridge._load_session_origin(session)
            bridge.session = Mock(return_value=session)
            bridge.ipc = RemoteDesktopIPC('/missing.sock', Path(folder), HOST, 'fixture', bridge.store,
                                          bridge._event, bridge._disconnected)
            bridge.ipc.legacy.connect = Mock(side_effect=DesktopUnavailable('desktop absent'))
            bridge.ipc.native.client = Native()
            bridge.ipc.native._queue_refresh = Mock()
            bridge._recover_cli_environment = Mock(return_value=True)
            try:
                bridge._attach(session, timeout=0)
                self.assertFalse(session.connected)
                self.assertFalse(session.discovering)
                with patch('bridge.app.service.open_in_desktop') as navigate, patch.object(bridge, '_ssh_enabled', return_value=True):
                    bridge.reconnect_session(SID, ssh_desktop=True)
                self.assertTrue(session.connected)
                self.assertEqual(session.runtime, 'desktop')
                self.assertEqual(session.origin, 'desktop')
                self.assertEqual(session.state['modelProvider'], 'original-provider')
                navigate.assert_not_called()
                bridge.cli_sessions.attach.assert_not_called()
                mismatched = copy.deepcopy(session.state)
                mismatched['cwd'] = '/different/project'
                with session.condition:
                    session.connected = False
                bridge._event({'method': 'thread-stream-state-changed', 'version': 13,
                    'sourceClientId': session.owner, 'params': {'hostId': HOST, 'conversationId': SID,
                    'change': {'type': 'snapshot', 'revision': 99, 'conversationState': mismatched}}})
                self.assertFalse(session.connected)
            finally:
                bridge.close()


class NativeReadTests(unittest.TestCase):
    def test_non_paginated_history_uses_the_same_native_connection(self):
        client = _RemoteClient('/fixture/sock', check_socket=False)
        with patch('bridge.clients.codex.app_server.CodexAppServer.request',
                   return_value={'thread': {'id': SID, 'turns': []}}) as request:
            self.assertEqual(client.request('thread/read', {'threadId': SID, 'includeTurns': True}),
                             {'thread': {'id': SID, 'turns': []}})
            self.assertEqual(request.call_count, 2)


if __name__ == '__main__':
    unittest.main()
