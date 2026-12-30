"""Native hints, file events, shared observers and lost-event fallback."""
import os
from pathlib import Path
import sys
import tempfile
import threading
import time
from types import SimpleNamespace
import unittest
from unittest.mock import Mock, patch

from bridge.clients.deepseek.adapter import DeepSeek
from bridge.clients.errors import BridgeUnavailable
from bridge.api.update_sources import source_for
from bridge.clients.manager import ClientAdapters, DesktopSessions
from bridge.features.network.updates import Source
from bridge.features.sessions.changes import SessionEvents, activity_changed
from bridge.features.sessions.sync import wait_for_watch


class SessionEventTests(unittest.TestCase):
    def setUp(self):
        area = tempfile.TemporaryDirectory(dir='.tmp')
        self.addCleanup(area.cleanup)
        self.path = Path(area.name).resolve()/'events.jsonl'
        self.path.write_text('first')
        self.events = SessionEvents()
        self.adapter = SimpleNamespace(record_path=lambda _: str(self.path), session_events=self.events)
        self.manager = SimpleNamespace(read_lock=threading.Lock(), binding_epochs={'claude': 1},
                                       require_enabled=Mock(), call=Mock(), adapters={'claude': self.adapter})

    def source(self):
        probe, wait, delay = DesktopSessions.sync_watch_source(self.manager, 'claude', 'one')
        self.addCleanup(wait.close)
        return probe, wait, delay

    def test_first_foreground_subscription_activates_its_deferred_entry_only_once(self):
        manager = self.manager
        manager.adapters = ClientAdapters()
        factory = Mock(return_value=self.adapter)
        manager.adapters.defer('claude', factory)
        manager.adapters.defer('deepseek', Mock(side_effect=AssertionError('wrong provider')))
        manager.sync_watch_source = lambda *args: DesktopSessions.sync_watch_source(manager, *args)
        manager.history_sync = Mock(side_effect=AssertionError('unexpected history poll'))
        server = SimpleNamespace(desktop_sessions=SimpleNamespace(resolve_instance=Mock(return_value=manager)))
        spec = {'kind': 'session', 'provider': 'claude', 'entry': 'claude:isolated', 'id': 'one', 'host': 'local'}
        for _ in range(2):
            probe, wait, _ = source_for(server, spec, 'login')
            self.addCleanup(wait.close)
            initial = probe()
            self.events.publish('one')
            self.assertNotEqual(initial, probe())
            wait.close()
            self.assertFalse(self.events.listeners)
        factory.assert_called_once_with()
        manager.history_sync.assert_not_called()
        manager.call.assert_not_called()

    def test_deferred_entry_cannot_bind_if_disabled_or_changed_during_activation(self):
        def changed():
            self.manager.binding_epochs['claude'] += 1
            return self.adapter

        self.manager.adapters = ClientAdapters()
        factory = Mock(side_effect=changed)
        self.manager.adapters.defer('claude', factory)
        self.manager.require_enabled.side_effect = ValueError('disabled')
        with self.assertRaises(ValueError):
            DesktopSessions.sync_watch_source(self.manager, 'claude', 'one')
        factory.assert_not_called()
        self.manager.require_enabled.side_effect = None
        with self.assertRaises(ValueError):
            DesktopSessions.sync_watch_source(self.manager, 'claude', 'one')
        self.assertFalse(self.events.listeners)

    def test_unbound_renderer_keeps_one_legacy_probe_per_interval(self):
        manager = self.manager
        manager.adapters = ClientAdapters()
        manager.adapters.defer('claude', lambda: SimpleNamespace(record_path=lambda sid: None))
        manager.sync_watch_source = lambda *args: DesktopSessions.sync_watch_source(manager, *args)
        manager.history_sync = Mock(return_value={'version': 'fallback'})
        spec = {'kind': 'session', 'provider': 'claude', 'entry': '', 'id': 'one', 'host': 'local'}
        probe, wait, delay = source_for(SimpleNamespace(desktop_sessions=manager), spec, 'login')
        self.assertIsNone(wait)
        self.assertEqual(delay, 3)
        manager.history_sync.assert_not_called()
        self.assertEqual(probe(), 'fallback')
        manager.history_sync.assert_called_once_with('claude', 'one', 'watch', {})

    def test_native_wake_without_file_write_preserves_session_and_binding_scope(self):
        probe, wait, _ = self.source()
        initial = probe()
        self.events.publish('other')
        self.assertEqual(probe(), initial)
        self.events.publish('one')
        then = time.monotonic()
        wait(initial, 3)
        self.assertLess(time.monotonic()-then, .5)
        self.assertNotEqual(probe(), initial)
        self.manager.call.assert_not_called()
        self.manager.binding_epochs['claude'] += 1
        with self.assertRaises(ValueError):
            probe()
        wait.close()
        self.events.publish('one')
        self.assertFalse(self.events.listeners)

    def test_activity_recheck_accepts_legacy_flags_without_repeated_wakes(self):
        active = ('active', ('one',))
        self.assertFalse(activity_changed(active, {'status': 'active', 'requests': True}))
        self.assertTrue(activity_changed(active, {'status': 'active', 'requests': False}))
        self.assertTrue(activity_changed(active, {'status': 'active', 'requests': ('two',)}))

    def test_harness_idle_event_gap_does_not_hide_changes_to_its_own_record(self):
        # Older plugins wake for turn/end, but not for a standalone todo/write.
        cursor = 'first'
        calls = []

        def read(action, sid=None, options=None):
            calls.append(action)
            if action == 'status':
                return {'sessionEvents': True, 'recordLocation': True}
            self.assertEqual(sid, 'one')
            if action == 'record-location':
                return {'path': str(self.path)}
            self.assertEqual(action, 'watch-session')
            return {'cursor': cursor}

        adapter = DeepSeek(self.path.parent, self.path.parent)
        adapter.call = read
        self.manager.adapters = {'deepseek': adapter}
        self.manager.binding_epochs = {'deepseek': 1}
        probe, wait, _ = DesktopSessions.sync_watch_source(self.manager, 'deepseek', 'one')
        before = probe()
        wait(before, .01)
        self.assertEqual(before, probe())
        with self.path.open('a') as record:
            record.write('{"type":"todo/write"}\n')
        wait(before, .01)
        updated = probe()
        self.assertNotEqual(before, updated)
        cursor = 'second'
        wait(updated, .01)
        self.assertNotEqual(updated, probe())
        self.assertEqual(calls.count('status'), 1)
        self.assertEqual(calls.count('record-location'), 1)
        self.assertEqual(calls.count('watch-session'), 4)
        self.manager.call.assert_not_called()
        self.manager.binding_epochs['deepseek'] += 1
        with self.assertRaises(ValueError):
            probe()

    def test_native_hint_uses_shared_fallback_only_without_transcript_events_or_a_record(self):
        adapter = DeepSeek(self.path.parent, self.path.parent)
        status = {'sessionEvents': True}
        adapter.call = lambda action, *args: status if action == 'status' else {'cursor': 'idle'}
        self.manager.adapters = {'deepseek': adapter}
        self.manager.binding_epochs = {'deepseek': 1}
        digest = self.manager.history_sync = Mock(side_effect=[{'version': 'first'}, {'version': 'todo'}])
        probe, wait, _ = DesktopSessions.sync_watch_source(self.manager, 'deepseek', 'one')
        old = probe()
        wait(old, .01)
        self.assertNotEqual(probe(), old)
        digest.assert_called_with('deepseek', 'one', 'watch', {})
        status['transcriptEvents'] = True
        probe, wait, _ = DesktopSessions.sync_watch_source(self.manager, 'deepseek', 'one')
        before = probe()
        wait(before, .01)
        self.assertEqual(probe(), before)
        self.assertEqual(digest.call_count, 2)

    def test_harness_record_unavailable_preserves_native_wait(self):
        adapter = DeepSeek(self.path.parent, self.path.parent)
        cursor = 'first'
        lookups = Mock(side_effect=[BridgeUnavailable('not yet persisted'), {'path': str(self.path)}])

        def read(action, sid=None, options=None):
            if action == 'status':
                return {'sessionEvents': True, 'recordLocation': True}
            if action == 'record-location':
                return lookups(sid)
            self.assertEqual(action, 'watch-session')
            return {'cursor': cursor}

        adapter.call = read
        self.manager.adapters = {'deepseek': adapter}
        self.manager.binding_epochs = {'deepseek': 1}
        with patch('bridge.clients.deepseek.adapter.time.monotonic', return_value=10) as now:
            probe, wait, _ = DesktopSessions.sync_watch_source(self.manager, 'deepseek', 'one')
            before = probe()
            cursor = 'second'
            wait(before, .01)
            self.assertNotEqual(before, probe())
            lookups.assert_called_once_with('one')
            now.return_value += 3
            wait(probe(), 3)
            persisted = probe()
            self.path.write_text('changed after persistence')
            self.assertNotEqual(persisted, probe())
            self.assertEqual(lookups.call_count, 2)
        self.manager.call.assert_not_called()

    def test_managed_remote_cli_wait_does_not_resolve_local_paths(self):
        from bridge.clients.claude.adapter import Claude

        adapter = Claude.__new__(Claude)
        adapter.remote_cli = SimpleNamespace(lock=threading.Lock(), owned={'one': object()},
                                             session_events=self.events)
        adapter.record_path = Mock(side_effect=AssertionError('remote path'))
        self.manager.adapters['claude'] = adapter
        with patch('bridge.features.sessions.changes.file_events', side_effect=OSError):
            probe, wait, _ = self.source()
        initial = probe()
        self.events.publish('one')
        wait(initial, .1)
        after = probe()
        self.assertNotEqual(after, initial)
        wait(after, .01)
        self.assertNotEqual(probe(), after)
        adapter.record_path.assert_not_called()
        self.manager.call.assert_not_called()

    @unittest.skipUnless(sys.platform == 'darwin', 'macOS kqueue')
    def test_mac_runtime_without_event_only_flag_keeps_native_wakes(self):
        legacy = SimpleNamespace(open=Mock(wraps=os.open), close=os.close,
                                 O_RDONLY=os.O_RDONLY, O_NONBLOCK=os.O_NONBLOCK, O_NOFOLLOW=os.O_NOFOLLOW)
        with patch('bridge.platforms.macos.file_events.os', legacy):
            probe, wait, interval = self.source()
            self.assertGreater(interval, .2)
            before = probe()
            self.path.write_text('next')
            wait(before, .5)
            self.assertNotEqual(probe(), before)
        for call in legacy.open.call_args_list:
            self.assertEqual(call.args[1], os.O_RDONLY | os.O_NONBLOCK | os.O_NOFOLLOW)

    def test_native_record_write_create_and_replace_wake_before_the_safety_poll(self):
        # Creating a sibling also wakes the Windows directory observer. Stage
        # it first so the probe cannot race the replacement on that extra wake.
        other = self.path.with_suffix('.new')
        other.write_text('rotation')
        probe, wait, interval = self.source()
        self.assertGreater(interval, .2)
        def append():
            with self.path.open('a') as stream:
                stream.write('next')
        def rotate():
            other.replace(self.path)
        for change in (append, rotate, append):
            previous = probe()
            worker = threading.Timer(.07, change)
            worker.start()
            try:
                start = time.monotonic()
                while previous == probe() and time.monotonic()-start < 2:
                    wait(previous, 2)
                self.assertNotEqual(probe(), previous)
                self.assertLess(time.monotonic()-start, 1)
            finally:
                worker.join()
        self.assertEqual(self.path.read_text(), 'rotationnext')

    def test_first_wake_is_immediate_and_a_burst_merges_into_the_next_probe(self):
        probe, wait, _ = self.source()
        first = probe()
        self.events.publish('one')
        with patch('bridge.features.sessions.changes.time.sleep') as settle:
            wait(first, 1)
            settle.assert_not_called()
            second = probe()
            self.events.publish('one')
            settle.side_effect = lambda _: self.events.publish('one')
            wait(second, 1)
            settle.assert_called_once()
            self.assertEqual(probe()[-1], 3)
        self.manager.call.assert_not_called()

    def test_native_hint_when_a_transcript_is_missing_and_during_the_quiet_grace(self):
        probe, wait, _ = self.source()
        self.path.unlink()
        self.assertIsNone(probe())
        self.events.publish('one')
        self.assertIsNotNone(probe())
        self.path.write_text('new')
        self.manager.history_views = {('claude', 'one', 1, id(self.adapter)): {'liveHead': ('active', False)}}
        with patch('bridge.clients.manager.time.monotonic', return_value=1) as now:
            probe()
            now.return_value += 2
            self.events.publish('one')
            probe()
            now.return_value += 1
            probe()
        self.manager.call.assert_not_called()

    def test_os_watch_failure_preserves_file_and_native_fallback(self):
        with patch('bridge.features.sessions.changes.file_events', side_effect=OSError):
            probe, wait, delay = self.source()
            self.assertEqual(delay, .2)
            initial = probe()
            self.events.publish('one')
            self.assertNotEqual(initial, probe())
            before = probe()
            self.path.write_text('replacement')
            self.assertNotEqual(before, probe())

    def test_http_long_watch_releases_even_after_error_or_immediate_result(self):
        read = Mock(return_value={'notModified': False})
        wait_for_watch(read, 5000, self.source())
        self.assertFalse(self.events.listeners)
        read.side_effect = ValueError
        with self.assertRaises(ValueError):
            wait_for_watch(read, 5000, self.source())
        self.assertFalse(self.events.listeners)

    def test_updates_release_after_last_subscription(self):
        signal = threading.Event()
        finished = threading.Event()
        source = Source(self.source, finished.set)
        source.listeners[signal] = 1
        source.thread.start()
        try:
            self.assertTrue(signal.wait(3))
            signal.clear()
            self.events.publish('one')
            self.assertTrue(signal.wait(.8))
            self.assertFalse(source.state[1])
        finally:
            source.stop.set()
            self.events.publish('one')
            self.assertTrue(finished.wait(3))
        self.assertFalse(self.events.listeners)
