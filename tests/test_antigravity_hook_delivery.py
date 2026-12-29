import json
import socket
import tempfile
import unittest
from pathlib import Path
from unittest import mock

from bridge.clients.antigravity import hook_ipc
from bridge.clients.antigravity.hook_ipc import HookIPCServer, _write_frame
from antigravity_hook_fixture import native_hook


class HookDeliveryTests(unittest.TestCase):
    def setUp(self):
        folder = tempfile.TemporaryDirectory(dir=Path(__file__).resolve().parents[1] / '.tmp')
        self.addCleanup(folder.cleanup)
        with mock.patch.object(HookIPCServer, '_start_server'):
            self.server = HookIPCServer(folder.name, session_resolver=lambda payload: 'chat')
        self.addCleanup(self.server.close)

    def failed_reply(self, failure):
        client, server = socket.socketpair()
        self.addCleanup(client.close)
        _write_frame(client, {'token': self.server.token, 'event': 'post_invocation',
                              'payload': native_hook('post_invocation')})
        client.shutdown(socket.SHUT_WR)
        with mock.patch('bridge.clients.antigravity.hook_ipc._write_frame', side_effect=failure):
            self.server._handle_client(server)

    def test_reply_failure_cannot_restore_concurrently_delivered_message(self):
        self.server.enqueue_follow_up('chat', 'delivered by another Hook', mode='steer')
        dispatch = self.server._dispatch_resolved
        def other_client_then_this(*args):
            self.assertIn('injectSteps', dispatch(*args))
            return dispatch(*args)
        with mock.patch.object(self.server, '_dispatch_resolved', side_effect=other_client_then_this):
            self.failed_reply(OSError('broken pipe'))
        self.assertEqual(self.server.get_queued_items('chat'), [])

    def test_reply_failure_cannot_restore_concurrently_cancelled_or_edited_message(self):
        for operation in ('cancel', 'edit'):
            with self.subTest(operation=operation):
                old = self.server.enqueue_follow_up('chat', operation, mode='steer')
                dispatch = self.server._dispatch_resolved
                def remove_then_dispatch(*args):
                    self.server.remove_queued_item('chat', old['id'])
                    return dispatch(*args)
                with mock.patch.object(self.server, '_dispatch_resolved', side_effect=remove_then_dispatch):
                    self.failed_reply(OSError('broken pipe'))
                self.assertEqual(self.server.get_queued_items('chat'), [])

    def test_partial_reply_does_not_replay_consumed_items_and_keeps_unselected_queue(self):
        self.server.enqueue_follow_up('chat', 'possibly delivered', mode='steer')
        queued = self.server.enqueue_follow_up('chat', 'not selected', mode='queue')
        def partial(conn, value):
            self.assertIn('injectSteps', value)
            conn.sendall(b'\0\0')
            raise OSError('reply outcome unknown')
        self.failed_reply(partial)
        self.assertEqual([x['id'] for x in self.server.get_queued_items('chat')], [queued['id']])
        self.assertEqual(json.loads(self.server.queues_file.read_text())['chat'][0]['id'], queued['id'])
        self.assertEqual(self.server.dispatch_hook_event('post_invocation', native_hook('post_invocation')), {})

    def test_save_json_cleans_tmp_and_handle_client_bounds_timeout_and_resolver_errors(self):
        target = self.server.permissions_file
        with mock.patch.object(Path, 'replace', side_effect=OSError('disk full')):
            with self.assertRaises(OSError):
                self.server._save_json(target, {'chat': 'mobile-ask'})
        self.assertFalse(target.with_suffix('.tmp').exists())

        client, server = socket.socketpair()
        self.addCleanup(client.close)
        self.addCleanup(server.close)
        _write_frame(client, {'token': self.server.token, 'event': 'pre_tool_use',
                              'payload': native_hook('pre_tool_use')})
        client.shutdown(socket.SHUT_WR)
        timeouts = []

        class _TrackedConn:
            def __enter__(self):
                return self
            def __exit__(self, *exc):
                return server.__exit__(*exc)
            @property
            def family(self):
                return server.family
            def settimeout(self, val):
                timeouts.append(val)
                return server.settimeout(val)
            def __getattr__(self, name):
                return getattr(server, name)

        with mock.patch.object(self.server, 'session_resolver', side_effect=RuntimeError('resolver boom')):
            self.server._handle_client(_TrackedConn())
        self.assertEqual(len(timeouts), 2)
        self.assertEqual(timeouts[0], hook_ipc._FRAME_READ_TIMEOUT)
        self.assertEqual(timeouts[1], hook_ipc.APPROVAL_TIMEOUT + 10.0)

    def test_prune_session_maps_bounds_idle_entries_and_preserves_protected_sessions(self):
        self.server._stop_requests.add('stopped-cid')
        self.server.enqueue_follow_up('queued-cid', 'keep me')
        for idx, name in enumerate(('stopped-cid', 'queued-cid', 'old-1', 'old-2')):
            self.server._dispatch_resolved(name, 'post_invocation', {'initialNumSteps': idx + 1, 'transcriptPath': f'/tmp/{name}'})
        with self.server._lock:
            self.server._heartbeats['old-1'] -= 1000.0
            self.server._heartbeats['old-2'] -= 900.0
        with mock.patch.object(hook_ipc, '_MAX_TRACKED_SESSIONS', 3):
            self.server._dispatch_resolved('fresh-1', 'post_invocation', {'initialNumSteps': 99, 'transcriptPath': '/tmp/fresh-1'})
        self.assertIn('stopped-cid', self.server._surface_hints)
        self.assertIn('stopped-cid', self.server._stop_requests)
        self.assertIn('queued-cid', self.server._heartbeats)
        self.assertIn('fresh-1', self.server._heartbeats)
        self.assertEqual(len(self.server._surface_hints), 3)
        self.assertEqual(set(self.server._surface_hints), {'stopped-cid', 'queued-cid', 'fresh-1'})
        self.assertNotIn('old-1', self.server._heartbeats)
        self.assertNotIn('old-2', self.server._heartbeats)
