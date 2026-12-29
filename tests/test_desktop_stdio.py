import json
import io
import os
from pathlib import Path
import sys
import threading
import unittest
from concurrent.futures import ThreadPoolExecutor
from types import SimpleNamespace
from unittest.mock import Mock, patch

from bridge.clients.codex.desktop_stdio import DesktopStdio
from bridge.clients.codex.app_server import AppServerUnavailable, AppServerUnknownResult, AppServerRequestNotSent
from bridge.clients.codex.desktop_runtime_host import _forward_input
from bridge.clients.codex.desktop_runtime_windows import MetadataClient
from bridge.clients.codex import desktop_runtime_windows as windows_runtime
from bridge.clients.local_rpc import LocalRequestNotSent
from bridge.features.sessions.create import DeleteRejected


class WindowsAuxiliaryCommandTests(unittest.TestCase):
    def test_auxiliary_commands_wait_and_preserve_native_exit_status_and_streams(self):
        home = Path('.tmp/desktop-auxiliary-home').resolve()
        config = {'version': 1, 'home': str(home), 'launcher': sys.executable,
                  'cli': 'native.exe', 'sandboxFamily': 'OpenAI.Codex_fixture'}
        configuration = windows_runtime.directory(home) / 'settings.json'
        env = {'CMB_CODEX_DESKTOP_CONFIGURATION': str(configuration), 'CODEX_HOME': str(home)}
        with patch.dict(sys.modules, {'msvcrt': SimpleNamespace(setmode=Mock())}), \
             patch.object(windows_runtime, '_read', return_value=config), \
             patch.object(windows_runtime.os, 'O_BINARY', 0, create=True), \
             patch.object(windows_runtime.sys, 'stdin', Mock()), \
             patch.object(windows_runtime.sys, 'stdout', Mock()), \
             patch.dict(os.environ, env, clear=True), \
             patch.object(windows_runtime.subprocess, 'CREATE_NO_WINDOW', 0x08000000, create=True), \
             patch.object(windows_runtime.subprocess, 'call', return_value=23) as call, \
             patch.object(windows_runtime.os, 'execve', side_effect=AssertionError('Windows CRT overlay')), \
             patch.object(windows_runtime, 'process_identity', side_effect=AssertionError('not a writer')):
            for args in (['--version'], ['app-server', '--print-startup-config']):
                with self.subTest(arguments=args):
                    self.assertEqual(windows_runtime.run(str(configuration), args), 23)
                    call.assert_called_with(['native.exe', *args],
                        env={'CODEX_HOME': str(home), 'CODEX_WINDOWS_SANDBOX_PACKAGE_FAMILY': 'OpenAI.Codex_fixture',
                             'CODEX_CLI_PATH':'native.exe'},
                        stdin=windows_runtime.sys.stdin, stdout=windows_runtime.sys.stdout,
                        stderr=windows_runtime.sys.stderr,
                        creationflags=0x08000000)


class DesktopStdioTests(unittest.TestCase):
    def setUp(self):
        self.writes, self.app, self.initialized = [], [], []
        self.info = {'codexHome': 'home', 'userAgent': 'Codex Desktop/0.180.0'}
        self.changed = threading.Event()
        def write(data):
            self.writes.append(json.loads(data)); self.changed.set()
        self.router = DesktopStdio(write, self.app.append, self.initialized.append)
        self.addCleanup(self.router.close)

    def ready(self):
        self.router.from_app({'method': 'initialize', 'id': 1, 'params': {'clientInfo': {'name': 'Codex Desktop'}}})
        self.router.from_native({'id': self.writes[-1]['id'], 'result': self.info})
        self.assertEqual(self.app, [{'id': 1, 'result': self.info}])
        self.assertTrue(self.router.ready)
        self.router.from_app({'method': 'initialized'})
        self.assertTrue(self.router.ready)
        self.assertEqual(self.initialized, [self.info])

    def test_old_handshake_reaches_original_app_but_cannot_publish_bridge_access(self):
        self.router.from_app({'method': 'initialize', 'id': 1, 'params': {}})
        old = dict(self.info, userAgent='Codex Desktop/0.179.9')
        self.router.from_native({'id': self.writes[-1]['id'], 'result': old})
        self.assertEqual(self.app, [{'id': 1, 'result': old}])
        self.assertFalse(self.initialized)
        self.assertFalse(self.router.ready)
        with self.assertRaises(AppServerRequestNotSent):
            self.router.request_packet('thread/read', {})
        self.assertEqual(len(self.writes), 1)

    def test_desktop_without_initialized_notification_can_use_metadata_after_handshake(self):
        self.router.from_app({'method': 'initialize', 'id': 1, 'params': {'clientInfo': {'name': 'Codex Desktop'}}})
        with self.assertRaises(AppServerRequestNotSent): self.router.request_packet('thread/list', {})
        self.router.from_native({'id': self.writes[-1]['id'], 'result': self.info})
        self.changed.clear()
        with ThreadPoolExecutor(max_workers=1) as pool:
            pending = pool.submit(self.router.request_packet, 'thread/list', {})
            self.assertTrue(self.changed.wait(1))
            self.router.from_native({'id': self.writes[-1]['id'], 'result': {'data': []}})
            self.assertEqual(pending.result(1)['result'], {'data': []})
        self.assertEqual(self.initialized, [self.info])

    def test_rejected_or_unverified_handshake_never_marks_ready(self):
        self.router.from_app({'method': 'initialize', 'id': 1, 'params': {}})
        self.router.from_native({'id': self.writes[-1]['id'], 'error': {'code': -32600, 'message': 'rejected'}})
        self.assertFalse(self.router.ready)
        self.assertFalse(self.initialized)
        self.router.from_app({'method': 'initialize', 'id': 2, 'params': {}})
        self.router.initialized = Mock(side_effect=ValueError('owner changed'))
        with self.assertRaisesRegex(ValueError, 'owner changed'):
            self.router.from_native({'id': self.writes[-1]['id'], 'result': dict(self.info, codexHome='other')})
        self.assertFalse(self.router.ready)

    def test_only_app_initializes_and_bridge_cannot_execute_turns(self):
        with self.assertRaises(AppServerRequestNotSent): self.router.request_packet('thread/read', {'includeTurns': False})
        self.ready()
        for params in ({}, {'includeTurns': True}, {'includeTurns': 0}):
            with self.assertRaises(AppServerRequestNotSent): self.router.request_packet('thread/read', params)
        with self.assertRaises(AppServerRequestNotSent): self.router.request_packet('turn/start', {})
        with self.assertRaises(AppServerRequestNotSent): self.router.request_packet('initialize', {})
        self.assertEqual(len(self.writes), 2)

    def test_app_requests_and_native_approvals_keep_their_original_ids(self):
        self.ready()
        self.router.from_app({'id': 1, 'method': 'thread/read', 'params': {'threadId': 'app-thread'}})
        outbound = self.writes[-1]['id']
        approval = {'id': outbound, 'method': 'item/commandExecution/requestApproval', 'params': {}}
        self.router.from_native(approval)
        self.router.from_app({'id': outbound, 'result': {'decision': 'decline'}})
        self.assertEqual(self.writes[-1], {'id': outbound, 'result': {'decision': 'decline'}})
        self.router.from_native({'id': outbound, 'result': {'thread': 'app-thread'}})
        self.assertEqual(self.app[-2:], [approval, {'id': 1, 'result': {'thread': 'app-thread'}}])

    def test_bridge_reply_is_private_and_notifications_still_reach_app(self):
        self.ready(); self.changed.clear()
        with ThreadPoolExecutor(max_workers=1) as pool:
            pending = pool.submit(self.router.request_packet, 'thread/fork', {'threadId': 'parent'})
            self.assertTrue(self.changed.wait(1))
            identifier = self.writes[-1]['id']
            notification = {'method': 'thread/started', 'params': {'thread': {'id': 'child'}}}
            self.router.from_native(notification)
            self.router.from_native({'id': identifier, 'result': {'thread': {'id': 'child'}}})
            self.assertEqual(pending.result(1)['result'], {'thread': {'id': 'child'}})
        self.assertEqual(self.app[-1], notification)
        self.assertEqual(len(self.app), 2)

    def test_timeout_never_replays_or_delivers_late_reply_to_app(self):
        self.ready()
        with self.assertRaises(AppServerUnknownResult): self.router.request_packet('thread/fork', {}, timeout=.001)
        self.router.from_native({'id': self.writes[-1]['id'], 'result': {'thread': {'id': 'late'}}})
        self.assertEqual(len(self.writes), 3)
        self.assertEqual(len(self.app), 1)

    def test_close_wakes_inflight_bridge_without_replaying(self):
        self.ready(); self.changed.clear()
        with ThreadPoolExecutor(max_workers=1) as pool:
            pending = pool.submit(self.router.request_packet, 'thread/fork', {})
            self.assertTrue(self.changed.wait(1)); self.router.close()
            with self.assertRaises(AppServerUnknownResult): pending.result(1)
        self.assertEqual(len(self.writes), 3)

    def test_id_expansion_rejects_only_large_app_request_and_drops_pending(self):
        self.ready()
        too_large = {'id': 7, 'method': 'thread/read', 'params': {'threadId': 'x' * 160}}
        valid = {'id': 8, 'method': 'thread/read', 'params': {'threadId': 'short'}}
        data = b''.join(json.dumps(value).encode()+b'\n' for value in (too_large, valid))
        with patch('bridge.clients.codex.desktop_stdio.MAX_LINE', 230):
            _forward_input(io.BytesIO(data), SimpleNamespace(send=self.router.from_app), self.app.append, threading.Event())
        self.assertTrue(self.router.ready)
        self.assertEqual(self.app[-1]['id'], 7)
        self.assertIn('error', self.app[-1])
        self.assertEqual(len(self.router.pending), 1)
        self.router.from_native({'id': self.writes[-1]['id'], 'result': {'ok': True}})
        self.assertEqual(self.app[-1], {'id': 8, 'result': {'ok': True}})


class MetadataClientTests(unittest.TestCase):
    def test_explicit_native_rejection_is_distinct_from_a_missing_reply(self):
        client = MetadataClient('.', {'generation': 'fixture'})
        client.service = Mock()
        with patch('bridge.clients.codex.desktop_runtime_windows._verify'):
            client.service._exchange.return_value = {'id': 'native-id', 'error': {'code': -32601, 'message': 'unsupported'}}
            with self.assertRaises(DeleteRejected): client.request('thread/delete', {'threadId': 'fixture'})
            client.service._exchange.side_effect = LocalRequestNotSent('peer changed')
            with self.assertRaises(AppServerRequestNotSent): client.request('thread/fork', {})
            client.service._exchange.side_effect = EOFError('reply missing')
            with self.assertRaises(AppServerUnknownResult): client.request('thread/fork', {})
