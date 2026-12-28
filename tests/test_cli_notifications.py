"""Retired Direct Codex notifications never connect to the native runtime."""
import tempfile
import unittest
import uuid
from pathlib import Path
from unittest.mock import patch

from bridge.app.service import Bridge

ROOT = Path(__file__).resolve().parents[1]


class RetiredCliNotificationsTests(unittest.TestCase):
    def setUp(self):
        self.temporary = tempfile.TemporaryDirectory(dir=ROOT / '.tmp')
        self.addCleanup(self.temporary.cleanup)
        self.home = Path(self.temporary.name) / 'codex-home'
        self.home.mkdir()
        self.bridge = Bridge(self.home, Path(self.temporary.name) / 'bridge-data')
        self.addCleanup(self.bridge.close)
        self.thread_id = str(uuid.uuid4())
        self.bridge.origins[self.thread_id] = 'cli'

    def test_stale_direct_watch_returns_retired_session_without_connecting(self):
        with patch.object(self.bridge.cli_sessions.client, 'connect',
                          side_effect=AssertionError('retired Direct Codex watch connected')) as connect:
            session = self.bridge.notification_session(self.thread_id)

        self.assertEqual(session.runtime, 'cli-retired')
        self.assertEqual(session.origin, 'cli')
        self.assertFalse(session.connected)
        self.assertIsNone(session.state)
        connect.assert_not_called()
