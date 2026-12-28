import socket
import subprocess
import tempfile
import threading
import unittest
from contextlib import ExitStack, contextmanager
from pathlib import Path
from unittest.mock import patch

from bridge.app.desktop import Desktop
from bridge.app.lifecycle import GatewayControl
from bridge.features.auth.auth import Auth
from bridge.features.notifications.channels import write_json


def available_port():
    with socket.socket() as listener:
        listener.bind(('127.0.0.1', 0))
        return listener.getsockname()[1]


class NetworkSettingsTests(unittest.TestCase):
    def setUp(self):
        temporary = Path(__file__).resolve().parents[1] / '.tmp'
        temporary.mkdir(exist_ok=True)
        directory = tempfile.TemporaryDirectory(dir=temporary, prefix='network-restart-')
        self.addCleanup(directory.cleanup)
        self.desktop = Desktop(directory.name)
        self.addCleanup(self.desktop.close_local)
        home = self.desktop.data_dir / 'codex'
        home.mkdir()
        self.port = available_port()
        write_json(self.desktop.data_dir/'desktop.json', {
            # Avoid discovering a real Codex runtime whose child can hold the fixture directory open.
            'port': self.port, 'codexHome': str(home), 'codexBin': str(home/'absent-codex'),
            'lan': False, 'connections': []})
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

    @contextmanager
    def pending_restart(self):
        tasks = {'手机终端': ['command-1']}
        stopped = threading.Event()
        control = GatewayControl(self.desktop.data_dir)
        control.start(stopped.set, lambda _: {'states': {}}, 'original', restart_impact=lambda: tasks.copy())

        def close():
            stopped.wait()
            control.close()

        worker = threading.Thread(target=close)
        worker.start()
        try:
            yield tasks, stopped
        finally:
            stopped.set()
            worker.join()

    def changed_tasks(self, apply, edit, tasks, stopped):
        first = apply(edit)
        self.assertEqual(first['impact'], ['手机终端'])
        self.assertTrue(first['confirmation'])
        self.assertFalse(stopped.is_set())
        self.assertEqual(self.desktop.preferences()['port'], self.port)
        tasks['手机终端'] = ['command-2']
        second = apply({**edit, 'confirmation': first['confirmation']})
        self.assertNotEqual(second['confirmation'], first['confirmation'])
        self.assertFalse(stopped.is_set())
        return {**edit, 'confirmation': second['confirmation']}

    def test_confirmation_is_bound_to_tasks_and_instance(self):
        with self.pending_restart() as (tasks, stopped):
            apply = self.desktop.network_settings
            apply(self.changed_tasks(apply, {'setting': 'port', 'value': available_port()}, tasks, stopped))
            self.assertTrue(stopped.is_set())
            self.assertTrue(self.desktop.status()['running'])
            self.assertNotEqual(self.desktop.status()['instanceId'], 'original')

    def password_edit(self, **changes):
        snapshot = self.desktop.snapshot()
        return {'dataDir': snapshot['dataDir'], 'passwordRevision': snapshot['passwordRevision'],
                'instanceId': snapshot['runtime']['instanceId'], 'password': 'temporary-test-password',
                'revokeBoundDevices': False, **changes}

    def test_password_confirmation_does_not_stop_or_write(self):
        app = self.desktop
        value = self.password_edit()
        original = app.config_path.read_bytes()
        with self.pending_restart() as (tasks, stopped):
            with self.assertRaisesRegex(ValueError, '网关实例已变化'):
                app.change_password(value)
            value['instanceId'] = 'original'
            with self.assertRaisesRegex(ValueError, '密码长度'):
                app.change_password({**value, 'password': 'short'})
            self.changed_tasks(app.change_password, value, tasks, stopped)
            self.assertEqual(app.config_path.read_bytes(), original)

    def test_password_restart_keeps_only_paired_phones(self):
        app = self.desktop
        auth = Auth(app.config()['auth'], app.data_dir)
        phone, _ = auth.new_session('192.0.2.1', 'BridgeMobile/0.1-iOS')
        auth.new_session('192.0.2.2', 'Safari')
        app.start(wait_ready=True)
        value = self.password_edit()
        original = value['instanceId']
        with self.assertRaisesRegex(ValueError, '网关实例已变化'):
            app.change_password({**value, 'instanceId': 'stale'})
        self.assertEqual(app.status()['instanceId'], original)
        with patch('bridge.app.desktop.save_settings', side_effect=AssertionError('notification write')):
            result = app.change_password(value)
        self.assertTrue(result['saved'])
        self.assertTrue(app.status()['running'], result.get('restartError'))
        self.assertNotEqual(app.status()['instanceId'], original)
        self.assertEqual([s['id'] for s in app.devices({'action': 'list'})['sessions']], [auth.key(phone)])
        self.assertFalse(app.snapshot()['credentialsAvailable'])
        edit = self.password_edit(password='another-test-password', revokeBoundDevices=True)
        app.change_password(edit)
        self.assertTrue(app.status()['running'])
        self.assertEqual(app.devices({'action': 'list'})['sessions'], [])

    def test_password_restart_recovers_write_failure_and_reports_start_failure(self):
        app = self.desktop
        app.start(wait_ready=True)
        value = self.password_edit()
        old = app.config()['auth']
        with patch('bridge.app.desktop.write_json', side_effect=OSError('write failed')), self.assertRaisesRegex(OSError, 'write failed'):
            app.change_password(value)
        self.assertEqual(app.config()['auth'], old)
        self.assertTrue(app.status()['running'])
        value['instanceId'] = app.status()['instanceId']
        with patch.object(app, 'start', side_effect=ValueError('start failed')) as start:
            result = app.change_password(value)
        start.assert_called_once()
        self.assertEqual(result['restartError'], 'start failed')
        self.assertFalse(app.status()['running'])
        committed = app.config()['auth']
        self.assertNotEqual(committed['hash'], old['hash'])
        retry = {'dataDir': value['dataDir'], 'port': self.port, 'passwordRevision': result['passwordRevision']}
        with self.assertRaises(ValueError):
            app.retry_password_start({**retry, 'port': 0})
        app.retry_password_start(retry)
        self.assertTrue(app.status()['running'])
        self.assertEqual(app.config()['auth'], committed)

    def test_offline_password_change_uses_only_saved_identity_and_reports_cleanup_failure(self):
        app = self.desktop
        edit = self.password_edit(revokeBoundDevices=True)
        prefs = (app.data_dir/'desktop.json').read_bytes()
        with self.assertRaises(ValueError):
            app.change_password({**edit, 'notifications': {'enabled': True, 'topic': ''}})
        config = app.config()
        config['auth'].update(mode='none', username='other', sessionHours=48)
        write_json(app.config_path, config)
        with self.assertRaisesRegex(ValueError, '设置已变化'):
            app.change_password(edit)
        with self.assertRaisesRegex(ValueError, '保留手机绑定'):
            app.change_password(self.password_edit())

        unlink = Path.unlink

        def deny_credential_cleanup(path, *args, **kwargs):
            if path == app.data_dir/'首次登录.txt':
                raise PermissionError(path)
            return unlink(path, *args, **kwargs)

        with patch.object(Path, 'unlink', deny_credential_cleanup):
            result = app.change_password(self.password_edit(revokeBoundDevices=True))
        self.assertTrue(result['saved'])
        self.assertIn('cleanupError', result)
        self.assertFalse(app.status()['running'])
        self.assertEqual((app.data_dir/'desktop.json').read_bytes(), prefs)
        self.assertNotIn('password', app.read_credentials({}))
        self.assertNotIn('temporary-test-password', app.config_path.read_text(encoding='utf-8'))
        self.assertEqual(app.snapshot()['auth'], {'mode': 'none', 'username': 'other', 'sessionHours': 48,
                                                  'rememberHours': 168, 'mobileHours': 0})
        with self.assertRaisesRegex(ValueError, '不同的新密码'):
            app.change_password(self.password_edit(revokeBoundDevices=True))
        later = app.snapshot()
        later['auth']['mode'] = 'password'
        committed = app.config()['auth']['hash']
        app.save(later)
        self.assertEqual(app.config()['auth']['hash'], committed)
        self.assertEqual(app.config()['auth']['mode'], 'password')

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
