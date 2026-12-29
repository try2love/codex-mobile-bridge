"""Native hints, file events, shared observers and lost-event fallback."""
from pathlib import Path
import tempfile
import threading
import time
from types import SimpleNamespace
import unittest
from unittest.mock import Mock, patch

from bridge.clients.manager import DesktopSessions
from bridge.features.network.updates import Source
from bridge.features.sessions.changes import SessionEvents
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
