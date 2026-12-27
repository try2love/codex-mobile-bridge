import tempfile
import unittest
from pathlib import Path
from types import SimpleNamespace
from unittest.mock import Mock, patch

from bridge.app.desktop import Desktop
from bridge.app.network_runtime import NetworkRuntime
from bridge.features.notifications.channels import write_json


class NetworkRuntimeTests(unittest.TestCase):
    def setUp(self):
        self.temp = tempfile.TemporaryDirectory()
        self.addCleanup(self.temp.cleanup)
        self.desktop = Desktop(self.temp.name)
        write_json(self.desktop.data_dir/'desktop.json', {'codexHome': self.temp.name, 'connections': [], 'lan': False})
        self.config = self.desktop.config()
        self.server = SimpleNamespace(instance_id='owner', origins={'http://127.0.0.1:8787'},
                                      hosts={'127.0.0.1:8787'}, secure_hosts=set(), local_access=True)
        self.factory = Mock(side_effect=lambda *args: Mock())
        self.monitor = Mock()
        self.runtime = NetworkRuntime(self.server, self.config, self.desktop.data_dir,
                                      self.desktop.preferences(), [], self.monitor, self.factory)
        self.runtime.start({})
        self.addCleanup(self.runtime.close)
        self.validate = patch.object(Desktop, 'check_startup')
        self.validate.start()
        self.addCleanup(self.validate.stop)

    def edit(self, row, previous=None):
        identifier = (row or previous)['id']
        return self.runtime.control({'instanceId': 'owner', 'edit': {'setting': 'connection',
            'id': identifier, 'previous': previous, 'value': row}})

    def test_unrelated_edits_and_rename_keep_transport_and_lan_owners(self):
        row = {'id': 'one', 'accessMode': 'external', 'enabled': True, 'name': 'One', 'publicUrl': 'https://one.example'}
        self.edit(row)
        first = self.runtime.entries['one'][1]
        saved = self.desktop.preferences()['connections'][0]
        self.edit({**saved, 'name': 'Renamed'}, saved)
        other = {**row, 'id': 'two', 'publicUrl': 'https://two.example'}
        self.edit(other)
        self.assertIs(self.runtime.entries['one'][1], first)
        first.close.assert_not_called()
        self.monitor.apply_preferences.assert_not_called()
        saved = self.desktop.preferences()['connections'][1]
        self.edit(None, saved)
        self.assertNotIn('https://two.example', self.server.origins)
        self.assertIn('https://one.example', self.server.origins)
        self.assertIn('http://127.0.0.1:8787', self.server.origins)

    def test_failed_new_transport_rolls_back_without_replacing_existing_owner(self):
        row = {'id': 'one', 'accessMode': 'external', 'enabled': True, 'name': 'One', 'publicUrl': 'https://one.example'}
        self.edit(row)
        first = self.runtime.entries['one'][1]
        before = self.desktop.preferences()
        self.factory.side_effect = OSError('fixture startup failed')
        with self.assertRaisesRegex(ValueError, '已恢复原配置'):
            self.edit({**row, 'id': 'two', 'publicUrl': 'https://two.example'})
        self.assertEqual(self.desktop.preferences(), before)
        self.assertIs(self.runtime.entries['one'][1], first)
        first.close.assert_not_called()

    def test_quick_entry_ignores_unrelated_transport_fields(self):
        row = {'id': 'quick', 'name': 'Quick', 'enabled': True, 'accessMode': 'quick'}
        with patch('bridge.app.network_runtime.QuickConnection', side_effect=lambda *args: Mock()) as quick:
            self.edit(row)
            owner = self.runtime.quick_owner
            saved = self.desktop.preferences()['connections'][0]
            self.edit({**saved, 'name': 'Edited', 'sshPort': 2022}, saved)
            self.assertIs(self.runtime.quick_owner, owner)
            quick.assert_called_once()
            owner.close.assert_not_called()

    def test_removed_quick_entry_cannot_publish_late_origin(self):
        row = {'id': 'quick', 'name': 'Quick', 'enabled': True, 'accessMode': 'quick'}
        with patch('bridge.app.network_runtime.QuickConnection', side_effect=lambda *args: Mock()) as quick:
            self.edit(row)
            owner = self.runtime.quick_owner
            callback = quick.call_args.args[3]
            callback(owner, 'https://old.trycloudflare.com')
            self.assertIn('old.trycloudflare.com', self.server.secure_hosts)
            self.edit(None, self.desktop.preferences()['connections'][0])
            callback(owner, 'https://late.trycloudflare.com')
            self.assertFalse(self.server.secure_hosts)
            self.assertFalse(self.server.origins - {'http://127.0.0.1:8787'})
            owner.close.assert_called_once()

    def test_wrong_instance_cannot_change_configuration(self):
        with self.assertRaisesRegex(ValueError, '实例已变化'):
            self.runtime.control({'instanceId': 'old', 'edit': {'setting': 'localAccess', 'value': False}})
        self.assertTrue(self.server.local_access)
