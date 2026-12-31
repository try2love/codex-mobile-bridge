"""Bounded health probes use the existing signed file connector, never native UI."""
import asyncio
from concurrent.futures import TimeoutError as FutureTimeoutError
import json
import os
import tempfile
import threading
import time
import unittest
from pathlib import Path
from unittest.mock import patch

from bridge.clients.claude import model
from bridge.clients.claude.adapter import Claude
from bridge.clients.errors import BridgeUnavailable, ResumePreflightBlocked
from bridge.clients.claude.mailbox import CONNECTOR_REVISION

ROOT = Path(__file__).resolve().parents[1]


class ClaudeConnectionProbe(unittest.TestCase):
    def setUp(self):
        self.temp = tempfile.TemporaryDirectory(dir=ROOT/'.tmp')
        self.addCleanup(self.temp.cleanup)
        self.adapter = Claude(Path(self.temp.name)/'adapter')
        self.adapter.prepare(); self.addCleanup(self.adapter.close)
        self.desktop = self.adapter.desktop
        self.reply({'seq': 0})

    def reply(self, value):
        (self.adapter.directory/'response.json').write_text(self.desktop.pack({
            'generation': self.desktop.generation, 'timestamp': time.time(), 'connected': True,
            'connectorRevision': CONNECTOR_REVISION, 'surfaces': {'code': ['mobileList', 'getAll']}, **value}))

    def watch_owner(self):
        def patched(mock):
            self.addCleanup(mock.stop)
            return mock.start()
        self.adapter.discovery = {'autoConnect': True, 'installed': True, 'automaticConnection': 'native-console'}
        self.adapter.native_descriptor = lambda: {'id': 'claude', 'installed': True,
            'executable': '/fixture/Claude', 'dataDirectory': '/fixture/profile'}
        patched(patch('bridge.clients.claude.adapter.sys.platform', 'darwin'))
        self.inspect = patched(patch('bridge.clients.lifecycle.inspect_client',
            return_value={'running': True, 'unknown': False, 'mainPids': [17]}))
        self.birth = patched(patch('bridge.platforms.macos.desktop.process_started_at',
                                             return_value=time.time() - 30))
        self.native = patched(patch('bridge.clients.claude.adapter.native_action'))

    def test_accepted_send_does_not_lose_its_connection_while_setup_lock_is_held(self):
        self.watch_owner()
        sid = model.gateway_id('code', 'fixture')
        self.adapter.index[sid] = {'backend': 'code', 'nativeId': 'fixture'}
        calls = []
        async def desktop_call(surface, method, *args, **kwargs):
            calls.append(method)
            return {'sessionId': 'fixture', 'turnRunning': False} if method == 'getSession' else True
        with patch.object(self.desktop, 'call', side_effect=desktop_call), self.adapter.setup_lock:
            # A submitting thread can still own setup_lock when dispatch starts.
            future = self.adapter._submit_call(lambda: self.adapter.dispatch('send', sid, {'text': 'test'}))
            self.assertEqual(future.result(timeout=2)['status'], 'accepted')
        self.assertEqual(calls, ['getSession', 'sendMessage'])

    def test_unavailable_send_is_blocked_before_write_with_one_consistent_reason(self):
        with patch.object(self.adapter, 'status', side_effect=[
                {'connected': False, 'reason': 'connection lost'},
                {'connected': True, 'reason': 'desktop available'}]) as status, patch.object(self.desktop, 'call') as call:
            with self.assertRaisesRegex(ResumePreflightBlocked, 'connection lost'):
                self.adapter.call('send', None, {'text': 'test'})
            status.assert_called_once()
            call.assert_not_called()

    def test_model_refusal_requires_matching_signed_readback_and_leaves_sends_alone(self):
        self.watch_owner()
        sid = model.gateway_id('code', 'fixture')
        self.adapter.index[sid] = {'backend': 'code', 'nativeId': 'fixture'}
        methods = {'code': ['getSession', 'setModel', 'setEffort']}
        self.reply({'seq': 0, 'surfaces': methods})
        error = "Error invoking remote method 'LocalSessions_$_setModel': Error: API Error: 503 No available channel for model private"
        original_write = self.desktop.write

        def respond(packet):
            original_write(packet)
            if packet['type'] != 'request':
                return
            calls.append(packet['method'])
            if packet['method'] == 'setModel':
                result = {'error': error}
            else:
                result = {'result': {'sessionId': 'fixture' if len(calls) == 1 else observed,
                                     'model': 'original', 'turnRunning': False}}
            self.reply({'seq': packet['seq'], 'surfaces': methods, 'done': True, **result})

        with patch.object(self.desktop, 'write', side_effect=respond):
            for observed, pending in (('fixture', set()), ('fixture', {1}), ('another', {1})):
                calls = []
                first = self.desktop.seq
                self.desktop.unconfirmed_mutations.update(pending)
                future = self.adapter._submit_call(lambda: self.adapter.dispatch('settings', sid,
                    {'manualModel': True, 'model': 'private', 'effort': 'low'}))
                if observed == 'fixture':
                    result = future.result(timeout=2)
                    self.assertEqual(result['status'], 'blocked')
                    self.assertEqual(result['message'], '模型服务请求失败（HTTP 503）')
                    self.assertEqual(self.desktop.unconfirmed_mutations, pending)
                    if not pending:
                        self.adapter._assert_reconnect_idle()
                else:
                    with self.assertRaises(BridgeUnavailable):
                        future.result(timeout=2)
                    self.assertEqual(self.desktop.unconfirmed_mutations, pending | {first + 2})
                self.assertEqual(calls, ['getSession', 'setModel', 'getSession'])

    def test_new_process_with_same_pid_cannot_inherit_signed_heartbeat_or_clear_write(self):
        self.watch_owner()
        self.reply({'timestamp': time.time() - 9, 'seq': 0})
        generation = self.desktop.generation
        self.assertTrue(self.adapter.status()['connected'])
        self.assertTrue(self.adapter.status()['connected'])
        self.inspect.assert_called_once()
        self.desktop.unconfirmed_mutations.add(17)
        self.birth.return_value = time.time() - 1
        self.assertFalse(self.adapter.status()['connected'])
        self.assertFalse(self.desktop.connected)
        self.reply({'seq': 0})
        self.assertFalse(self.adapter.status()['connected'])
        self.assertEqual(self.desktop.unconfirmed_mutations, {17})
        self.assertEqual(self.desktop.generation, generation)
        with self.assertRaisesRegex(ValueError, '未确认'):
            self.adapter.reconnect()
        self.native.assert_not_called()

    def test_recycled_pid_during_read_does_not_authorize_the_successor(self):
        self.watch_owner()
        self.assertTrue(self.adapter.status()['connected'])
        async def delayed(*args, **kwargs):
            self.birth.return_value = time.time() - 1
            self.reply({'seq': 1, 'done': True, 'result': []})
        with patch.object(self.desktop, 'call', side_effect=delayed):
            with self.assertRaises(BridgeUnavailable):
                self.adapter.check_connection()
        self.assertFalse(self.adapter.status()['connected'])
        self.assertIsNone(self.adapter.setup_thread)
        self.native.assert_not_called()

    def test_absent_owner_fences_old_read_and_ambiguous_inventory_never_replays(self):
        self.watch_owner()
        self.inspect.return_value = {'running': False, 'mainPids': [], 'unknown': False}
        # The last signed heartbeat and the missing-owner observation may
        # share one wall-clock tick. It must not remain eligible for dispatch.
        now = time.time()
        with patch('time.time', return_value=now):
            self.reply({'seq': 0})
            self.assertTrue(self.desktop.connected)
            self.assertFalse(self.adapter.status()['connected'])
            self.assertFalse(self.desktop.connected)
        self.inspect.return_value = {'running': True, 'mainPids': [2, 3], 'unknown': True}
        with patch('time.time', return_value=now + 1):
            self.reply({'seq': 0})
            # Advance the real mailbox stamp as well as the simulated clock.
            # Consecutive same-sized writes can share an NTFS timestamp.
            os.utime(self.adapter.directory/'response.json', (now + 1, now + 1))
            self.assertTrue(self.desktop.connected)
            self.assertEqual(self.desktop.read()['timestamp'], now + 1)
            self.assertFalse(self.adapter.status()['connected'])
            self.assertEqual(self.inspect.call_count, 2)
        self.assertIsNone(self.adapter.setup_thread)
        self.native.assert_not_called()

    def test_new_owner_requires_one_signed_reply_and_never_takes_focus(self):
        self.watch_owner()
        self.reply({'timestamp': time.time() - 9})
        self.birth.return_value = time.time() - 1
        self.assertFalse(self.adapter.status()['connected'])
        self.reply({'seq': 0})
        self.assertFalse(self.adapter.status()['connected'])
        deadline = time.monotonic() + 1
        while time.monotonic() < deadline:
            packet = json.loads((self.adapter.directory/'request.json').read_text())
            request = json.loads(packet['payload'])
            if request['type'] == 'request':
                break
            time.sleep(.01)
        self.assertEqual(request.get('method'), 'mobileList')
        self.assertFalse(self.adapter.status()['connected'])
        self.reply({'seq': request['seq'], 'done': True, 'result': {}})
        self.adapter.setup_thread.join(2)
        self.assertTrue(self.adapter.status()['connected'])
        self.assertEqual(self.desktop.seq, 1)
        self.native.assert_not_called()

    def test_expired_heartbeat_same_process_and_manual_setup_cannot_trigger_automatic_ui(self):
        self.watch_owner()
        self.assertTrue(self.adapter.status()['connected'])
        self.reply({'timestamp': time.time() - 25})
        self.assertFalse(self.adapter.status()['connected'])
        self.reply({'seq': 0})
        self.adapter.connection_probe_failed = True
        with patch.object(self.adapter, 'setup_thread', threading.current_thread()):
            self.assertFalse(self.adapter.status()['connected'])
        self.adapter.cancel()
        self.assertFalse(self.adapter.status()['connected'])
        self.assertIsNone(self.adapter.setup_thread)
        self.native.assert_not_called()

    def test_same_pid_with_other_image_or_user_is_not_the_desktop_owner(self):
        from bridge.platforms.macos.desktop import process_started_at
        from bridge.platforms.macos import force_exit
        import os
        executable = Path(self.temp.name).resolve()/'Claude'
        with patch.object(force_exit, 'Native') as native, patch.object(os, 'getuid', create=True, return_value=6):
            info = dict(pid=42, uid=6, ruid=6, image=str(executable), zombie=False, started=(391, 500000))
            native.return_value.identity.return_value = info
            self.assertEqual(process_started_at(42, executable), 391.5)
            for key, mismatch in [('uid', 1), ('pid', 1), ('ruid', 1), ('image', '/foreign'), ('zombie', True)]:
                native.return_value.identity.return_value = {**info, key: mismatch}
                self.assertIsNone(process_started_at(42, executable))

    def test_current_connector_must_answer_a_real_signed_read(self):
        self.adapter.connection_probe_failed = True
        seen = []
        def respond():
            deadline = time.monotonic() + 2
            while time.monotonic() < deadline:
                packet = json.loads((self.adapter.directory/'request.json').read_text())
                request = json.loads(packet['payload'])
                if request['type'] == 'request':
                    seen.append(request)
                    self.reply({'seq': request['seq'], 'done': True, 'result': {'code': []}})
                    return
                time.sleep(.01)
        worker = threading.Thread(target=respond); worker.start()
        with patch('bridge.clients.claude.adapter.native_action') as native, patch.object(self.adapter, 'prepare') as prepare:
            self.adapter.check_connection()
        worker.join(3)
        self.assertEqual([(row['surface'], row['method'], row['args']) for row in seen], [('code', 'mobileList', [])])
        self.assertIs(self.adapter.desktop, self.desktop)
        self.assertTrue(self.adapter.status()['connected'])
        native.assert_not_called(); prepare.assert_not_called()

    def test_fresh_heartbeat_without_rpc_response_does_not_report_success(self):
        self.assertTrue(self.desktop.connected)
        generation = self.desktop.generation
        started = time.monotonic()
        with patch('bridge.clients.claude.adapter.native_action') as native, patch.object(self.adapter, 'prepare') as prepare:
            with self.assertRaisesRegex(BridgeUnavailable, '暂未响应'):
                self.adapter.check_connection()
        self.assertLess(time.monotonic() - started, 5.5)
        self.assertEqual(self.desktop.generation, generation)
        self.assertEqual(self.desktop.seq, 1)
        native.assert_not_called(); prepare.assert_not_called()

    def test_failed_probe_reaches_console_in_one_explicit_reconnect_despite_fresh_heartbeat(self):
        self.adapter.discovery = {'installed': True, 'automaticConnection': 'native-console',
                                  'executable': '/fixture/Claude', 'dataHome': '/fixture/profile'}
        with self.assertRaises(BridgeUnavailable):
            self.adapter.check_connection()
        # A renderer can continue heartbeats while its IPC reads are stuck.
        self.reply({'seq': 1})
        self.assertFalse(self.adapter.status()['connected'])
        generation, actions = self.desktop.generation, []
        requests = []
        def respond():
            deadline = time.monotonic() + 2
            while time.monotonic() < deadline:
                try:
                    packet = json.loads((self.adapter.directory/'request.json').read_text())
                except PermissionError:
                    # Windows can deny a read during the mailbox's atomic replace.
                    time.sleep(.01)
                    continue
                request = json.loads(packet['payload'])
                if request['type'] == 'request' and request['seq'] > 1:
                    requests.append(request)
                    self.reply({'seq': request['seq'], 'done': True, 'result': []})
                    return
                time.sleep(.01)
        worker = threading.Thread(target=respond); worker.start()
        def native(name, **kwargs):
            actions.append(name)
            if name == 'connect':
                self.assertIs(self.adapter.desktop, self.desktop)
                self.assertEqual(self.desktop.generation, generation)
                self.reply({'seq': 1})
                return {'setupState': 'submitted', 'submission': 'submitted', 'consoleCleanupPending': False}
            return {'setupState': 'connected' if name == 'close-devtools' else 'ready'}
        with patch('bridge.clients.claude.adapter.native_action', side_effect=native), \
             patch('bridge.clients.claude.adapter.running_app', return_value=42), \
             patch('bridge.clients.claude.adapter.claude_data_home', return_value='/fixture/profile'), \
             patch('bridge.clients.claude.adapter.developer_mode_enabled', return_value=True), \
             patch.object(self.adapter.setup_cancel, 'wait', return_value=False):
            self.adapter.connect(existing_only=True)
            self.adapter.setup_thread.join(timeout=2)
        worker.join(3)
        self.assertFalse(self.adapter.setup_thread.is_alive())
        self.assertEqual(actions.count('connect'), 1)
        self.assertEqual([(row['surface'], row['method'], row['args']) for row in requests], [('code', 'mobileList', [])])
        self.assertTrue(self.adapter.status()['connected'])

    def test_reconnect_heartbeat_cannot_clear_failed_probe_or_trigger_replay(self):
        self.adapter.discovery = {'installed': True, 'automaticConnection': 'native-console',
                                  'executable': '/fixture/Claude', 'dataHome': '/fixture/profile',
                                  'dataHomeExplicit': True}
        self.adapter.connection_probe_failed = True
        actions = []
        def native(name, **kwargs):
            actions.append(name)
            if name == 'check': return {'setupState': 'ready'}
            self.assertEqual(name, 'connect')
            self.reply({'seq': 0})  # Old renderer heartbeat, not a bootstrap or RPC receipt.
            return {'setupState': 'submitted'}
        call = self.desktop.call
        async def bounded_call(surface, method, *args, **kwargs):
            return await call(surface, method, *args, timeout=.03)
        with patch('bridge.clients.claude.adapter.native_action', side_effect=native), \
             patch('bridge.clients.claude.adapter.running_app', return_value=42), \
             patch('bridge.clients.claude.adapter.developer_mode_enabled', return_value=True), \
             patch.object(self.desktop, 'call', side_effect=bounded_call), \
             patch.object(self.adapter.setup_cancel, 'wait', return_value=False):
            self.adapter._connect_native(False, self.adapter.directory/'cancel', existing_only=True)
        self.assertEqual(actions, ['check', 'connect'])
        self.assertFalse(self.adapter.status()['connected'])
        self.assertTrue(self.adapter.connection_probe_failed)
        self.assertEqual(self.adapter.status()['setupState'], 'needs-retry')
        request = json.loads(json.loads((self.adapter.directory/'request.json').read_text())['payload'])
        self.assertEqual((request['seq'], request['surface'], request['method'], request['args']), (1, 'code', 'mobileList', []))

    def test_macos_only_explicit_initialization_selects_foreground_path(self):
        self.adapter.discovery = {'installed': True, 'automaticConnection': 'native-console',
                                  'executable': '/fixture/Claude', 'dataHome': '/fixture/profile'}
        self.adapter.connection_probe_failed = True
        for explicit in (False, True):
            with self.subTest(explicit=explicit), \
                 patch('bridge.clients.claude.adapter.sys.platform', 'darwin'), \
                 patch('bridge.clients.claude.adapter.threading.Thread') as thread:
                thread.return_value.is_alive.return_value = False
                if explicit: self.adapter.connect(existing_only=True)
                else: self.adapter.reconnect()
            self.assertEqual(thread.call_args.kwargs['target'], self.adapter._connect_native)
            self.assertEqual(thread.call_args.kwargs['kwargs'], {'existing_only': True, 'foreground': explicit})

    def test_macos_silent_reconnect_never_checks_permissions_or_opens_native_ui(self):
        self.adapter.discovery = {'installed': True, 'automaticConnection': 'native-console',
                                  'executable': '/fixture/Claude', 'dataHome': '/fixture/profile'}
        self.reply({'connected': False})
        generation = self.desktop.generation
        with patch('bridge.clients.claude.adapter.sys.platform', 'darwin'), \
             patch('bridge.clients.claude.adapter.native_action') as native, \
             patch('bridge.clients.claude.adapter.running_app') as running:
            self.adapter.reconnect()
            self.adapter.setup_thread.join(timeout=2)
        self.assertFalse(self.adapter.setup_thread.is_alive())
        self.assertEqual(self.adapter.status()['setupState'], 'needs-initialization')
        self.assertFalse(self.adapter.status()['connected'])
        self.assertEqual(self.desktop.generation, generation)
        native.assert_not_called(); running.assert_not_called()

    def test_macos_initial_auto_recovery_creates_mailbox_without_native_ui(self):
        directory = self.adapter.directory/'auto'
        directory.mkdir()
        (directory/'discovery.json').write_text(json.dumps({'installed': True,
            'automaticConnection': 'native-console', 'autoConnect': True,
            'executable': '/fixture/Claude', 'dataHome': '/fixture/profile'}))
        with patch('bridge.clients.claude.adapter.sys.platform', 'darwin'), \
             patch('bridge.clients.claude.adapter.native_action') as native, \
             patch('bridge.clients.claude.adapter.running_app') as running:
            adapter = Claude(directory)
            self.addCleanup(adapter.close)
            adapter.setup_thread.join(timeout=2)
        self.assertFalse(adapter.setup_thread.is_alive())
        self.assertTrue((directory/'connection.json').is_file())
        self.assertEqual(adapter.status()['setupState'], 'needs-initialization')
        native.assert_not_called(); running.assert_not_called()

    def test_macos_silent_recovery_requires_actual_rpc_after_failed_probe(self):
        self.adapter.discovery = {'installed': True, 'automaticConnection': 'native-console',
                                  'executable': '/fixture/Claude', 'dataHome': '/fixture/profile'}
        self.adapter.connection_probe_failed = True
        seen = []
        def respond():
            deadline = time.monotonic() + 2
            while time.monotonic() < deadline:
                request = json.loads(json.loads((self.adapter.directory/'request.json').read_text())['payload'])
                if request['type'] == 'request':
                    seen.append(request)
                    self.reply({'seq': request['seq'], 'done': True, 'result': []})
                    return
                time.sleep(.01)
        worker = threading.Thread(target=respond); worker.start()
        with patch('bridge.clients.claude.adapter.sys.platform', 'darwin'), \
             patch('bridge.clients.claude.adapter.native_action') as native, \
             patch('bridge.clients.claude.adapter.running_app') as running:
            self.adapter.reconnect()
            self.adapter.setup_thread.join(timeout=2)
        worker.join(3)
        self.assertFalse(self.adapter.setup_thread.is_alive())
        self.assertEqual([(row['surface'], row['method'], row['args']) for row in seen], [('code', 'mobileList', [])])
        self.assertTrue(self.adapter.status()['connected'])
        self.assertFalse(self.adapter.connection_probe_failed)
        native.assert_not_called(); running.assert_not_called()

    def test_macos_silent_heartbeat_cannot_clear_failed_rpc_or_inject_console(self):
        self.adapter.connection_probe_failed = True
        call = self.desktop.call
        async def bounded_call(surface, method, *args, **kwargs):
            return await call(surface, method, *args, timeout=.03)
        with patch('bridge.clients.claude.adapter.sys.platform', 'darwin'), \
             patch('bridge.clients.claude.adapter.native_action') as native, \
             patch('bridge.clients.claude.adapter.running_app') as running, \
             patch.object(self.desktop, 'call', side_effect=bounded_call):
            self.adapter._connect_native(False, self.adapter.directory/'cancel', existing_only=True, foreground=False)
        self.assertEqual(self.adapter.status()['setupState'], 'needs-initialization')
        self.assertFalse(self.adapter.status()['connected'])
        self.assertTrue(self.adapter.connection_probe_failed)
        self.assertEqual(self.desktop.seq, 1)
        native.assert_not_called(); running.assert_not_called()

    def test_macos_silent_reconnect_cannot_resume_from_a_pre_stop_heartbeat(self):
        self.adapter.discovery = {'installed': True, 'automaticConnection': 'native-console',
                                  'executable': '/fixture/Claude', 'dataHome': '/fixture/profile'}
        self.desktop.close()
        generation = self.desktop.generation
        with patch('bridge.clients.claude.adapter.sys.platform', 'darwin'), \
             patch('bridge.clients.claude.adapter.native_action') as native:
            self.adapter.reconnect()
            self.adapter.setup_thread.join(timeout=2)
        self.assertEqual(self.adapter.status()['setupState'], 'needs-initialization')
        self.assertFalse(self.adapter.status()['connected'])
        self.assertEqual(self.desktop.generation, generation)
        request = json.loads(json.loads((self.adapter.directory/'request.json').read_text())['payload'])
        self.assertEqual(request['type'], 'idle')
        native.assert_not_called()
        self.reply({'seq': 0})
        self.assertTrue(self.adapter.status()['connected'])

    def test_macos_silent_reconnect_keeps_unconfirmed_mutation_gate(self):
        self.desktop.unconfirmed_mutations.add(1)
        request = (self.adapter.directory/'request.json').read_bytes()
        with patch('bridge.clients.claude.adapter.sys.platform', 'darwin'), \
             patch('bridge.clients.claude.adapter.native_action') as native:
            with self.assertRaisesRegex(ValueError, '未确认的请求'):
                self.adapter.reconnect()
        self.assertEqual((self.adapter.directory/'request.json').read_bytes(), request)
        native.assert_not_called()

    def test_explicit_initialization_cannot_bypass_unconfirmed_mutation_gate(self):
        self.desktop.unconfirmed_mutations.add(1)
        request = (self.adapter.directory/'request.json').read_bytes()
        for platform in ('darwin', 'win32'):
            with self.subTest(platform=platform), \
                 patch('bridge.clients.claude.adapter.sys.platform', platform), \
                 patch('bridge.clients.claude.adapter.native_action') as native, \
                 patch.object(self.adapter, 'prepare') as prepare:
                with self.assertRaisesRegex(ValueError, '未确认的请求'):
                    self.adapter.connect()
                self.assertEqual((self.adapter.directory/'request.json').read_bytes(), request)
                native.assert_not_called(); prepare.assert_not_called()

    def test_mailbox_reset_preserves_unconfirmed_request_and_generation(self):
        self.desktop.unconfirmed_mutations.add(1)
        request = (self.adapter.directory/'request.json').read_bytes()
        generation = self.desktop.generation
        with self.assertRaisesRegex(ValueError, '未确认的请求'):
            self.adapter.prepare(reset=True)
        self.assertIs(self.adapter.desktop, self.desktop)
        self.assertEqual(self.desktop.generation, generation)
        self.assertFalse(self.desktop.stopped)
        self.assertEqual((self.adapter.directory/'request.json').read_bytes(), request)

    def test_recovery_read_probe_does_not_bypass_normal_calls_or_accept_cancelled_owner(self):
        self.adapter.reconnecting = True
        with self.assertRaisesRegex(BridgeUnavailable, '正在重新连接'):
            self.adapter.call('send')
        with self.assertRaisesRegex(BridgeUnavailable, '正在重新连接'):
            self.adapter.check_connection()
        self.assertEqual(self.desktop.seq, 0)
        for invalidate in ('cancel', 'owner'):
            with self.subTest(invalidate=invalidate):
                self.adapter.desktop = self.desktop
                self.adapter.setup_cancel.clear()
                async def invalidate_after_reply(*args, **kwargs):
                    if invalidate == 'cancel': self.adapter.setup_cancel.set()
                    else: self.adapter.desktop = None
                    return []
                with patch.object(self.desktop, 'call', side_effect=invalidate_after_reply):
                    with self.assertRaisesRegex(BridgeUnavailable, '暂未响应'):
                        self.adapter.check_connection(_reconnect_probe=True)
                self.assertTrue(self.adapter.connection_probe_failed)
        self.adapter.desktop = self.desktop
        self.adapter.setup_cancel.clear()
        self.adapter.reconnecting = False

    def test_busy_original_operation_is_neither_cancelled_nor_overwritten(self):
        async def occupy(): await self.desktop.lock.acquire()
        asyncio.run_coroutine_threadsafe(occupy(), self.adapter.loop).result(timeout=1)
        self.desktop.write({'type': 'request', 'generation': self.desktop.generation, 'seq': 7,
                            'surface': 'code', 'method': 'sendMessage', 'args': ['fixture'],
                            'expires': time.time() + 30})
        original = (self.adapter.directory/'request.json').read_bytes()
        try:
            with self.assertRaisesRegex(BridgeUnavailable, '暂未响应'):
                self.adapter.check_connection()
            self.assertTrue(self.desktop.lock.locked())
            self.assertEqual((self.adapter.directory/'request.json').read_bytes(), original)
            self.assertEqual(self.desktop.seq, 0)
        finally:
            self.adapter.loop.call_soon_threadsafe(self.desktop.lock.release)

    def test_probe_outer_timeout_keeps_mailbox_locked_until_slow_write_finishes(self):
        entered, release, written = threading.Event(), threading.Event(), threading.Event()
        write = self.desktop.write
        def slow_write(value):
            entered.set()
            release.wait(2)
            write(value)
            written.set()
        submit = asyncio.run_coroutine_threadsafe
        submitted = []
        def shortened(operation, loop):
            future = submit(operation, loop); original_result = future.result
            future.result = lambda timeout=None: original_result(timeout=.05 if timeout == 5 else timeout)
            submitted.append(future)
            return future
        with patch.object(self.desktop, 'write', side_effect=slow_write), \
             patch('bridge.clients.claude.adapter.asyncio.run_coroutine_threadsafe', side_effect=shortened):
            try:
                with self.assertRaisesRegex(BridgeUnavailable, '暂未响应'):
                    self.adapter.check_connection()
                self.assertTrue(entered.wait(1))
                self.assertFalse(submitted[0].done())
                self.assertIn(submitted[0], self.adapter.pending_calls)
                self.assertTrue(self.desktop.lock.locked())
                with self.assertRaisesRegex(ValueError, '未确认的请求'):
                    self.adapter.connect(existing_only=True)
            finally:
                release.set()
                self.assertTrue(written.wait(1))
                self.reply({'seq': 1, 'done': True, 'result': []})
                if not submitted[0].cancelled(): submitted[0].result(timeout=1)
        self.assertFalse(self.desktop.lock.locked())

    def test_inflight_dispatch_survives_outer_timeout_and_blocks_reconnect_between_rpcs(self):
        completed = threading.Event()
        async def dispatch(*args):
            while not completed.is_set(): await asyncio.sleep(.01)
            return {'status': 'accepted'}
        submit = asyncio.run_coroutine_threadsafe
        submitted = []
        def shortened(operation, loop):
            future = submit(operation, loop); original_result = future.result
            future.result = lambda timeout=None: original_result(timeout=.02 if timeout == 100 else timeout)
            submitted.append(future)
            return future
        with patch.object(self.adapter, 'dispatch', side_effect=dispatch), \
             patch('bridge.clients.claude.adapter.asyncio.run_coroutine_threadsafe', side_effect=shortened):
            with self.assertRaises(FutureTimeoutError): self.adapter.call('send')
        try:
            self.assertFalse(self.desktop.lock.locked(), 'Fixture is between RPCs')
            self.assertFalse(submitted[0].done())
            self.assertIn(submitted[0], self.adapter.pending_calls)
            with patch.object(self.adapter, 'prepare') as prepare, patch.object(self.desktop, 'close') as close:
                with self.assertRaisesRegex(ValueError, '未确认的请求'):
                    self.adapter.connect(existing_only=True)
            prepare.assert_not_called(); close.assert_not_called()
            self.assertFalse(submitted[0].cancelled())
        finally:
            completed.set(); submitted[0].result(timeout=1)

    def test_read_only_classification_covers_reads_and_access_lookup_only(self):
        from bridge.clients.claude.adapter import read_only_action
        for action in ('list', 'detail', 'catalog', 'projects', 'account',
                       'archive-state', 'record-location', 'image', 'watch-activity'):
            self.assertTrue(read_only_action(action, {}), action)
        self.assertTrue(read_only_action('access', {}))
        self.assertTrue(read_only_action('access', None))
        self.assertFalse(read_only_action('access', {'mode': 'plan'}))
        for action in ('send', 'stop', 'settings', 'respond', 'create', 'resume', 'fork',
                       'archive', 'rename', 'compact', 'work-mode', 'project-trust'):
            self.assertFalse(read_only_action(action, {}), action)

    def test_pending_read_only_call_is_cancelled_as_soon_as_desktop_disconnects(self):
        completed = threading.Event()
        async def dispatch(*args):
            while not completed.is_set(): await asyncio.sleep(.01)
        self.reply({'connected': False})
        future = self.adapter._submit_call(dispatch, read_only=True)
        try:
            self.adapter._assert_reconnect_idle()
            self.assertTrue(future.cancelled())
            self.assertEqual(self.adapter.pending_calls, set())
            self.assertEqual(self.adapter.pending_reads, set())
        finally:
            completed.set()

    def test_write_call_is_not_preempted_when_read_only_call_is_cancelled(self):
        completed = threading.Event()
        async def dispatch(*args):
            while not completed.is_set(): await asyncio.sleep(.01)
        self.reply({'connected': False})
        write = self.adapter._submit_call(dispatch)
        read = self.adapter._submit_call(dispatch, read_only=True)
        try:
            with self.assertRaisesRegex(ValueError, '未确认的请求'):
                self.adapter._assert_reconnect_idle()
            self.assertTrue(read.cancelled())
            self.assertFalse(write.cancelled())
            self.assertEqual(self.adapter.pending_calls, {write})
            self.assertEqual(self.adapter.pending_reads, set())
        finally:
            completed.set(); write.result(timeout=1)

    def test_cancelled_read_releases_mailbox_lock_before_reconnect(self):
        held = threading.Event()
        async def dispatch(*args):
            async with self.desktop.lock:
                held.set()
                await asyncio.sleep(30)
        self.reply({'connected': False})
        future = self.adapter._submit_call(dispatch, read_only=True)
        self.assertTrue(held.wait(2))
        self.assertTrue(self.desktop.lock.locked())
        started = time.monotonic()
        self.adapter._assert_reconnect_idle()
        self.assertLess(time.monotonic() - started, 1.0)
        self.assertTrue(future.cancelled())
        self.assertFalse(self.desktop.lock.locked())

    def test_cancelled_read_call_raises_retryable_error_to_its_caller(self):
        entered = threading.Event()
        async def dispatch(*args):
            entered.set()
            await asyncio.sleep(30)
        self.reply({'connected': False})
        failures = []
        def invoke():
            try:
                self.adapter.call('detail', 'claude-code:fixture', timeout=100)
            except Exception as exc:
                failures.append(exc)
        with patch.object(self.adapter, 'dispatch', side_effect=dispatch):
            worker = threading.Thread(target=invoke); worker.start()
            self.assertTrue(entered.wait(2))
            self.adapter._assert_reconnect_idle()
            worker.join(2)
        self.assertFalse(worker.is_alive())
        self.assertEqual(len(failures), 1)
        self.assertIsInstance(failures[0], BridgeUnavailable)
        self.assertIn('正在重新连接', str(failures[0]))

    def test_cancelled_desktop_listing_returns_retryable_error(self):
        entered = threading.Event()
        async def listing():
            entered.set()
            await asyncio.sleep(30)
        failures = []
        def invoke():
            try:
                self.adapter.desktop_listing()
            except Exception as exc:
                failures.append(exc)
        with patch.object(self.adapter, 'listing', side_effect=listing):
            worker = threading.Thread(target=invoke); worker.start()
            self.assertTrue(entered.wait(2))
            self.reply({'connected': False})
            self.adapter._assert_reconnect_idle()
            worker.join(2)
        self.assertFalse(worker.is_alive())
        self.assertEqual(len(failures), 1)
        self.assertIsInstance(failures[0], BridgeUnavailable)
        self.assertIn('正在重新连接', str(failures[0]))

    def test_outer_deadline_never_authorizes_a_pending_mutation_to_be_cancelled(self):
        completed = threading.Event()

        async def write(*args):
            while not completed.is_set():
                await asyncio.sleep(.01)

        try:
            with patch.object(self.adapter, 'dispatch', side_effect=write):
                with self.assertRaises(FutureTimeoutError):
                    self.adapter.call('send', timeout=.02)
            self.reply({'connected': False})
            pending, = self.adapter.pending_calls
            with self.assertRaisesRegex(ValueError, '未确认的请求'):
                self.adapter._assert_reconnect_idle()
            self.assertFalse(pending.cancelled())
            completed.set()
            pending.result(timeout=1)
            self.adapter._assert_reconnect_idle()
            self.assertFalse(self.adapter.pending_calls or self.adapter.pending_reads)
        finally:
            completed.set()

    def test_disconnected_held_mailbox_blocks_remote_connection_before_native_ui(self):
        self.reply({'connected': False})
        async def occupy(): await self.desktop.lock.acquire()
        asyncio.run_coroutine_threadsafe(occupy(), self.adapter.loop).result(timeout=1)
        try:
            with patch.object(self.adapter, 'prepare') as prepare, \
                 patch.object(self.desktop, 'close') as close, patch('bridge.clients.claude.adapter.native_action') as native:
                with self.assertRaisesRegex(ValueError, '未确认的请求'):
                    self.adapter.connect(existing_only=True)
            prepare.assert_not_called(); close.assert_not_called(); native.assert_not_called()
        finally: self.adapter.loop.call_soon_threadsafe(self.desktop.lock.release)

    @patch('bridge.clients.claude.adapter.sys.platform', 'darwin')
    def test_pending_rpc_is_rechecked_after_screen_saver_wait(self):
        self.reply({'connected': False})
        def action(name, **kwargs):
            if name == 'check': return {'setupState': 'needs-screen-saver', 'reason': 'screen saver'}
            self.assertEqual(name, 'wait-desktop')
            async def occupy(): await self.desktop.lock.acquire()
            asyncio.run_coroutine_threadsafe(occupy(), self.adapter.loop).result(timeout=1)
            return {'setupState': 'ready'}
        try:
            with patch('bridge.clients.claude.adapter.native_action', side_effect=action), \
                 patch('bridge.clients.claude.adapter.running_app') as running, \
                 patch.object(self.adapter, 'prepare') as prepare, \
                 patch.object(self.adapter.setup_cancel, 'wait', return_value=False):
                self.adapter._connect_native(False, self.adapter.directory/'cancel', existing_only=True)
            self.assertIn('未确认的请求', self.adapter.status()['reason'])
            running.assert_not_called(); prepare.assert_not_called()
        finally: self.adapter.loop.call_soon_threadsafe(self.desktop.lock.release)

    def test_failed_probe_cannot_treat_heartbeat_as_recovery_during_screen_saver_wait(self):
        self.adapter.connection_probe_failed = True
        def native(name, **kwargs):
            self.assertEqual(name, 'wait-desktop')
            self.assertFalse(kwargs['recovered']())
            return {'setupState': 'ready'}
        with patch('bridge.clients.claude.adapter.native_action', side_effect=native):
            self.assertTrue(self.adapter._await_desktop({'setupState': 'needs-screen-saver'}, self.adapter.setup_cancel))

    def test_unconfirmed_send_survives_failed_call_and_later_read_probe(self):
        self.reply({'surfaces': {'code': ['sendMessage', 'mobileList']}})
        future = asyncio.run_coroutine_threadsafe(self.desktop.call('code', 'sendMessage', 'fixture', timeout=.03), self.adapter.loop)
        with self.assertRaises(BridgeUnavailable): future.result(timeout=1)
        self.assertFalse(self.desktop.lock.locked())
        self.assertEqual(self.desktop.unconfirmed_mutations, {1})
        with self.assertRaisesRegex(ValueError, '未确认的请求'):
            self.adapter.connect(existing_only=True)
        # A later read success is not an acknowledgement of the timed-out send.
        self.reply({'seq': 2, 'done': True, 'result': []}); self.desktop.read()
        self.assertEqual(self.desktop.unconfirmed_mutations, {1})
        with self.assertRaisesRegex(ValueError, '未确认的请求'):
            self.adapter.connect(existing_only=True)
        self.reply({'seq': 1, 'done': True, 'result': True}); self.desktop.read()
        self.assertEqual(self.desktop.unconfirmed_mutations, set())

    def test_late_signed_ack_is_rechecked_when_file_size_and_timestamp_are_unchanged(self):
        import os
        response = self.adapter.directory/'response.json'
        stamp = 1_700_000_000_000_000_000
        self.desktop.unconfirmed_mutations.add(1)
        self.reply({'timestamp': 1_700_000_000, 'seq': 2, 'done': True, 'result': None})
        os.utime(response, ns=(stamp, stamp))
        before = response.stat()
        self.desktop.read()
        self.assertEqual(self.desktop.unconfirmed_mutations, {1})
        self.reply({'timestamp': 1_700_000_000, 'seq': 1, 'done': True, 'result': True})
        os.utime(response, ns=(stamp, stamp))
        self.assertEqual((response.stat().st_mtime_ns, response.stat().st_size),
                         (before.st_mtime_ns, before.st_size))
        with patch.object(self.desktop.lock, 'locked', return_value=True):
            self.assertEqual(self.desktop.read()['seq'], 2)
            self.assertEqual(self.desktop.unconfirmed_mutations, {1})
        self.assertFalse(self.desktop.lock.locked())
        self.assertEqual(self.desktop.read()['seq'], 1)
        self.assertEqual(self.desktop.unconfirmed_mutations, set())

    def test_remote_reinjection_preserves_owner_and_blocks_new_calls_until_finished(self):
        for stopped in (False, True):
            with self.subTest(stopped=stopped):
                self.adapter.discovery = {'installed': True, 'executable': '/fixture/Claude', 'dataHome': '/fixture/profile'}
                self.reply({'connected': False})
                generation = self.desktop.generation
                if stopped:
                    self.reply({'connected': True})
                    self.desktop.close()
                    self.assertFalse(self.desktop.connected, 'A fresh pre-stop heartbeat cannot undo local cancellation')
                actions = []
                def native(name, **kwargs):
                    actions.append(name)
                    if name == 'connect':
                        self.assertTrue(self.adapter.reconnecting)
                        with self.assertRaisesRegex(BridgeUnavailable, '正在重新连接'):
                            self.adapter.call('list')
                        self.assertIs(self.adapter.desktop, self.desktop)
                        self.assertEqual(self.desktop.generation, generation)
                        if stopped:
                            current = json.loads(json.loads((self.adapter.directory/'request.json').read_text())['payload'])
                            self.assertEqual(current['type'], 'idle')
                            self.assertFalse(self.desktop.stopped)
                        self.reply({'seq': 0, 'done': True, 'result': None})
                        return {'setupState': 'submitted'}
                    return {'setupState': 'connected' if name == 'close-devtools' else 'ready'}
                with patch('bridge.clients.claude.adapter.native_action', side_effect=native), \
                     patch('bridge.clients.claude.adapter.running_app', return_value=42), \
                     patch('bridge.clients.claude.adapter.claude_data_home', return_value='/fixture/profile'), \
                     patch('bridge.clients.claude.adapter.developer_mode_enabled', return_value=True), \
                     patch.object(self.desktop, 'close') as close, \
                     patch.object(self.adapter.setup_cancel, 'wait', return_value=False):
                    self.adapter._connect_native(False, self.adapter.directory/'cancel', existing_only=True)
                close.assert_not_called()
                self.assertIn('connect', actions, 'Resume must not accept a cached heartbeat and skip actual connection')
                self.assertFalse(self.adapter.reconnecting)
                self.assertTrue(self.adapter.status()['connected'])

    def test_signed_list_is_usable_while_native_console_cleanup_is_pending(self):
        for platform, existing_only in (('win32', False), ('darwin', True)):
            with self.subTest(platform=platform):
                self.adapter.discovery = {'installed': True, 'executable': '/fixture/Claude',
                                          'dataHome': '/fixture/profile'}
                self.reply({'connected': False})
                cleanup_started, release_cleanup = threading.Event(), threading.Event()
                failures = []

                def native(name, **kwargs):
                    if name == 'connect':
                        self.desktop = self.adapter.desktop
                        self.reply({'seq': 0, 'done': True, 'result': None})
                        return {'setupState': 'submitted'}
                    if name == 'close-devtools':
                        cleanup_started.set()
                        release_cleanup.wait(2)
                        return {'setupState': 'connected'}
                    return {'setupState': 'ready'}

                def connect():
                    try:
                        self.adapter._connect_native(False, self.adapter.directory/'cancel', existing_only=existing_only)
                    except Exception as exc:
                        failures.append(exc)

                def answer_list():
                    deadline = time.monotonic() + 2
                    while time.monotonic() < deadline:
                        request = self.desktop._request_packet()
                        if request.get('type') == 'request':
                            self.reply({'seq': request['seq'], 'done': True,
                                        'result': {'code': []}})
                            return
                        time.sleep(.01)

                with patch('bridge.clients.claude.adapter.sys.platform', platform), \
                     patch('bridge.clients.claude.adapter.native_action', side_effect=native), \
                     patch('bridge.clients.claude.adapter.running_app', return_value=42), \
                     patch('bridge.clients.claude.adapter.claude_data_home', return_value='/fixture/profile'), \
                     patch('bridge.clients.claude.adapter.developer_mode_enabled', return_value=True), \
                     patch.object(self.adapter.cli, 'status', return_value={'cliAvailable': False}), \
                     patch.object(self.adapter.setup_cancel, 'wait', return_value=False):
                    worker = threading.Thread(target=connect)
                    worker.start()
                    try:
                        self.assertTrue(cleanup_started.wait(2))
                        self.assertTrue(self.adapter.status()['connected'])
                        self.assertTrue(self.adapter.status()['consoleCleanupPending'])
                        self.assertFalse(self.adapter.reconnecting)
                        responder = threading.Thread(target=answer_list)
                        responder.start()
                        try:
                            self.assertEqual(self.adapter.desktop_listing()['sessions'], [])
                        finally:
                            responder.join(2)
                    finally:
                        release_cleanup.set()
                        worker.join(2)
                self.assertFalse(worker.is_alive())
                self.assertEqual(failures, [])
                self.assertFalse(self.adapter.status()['consoleCleanupPending'])
