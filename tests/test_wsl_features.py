"""Retired WSL Direct chat features and notification boundary."""
import time
import unittest
import uuid

from bridge.features.endpoints.wsl_features import WslFeatures
from tests import test_wsl_entries as fixtures


class WslFeaturesTests(unittest.TestCase):
    setUp = fixtures.WslSessionTests.setUp

    def test_goal_and_chat_feature_surface_is_absent(self):
        retired = ('send_goal', 'cancel_goal', 'edit_goal', 'set_goal_status', '_goal_control',
                   '_read_goal', '_view_features', '_refresh_features')
        self.assertTrue(all(not hasattr(self.entry, name) for name in retired))
        self.assertIsNone(self.entry.server)


class RetiredWslNotificationTests(unittest.TestCase):
    def test_retired_watch_returns_disconnected_without_touching_entry(self):
        identifier = str(uuid.uuid4())
        session = WslFeatures.notification_session(object(), identifier)
        self.assertFalse(session.connected)
        self.assertFalse(session.watched)
        self.assertFalse(session.loading)
        self.assertLessEqual(session.notification_probe_until, time.monotonic())
        self.assertIn('retired', session.error)
        session.watched = True
        self.assertTrue(WslFeatures.release_notification_session(None, session))
        self.assertFalse(session.watched)


if __name__ == '__main__':
    unittest.main()
