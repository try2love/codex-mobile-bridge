import tempfile
import threading
import unittest
from pathlib import Path
from unittest.mock import Mock, patch

from bridge.clients.codex.app_server import AppServerReadTimeout, AppServerUnavailable, AppServerUnknownResult
from bridge.clients.codex.cli_session import CliSessions
from test_codex_app_server import FixtureProcess


class CliProxyRecoveryTests(unittest.TestCase):
    def setUp(self):
        self.temp = tempfile.TemporaryDirectory(dir=Path(__file__).resolve().parents[1] / '.tmp')
        self.processes = []
        self.disconnects = []
        def factory(*args, **kwargs):
            process = FixtureProcess(*args, **kwargs)
            def thread(params):
                return {'id': params['threadId'], 'cwd': '/project', 'modelProvider': 'original',
                        'path': '/fixture/.codex/sessions/record.jsonl',
                        'status': {'type': 'idle'}, 'turns': []}
            process.results.update({
                'thread/read': lambda params: {'thread': thread(params)},
                'thread/resume': lambda params: {'thread': thread(params), 'cwd': '/project', 'modelProvider': 'original'},
                'thread/goal/get': {'goal': None}})
            self.processes.append(process)
            return process
        self.sessions = CliSessions(Path(self.temp.name), lambda *_: None,
                                    lambda *_: self.disconnects.append(True), alias='fixture', process_factory=factory)
        self.sessions.lifecycle = None
        self.sessions._start_daemon = Mock(side_effect=AssertionError('must not restart daemon'))
        self.client = self.sessions.client
        self.sessions._runtime_home(self.client.connect())
        self.processes[0].drop.add('thread/loaded/list')
        request = self.client.request
        def bounded(method, params=None, **kwargs):
            # Only deliberately dropped replies need an accelerated timeout.
            # Healthy fixture threads must not depend on 100 ms scheduling.
            if self.client.process and method in self.client.process.drop:
                kwargs['timeout'] = .1
            return request(method, params, **kwargs)
        self.bounded = patch.object(self.client, 'request', side_effect=bounded)
        self.bounded.start()

    def tearDown(self):
        self.bounded.stop()
        self.client.close()
        self.temp.cleanup()

    def loaded_join(self):
        self.sessions.store.cli_identity = Mock(return_value={
            'id': 'thread-a', 'origin': 'cli', 'originator': 'Codex Desktop', 'thread_source': 'cli',
            'source': 'vscode', 'home': '/fixture/.codex', 'rollout_path': '/fixture/.codex/sessions/record.jsonl',
            'cwd': '/project', 'model_provider': 'original'})
        return self.sessions.attach('thread-a', explicit=True, loaded_guard=lambda: None)

    def test_list_selection_recovers_stalled_probe_and_checks_loading_again_before_single_join(self):
        state = self.loaded_join()
        self.assertEqual(state['id'], 'thread-a')
        self.assertEqual(len(self.processes), 2)
        self.assertTrue(self.processes[0].ended)
        methods = [m['method'] for m in self.processes[1].seen]
        self.assertEqual(methods.count('thread/resume'), 1)
        self.assertGreaterEqual(methods[:methods.index('thread/resume')].count('thread/loaded/list'), 2)
        self.sessions.store.cli_identity.assert_called_once_with('thread-a')
        self.sessions._start_daemon.assert_not_called()

    def test_idle_release_only_detaches_the_verified_subscription(self):
        process = self.processes[0]
        process.drop.clear()
        self.loaded_join()
        process.results['thread/unsubscribe'] = {'status': 'unsubscribed'}
        process.results['thread/backgroundTerminals/list'] = {'data': [{'id': 'busy'}]}
        self.assertFalse(self.sessions.release_idle('thread-a', lambda: True))
        process.results['thread/backgroundTerminals/list'] = {'data': []}
        self.assertFalse(self.sessions.release_idle('thread-a', lambda: False))
        self.assertIn('thread-a', self.sessions.joined)
        self.assertTrue(self.sessions.release_idle('thread-a', lambda: True))
        self.assertNotIn('thread-a', self.sessions.joined)
        self.assertIs(self.client.process, process)
        methods = [m['method'] for m in process.seen]
        self.assertEqual(methods.count('thread/unsubscribe'), 1)
        self.assertNotIn('turn/interrupt', methods)
        self.assertFalse(self.disconnects)

    def test_lost_unsubscribe_ack_does_not_replay_or_reuse_a_writer(self):
        process = self.processes[0]
        process.drop.clear()
        self.loaded_join()
        process.results['thread/backgroundTerminals/list'] = {'data': []}
        process.drop.add('thread/unsubscribe')
        with self.assertRaises(AppServerUnknownResult):
            self.sessions.release_idle('thread-a', lambda: True)
        self.assertFalse(self.sessions.release_idle('thread-a', lambda: True))
        with self.assertRaises(AppServerUnavailable):
            self.loaded_join()
        self.assertEqual(sum(m['method'] == 'thread/unsubscribe' for m in process.seen), 1)

    def test_turn_starting_during_idle_audit_prevents_unsubscribe(self):
        process = self.processes[0]
        process.drop.clear()
        self.loaded_join()
        def busy(_):
            process.results['thread/read'] = {'thread': {'id': 'thread-a', 'status': {'type': 'active'}}}
            return {'data': []}
        process.results['thread/backgroundTerminals/list'] = busy
        self.assertFalse(self.sessions.release_idle('thread-a', lambda: True))
        self.assertIn('thread-a', self.sessions.joined)
        self.assertNotIn('thread/unsubscribe', [m['method'] for m in process.seen])

    def test_connection_stays_warm_for_sibling_then_expires_when_unused(self):
        process = self.processes[0]
        process.drop.clear()
        self.loaded_join()
        count = len(process.seen)
        self.loaded_join()
        self.assertEqual(len(process.seen), count)
        self.assertFalse(self.sessions.retire_idle_proxy(1))
        self.sessions._invalidate('thread-a', process)
        self.assertFalse(self.sessions.retire_idle_proxy(2))
        self.assertFalse(self.sessions.retire_idle_proxy(601))
        self.assertTrue(self.sessions.retire_idle_proxy(603))
        self.assertTrue(process.ended)
        self.sessions._start_daemon.assert_not_called()

    def test_list_selection_never_cold_resumes_when_new_proxy_lacks_thread(self):
        factory = self.client.process_factory
        def unloaded(*args, **kwargs):
            process = factory(*args, **kwargs)
            process.results['thread/loaded/list'] = {'data': []}
            return process
        self.client.process_factory = unloaded
        self.assertIsNone(self.loaded_join())
        self.assertEqual(len(self.processes), 2)
        self.assertFalse(any(m['method'] == 'thread/resume' for p in self.processes for m in p.seen))
        self.sessions._start_daemon.assert_not_called()

    def test_neither_automatic_nor_manual_join_recycles_a_busy_proxy(self):
        process = self.client.process
        for protected in (self.sessions.joined, self.client.pending):
            with self.subTest(protected=type(protected).__name__), patch.dict(protected, {'other': process}):
                with self.assertRaises(AppServerReadTimeout):
                    self.loaded_join()
                with self.assertRaises(AppServerReadTimeout):
                    self.sessions.attach('thread-a', explicit=True)
                self.assertIs(self.client.process, process)
                self.assertFalse(process.ended)
        self.assertEqual(self.disconnects, [])

    def test_list_selection_never_replays_a_lost_resume(self):
        self.processes[0].drop = {'thread/resume'}
        with self.assertRaises(AppServerUnknownResult):
            self.loaded_join()
        self.assertEqual(len(self.processes), 1)
        self.assertEqual(sum(m['method']=='thread/resume' for m in self.processes[0].seen), 1)
        self.assertTrue(self.sessions.metadata['thread-a']['cleanupOnly'])

    def test_resume_replaces_only_stalled_proxy_and_retains_native_identity(self):
        state = self.sessions.attach('thread-a', explicit=True)
        self.assertEqual((state['id'], state['modelProvider']), ('thread-a', 'original'))
        self.assertEqual(len(self.processes), 2)
        self.assertTrue(self.processes[0].ended)
        self.assertEqual(self.disconnects, [True])
        methods = [m['method'] for p in self.processes for m in p.seen]
        self.assertEqual(methods.count('thread/resume'), 1)
        self.assertNotIn('turn/start', methods)
        self.sessions._start_daemon.assert_not_called()

    def test_changed_runtime_home_is_rejected_before_resume(self):
        factory = self.client.process_factory
        def changed(*args, **kwargs):
            process = factory(*args, **kwargs)
            process.results['initialize'] = {'codexHome': '/other/.codex'}
            return process
        self.client.process_factory = changed
        with self.assertRaisesRegex(AppServerUnavailable, 'another home'):
            self.sessions.attach('thread-a', explicit=True)
        self.assertFalse(any(m['method'] == 'thread/resume' for p in self.processes for m in p.seen))
        self.assertEqual(str(self.sessions.remote_home), '/fixture/.codex')

    def test_second_timeout_stops_without_resume_or_daemon_start(self):
        factory = self.client.process_factory
        def stalled(*args, **kwargs):
            process = factory(*args, **kwargs)
            process.drop.add('thread/loaded/list')
            return process
        self.client.process_factory = stalled
        with self.assertRaises(AppServerReadTimeout):
            self.sessions.attach('thread-a', explicit=True)
        self.assertEqual(len(self.processes), 2)
        self.assertFalse(any(m['method'] == 'thread/resume' for p in self.processes for m in p.seen))
        self.sessions._start_daemon.assert_not_called()

    def test_old_cleanup_finishes_before_concurrent_new_join(self):
        attempted, connected = threading.Event(), threading.Event()
        errors, competitors = [], []
        original_connect, original_disconnect = self.client.connect, self.sessions._disconnect
        def connect(*args, **kwargs):
            if threading.current_thread().name == 'second-join':
                attempted.set()
                result = original_connect(*args, **kwargs)
                connected.set()
                return result
            return original_connect(*args, **kwargs)
        def join():
            try:
                self.sessions.attach('thread-b', explicit=True)
            except Exception as error:
                errors.append(error)
        def disconnect():
            worker = threading.Thread(target=join, name='second-join', daemon=True)
            competitors.append(worker)
            worker.start()
            self.assertTrue(attempted.wait(2))
            self.assertFalse(connected.is_set())
            original_disconnect()
        with patch.object(self.client, 'connect', side_effect=connect), patch.object(self.sessions, '_disconnect', side_effect=disconnect):
            self.sessions.attach('thread-a', explicit=True)
            for worker in competitors:
                worker.join(2)
                self.assertFalse(worker.is_alive())
        self.assertEqual(errors, [])
        self.assertEqual(set(self.sessions.joined), {'thread-a', 'thread-b'})
        self.assertTrue(all(p is self.client.process for p in self.sessions.joined.values()))
        self.assertEqual(len(self.processes), 2)
