"""WSL registration and retired Python Direct Codex chat boundaries."""
import copy
import json
import tempfile
import threading
import unittest
import uuid
from email.message import Message
from pathlib import Path
from types import SimpleNamespace
from unittest.mock import Mock, patch

from bridge.clients.codex.ipc import IPCError
from bridge.features.endpoints.registry import Entries, entry_id
from bridge.features.endpoints.wsl import WslEntry
from bridge.platforms.windows import wsl

ROOT = Path(__file__).resolve().parents[1]


class Runtime:
    def __init__(self, identifier):
        self.closed = False
        self.calls = []
        self.responses = []
        self.lock = threading.RLock()
        self.pending = {}
        self.thread = {'id': identifier, 'cwd': '/home/fixture/project', 'modelProvider': 'original_api',
                       'model': 'original-model', 'reasoningEffort': 'high', 'status': {'type': 'idle'},
                       'canAcceptDirectInput': True}
        self.turns = []

    def request(self, method, params):
        self.calls.append((method, copy.deepcopy(params)))
        if method == 'thread/loaded/list':
            return {'data': [self.thread['id']], 'nextCursor': None}
        if method == 'thread/read':
            return {'thread': copy.deepcopy(self.thread)}
        if method == 'thread/resume':
            return {'thread': copy.deepcopy(self.thread), 'model': self.thread['model'],
                    'approvalPolicy': 'on-request', 'sandbox': {'type': 'workspaceWrite'}}
        if method == 'thread/turns/list':
            return {'data': copy.deepcopy(self.turns), 'nextCursor': None}
        if method == 'config/read':
            return {'config': {'model_provider': 'original_api', 'model': self.thread['model'],
                               'model_providers': {'original_api': {'base_url': 'https://old.invalid/v1'}}}}
        raise AssertionError('Unexpected synthetic RPC: ' + method)

    def write(self, value):
        self.responses.append(copy.deepcopy(value))

    def close(self):
        self.closed = True


class WslRegistryTests(unittest.TestCase):
    def setUp(self):
        Path(ROOT / '.tmp').mkdir(exist_ok=True)
        self.temp = tempfile.TemporaryDirectory(dir=ROOT / '.tmp')
        self.addCleanup(self.temp.cleanup)
        self.entries = Entries(self.temp.name)
        self.addCleanup(self.entries.close)
        self.info = {'user': 'fixture', 'userHome': '/home/fixture',
                     'homes': [{'home': '/home/fixture/.codex', 'windowsHome': None, 'daemon': None}]}

    def test_only_explicit_scan_discovers_registered_wsl_codex_homes(self):
        with patch.object(wsl, 'running_distributions', return_value=['Ubuntu']), \
                patch.object(wsl, 'probe', return_value=self.info) as probe:
            result = self.entries.scan()
        self.assertEqual(len(result['entries']), 2)
        row = result['entries'][1]
        self.assertTrue(row['id'].startswith('wsl:'))
        self.assertEqual(row['kind'], 'wsl-cli')
        probe.assert_called_once_with('Ubuntu')

    def test_app_inventory_does_not_probe_or_connect_registered_entry(self):
        row = {'id': entry_id('Ubuntu', 'fixture', '/home/fixture/.codex'),
               'distribution': 'Ubuntu', 'user': 'fixture', 'home': '/home/fixture/.codex',
               'label': 'Fixture', 'enabled': True}
        self.entries.entries = [row]
        with patch.object(wsl, 'displayed_distributions', return_value={'Ubuntu'}), \
                patch.object(wsl, 'probe', side_effect=AssertionError('inventory must not connect')):
            value = self.entries.applications()
        self.assertEqual(value[0]['id'], row['id'])
        self.assertFalse(value[0]['connected'])
        self.assertFalse(self.entries.bridges)


class WslSessionTests(unittest.TestCase):
    def setUp(self):
        Path(ROOT / '.tmp').mkdir(exist_ok=True)
        self.temp = tempfile.TemporaryDirectory(dir=ROOT / '.tmp')
        self.addCleanup(self.temp.cleanup)
        self.identifier = str(uuid.uuid4())
        self.row = {'id': entry_id('Ubuntu', 'fixture', '/home/fixture/.codex'),
                    'distribution': 'Ubuntu', 'user': 'fixture', 'home': '/home/fixture/.codex',
                    'label': 'WSL fixture'}
        self.entry = WslEntry(self.row, self.temp.name)
        self.addCleanup(self.entry.close)

    def make_entry(self):
        return WslEntry(self.row, self.temp.name)

    def test_old_chat_attach_write_history_and_create_methods_are_absent(self):
        retired = (
            'session', 'list', 'view', 'activate', 'connect', 'create_chat', 'send', '_send',
            'offline_delivery', 'respond', 'interrupt', 'archive', 'pin', 'rename', 'organization',
            'timeline_read', 'full_history', 'activity', 'permissions', 'settings', 'catalog',
            'creation_models', 'workspace', 'upload', 'manage_messages', '_dispatch_queued',
            'release_connection', 'cli_connections', 'released_cli', 'compact', '_event', '_refresh', '_maintain',
        )
        self.assertTrue(all(not hasattr(self.entry, name) for name in retired))
        self.assertTrue(hasattr(self.entry, 'account_session'))
        self.assertTrue(hasattr(self.entry, 'access_summary'))
        self.assertTrue(hasattr(self.entry, 'terminal'))

    def test_account_runtime_probes_existing_daemon_without_start_or_attach_fallback(self):
        probe_result = {'user': self.row['user'],
                        'homes': [{'home': self.row['home'], 'daemon': None}]}
        with patch('bridge.features.endpoints.wsl.wsl.probe', return_value=probe_result) as probe, \
                patch('bridge.features.endpoints.wsl.wsl.Stream') as stream:
            with self.assertRaises(IPCError):
                self.entry.runtime()
        probe.assert_called_once_with(self.row['distribution'], self.row['user'])
        stream.assert_not_called()
        self.assertFalse(hasattr(wsl, 'ensure_daemon'))
        with self.assertRaises(TypeError):
            self.entry.runtime(allow_start=True)
        self.assertFalse(self.entry.server)

    def test_account_session_is_minimal_and_does_not_attach(self):
        session = self.entry.account_session(self.identifier)
        self.assertFalse(session.connected)
        self.assertFalse(session.activating)
        self.assertEqual(session.state, {'id': self.identifier, 'requests': []})
        self.assertFalse(self.entry.server)

    def test_wsl_chat_http_route_rejects_before_reading_upload_body(self):
        from bridge.api.httpd import Handler
        entries = Entries(self.temp.name)
        self.addCleanup(entries.close)
        entries.entries = [{**self.row, 'enabled': True}]
        entries.bridges[self.entry.host] = self.entry
        body_read = Mock(return_value=b'fixture')
        handler = Handler.__new__(Handler)
        handler.path = '/api/sessions/' + self.identifier + '/workspace/upload?host=' + self.entry.host + '&path=late.txt'
        handler.headers = Message()
        handler.headers['Content-Length'] = '7'
        handler.rfile = SimpleNamespace(read=body_read)
        handler.check_request = Mock()
        handler.client = lambda: {'ip': '127.0.0.1'}
        handler.authorized = lambda _: {'csrf': 'fixture'}
        handler.output = Mock()
        handler.server = SimpleNamespace(bridge=SimpleNamespace(for_host=entries.get, entries=entries),
            transfer_directory=Path(self.temp.name),
            desktop_sessions=SimpleNamespace(require_enabled=lambda _: None),
            auth=SimpleNamespace(permitted=lambda _: True, config={'mode': 'password'}))
        handler.handle_method(True)
        body_read.assert_not_called()
        self.assertEqual(handler.output.call_args.args[0], 404)
        self.assertEqual(handler.output.call_args.args[1], {'error': '接口不存在'})

    def test_wsl_account_summary_stays_external_and_does_not_expose_desktop_accounts(self):
        runtime = Runtime(self.identifier)
        self.entry.runtime = lambda: runtime
        value = self.entry.access_summary()
        self.assertEqual(value['scope'], 'wsl')
        self.assertEqual(value['current']['name'], '原 WSL 终端接入')
        self.assertFalse(value['canSwitch'])
        self.assertEqual(value['accounts'], [])
        self.assertNotIn('model_providers', json.dumps(value))


if __name__ == '__main__':
    unittest.main()
