import socket
import subprocess
import tempfile
import threading
import unittest
from contextlib import ExitStack
from unittest.mock import patch

from bridge.app.desktop import Desktop
from bridge.app.lifecycle import GatewayControl
from bridge.features.notifications.channels import write_json


def available_port():
    with socket.socket() as listener:
        listener.bind(('127.0.0.1', 0))
        return listener.getsockname()[1]


class NetworkSettingsTests(unittest.TestCase):
    def setUp(self):
        directory = tempfile.TemporaryDirectory()
        self.addCleanup(directory.cleanup)
        self.desktop = Desktop(directory.name)
        self.port = available_port()
        write_json(self.desktop.data_dir/'desktop.json', {
            'port': self.port, 'codexHome': directory.name, 'lan': False, 'connections': []})
        self.desktop.config()
        start_process = subprocess.Popen
        gateways = ExitStack()

        def track_gateway(args, *positional, **kwargs):
            process = start_process(args, *positional, **kwargs)
            if isinstance(args, (tuple, list)) and '--connection-secrets-stdin' in args:
                gateways.callback(self.wait_for_exit, process)
            return process

        spawn = patch('bridge.app.desktop.subprocess.Popen', side_effect=track_gateway)
        spawn.start()
        self.addCleanup(spawn.stop)
        self.addCleanup(gateways.close)
        self.addCleanup(self.stop)

    @staticmethod
    def wait_for_exit(process):
        # Windows holds the inherited gateway.log handle until the child exits.
        try:
            process.wait(timeout=15)
        except subprocess.TimeoutExpired:
            process.kill()
            process.wait(timeout=5)
            raise

    def stop(self):
        if self.desktop.status()['running']:
            self.desktop.stop()

    def test_offline_edit_preserves_auth_and_does_not_start(self):
        old = self.desktop.config()['auth']
        self.desktop.network_settings({'setting': 'port', 'value': available_port()})
        self.assertFalse(self.desktop.status()['running'])
        self.assertEqual(self.desktop.config()['auth'], old)

    def test_confirmation_is_bound_to_tasks_and_instance(self):
        app = self.desktop
        activities = {'手机终端': ['command-1']}
        stopped = threading.Event()
        control = GatewayControl(app.data_dir)
        control.start(stopped.set, lambda _: {'states': {}}, 'original',
                      restart_impact=lambda: dict(activities))
        def cleanup():
            stopped.wait()
            control.close()

        worker = threading.Thread(target=cleanup)
        worker.start()
        try:
            edit = {'setting': 'port', 'value': available_port()}
            first = app.network_settings(edit)
            self.assertEqual(first['impact'], ['手机终端'])
            self.assertFalse(stopped.is_set())
            self.assertEqual(app.preferences()['port'], self.port)
            activities['手机终端'] = ['command-2']
            second = app.network_settings({**edit, 'confirmation': first['confirmation']})
            self.assertNotEqual(second['confirmation'], first['confirmation'])
            self.assertFalse(stopped.is_set())
            app.network_settings({**edit, 'confirmation': second['confirmation']})
            self.assertTrue(stopped.is_set())
            self.assertTrue(app.status()['running'])
            self.assertNotEqual(app.status()['instanceId'], 'original')
        finally:
            stopped.set()
            worker.join()

    def test_live_entry_edits_keep_gateway_instance_and_auth(self):
        app = self.desktop
        app.start(wait_ready=True)
        original = app.status()['instanceId']
        auth = app.config()['auth']
        row = {'id': 'fixed', 'name': 'External', 'enabled': True,
               'accessMode': 'external', 'publicUrl': 'https://fixture.example'}
        app.network_settings({'setting': 'connection', 'id': 'fixed', 'previous': None, 'value': row})
        self.assertEqual(app.status()['instanceId'], original)
        saved = app.preferences()['connections'][0]
        app.network_settings({'setting': 'connection', 'id': 'fixed', 'previous': saved, 'value': None})
        self.assertEqual(app.status()['instanceId'], original)
        app.network_settings({'setting': 'localAccess', 'value': False})
        self.assertEqual(app.status()['instanceId'], original)
        self.assertEqual(app.config()['auth'], auth)

    def test_live_restart_conflict_and_rollback(self):
        app = self.desktop
        app.start(wait_ready=True)
        original = app.status()['instanceId']
        app.network_settings({'setting': 'lanInterfaces', 'value': ['offline-adapter']})
        self.assertEqual(app.status()['instanceId'], original)
        with socket.socket() as occupied:
            occupied.bind(('127.0.0.1', 0))
            with self.assertRaisesRegex(ValueError, '端口'):
                app.network_settings({'setting': 'port', 'value': occupied.getsockname()[1]})
        self.assertEqual(app.status()['instanceId'], original)
        next_port = available_port()
        edit = {'setting': 'port', 'value': next_port}
        start = app.start

        def fail_new(value, *, wait_ready):
            if app.preferences()['port'] == next_port:
                raise ValueError('模拟启动失败')
            return start(value, wait_ready=wait_ready)

        with patch.object(app, 'start', side_effect=fail_new), self.assertRaisesRegex(ValueError, '已恢复原配置'):
            app.network_settings(edit)
        self.assertTrue(app.status()['running'])
        self.assertEqual(app.preferences()['port'], self.port)
        app.network_settings(edit)
        self.assertTrue(app.status()['running'])
        self.assertEqual(app.preferences()['port'], next_port)
        self.assertNotEqual(app.status()['instanceId'], original)
