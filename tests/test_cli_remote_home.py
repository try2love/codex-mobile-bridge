import tempfile
import unittest
from pathlib import Path

from bridge.app.service import Bridge
from bridge.clients.codex.remote import RemoteCatalog, RemoteStore


class RemoteBridgeReadOnlyCompatibilityTests(unittest.TestCase):
    def test_ssh_bridge_keeps_remote_history_and_project_adapters_without_direct_cli_proxy(self):
        with tempfile.TemporaryDirectory() as folder:
            root = Path(folder)
            bridge = Bridge(root, root / 'bridge-data', host='ssh:fixture', alias='fixture-host')
            try:
                self.assertIsInstance(bridge.store, RemoteStore)
                self.assertIsInstance(bridge.catalog_reader, RemoteCatalog)
                self.assertEqual(bridge.cli_sessions.alias, 'fixture-host')
                self.assertFalse(bridge.cli_sessions.available())
                self.assertIsNone(bridge.cli_sessions.client.process)
                self.assertNotIn('ssh', bridge.cli_sessions.client.command[0].lower())
                self.assertFalse(hasattr(bridge.cli_sessions, 'attach'))
                self.assertFalse(hasattr(bridge.cli_sessions, '_runtime_home'))
            finally:
                bridge.close()
