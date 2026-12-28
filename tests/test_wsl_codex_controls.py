"""Retired Python WSL chat connector boundaries."""
import unittest
from unittest.mock import patch

from bridge.clients.codex.ipc import IPCError
from tests import test_wsl_entries as fixtures


class RetiredWslChatTests(unittest.TestCase):
    setUp = fixtures.WslSessionTests.setUp

    def test_old_chat_attach_write_and_history_surface_is_absent(self):
        retired = (
            'session', 'list', 'view', 'activate', 'connect', 'create_chat', 'send', '_send',
            'offline_delivery', 'respond', 'interrupt', 'archive', 'pin', 'rename', 'organization',
            'timeline_read', 'full_history', 'activity', 'permissions', 'settings', 'catalog',
            'creation_models', 'workspace', 'upload', 'manage_messages', '_dispatch_queued',
            'release_connection', 'cli_connections', '_event', '_refresh', '_maintain',
        )
        self.assertTrue(all(not hasattr(self.entry, name) for name in retired))
        self.assertTrue(hasattr(self.entry, 'account_session'))
        self.assertTrue(hasattr(self.entry, 'access_summary'))
        self.assertTrue(hasattr(self.entry, 'terminal'))

    def test_account_state_container_and_runtime_never_start_a_wsl_daemon(self):
        session = self.entry.account_session(self.identifier)
        self.assertFalse(session.connected)
        self.assertEqual(session.state, {'id': self.identifier, 'requests': []})
        with patch('bridge.features.endpoints.wsl.wsl.probe', return_value={
                'user': self.row['user'], 'homes': [{'home': self.row['home'], 'daemon': None}]}) as probe:
            with self.assertRaises(IPCError):
                self.entry.runtime()
        probe.assert_called_once_with(self.row['distribution'], self.row['user'])
        self.assertFalse(hasattr(self.entry.__class__, 'activate'))
        self.assertFalse(hasattr(self.entry.__class__, 'send'))
        with self.assertRaises(TypeError):
            self.entry.runtime(allow_start=True)


if __name__ == '__main__':
    unittest.main()
