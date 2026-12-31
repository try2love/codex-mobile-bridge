"""Manual bundles bind one authenticated local profile without native lifecycle."""
import json
import os
import sqlite3
import tempfile
import threading
import unittest
import uuid
import zipfile
import tarfile
from http.server import BaseHTTPRequestHandler, ThreadingHTTPServer
from pathlib import Path
from unittest.mock import patch

from bridge.clients.deepseek.manual import ManualDeepSeek, export_package, package_files, discover_plugins
from bridge.clients.manager import DesktopSessions

ROOT = Path(__file__).resolve().parents[1]


class ManualPluginTests(unittest.TestCase):
    def setUp(self):
        self.temp = tempfile.TemporaryDirectory(dir=ROOT/'.tmp')
        self.addCleanup(self.temp.cleanup)
        self.root = Path(self.temp.name).resolve()
        self.directory = self.root/'home/profiles/fixture/codex-mobile-bridge'
        self.directory.mkdir(parents=True, mode=0o700)
        self.package = self.root/'plugin'
        self.package.mkdir()
        for name, value in package_files().items():
            (self.package/name).write_bytes(value)
        self.binding = {'protocol': 1, 'home': str(self.root/'home'), 'profile': 'fixture',
                        'profileDirectory': str(self.directory.parent), 'directory': str(self.directory),
                        'instanceId': str(uuid.uuid4()), 'packageDirectory': str(self.package)}
        self.save('binding.json', self.binding)
        self.save('connection.json', {'token': 'a'*64, 'endpoint': str(self.directory/'endpoint.json'),
                                      'instanceId': self.binding['instanceId']})
        owner = self
        self.calls = []
        self.requests = []
        self.running_plugin = None
        class Handler(BaseHTTPRequestHandler):
            def log_message(self, *args): pass
            def do_POST(self):
                request = json.loads(self.rfile.read(int(self.headers['Content-Length'])))
                owner.calls.append(request['action'])
                owner.requests.append(request)
                if self.headers.get('Authorization') != 'Bearer '+'a'*64:
                    self.send_response(403); self.end_headers(); return
                data = json.dumps({'connected': True, 'configured': True, 'bridgeRevision': (owner.running_plugin or {}).get('revision', 11),
                                   'plugin': owner.running_plugin, 'sessions': [], 'status': 'accepted', 'current': {'label': 'Fixture'}}).encode()
                if request['action'] == 'status' and getattr(owner, 'negotiates', False):
                    reply = json.loads(data)
                    reply['bridgeRevision'] = request['body'].get('revision', reply['bridgeRevision'])
                    data = json.dumps(reply).encode()
                self.send_response(200); self.send_header('Content-Length', str(len(data)))
                self.end_headers(); self.wfile.write(data)
        self.server = ThreadingHTTPServer(('127.0.0.1', 0), Handler)
        self.thread = threading.Thread(target=self.server.serve_forever, kwargs={'poll_interval': .01})
        self.thread.start()
        self.addCleanup(self.close_server)
        self.save('endpoint.json', {'port': self.server.server_port, 'pid': os.getpid(), 'generation': 'fixture'})

    def close_server(self):
        self.server.shutdown(); self.thread.join(); self.server.server_close()

    def save(self, name, value):
        path = self.directory/name
        path.write_text(json.dumps(value)); path.chmod(0o600)

    def manager(self):
        manager = DesktopSessions(self.root/'gateway', gateway_running=True)
        manager.config['enabled'] = {'codex': False, 'claude': False, 'deepseek': False}
        self.addCleanup(manager.close)
        return manager

    def bind(self, manager):
        return manager.control({'action': 'bind-deepseek-plugin', 'file': str(self.directory/'binding.json')})

    def test_scan_profiles_without_executable_discovery_or_network(self):
        manager = self.manager()
        with patch('bridge.clients.deepseek.manual.DeepSeek.call', side_effect=AssertionError('scan must not connect')):
            candidates = manager.control({'action': 'scan-deepseek-plugins', 'home': str(self.root/'home')})['candidates']
        self.assertEqual(candidates, [{'profile': 'fixture', 'file': str(self.directory/'binding.json')}])
        self.assertNotIn('deepseekManualBinding', manager.config)
        self.assertEqual(self.calls, [])
        (self.root/'home/profiles/alias').symlink_to(self.directory.parent)
        self.assertEqual(len(discover_plugins(str(self.root/'home'))), 1)
        self.save('binding.json', {**self.binding, 'home': str(self.root/'unrelated')})
        self.assertEqual(discover_plugins(str(self.root/'home')), [])
        self.assertEqual(discover_plugins(str(self.root/'not-installed')), [])

    def test_unloaded_bound_profile_points_to_reload_instead_of_desktop_install(self):
        self.modern()
        adapter = ManualDeepSeek(self.directory/'binding.json')
        before = (self.directory/'binding.json').read_bytes()
        (self.directory/'endpoint.json').unlink()
        with self.assertRaisesRegex(Exception, '档案“fixture”.*重新加载.*无需重复安装'):
            adapter.call('list')
        self.assertEqual((self.directory/'binding.json').read_bytes(), before)
        self.assertEqual(self.calls, [])

    def test_export_contains_same_host_and_no_private_state(self):
        result = export_package(str(self.root))
        with zipfile.ZipFile(result['path']) as archive:
            self.assertEqual(len(archive.namelist()), 8)
            self.assertEqual(archive.read('dsh-codex-mobile-bridge/host.mjs'),
                             (ROOT/'bridge/clients/deepseek/host.mjs').read_bytes())
            self.assertFalse(any('connection' in name or 'binding' in name for name in archive.namelist()))
        with tarfile.open(result['tarPath']) as archive:
            self.assertEqual(set(archive.getnames()), {'package/'+name for name in package_files()})
            manifest = json.load(archive.extractfile('package/package.json'))
            self.assertEqual(manifest['engines']['dsh'], '*')
        with self.assertRaises(FileExistsError): export_package(str(self.root))
        other = self.root/'again'
        other.mkdir()
        second = export_package(str(other))
        self.assertEqual((result['sha256'], result['tarSha256']), (second['sha256'], second['tarSha256']))

    def modern(self, version='0.2.0', revision=11):
        plugin = {'name': 'dsh-codex-mobile-bridge', 'version': version, 'protocol': 1, 'revision': revision}
        manifest = json.loads((self.package/'package.json').read_text())
        manifest.update(version=version, dshBridge={'protocol': 1, 'revision': revision})
        (self.package/'package.json').write_text(json.dumps(manifest))
        self.binding['plugin'] = plugin
        self.save('binding.json', self.binding)
        self.running_plugin = plugin.copy()
        return plugin

    def test_local_update_check_does_not_contact_or_change_the_plugin(self):
        from bridge.clients.deepseek.manual import plugin_update
        self.modern('0.2.0', 9)
        manager = self.manager()
        self.bind(manager)
        saved = manager.config['deepseekManualBinding']
        files = (manager.config_path, self.directory/'connection.json', self.directory/'binding.json')
        before = [path.read_bytes() for path in files]
        self.calls.clear()
        with patch.object(manager, 'status', return_value={}):
            info = manager.control({'action': 'status'})['deepseekPlugin']
        self.assertEqual(info, {'installed': '0.2.0', 'available': '0.2.3', 'state': 'update'})
        with patch.object(manager, 'clients_status', return_value={'clients': []}):
            self.assertEqual(manager.control({'action': 'clients'})['deepseekPlugin'], info)
        self.assertEqual([path.read_bytes() for path in files], before)
        self.assertEqual(plugin_update(None), {'available': '0.2.3', 'state': 'unbound'})
        for release, expected in [('0.2.2', 'update'), ('0.2.3-rc.1', 'update'), ('0.2.3+build.1', 'compatible'),
                                  ('0.2.10', 'compatible'), ('1.0.0', 'compatible')]:
            self.modern(release)
            self.assertEqual(plugin_update(saved)['state'], expected)
        self.modern('0.3.0', 14)
        self.assertEqual(plugin_update(saved)['state'], 'incompatible')
        self.modern('0.2.1', 11)
        (self.package/'package.json').write_bytes(package_files()['package.json'])
        self.assertEqual(plugin_update(saved), {'installed': '0.2.3', 'available': '0.2.3', 'state': 'reload'})
        self.assertEqual(plugin_update(dict(saved, instanceId='changed'))['state'], 'unverified')
        self.assertEqual(self.calls, [])

    def test_export_does_not_invalidate_an_active_binding_or_pending_resume(self):
        manager = self.manager()
        self.modern()
        self.bind(manager)
        manager.config['enabled']['deepseek'] = True
        manager.pending_resumes['deepseek']['sid'] = 'pending'
        epochs = (manager.binding_epochs.copy(), manager.read_epochs.copy())
        self.calls.clear()
        package = manager.control({'action': 'export-deepseek-plugin', 'destination': str(self.root)})
        self.assertTrue(Path(package['tarPath']).is_file())
        self.assertEqual(epochs, (manager.binding_epochs, manager.read_epochs))
        self.assertEqual(manager.pending_resumes['deepseek'], {'sid': 'pending'})
        self.assertEqual(self.calls, [])

    def test_compatible_patch_and_handshake_not_source_equality(self):
        self.modern('0.2.3')
        (self.package/'host.mjs').write_text('// independently installed compatible patch')
        adapter = ManualDeepSeek(self.directory/'binding.json')
        self.assertFalse(adapter.call('status')['updateRequired'])
        self.modern('0.2.4')
        self.assertTrue(adapter.call('status')['connected'])
        self.running_plugin['revision'] = 12
        before = self.calls.count('send')
        with self.assertRaisesRegex(Exception, '运行版本'): adapter.call('send')
        self.assertEqual(self.calls.count('send'), before)

    def install_current(self, name='release-022'):
        self.package = self.root/name
        self.package.mkdir()
        for file, content in package_files().items():
            (self.package/file).write_bytes(content)
        manifest = json.loads((self.package/'package.json').read_bytes())
        self.running_plugin = {'name': manifest['name'], 'version': manifest['version'], **manifest['dshBridge']}
        self.binding.update(packageDirectory=str(self.package), plugin=self.running_plugin)
        self.save('binding.json', self.binding)
        self.negotiates = True

    def test_verified_directory_move_preserves_identity_and_checks_each_generation(self):
        self.modern('0.2.0', 9)
        manager = self.manager()
        self.bind(manager)
        adapter = manager.adapters['deepseek']
        paths = [manager.config_path, self.directory/'connection.json']
        before = [path.read_bytes() for path in paths]
        self.assertEqual(self.requests[-1]['body'], {})
        self.install_current()
        self.assertEqual(adapter.call('status')['bridgeRevision'], 13)
        self.assertEqual(self.requests[-1]['body'], {'revision': 13, 'identityOnly': False})
        self.assertEqual(adapter.call('list')['sessions'], [])
        self.assertEqual(self.requests[-2]['body'], {'revision': 13, 'identityOnly': True})
        self.assertEqual([path.read_bytes() for path in paths], before)
        self.assertEqual(adapter.binding, self.binding)
        self.negotiates = False
        with self.assertRaisesRegex(ValueError, '运行版本'):
            adapter.call('send')
        self.assertNotIn('send', self.calls)
        self.install_current('replacement')
        (self.package/'host.mjs').write_text('// other source')
        count = len(self.calls)
        with self.assertRaisesRegex(ValueError, '核对来源'):
            adapter.call('send')
        self.assertEqual(len(self.calls), count)

    def test_changed_endpoint_between_handshake_and_command_never_receives_the_write(self):
        from bridge.clients.deepseek.adapter import DeepSeek
        self.install_current()
        adapter = ManualDeepSeek(self.directory/'binding.json')
        original = DeepSeek.call
        def reloaded(client, action, *args, **kwargs):
            value = original(client, action, *args, **kwargs)
            if action == 'status':
                self.save('endpoint.json', {'port': self.server.server_port, 'pid': os.getpid(), 'generation': 'new'})
            return value
        with patch.object(DeepSeek, 'call', reloaded):
            with self.assertRaisesRegex(ValueError, '本次操作未发送'):
                adapter.call('send', 'sid', {'text': 'do not send'})
        self.assertEqual(self.calls, ['status'])

    def test_original_binding_recovers_after_gateway_starts_during_package_reload(self):
        self.modern('0.2.1')
        manager = self.manager()
        self.bind(manager)
        manager.config['enabled']['deepseek'] = True
        manager._save_client_settings(manager.config)
        (self.package/'package.json').write_bytes(package_files()['package.json'])
        restored = DesktopSessions(self.root/'gateway', gateway_running=True)
        self.addCleanup(restored.close)
        self.assertFalse(restored.status()['deepseek']['connected'])
        self.assertIn('重新加载', restored.deepseek_restore_error)
        self.install_current()
        self.assertTrue(restored.status()['deepseek']['connected'])
        self.assertIsNone(restored.deepseek_restore_error)
        self.assertEqual(restored.adapters['deepseek'].binding['instanceId'], self.binding['instanceId'])

    def test_new_release_with_same_wire_contract_remains_compatible(self):
        for version in ('0.3.0', '1.0.0', '1.1.0-rc.1+fixture'):
            self.modern(version)
            self.assertTrue(ManualDeepSeek(self.directory/'binding.json').call('status')['connected'])

    def test_unknown_protocol_and_malformed_release_rejected_before_traffic(self):
        for version, revision in [('invalid', 11), ('0.2.0', 10), ('0.2.0', 14)]:
            self.modern(version, revision)
            with self.assertRaisesRegex(ValueError, '不兼容'): ManualDeepSeek(self.directory/'binding.json')
        self.assertEqual(self.calls, [])

    def test_preview_is_read_only_and_confirmed_instance_is_rechecked(self):
        self.modern()
        manager = self.manager()
        preview = manager.control({'action': 'preview-deepseek-plugin', 'file': str(self.directory/'binding.json')})
        self.assertEqual(preview['profile'], 'fixture')
        self.assertNotIn('deepseekManualBinding', manager.config)
        self.assertEqual(self.calls, ['status'])
        with self.assertRaisesRegex(ValueError, '实例已改变'):
            manager.control({'action': 'bind-deepseek-plugin', 'file': preview['file'], 'instanceId': str(uuid.uuid4())})
        self.assertNotIn('deepseekManualBinding', manager.config)

    def test_bind_checks_source_identity_and_credentials_before_traffic(self):
        adapter = ManualDeepSeek(self.directory/'binding.json')
        self.assertEqual(adapter.call('status')['bindingMode'], 'manual')
        self.assertFalse(adapter.call('status')['nativeQuit'])
        self.save('connection.json', {'token': 'b'*64, 'endpoint': str(self.directory/'endpoint.json'),
                                      'instanceId': self.binding['instanceId']})
        before = len(self.calls)
        with self.assertRaisesRegex(ValueError, '凭据已改变'): adapter.call('send')
        self.assertEqual(len(self.calls), before)
        (self.package/'host.mjs').write_text('different plugin')
        preserved = {path: path.read_bytes() for path in self.directory.iterdir() if path.is_file()}
        with self.assertRaisesRegex(ValueError, '升级插件.*原绑定和凭据保留'):
            ManualDeepSeek(self.directory/'binding.json')
        self.assertEqual(preserved, {path: path.read_bytes() for path in preserved})

    def test_changed_instance_and_symlink_are_rejected(self):
        with self.assertRaisesRegex(ValueError, '实例已改变'):
            ManualDeepSeek(self.directory/'binding.json', str(uuid.uuid4()))
        path = self.directory/'binding.json'; path.rename(path.with_suffix('.saved'))
        path.symlink_to(path.with_suffix('.saved'))
        with self.assertRaisesRegex(ValueError, '权限不安全'): ManualDeepSeek(path)

    def test_bind_requires_disabled_access_and_preserves_official_settings(self):
        manager = self.manager()
        manager.config.update(deepseekHome='/official-home', deepseekAdapterDirectory='/official-connector')
        manager.config['enabled']['deepseek'] = True
        with self.assertRaisesRegex(ValueError, '先仅停用'): self.bind(manager)
        self.assertEqual(self.calls, [])
        manager.config['enabled']['deepseek'] = False
        self.assertTrue(self.bind(manager)['bound'])
        self.assertEqual(manager.config['deepseekHome'], '/official-home')
        self.assertEqual(manager.config['deepseekAdapterDirectory'], '/official-connector')
        self.assertTrue(manager.adapters['deepseek'].receipts_path.is_file())
        self.assertFalse(manager.control({'action': 'unbind-deepseek-plugin'})['bound'])
        self.assertTrue((self.directory/'connection.json').is_file())

    def test_binding_closes_receipt_initialization_connection(self):
        manager = self.manager()
        original = sqlite3.connect
        opened = []
        def connect(*args, **kwargs):
            connection = original(*args, **kwargs)
            opened.append(connection)
            return connection
        with patch('bridge.clients.manager.sqlite3.connect', side_effect=connect):
            self.bind(manager)
        self.assertEqual(len(opened), 1)
        with self.assertRaises(sqlite3.ProgrammingError):
            opened[0].execute('SELECT 1')

    def test_scan_and_startup_never_launch_or_replace_manual_instance(self):
        manager = self.manager(); self.bind(manager)
        adapter = manager.adapters['deepseek']
        discovered = {p: {'id': p, 'installed': False, 'dataDirectory': '/other'} for p in ('codex','claude','deepseek')}
        with patch('bridge.clients.discovery.discover_clients', return_value=discovered), \
             patch('bridge.clients.lifecycle.inspect_clients', return_value={}), \
             patch('bridge.clients.lifecycle.launch_client') as launch:
            manager.scan()
            self.assertIs(manager.adapters['deepseek'], adapter)
            rows = manager.toggle_client({'provider': 'deepseek', 'enabled': True})['clients']
            row = next(row for row in rows if row['id']=='deepseek')
            self.assertTrue(row['connected']); self.assertFalse(row['canForceQuit'])
            manager.start_enabled()
            launch.assert_not_called()
            with self.assertRaisesRegex(ValueError, '仅支持停用'):
                manager.toggle_client({'provider': 'deepseek', 'enabled': False, 'quitDesktop': True})
            with self.assertRaisesRegex(ValueError, '不管理第三方'):
                manager.recover_deepseek({'action': 'deepseek-recovery-preview'})
        self.assertNotIn('quit', self.calls)

    def test_manual_accounts_are_read_only_and_notifications_use_same_adapter(self):
        manager = self.manager(); self.bind(manager)
        self.assertTrue(manager.client_accounts('deepseek', {})['readOnly'])
        for operation in ('save-api', 'switch', 'import'):
            with self.assertRaisesRegex(ValueError, '第三方客户端'):
                manager.client_accounts('deepseek', {'operation': operation})
        manager.config['enabled']['deepseek'] = True
        manager.notification_rows()
        self.assertIn('list', self.calls)
        self.assertFalse(any(action in self.calls for action in ('create','send','quit')))

    def test_new_bindings_pin_the_credential_across_restart_and_legacy_bindings_still_restore(self):
        self.modern('0.2.1')
        manager = self.manager()
        self.bind(manager)
        saved = manager.config['deepseekManualBinding']
        self.assertNotIn('credentialSha256', manager.control({'action':'status'})['deepseekBinding'])
        saved.pop('credentialSha256')
        manager._save_client_settings(manager.config)
        legacy = DesktopSessions(self.root/'gateway', gateway_running=True)
        self.addCleanup(legacy.close)
        self.assertTrue(legacy.adapters['deepseek'].call('status')['connected'])
        self.bind(manager)
        config = json.loads((self.directory/'connection.json').read_bytes())
        self.save('connection.json', dict(config, token='b'*64))
        self.calls.clear()
        restored = DesktopSessions(self.root/'gateway', gateway_running=True)
        self.addCleanup(restored.close)
        with self.assertRaisesRegex(ValueError, '无法验证'):
            restored.adapters['deepseek']
        self.assertEqual(self.calls, [])

    def test_restore_fails_closed_after_identity_change(self):
        manager = self.manager(); self.bind(manager)
        self.binding['instanceId'] = str(uuid.uuid4()); self.save('binding.json', self.binding)
        restored = DesktopSessions(self.root/'gateway', gateway_running=True)
        self.addCleanup(restored.close)
        self.assertIsNone(restored.adapters.get('deepseek'))
        with self.assertRaisesRegex(Exception, '无法验证'): restored.call('deepseek', 'list')
        self.assertIn('不会切换到其他实例', restored.deepseek_restore_error)
        with self.assertRaisesRegex(Exception, '无法验证'): restored.client_accounts('deepseek', {})


if __name__ == '__main__': unittest.main()
