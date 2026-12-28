"""Claude restart recovery uses only injected inspection, native helpers and mocks."""
import copy
import json
import unittest

import test_client_lifecycle as lifecycle


class ClaudeRecovery(unittest.TestCase):
    def setUp(self):
        fixture = lifecycle.ClientLifecycleTests()
        fixture.setUp()
        self.addCleanup(fixture.doCleanups)
        self.fixture, self.manager, self.claude = fixture, fixture.manager, fixture.claude
        self.manager.config['enabled']['claude'] = True
        self.claude.directory = fixture.root/'claude-recovery'
        self.claude.directory.mkdir()
        (self.claude.directory/'connection.json').write_text('{"token":"fixture"}')
        self.claude.discovery = {'installed': True, 'automaticConnection': 'native-console', 'autoConnect': True}
        self.claude.setup_thread = None
        self.claude.reconnecting = False
        self.claude.status.return_value = {'connected': False, 'setupState': 'needs-initialization'}
        self.marker = self.manager.directory/'claude'/'recovery.json'
        self.marker.parent.mkdir(parents=True, exist_ok=True)

    def write_marker(self, pid):
        self.marker.write_text(json.dumps({'pid': pid, 'connectedAt': 1.0}))

    def tick(self, now, pids, *, frontmost='com.anthropic.claudefordesktop', setup='ready', unknown=False):
        observed = {'running': bool(pids), 'pids': list(pids), 'mainPids': list(pids), 'unknown': unknown}
        native = lambda action: {'setupState': setup}
        self.manager._claude_recovery_tick(now, inspect=lambda _: copy.deepcopy(observed),
                                           native=native, frontmost=lambda: frontmost)

    def test_restarted_pid_is_invalidated_then_auto_connects_at_most_three_times(self):
        self.claude.status.return_value = {'connected': True}
        self.write_marker(11)
        self.tick(0, [22])
        self.claude.mark_disconnected.assert_called_once_with()
        self.claude.connect.assert_not_called()
        self.assertFalse(json.loads((self.manager.directory.parent/'client-status-event.json').read_text()) is None)
        self.assertIsNone(self.manager.client_cache)

        self.claude.status.return_value = {'connected': False}
        self.tick(4.9, [22])
        self.claude.connect.assert_not_called()
        self.tick(5, [22])
        self.assertEqual(self.claude.connect.call_count, 1)
        self.tick(6.9, [22])
        self.assertEqual(self.claude.connect.call_count, 1)
        self.tick(7, [22])
        self.tick(9, [22])
        self.assertEqual(self.claude.connect.call_count, 3)
        self.tick(12, [22])
        self.tick(20, [22])
        self.assertEqual(self.claude.connect.call_count, 3)

    def test_successful_auto_connect_records_new_pid_and_stays_connected(self):
        self.claude.status.return_value = {'connected': True}
        self.write_marker(11)
        self.tick(0, [22])
        self.claude.mark_disconnected.reset_mock()
        self.claude.status.return_value = {'connected': False}
        self.claude.connect.side_effect = lambda: self.claude.status.return_value.update(connected=True)
        self.tick(5, [22])
        self.assertEqual(self.claude.connect.call_count, 1)
        self.assertEqual(json.loads(self.marker.read_text())['pid'], 22)
        self.tick(6, [22])
        self.claude.mark_disconnected.assert_not_called()
        self.assertEqual(self.claude.connect.call_count, 1)

    def test_async_connector_that_finishes_after_attempt_is_accepted_not_invalidated_again(self):
        self.claude.status.return_value = {'connected': True}
        self.write_marker(11)
        self.tick(0, [22])
        self.claude.mark_disconnected.reset_mock()
        self.claude.status.return_value = {'connected': False}
        self.tick(5, [22])
        self.assertEqual(self.claude.connect.call_count, 1)
        self.assertEqual(json.loads(self.marker.read_text())['pid'], 11)
        # The connector signs in later, after connect() already returned.
        self.claude.status.return_value = {'connected': True}
        self.tick(7, [22])
        self.claude.mark_disconnected.assert_not_called()
        self.assertEqual(json.loads(self.marker.read_text())['pid'], 22)
        self.tick(8, [22])
        self.claude.mark_disconnected.assert_not_called()
        self.assertEqual(self.claude.connect.call_count, 1)

    def test_guards_skip_attempts_when_another_app_is_frontmost_or_helper_is_not_ready(self):
        self.write_marker(11)
        self.tick(0, [22])
        self.claude.connect.reset_mock()
        self.tick(6, [22], frontmost='com.apple.finder')
        self.tick(7, [22], setup='needs-permission')
        self.claude.connect.assert_not_called()
        self.tick(8, [22])
        self.assertEqual(self.claude.connect.call_count, 1)

    def test_new_main_pid_resets_the_attempt_budget(self):
        self.write_marker(11)
        self.tick(0, [22])
        for now in (6, 8, 10):
            self.tick(now, [22])
        self.assertEqual(self.claude.connect.call_count, 3)
        self.tick(11, [33])
        self.assertEqual(self.claude.connect.call_count, 4)
        self.tick(12, [33])
        self.assertEqual(self.claude.connect.call_count, 4)

    def test_recovery_requires_enabled_native_setup_and_a_running_single_process(self):
        self.write_marker(11)
        self.claude.discovery['autoConnect'] = False
        self.tick(0, [22]); self.tick(6, [22])
        self.claude.connect.assert_not_called()
        self.claude.discovery['autoConnect'] = True
        self.manager.config['enabled']['claude'] = False
        self.tick(7, [22])
        self.claude.connect.assert_not_called()
        self.manager.config['enabled']['claude'] = True
        self.tick(8, [22, 33])
        self.claude.connect.assert_not_called()
        self.tick(9, [], unknown=True)
        self.claude.connect.assert_not_called()
        self.tick(10, [22])
        self.assertEqual(self.claude.connect.call_count, 1)

    def test_connected_pid_is_recorded_as_the_marker(self):
        self.claude.status.return_value = {'connected': True}
        self.tick(0, [22])
        self.tick(1, [22])
        self.assertEqual(json.loads(self.marker.read_text())['pid'], 22)
        self.claude.connect.assert_not_called()

    def test_heartbeat_loss_after_connected_marks_disconnected_and_starts_recovery(self):
        self.claude.status.return_value = {'connected': True}
        self.tick(0, [22])
        self.tick(1, [22])
        self.claude.mark_disconnected.reset_mock()
        self.claude.status.return_value = {'connected': False}
        self.tick(6, [22])
        self.claude.mark_disconnected.assert_called_once_with()
        self.assertEqual(self.claude.connect.call_count, 1)
        self.tick(7, [22])
        self.assertEqual(self.claude.connect.call_count, 1)

    def test_explicit_initialize_refreshes_liveness_before_connect_inside_heartbeat_window(self):
        self.claude.status.return_value = {'connected': True}
        self.write_marker(11)
        previous = self.fixture.inspect.side_effect
        self.fixture.inspect.side_effect = lambda descriptor: (
            {'running': True, 'pids': [22, 23], 'mainPids': [22], 'runtimePids': [23], 'unknown': False}
            if descriptor['id'] == 'claude' else previous(descriptor))
        calls = []
        self.claude.mark_disconnected.side_effect = lambda: calls.append('invalidate')
        self.claude.connect.side_effect = lambda: calls.append('connect')
        self.manager.toggle_client({'provider': 'claude', 'enabled': True, 'initializeDesktop': True})
        self.assertEqual(calls, ['invalidate', 'connect'])
        event = json.loads((self.manager.directory.parent/'client-status-event.json').read_text())
        self.assertTrue(event['revision'])

    def test_liveness_refresh_ignores_same_pid_unknown_or_missing_marker(self):
        self.claude.status.return_value = {'connected': True}
        self.write_marker(11)
        previous = self.fixture.inspect.side_effect
        state = {'mainPids': [11], 'unknown': False}
        self.fixture.inspect.side_effect = lambda descriptor: (
            {'running': True, 'pids': [11], 'mainPids': list(state['mainPids']), 'unknown': state['unknown']}
            if descriptor['id'] == 'claude' else previous(descriptor))
        self.assertFalse(self.manager._claude_refresh_liveness())
        state['mainPids'] = [22]
        state['unknown'] = True
        self.assertFalse(self.manager._claude_refresh_liveness())
        state.update(mainPids=[22, 33], unknown=False)
        self.assertFalse(self.manager._claude_refresh_liveness())
        state.update(mainPids=[22])
        self.marker.unlink()
        self.assertFalse(self.manager._claude_refresh_liveness())
        self.write_marker(11)
        self.assertTrue(self.manager._claude_refresh_liveness())
        self.claude.mark_disconnected.assert_called_once_with()


if __name__ == '__main__':
    unittest.main()
