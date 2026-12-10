import json
import tempfile
import threading
import unittest
from pathlib import Path
from unittest.mock import Mock, patch

from bridge.features.notifications.events import MobileEvents
from bridge.features.updates.announcements import ReleaseAnnouncements
from bridge.features.updates.mobile import version_key

ROOT = Path(__file__).resolve().parents[1]


def release(version='2.2.3', **overrides):
    return {'version': version, 'notes': 'Release notes', 'size': 123,
            'sha256': 'a' * 64, 'prerelease': '-' in version, **overrides}


def device(version='2.2.2', **overrides):
    return {'kind': 'app', 'platform': 'Android', 'appVersion': version, **overrides}


class ReleaseAnnouncementTests(unittest.TestCase):
    def setUp(self):
        self.directory = tempfile.TemporaryDirectory(dir=ROOT / '.tmp')
        self.fetch = Mock(return_value=[release(), release('2.2.4-preview.1')])
        self.service = ReleaseAnnouncements(self.directory.name, self.fetch, version_key)

    def tearDown(self):
        self.service.close()
        if self.service.worker:
            self.service.worker.join(2)
            self.assertFalse(self.service.worker.is_alive())
        self.directory.cleanup()

    def test_login_device_version_platform_and_channel_filter(self):
        for info in ({}, None, device(kind='browser'), device(platform='unsupported'), device('invalid')):
            self.assertEqual(self.service.snapshot(Mock(), info)['releases'], [])
        self.assertIsNone(self.service.worker)
        self.fetch.assert_not_called()
        self.service.refresh()
        self.assertEqual([r['version'] for r in self.service.snapshot(Mock(), device())['releases']], ['2.2.3'])
        self.assertEqual(len(self.service.snapshot(Mock(), device('2.2.3-preview.1'))['releases']), 2)
        self.assertEqual(self.service.snapshot(Mock(), device('2.3.0'))['releases'], [])

    def test_platform_candidates_share_observer_without_cross_platform_updates(self):
        self.fetch.return_value = [release(), release(platform='iOS'), release('2.2.4-preview.1', platform='HarmonyOS')]
        self.service.refresh()
        ios = self.service.snapshot(Mock(), device(platform='iOS'))
        harmony = self.service.snapshot(Mock(), device('2.2.3-preview.1', platform='HarmonyOS'))
        self.assertEqual(ios['platform'], 'iOS')
        self.assertEqual([r['version'] for r in ios['releases']], ['2.2.3'])
        self.assertEqual([r['version'] for r in harmony['releases']], ['2.2.4-preview.1'])
        cloud = self.service.catalog(Mock())
        self.assertEqual([r['version'] for r in cloud['releases']], ['2.2.3'])
        self.assertEqual(cloud['platforms']['iOS'], ios['releases'])
        self.assertEqual(cloud['platforms']['HarmonyOS'], harmony['releases'])
        restored = ReleaseAnnouncements(self.directory.name, self.fetch, version_key)
        try:
            self.assertEqual(restored.snapshot(Mock(), device(platform='iOS'))['releases'], ios['releases'])
        finally:
            restored.close()
            if restored.worker:
                restored.worker.join(2)

    def test_one_worker_for_all_devices_and_cloud_snapshot(self):
        fetched = threading.Event()
        self.fetch.side_effect = lambda: (fetched.set(), [release()])[1]
        changed = threading.Event()
        with self.service.lock:
            for _ in range(8):
                self.service.snapshot(changed.set, device())
                self.service.catalog(changed.set)
            worker = self.service.worker
        self.assertTrue(fetched.wait(2))
        self.assertTrue(changed.wait(2))
        self.assertIs(self.service.worker, worker)
        self.fetch.assert_called_once()
        self.assertEqual(self.service.catalog(changed.set)['releases'][0]['version'], '2.2.3')

    def test_cache_catches_up_without_rechecking_and_does_not_change_unread(self):
        mobile = MobileEvents(self.directory.name)
        mobile.append(['fixture'], {'id': 'chat', 'host': 'local'}, 'Title', 'Body', True)
        before = mobile.read()
        self.service.changed = mobile.changed
        generation = mobile.version()
        self.service.refresh()
        self.assertEqual(mobile.version(), generation + 1)
        self.assertEqual(mobile.read(), before)
        self.service.refresh()
        self.assertEqual(mobile.version(), generation + 1)
        restored = ReleaseAnnouncements(self.directory.name, Mock(side_effect=AssertionError('unexpected fetch')), version_key)
        try:
            snapshot = restored.snapshot(mobile.changed, device())
            self.assertEqual(snapshot['releases'][0]['version'], '2.2.3')
            self.assertTrue(snapshot['checkedAt'])
            self.assertEqual(mobile.read(), before)
        finally:
            restored.close()
            restored.worker.join(2)

    def test_failure_preserves_last_release_and_close_prevents_late_write(self):
        self.service.refresh()
        before = self.service.path.read_bytes()
        self.fetch.side_effect = OSError('offline')
        with self.assertRaises(OSError):
            self.service.refresh()
        self.assertEqual(self.service.path.read_bytes(), before)
        self.fetch.side_effect = lambda: (self.service.close(), [release('2.3.0')])[1]
        self.service.refresh()
        self.assertEqual(self.service.path.read_bytes(), before)

    def test_catalog_is_bounded_validated_and_selects_latest_per_channel(self):
        rows = [release('2.2.2'), release('2.2.4-preview.1'), release(), release('2.2.4-preview.2'),
                release('9.0.0', size=True), release('9.0.1', sha256='bad'),
                release('bad'), None, release('9.0.2', notes=3), release('9.0.3', size=1 << 30)]
        result = self.service.select(rows)
        self.assertEqual([r['version'] for r in result], ['2.2.3', '2.2.4-preview.2'])
        self.assertEqual(self.service.select(list(reversed(rows))), result)
        self.assertEqual(len(self.service.select([release(notes='x' * 20000)])[0]['notes']), 12000)
        with self.assertRaises(ValueError):
            self.service.select({})

    def test_invalid_cache_is_ignored_and_retried(self):
        self.service.path.write_text(json.dumps({'schema': 1, 'checkedAt': 999999999999, 'releases': [release()]}))
        restored = ReleaseAnnouncements(self.directory.name, self.fetch, version_key)
        self.assertEqual(restored.value['checkedAt'], 0)
        restored.close()

    def test_worker_retries_failure_then_waits_hour_after_success(self):
        self.fetch.side_effect = [OSError('offline'), [release()]]
        with patch.object(self.service.stopped, 'wait', side_effect=[False, False, True]) as wait:
            self.service._run()
        self.assertEqual([call.args[0] for call in wait.call_args_list], [0, 300, 3600])
