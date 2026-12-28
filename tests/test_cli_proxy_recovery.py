import tempfile
import unittest
from pathlib import Path
from unittest.mock import patch

from bridge.clients.codex.cli_session import CodexCliRuntime


class RetiredDirectCodexTransportTests(unittest.TestCase):
    def test_ssh_alias_never_constructs_or_recovers_a_python_proxy(self):
        with tempfile.TemporaryDirectory() as folder:
            sessions = CodexCliRuntime(Path(folder) / 'unused-local-home', alias='retired-host')
            try:
                self.assertFalse(sessions.available())
                self.assertIsNone(sessions.client.process)
                self.assertNotIn('ssh', sessions.client.command[0].lower())
                self.assertFalse(hasattr(sessions, 'attach'))
                self.assertFalse(hasattr(sessions, '_runtime_home'))
                self.assertFalse(hasattr(sessions, '_connect_explicit'))
                with patch.object(sessions.client, 'connect') as connect:
                    self.assertFalse(sessions.available())
                connect.assert_not_called()
            finally:
                sessions.close()
