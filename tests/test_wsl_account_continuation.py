"""WSL account route safeguards remain without a Python chat connector."""
import contextlib
import io
import json
import os
from pathlib import Path
import tempfile
import unittest
from unittest.mock import patch

from bridge.clients.codex.ipc import IPCError
from bridge.features.accounts import wsl_account_worker as worker
from bridge.features.endpoints.wsl import WslEntry
from tests.test_wsl_accounts import install_target_toml

ROOT = Path(__file__).resolve().parents[1]


@unittest.skipUnless(os.name == 'posix', 'AccountStore fixtures require POSIX file permissions')
class WslAccountContinuationTests(unittest.TestCase):
    def setUp(self):
        install_target_toml(self)
        (ROOT / '.tmp').mkdir(exist_ok=True)
        self.temp = tempfile.TemporaryDirectory(dir=ROOT / '.tmp')
        self.addCleanup(self.temp.cleanup)
        self.home = Path(self.temp.name).resolve() / 'original-home'
        self.home.mkdir()
        (self.home / 'auth.json').write_text('{"OPENAI_API_KEY":"old-fixture-key"}')
        (self.home / 'config.toml').write_text(
            'model_provider = "original_api"\nmodel = "original-model"\n'
            '[history]\npersistence = "save-all"\n'
            '[model_providers.original_api]\nname = "Original API"\n'
            'base_url = "https://old.invalid/v1"\nwire_api = "responses"\n'
            'requires_openai_auth = true\n')
        self.row = {'id': 'wsl:' + 'a' * 32, 'distribution': 'FixtureUbuntu',
                    'user': 'fixture', 'home': str(self.home), 'label': 'Fixture'}
        self.entry = WslEntry(self.row, Path(self.temp.name) / 'entry')
        self.addCleanup(self.entry.close)
        self.store = worker.AccountStore('codex', self.home, guard=lambda *_: [])
        self.entry.read = self.execute_worker

    def execute_worker(self, _alias, source, **_options):
        output = io.StringIO()
        with patch.dict(os.environ, {}, clear=True), contextlib.redirect_stdout(output):
            exec(source, {'__file__': worker.__file__})
        return json.loads(output.getvalue())

    def test_chat_attach_send_history_create_and_model_surfaces_are_removed(self):
        retired = ('_target', '_subscribe', 'activate', 'session', 'view', 'send', 'create_chat',
                   'timeline_read', 'full_history', 'catalog', 'creation_models', '_dispatch_queued')
        self.assertTrue(all(not hasattr(self.entry, name) for name in retired))
        self.assertIsNone(self.entry.server)
    def test_route_summary_remains_readonly_and_does_not_expose_secrets(self):
        self.store.change({'action': 'save-api', 'name': 'Replacement fixture',
                           'model': 'replacement-model', 'baseUrl': 'https://new.invalid/v1',
                           'apiKey': 'new-fixture-key'})
        switched = self.store.change({'action': 'switch', 'id': self.store.public()['accounts'][0]['id'],
                                      'expectedIdentity': self.store.public()['identity']})
        before = {path: path.read_bytes() for path in self.home.rglob('*') if path.is_file()}
        with patch.object(worker, 'runtime_blockers', side_effect=AssertionError('no process inspection')), \
                patch.object(worker, 'fetch_models', side_effect=AssertionError('no model lookup')):
            summary = self.entry._account_route()
        self.assertTrue(summary['managed'])
        self.assertTrue(summary['valid'])
        self.assertEqual(summary['baseUrl'], 'https://new.invalid/v1')
        self.assertNotIn('new-fixture-key', json.dumps(summary))
        self.assertNotIn('old-fixture-key', json.dumps(summary))
        self.assertEqual(self.store.public()['identity'], switched['identity'])
        self.assertEqual({path: path.read_bytes() for path in before}, before)
        self.assertIsNone(self.entry.server)

    def test_unmanaged_home_stays_outside_account_store_validation(self):
        legacy = Path(self.temp.name) / 'legacy'
        legacy.mkdir()
        alias = Path(self.temp.name) / 'linked-home'
        alias.symlink_to(legacy, target_is_directory=True)
        self.entry.row['home'] = str(alias)
        with patch.object(self.entry, 'read', side_effect=AssertionError('unmanaged homes need no worker')) as read:
            self.assertEqual(self.entry._account_route(), {'managed': False})
        read.assert_not_called()
        self.assertFalse(list(legacy.iterdir()))
        self.assertIsNone(self.entry.server)

    def test_runtime_rejects_missing_daemon_without_starting_or_attaching(self):
        info = {'user': self.row['user'], 'homes': [{'home': self.row['home'], 'daemon': None}]}
        with patch('bridge.features.endpoints.wsl.wsl.probe', return_value=info) as probe, \
                patch('bridge.features.endpoints.wsl.wsl.Stream') as stream:
            with self.assertRaises(IPCError):
                self.entry.runtime()
        probe.assert_called_once_with(self.row['distribution'], self.row['user'])
        stream.assert_not_called()
        self.assertIsNone(self.entry.server)


if __name__ == '__main__':
    unittest.main()
