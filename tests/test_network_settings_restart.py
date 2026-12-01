import socket
import subprocess
import tempfile
import threading
import unittest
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
        self.processes = []
        popen = subprocess.Popen
        def launch(*args, **kwargs):
            process = popen(*args, **kwargs)
            command = args[0]
            if 'serve' in command and '--data-dir' in command and command[command.index('--data-dir') + 1] == str(self.desktop.data_dir):
                self.processes.append(process)
            return process
        capture = patch('bridge.app.desktop.subprocess.Popen', side_effect=launch)
        capture.start()
        self.addCleanup(capture.stop)
        self.addCleanup(self.stop)

    def stop(self):
        if self.desktop.status()['running']:
            self.desktop.stop()
        # A removed control record acknowledges shutdown before the child has
        # finished closing its inherited gateway.log handle on Windows.
        for process in self.processes:
            process.wait(timeout=20)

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
