import hashlib
import io
import json
import tempfile
import unittest
from contextlib import closing
from pathlib import Path
from unittest.mock import Mock, patch

from bridge.clients.deepseek.adapter import DeepSeek, MARKER, BRIDGE_REVISION
from bridge.clients.errors import BridgeUnavailable, DesktopInternalError
from bridge.clients.deepseek.setup import insertion, legacy_account_configured
from bridge.clients.deepseek import provenance


class DeepSeekInsertionTests(unittest.TestCase):
    def test_flow_folding_preserves_scalar_values(self):
        """Match Harness's quoted YAML folding without loading user YAML."""
        cases = [
            ('Application\n    Support', 'Application Support'),
            ('Application \t\n \tSupport', 'Application Support'),
            ('Application\n \t\n    Support', 'Application\nSupport'),
            ('Application\n\n\n    Support', 'Application\n\nSupport'),
            ('Application\\\n    Support', 'ApplicationSupport'),
            ('Application  \\\n    Support', 'Application  Support'),
            (r'Application\nSupport', 'Application\nSupport'),
            ('Application'+'\\'*2+'\n    Support', 'Application\\ Support'),
            (r'应用 \"quoted\" \\path'+'\n    Support', '应用 "quoted" \\path Support'),
        ]
        for newline in ('\n', '\r\n'):
            for raw, expected in cases:
                with self.subTest(newline=newline, raw=raw):
                    text = MARKER+newline+'- {"value": "'+raw.replace('\n', newline)+'"}'+newline
                    self.assertEqual(insertion(text)[0], {'value': expected})

    def test_folded_paths_preserve_original_block_offsets(self):
        """Keep path characters and unrelated patch bytes across both line endings."""
        paths = ['/Users/example/Library/Application Support/bridge/connection.json',
                 r'C:\Users\example\Application Support\bridge\connection.json',
                 '/Users/示例/Application Support/引号"与反斜线\\/connection.json']
        for newline in ('\n', '\r\n'):
            for path in paths:
                with self.subTest(newline=newline, path=path):
                    expected = {'insert': [{'id': 'codex-mobile-desktop',
                                           'name': 'file:///tmp/mobile-host.mjs',
                                           'config': {'configPath': path}}]}
                    scalar = json.dumps(path, ensure_ascii=False)
                    flow = json.dumps(expected, ensure_ascii=False).replace(
                        scalar, scalar.replace(' ', newline+'    ', 1))
                    prefix = '- id: user-setting'+newline+'  config: !!js "never execute"'+newline
                    suffix = '- id: later-user-setting'+newline+'  config: true'+newline
                    text = prefix+MARKER+newline+'- '+flow+newline+suffix
                    entry, start, end = insertion(text)
                    self.assertEqual(entry, expected)
                    self.assertEqual(text[:start]+text[end:], prefix+suffix)

    def test_folded_duplicate_keys_and_unknown_forms_are_rejected(self):
        """Preserve duplicate-key checks and the accepted flow subset."""
        for flow in ['{"config Path": 1, "config\n    Path": 2}',
                     "{'insert': []}", '{"insert": *alias}', '{"insert": []']:
            with self.subTest(flow=flow):
                with self.assertRaises(ValueError):
                    insertion(MARKER+'\n- '+flow+'\n')


class DeepSeekMigrationTests(unittest.TestCase):
    def setUp(self):
        root = Path(__file__).resolve().parents[1]/'.tmp'
        root.mkdir(exist_ok=True)
        self.temp = tempfile.TemporaryDirectory(dir=root)
        self.addCleanup(self.temp.cleanup)
        self.root = Path(self.temp.name).resolve()
        self.home = self.root/'dsh'
        self.profile = self.home/'profiles/desktop/cordis.patch.yml'
        self.profile.parent.mkdir(parents=True)
        self.profile.write_text('- id: user-setting\n  config: !!js "do not evaluate"\n')
        self.old = DeepSeek(self.root/'Application Support/desktop-lab/desktop-sessions/deepseek', self.home)
        self.old.ensure_installed()
        self.new_path = self.root/'new-preview/desktop-sessions/deepseek'
        self.new = DeepSeek(self.new_path, self.home)

    def normalize(self):
        text = self.profile.read_text()
        entry = json.loads(self.old._line()[2:])
        flow = '- '+json.dumps(entry, ensure_ascii=False, indent=2)
        flow = flow.replace('mobile-host.mjs', 'mobile-\\\n              host.mjs')
        flow = flow.replace('/desktop-lab/', '/desktop-\\\n                  lab/')
        self.profile.write_text(text.split(MARKER)[0]+MARKER+'\n'+flow+'\n- id: later-user-setting\n  config: true\n')

    def installed_artifact(self, name='revision3-host.mjs', revision=3, *, crlf=False):
        content = (Path(__file__).parent/'fixtures/deepseek'/name).read_bytes()
        if crlf:
            content = content.replace(b'\r\n', b'\n').replace(b'\n', b'\r\n')
        (self.old.directory/'mobile-host.mjs').write_bytes(content)
        # Model the trusted installer writing its own artifact, not a hash stub
        # that tells the verifier arbitrary bytes belong to a known release.
        previous = provenance.read_receipt(self.home, self.old.directory)
        with patch.object(provenance, 'packaged_source', return_value=(content, {'protocol': 1, 'revision': revision})):
            self.old._record_installation(content, previous=previous)
        return content

    def legacy(self):
        return self.installed_artifact()

    def grant(self, *, issuer='https://platform.deepseek.com', token='private-test-token', kind='grant'):
        path = self.home/'.credentials.yaml'
        path.write_text('version: 1\nrecords:\n  deepseek-account-platform/default:\n    kind: '+kind+
                        '\n    payload:\n      version: 1\n      token: '+json.dumps(token)+
                        '\n      issuer: '+issuer+'\n')
        path.chmod(0o600)
        return path

    def test_normalized_same_owner_install_and_uninstall_preserve_user_settings(self):
        self.normalize()
        before = self.profile.read_text()
        self.assertEqual(insertion(before)[0], json.loads(self.old._line()[2:]))
        self.assertTrue(self.old.installation_status()['installed'])
        self.assertFalse(self.old.ensure_installed()['changed'])
        self.assertEqual(self.profile.read_text(), before)
        self.old.uninstall()
        after = self.profile.read_text()
        self.assertNotIn(MARKER, after)
        self.assertIn('config: !!js "do not evaluate"', after)
        self.assertIn('- id: later-user-setting\n  config: true', after)

    def test_folded_config_path_reuses_connector_without_rewriting(self):
        """A Harness save must not invalidate or replace the owned connector."""
        self.normalize()
        self.profile.write_text(self.profile.read_text().replace(
            'Application Support', 'Application\n              Support'))
        paths = [*self.old.directory.iterdir(), self.profile]
        before = {path: (path.read_bytes(), path.stat().st_mtime_ns) for path in paths}
        self.assertTrue(self.old.installation_status()['installed'])
        self.assertFalse(self.old.ensure_installed()['changed'])
        self.assertTrue(self.new.discover_existing()['reused'])
        self.assertEqual(self.new.directory, self.old.directory)
        self.assertFalse(self.new_path.exists())
        self.assertEqual(before, {path: (path.read_bytes(), path.stat().st_mtime_ns) for path in paths})
        self.old.uninstall()
        after = self.profile.read_text()
        self.assertNotIn(MARKER, after)
        self.assertIn('config: !!js "do not evaluate"', after)
        self.assertIn('- id: later-user-setting\n  config: true', after)

    def test_known_old_adapter_reuses_endpoint_and_shared_ledger_without_any_write(self):
        self.legacy()
        self.normalize()
        endpoint = self.old.directory/'endpoint.json'
        endpoint.write_text('{"port":32123,"pid":4321}')
        snapshot = {p: (p.read_bytes(), p.stat().st_mtime_ns) for p in self.old.directory.iterdir()}
        snapshot[self.profile] = (self.profile.read_bytes(), self.profile.stat().st_mtime_ns)
        result = self.new.ensure_installed()
        self.assertTrue(result['reused'])
        self.assertTrue(result['legacyProtocol'])
        self.assertTrue(result['protocolReady'])
        self.assertTrue(result['restartRequired'])
        self.assertEqual(self.new.directory, self.old.directory)
        self.assertEqual(self.new.receipts_path, self.old.directory.parent/'requests.sqlite')
        self.assertFalse(self.new_path.exists())
        self.assertEqual(snapshot, {p: (p.read_bytes(), p.stat().st_mtime_ns) for p in snapshot})
        self.assertTrue(self.new.ensure_installed()['reused'])

    def test_real_compatible_artifact_survives_gateway_source_change_without_writes(self):
        for crlf in (False, True):
            self.installed_artifact('revision11-host.mjs', 11, crlf=crlf)
            before = {path: (path.read_bytes(), path.stat().st_mtime_ns) for path in
                      (*self.old.directory.iterdir(), self.profile, provenance.receipt_path(self.home, self.old.directory))}
            adapter = DeepSeek(self.new_path, self.home)
            found = adapter.discover_existing()
            self.assertTrue(found['reused'])
            self.assertFalse(found['updateRequired'])
            self.assertEqual(adapter.receipts_path, self.old.directory.parent/'requests.sqlite')
            self.assertEqual(before, {path: (path.read_bytes(), path.stat().st_mtime_ns) for path in before})
            self.assertFalse(self.new_path.exists())

    def test_actual_old_artifact_without_provenance_does_not_self_authorize(self):
        self.installed_artifact('revision11-host.mjs', 11)
        provenance.receipt_path(self.home, self.old.directory).unlink()
        before = {path: path.read_bytes() for path in (*self.old.directory.iterdir(), self.profile)}
        with self.assertRaisesRegex(ValueError, '缺少来源记录'):
            self.new.discover_existing()
        self.assertEqual(before, {path: path.read_bytes() for path in before})
        self.assertFalse(provenance.receipt_path(self.home, self.old.directory).exists())

    def test_current_source_lf_and_crlf_are_reused_as_current_without_writes(self):
        source = self.old.directory/'mobile-host.mjs'
        current = Path(__file__).resolve().parents[1]/'bridge/clients/deepseek/host.mjs'
        lf = current.read_bytes().replace(b'\r\n', b'\n')
        self.assertIn(b'\n', lf)
        for content in (lf, lf.replace(b'\n', b'\r\n')):
            with self.subTest(line_ending='CRLF' if b'\r\n' in content else 'LF'):
                source.write_bytes(content)
                before = {path: (path.read_bytes(), path.stat().st_mtime_ns)
                          for path in (*self.old.directory.iterdir(), self.profile)}
                adapter = DeepSeek(self.new_path, self.home)
                discovered = adapter.discover_existing()
                self.assertTrue(discovered['reused'])
                self.assertFalse(discovered['legacyProtocol'])
                self.assertFalse(discovered['updateRequired'])
                self.assertFalse(discovered['restartRequired'])
                self.assertTrue(adapter.ensure_installed()['reused'])
                self.assertEqual(adapter.directory, self.old.directory)
                self.assertEqual(before, {path: (path.read_bytes(), path.stat().st_mtime_ns)
                                          for path in before})
                self.assertFalse(self.new_path.exists())

        source.write_bytes(lf)
        original_read_bytes = Path.read_bytes
        def packaged_crlf(path):
            return lf.replace(b'\n', b'\r\n') if path == current else original_read_bytes(path)
        before = {path: (path.read_bytes(), path.stat().st_mtime_ns)
                  for path in (*self.old.directory.iterdir(), self.profile)}
        with patch.object(Path, 'read_bytes', autospec=True, side_effect=packaged_crlf):
            discovered = DeepSeek(self.new_path, self.home).discover_existing()
        self.assertTrue(discovered['reused'])
        self.assertFalse(discovered['legacyProtocol'])
        self.assertFalse(discovered['updateRequired'])
        self.assertEqual(before, {path: (path.read_bytes(), path.stat().st_mtime_ns)
                                  for path in before})

        for content in (lf.replace(b'\n', b'\r\n')+b'// modified code\r\n',
                        lf.replace(b'\n', b'\r\n', 1)):
            with self.subTest(modification='code' if b'modified code' in content else 'mixed endings'):
                source.write_bytes(content)
                before = {path: (path.read_bytes(), path.stat().st_mtime_ns)
                          for path in (*self.old.directory.iterdir(), self.profile)}
                with self.assertRaisesRegex(ValueError, '尚未修改配置|无法验证'):
                    self.new.ensure_installed()
                self.assertEqual(before, {path: (path.read_bytes(), path.stat().st_mtime_ns)
                                          for path in before})
                self.assertFalse(self.new_path.exists())

    def test_restore_saved_directory_is_checked_against_actual_insertion(self):
        self.assertTrue(self.new.use_existing(self.old.directory)['reused'])
        with self.assertRaisesRegex(ValueError, '尚未修改配置|无法验证'):
            self.new.use_existing(self.root/'unrelated')

    def test_revision_three_without_quit_is_readable_but_requires_explicit_update(self):
        self.legacy()
        credentials = (self.old.directory/'connection.json').read_bytes()
        (self.old.directory/'endpoint.json').write_text('{"port":32123,"pid":4321}')
        class Opener:
            def open(self, request, timeout):
                return io.BytesIO(json.dumps({'connected': True, 'bridgeRevision': 3, 'configured': True}).encode())
        with patch('bridge.clients.deepseek.adapter.urllib.request.build_opener', return_value=Opener()):
            for adapter in (self.new, self.old):
                self.assertTrue(adapter.ensure_installed()['updateRequired'])
                self.assertTrue(adapter.call('status')['updateRequired'])
        self.assertEqual(credentials, (self.old.directory/'connection.json').read_bytes())

    def test_changed_or_foreign_source_and_wrong_installation_home_fail_closed(self):
        before = self.profile.read_bytes()
        source = self.old.directory/'mobile-host.mjs'
        original_source = source.read_bytes()
        source.write_text('// not our recognized adapter')
        with self.assertRaisesRegex(ValueError, '尚未修改配置|无法验证'):
            self.new.ensure_installed()
        source.write_bytes(original_source)
        record = self.old.directory/'installation.json'
        saved = json.loads(record.read_text())
        record.write_text(json.dumps({**saved, 'home': str(self.root/'some-other-dsh')}))
        with self.assertRaisesRegex(ValueError, '尚未修改配置|无法验证'):
            self.new.ensure_installed()
        self.assertEqual(self.profile.read_bytes(), before)
        self.assertFalse(self.new_path.exists())

    def test_malformed_duplicate_and_unknown_yaml_are_not_repaired_as_owned(self):
        for value in [MARKER+'\n- !!js "anything"\n', MARKER+'\n- {"insert": []\n',
                      MARKER+'\n- {"insert": [], "insert": []}\n',
                      MARKER+'\n- {}\n'+MARKER+'\n- {}\n']:
            self.profile.write_text(value)
            with self.assertRaises(ValueError):
                self.new.ensure_installed()
            self.assertEqual(self.profile.read_text(), value)
        self.assertFalse(self.new_path.exists())

    def test_legacy_ready_requires_matching_live_catalog_and_stored_grant(self):
        self.legacy()
        self.grant()
        self.new.ensure_installed()
        (self.old.directory/'endpoint.json').write_text('{"port":32123,"pid":4321}')
        responses = {'status': {'connected': True}, 'list': {'sessions': [{'id': 'native-one'}]},
                     'catalog': {'models': [{'id': 'deepseek-account/deepseek-flash'}]}}
        class Opener:
            def open(self, request, timeout):
                return io.BytesIO(json.dumps(responses[json.loads(request.data)['action']]).encode())
        with patch('bridge.clients.deepseek.adapter.urllib.request.build_opener', return_value=Opener()):
            status = self.new.call('status')
            self.assertTrue(status['configured'])
            self.assertTrue(status['updateRequired'])
            self.assertEqual(status['configurationEvidence'], 'stored-account-and-catalog')
            self.assertNotIn('private-test-token', json.dumps(status))
            responses['catalog']['models'] = [{'id': 'other/model'}]
            self.assertFalse(self.new.call('status')['configured'])
            self.grant(token='')
            self.assertFalse(self.new.call('status')['configured'])

    def test_loaded_revision_and_missing_detail_capabilities_do_not_claim_modern_controls(self):
        self.new.ensure_installed()
        (self.old.directory/'endpoint.json').write_text('{"port":32123,"pid":4321}')
        responses = {'status': {'connected': True, 'configured': True}, 'detail': {
            'session': {'id': 'native-one'}, 'records': [{'event': {'seq': 1, 'type': 'assistant/message',
            'data': {'message': {'content': [{'type': 'text', 'text': 'old history'}]}}}}]}}
        class Opener:
            def open(self, request, timeout):
                return io.BytesIO(json.dumps(responses[json.loads(request.data)['action']]).encode())
        with patch('bridge.clients.deepseek.adapter.urllib.request.build_opener', return_value=Opener()):
            self.assertTrue(self.new.call('status')['updateRequired'])
            detail = self.new.call('detail', 'native-one')
            self.assertEqual(detail['messages'][0]['text'], 'old history')
            self.assertFalse(detail['capabilities']['attachments'])
            self.assertFalse(detail['capabilities']['send'])
            self.assertIn('更新', detail['notice'])
            responses['status']['bridgeRevision'] = BRIDGE_REVISION
            self.assertFalse(self.new.call('status')['updateRequired'])

    def test_credential_metadata_check_never_accepts_empty_foreign_or_executable_yaml(self):
        self.grant()
        self.assertTrue(legacy_account_configured(self.home))
        for kwargs in ({'issuer': 'https://another.example'}, {'token': ''}, {'kind': 'api-key'}):
            self.grant(**kwargs)
            self.assertFalse(legacy_account_configured(self.home))
        self.grant().write_text('version: 1\nrecords: !!js "never execute"')
        self.assertFalse(legacy_account_configured(self.home))

    def test_manager_restores_only_a_verified_saved_connector_directory(self):
        from bridge.clients.manager import DesktopSessions
        data = self.root/'preview-manager'
        settings = data/'desktop-sessions/settings.json'
        settings.parent.mkdir(parents=True)
        settings.write_text(json.dumps({'deepseekHome': str(self.home),
                                        'deepseekAdapterDirectory': str(self.old.directory)}))
        manager = DesktopSessions(data)
        try:
            self.assertEqual(manager.adapters['deepseek'].directory, self.old.directory)
            self.assertTrue(manager.adapters['deepseek'].reused)
            self.assertEqual(manager.adapters['deepseek'].receipts_path, self.old.directory.parent/'requests.sqlite')
        finally:
            manager.close()
        settings.write_text(json.dumps({'deepseekHome': str(self.home),
                                        'deepseekAdapterDirectory': str(self.root/'unrelated-directory')}))
        manager = DesktopSessions(data)
        try:
            self.assertIsNone(manager.adapters.get('deepseek'))
            manager.config['enabled'] = {'deepseek': True}
            with patch.object(DeepSeek, 'call') as native:
                with self.assertRaisesRegex(ValueError, '请重新扫描'):
                    manager.call('deepseek', 'list')
                self.assertEqual(manager.config['setup']['deepseek']['setupStatus'], 'failed')
                with self.assertRaisesRegex(ValueError, '请重新扫描'):
                    manager.require_enabled('deepseek')
                row = next(row for row in manager.clients()['clients'] if row['id'] == 'deepseek')
                self.assertFalse(row['configured'])
                self.assertFalse(row['connected'])
                native.assert_not_called()
        finally:
            manager.close()

    def test_connected_recovered_scan_skips_all_launch_and_restart_operations(self):
        from bridge.clients.manager import DesktopSessions
        self.normalize()
        data = self.root/'scan-manager'
        manager = DesktopSessions(data)
        discovered = {provider: {'id': provider, 'installed': provider == 'deepseek',
                                'dataDirectory': str(self.home), 'executable': '/fixture/Harness',
                                'desktopProfileReady': True} for provider in ('codex', 'claude', 'deepseek')}
        manager.config['setup'] = {'deepseek': {'setupStatus': 'restart-required', 'restartConnected': True}}
        manager.deepseek_restore_error = '已有 Harness 接入无法验证，请重新扫描'
        try:
            with patch('bridge.clients.discovery.discover_clients', return_value=discovered), \
                    patch('bridge.app.desktop.Desktop.preferences', return_value={}), \
                    patch.object(DeepSeek, 'call', return_value={'connected': True, 'configured': True, 'bridgeRevision': BRIDGE_REVISION}), \
                    patch('bridge.clients.lifecycle.launch_deepseek') as launch:
                result = manager.scan()
            launch.assert_not_called()
            row = next(row for row in result['clients'] if row['id'] == 'deepseek')
            self.assertTrue(row['configured'])
            self.assertFalse(row['enabled'])
            self.assertEqual(row['setupStatus'], 'ready')
            self.assertEqual(row['reason'], '接入配置已就绪')
            self.assertIsNone(manager.deepseek_restore_error)
            saved = json.loads(manager.config_path.read_text())
            self.assertEqual(saved['deepseekAdapterDirectory'], str(self.old.directory))
            self.assertNotIn('restartEndpoint', saved['setup']['deepseek'])
        finally:
            manager.close()
        reopened = DesktopSessions(data)
        try:
            self.assertTrue(reopened.adapters['deepseek'].reused)
            self.assertEqual(reopened.adapters['deepseek'].directory, self.old.directory)
        finally:
            reopened.close()


    def test_old_source_is_reported_as_needing_upgrade_without_scan_writes(self):
        self.legacy()
        before = (self.old.directory/'mobile-host.mjs').read_bytes()
        result = self.new.ensure_installed()
        self.assertTrue(result['updateRequired'])
        self.assertTrue(result['restartRequired'])
        self.assertEqual((self.old.directory/'mobile-host.mjs').read_bytes(), before)

    def test_explicit_update_keeps_credentials_receipts_profile_and_endpoint(self):
        self.legacy()
        self.normalize()
        self.grant()
        (self.old.directory/'endpoint.json').write_text('{"port":32123,"pid":4321}')
        ledger = self.old.directory.parent/'requests.sqlite'
        ledger.write_bytes(b'unchanged receipt fixture')
        self.new.ensure_installed()
        unchanged = [self.profile, self.home/'.credentials.yaml', ledger,
                     self.old.directory/'connection.json', self.old.directory/'installation.json',
                     self.old.directory/'endpoint.json']
        before = {p: (p.read_bytes(), p.stat().st_mtime_ns) for p in unchanged}
        result = self.new.update_existing()
        self.assertTrue(result['changed'])
        self.assertTrue(result['restartRequired'])
        self.assertEqual((self.old.directory/'mobile-host.mjs').read_bytes(),
                         Path(__file__).resolve().parents[1].joinpath('bridge/clients/deepseek/host.mjs').read_bytes())
        self.assertEqual(before, {p: (p.read_bytes(), p.stat().st_mtime_ns) for p in unchanged})
        self.assertEqual(self.new.receipts_path, ledger)
        self.assertFalse(self.new_path.exists())
        self.assertFalse(self.new.update_existing()['changed'])

    def test_explicit_update_rechecks_ownership_before_overwriting(self):
        self.legacy()
        self.new.ensure_installed()
        target = self.old.directory/'mobile-host.mjs'
        target.write_text('// user replaced source after scan')
        before = target.read_bytes()
        with self.assertRaisesRegex(ValueError, '尚未修改配置|无法验证'):
            self.new.update_existing()
        self.assertEqual(target.read_bytes(), before)

    def migration_manager(self):
        from bridge.clients.manager import DesktopSessions
        manager = DesktopSessions(self.root/'upgrade-manager', gateway_running=True)
        self.addCleanup(manager.close)
        discovered = {provider: {'id': provider, 'installed': provider == 'deepseek',
                                'dataDirectory': str(self.home), 'executable': '/fixture/Harness',
                                'desktopProfileReady': True} for provider in ('codex', 'claude', 'deepseek')}
        for target, options in [
                ('bridge.clients.discovery.discover_clients', {'return_value': discovered}),
                ('bridge.app.desktop.Desktop.preferences', {'return_value': {}}),
                ('bridge.clients.lifecycle.inspect_client', {'return_value': {'running': True, 'pids': [11, 12], 'mainPids': [11], 'runtimePids': [12], 'unknown': False}}),
                ('bridge.clients.lifecycle.stop_deepseek', {'return_value': None}),
                ('bridge.clients.lifecycle.stop_client', {'return_value': None})]:
            mocked = patch(target, **options); mocked.start(); self.addCleanup(mocked.stop)
        manager.config['discovered'] = discovered
        manager._deepseek_endpoint = Mock(return_value={'port': 32323, 'pid': 12})
        return manager

    def test_legacy_scan_offers_confirmed_restart_without_launching_or_claiming_ready(self):
        self.legacy()
        manager = self.migration_manager()
        before = (self.old.directory/'mobile-host.mjs').read_bytes()
        with patch.object(DeepSeek, 'call', return_value={'connected': True, 'configured': True}), \
                patch('bridge.clients.lifecycle.launch_deepseek') as launch:
            result = manager.scan()
            row = next(row for row in result['clients'] if row['id'] == 'deepseek')
            self.assertEqual(row['setupStatus'], 'restart-required')
            self.assertFalse(row['configured'])
            self.assertFalse(row['enabled'])
            self.assertIn('更新', row['reason'])
            launch.assert_not_called()
        self.assertEqual((self.old.directory/'mobile-host.mjs').read_bytes(), before)

    def test_reconnect_keeps_running_legacy_host_and_source_until_explicit_restart(self):
        self.legacy()
        manager = self.migration_manager()
        before = {p: (p.read_bytes(), p.stat().st_mtime_ns)
                  for p in (*self.old.directory.iterdir(), self.profile)}
        with patch.object(DeepSeek, 'call', return_value={'connected': True, 'configured': True,
                                                        'updateRequired': True, 'bridgeRevision': 6}), \
                patch.object(manager, '_stop_client') as stop, \
                patch('bridge.clients.lifecycle.launch_deepseek') as launch:
            manager.scan()
            manager.connect_deepseek()
            stop.assert_not_called()
            launch.assert_not_called()
            self.assertEqual(before, {p: (p.read_bytes(), p.stat().st_mtime_ns) for p in before})
            row = next(row for row in manager.clients(refresh=True)['clients'] if row['id'] == 'deepseek')
            self.assertEqual(row['setupStatus'], 'restart-required')
            self.assertFalse(row['configured'])

    def test_compatible_host_with_broken_catalog_waits_for_process_and_endpoint_to_exit(self):
        original = self.installed_artifact('revision11-host.mjs', revision=11)
        manager = self.migration_manager()
        manager.scan()
        manager.config.setdefault('enabled', {})['deepseek'] = True
        source = self.old.directory/'mobile-host.mjs'
        saved = {p: p.read_bytes() for p in (self.profile, self.old.directory/'connection.json',
                                              self.old.directory/'installation.json')}
        stopped = {'running': False, 'unknown': False, 'pids': [], 'mainPids': [], 'runtimePids': []}
        with patch.object(DeepSeek, 'call', side_effect=DesktopInternalError('internal')) as status, \
                patch('threading.Timer') as timer, patch.object(manager, '_stop_client') as stop, \
                patch('bridge.clients.lifecycle.launch_deepseek') as launch:
            manager.connect_deepseek()
            launch.assert_not_called()
            stop.assert_not_called()
            check = timer.call_args.args[1]
            check()
            self.assertEqual(source.read_bytes(), original)
            with patch('bridge.clients.lifecycle.inspect_client', return_value=stopped):
                check()  # An authenticated HTTP 500 still proves a responder exists.
                self.assertEqual(source.read_bytes(), original)
                status.side_effect = BridgeUnavailable('closed')
                check()
        self.assertEqual(source.read_bytes(), provenance.packaged_source()[0])
        self.assertEqual(saved, {p: p.read_bytes() for p in saved})
        launch.assert_not_called()
        stop.assert_not_called()

    def test_running_gateway_host_requires_complete_idle_and_verifies_new_endpoint(self):
        import sqlite3
        from bridge.clients.deepseek import upgrade
        original = self.legacy()
        manager = self.migration_manager()
        manager.scan()
        manager.config.setdefault('enabled', {})['deepseek'] = True
        adapter = manager.adapters['deepseek']
        adapter.use_existing(self.old.directory)
        identity = adapter.pending_upgrade()
        slot = manager.component_updates['deepseek']
        row = manager._descriptor('deepseek')
        endpoint = adapter.directory/'endpoint.json'
        endpoint.write_text(json.dumps({'pid':12,'port':32323,'generation':'first'}))
        file = adapter.directory/'mobile-host.mjs'
        saved = {p:p.read_bytes() for p in (self.profile, adapter.directory/'connection.json',
                                              adapter.directory/'installation.json')}
        with closing(sqlite3.connect(adapter.receipts_path)) as db, db:
            db.execute('CREATE TABLE IF NOT EXISTS requests (id TEXT PRIMARY KEY, fingerprint TEXT, result TEXT)')
        idle = {'status':'idle', 'runtimeKnown':True, 'requests':[]}
        status = {'connected':True, 'bridgeRevision':3}
        listing = {'sessions': [idle], 'complete':True, 'bridgeRevision':3}
        running = {'running':True, 'unknown':False, 'mainPids':[11], 'runtimePids':[12], 'pids':[11,12]}
        stopped = {'running':False, 'unknown':False, 'mainPids':[], 'runtimePids':[], 'pids':[]}
        snapshot = {'state':running, 'identities':{11:'main',12:'host'}, 'executable':'test', 'home':str(self.home),
                    'unrecognized':[]}
        def call(action):
            return status if action == 'status' else listing
        def drive():
            upgrade.activate(manager, adapter, row, identity)
        with patch.object(upgrade.recovery, '_snapshot', return_value=snapshot), \
             patch.object(adapter,'call',side_effect=call), patch.object(upgrade,'inspect_client',return_value=stopped), \
             patch.object(upgrade,'launch_deepseek',return_value={'launched':True,'running':True}) as launch, \
             patch('bridge.clients.lifecycle.stop_client') as stop, patch('bridge.clients.lifecycle.stop_deepseek') as stop_win:
            for evidence in ({**idle,'status':'running'}, {**idle,'requests':[{}]}, {**idle,'runtimeKnown':False}):
                listing['sessions'] = [idle, evidence]
                with self.assertRaises(ValueError):
                    drive()
                self.assertEqual(file.read_bytes(), original)
            listing.update(sessions=[idle], complete=False)
            with self.assertRaises(ValueError):
                drive()
            listing.update(complete=True, bridgeRevision=4)
            with self.assertRaises(ValueError):
                drive()
            listing['bridgeRevision'] = 3
            drive()
            token = slot.view()['target']
            slot.idle_since -= 16
            endpoint.write_text(json.dumps({'pid':12,'port':32323,'generation':'second'}))
            drive()
            self.assertNotEqual(slot.view()['target'], token)
            self.assertEqual(file.read_bytes(), original)
            self.assertFalse(stop.called or stop_win.called or launch.called)
            slot.idle_since -= 16
            # The final, in-gate audit sees a new approval just before quit.
            pending = {**listing, 'sessions':[{**idle, 'requests':[{}]}]}
            with patch.object(adapter, 'call', side_effect=[status, listing, status, pending]):
                with self.assertRaises(ValueError):
                    drive()
            self.assertEqual(slot.view()['state'], 'waiting')
            self.assertIsNone(slot.idle_since)
            self.assertFalse(stop.called or stop_win.called or launch.called)
            drive()
            slot.idle_since -= 16
            drive()
            self.assertEqual(stop.call_count + stop_win.call_count, 1)
            launch.assert_called_once()
            self.assertEqual(slot.view()['state'], 'applying')
            self.assertEqual(file.read_bytes(), provenance.packaged_source()[0])
            self.assertEqual(saved, {p:p.read_bytes() for p in saved})
            self.assertFalse(upgrade.verify(manager, adapter))
            status.update(bridgeRevision=BRIDGE_REVISION)
            self.assertTrue(upgrade.verify(manager, adapter))
            self.assertIsNone(slot.view())

    def test_enabled_legacy_host_updates_only_after_observed_exit_without_relaunch(self):
        original = self.legacy()
        manager = self.migration_manager()
        manager.scan()
        manager.config.setdefault('enabled', {})['deepseek'] = True
        source = self.old.directory/'mobile-host.mjs'
        saved = {p: p.read_bytes() for p in (self.profile, self.old.directory/'connection.json',
                                              self.old.directory/'installation.json')}
        stopped = {'running':False, 'unknown':False, 'pids':[], 'mainPids':[], 'runtimePids':[]}
        before = provenance.read_receipt(self.home, self.old.directory)
        with patch.object(DeepSeek, 'call', return_value={'connected':True, 'updateRequired':True,
                'bridgeRevision':3}) as status, patch('threading.Timer') as timer, \
                patch.object(manager, '_stop_client') as stop, patch('bridge.clients.lifecycle.launch_deepseek') as launch:
            manager.connect_deepseek()
            check = timer.call_args.args[1]
            check()
            with patch('bridge.clients.lifecycle.inspect_client', return_value={**stopped, 'unknown':True}) as inspect:
                check()
                inspect.return_value = stopped
                check()  # A live endpoint still answers.
                self.assertEqual(source.read_bytes(), original)
                status.side_effect = BridgeUnavailable('closed')
                check()
            stop.assert_not_called()
            launch.assert_not_called()
        self.assertEqual(source.read_bytes(), provenance.packaged_source()[0])
        self.assertEqual(saved, {p:p.read_bytes() for p in saved})
        after = provenance.read_receipt(self.home, self.old.directory)
        self.assertEqual((after['revision'], after['installationId']), (BRIDGE_REVISION, before['installationId']))
        self.assertNotIn('requiredBridgeRevision', manager.config['setup']['deepseek'])

    def test_deferred_update_is_cancelled_when_disabled_or_profile_changes(self):
        original = self.legacy()
        manager = self.migration_manager()
        manager.scan()
        manager.config.setdefault('enabled', {})['deepseek'] = True
        with patch.object(DeepSeek, 'call', return_value={'connected': True, 'updateRequired': True,
                'bridgeRevision':3}), patch('threading.Timer') as timer:
            manager.connect_deepseek()
            check = timer.call_args.args[1]
            with patch('bridge.clients.lifecycle.inspect_client') as inspect:
                manager.config['enabled']['deepseek'] = False
                check()
                manager.config['enabled']['deepseek'] = True
                manager.config['discovered']['deepseek']['dataDirectory'] = str(self.root/'other')
                check()
                inspect.assert_not_called()
        self.assertEqual((self.old.directory/'mobile-host.mjs').read_bytes(), original)

    def test_auto_upgrade_does_not_replace_a_newer_installation_or_changed_source(self):
        self.legacy()
        self.new.ensure_installed()
        expected = self.new.pending_upgrade()
        self.assertIsNotNone(expected)
        original = self.installed_artifact('revision11-host.mjs', 99)
        with self.assertRaises(provenance.ProvenanceError):
            self.new.update_existing(expected=expected)
        self.assertIsNone(self.new.pending_upgrade())
        with self.assertRaises(provenance.ProvenanceError):
            self.new.update_existing()
        self.assertEqual((self.old.directory/'mobile-host.mjs').read_bytes(), original)

    def test_confirmed_restart_updates_source_and_waits_for_new_loaded_revision(self):
        self.legacy()
        manager = self.migration_manager()
        manager.config['enabled'] = {'deepseek': True}
        live = {'connected': True, 'configured': True, 'updateRequired': True, 'bridgeRevision': 3}
        def call(adapter, action, *args):
            return dict(live) if action == 'status' else {'complete': True, 'bridgeRevision': 3, 'sessions': []}
        with patch.object(DeepSeek, 'call', autospec=True, side_effect=call), \
                patch('bridge.clients.lifecycle.launch_deepseek') as launch:
            manager.scan()
            manager.connect_deepseek(restart=True)
            launch.assert_called_once()
            self.assertNotIn('restart', launch.call_args.kwargs)
            self.assertEqual((self.old.directory/'mobile-host.mjs').read_bytes(),
                             Path(__file__).resolve().parents[1].joinpath('bridge/clients/deepseek/host.mjs').read_bytes())
            row = next(row for row in manager.scan()['clients'] if row['id'] == 'deepseek')
            self.assertEqual(row['setupStatus'], 'restart-required')
            self.assertFalse(row['configured'])
            live.update(bridgeRevision=BRIDGE_REVISION, updateRequired=False)
            row = next(row for row in manager.clients(refresh=True)['clients'] if row['id'] == 'deepseek')
            self.assertEqual(row['setupStatus'], 'ready')
            self.assertTrue(row['configured'])

    def test_failed_launch_retains_pending_upgrade_without_rewriting_credentials(self):
        self.legacy()
        manager = self.migration_manager()
        before = (self.old.directory/'connection.json').read_bytes()
        def call(adapter, action, *args):
            return {'connected': True, 'configured': True, 'updateRequired': True, 'bridgeRevision': 3} if action == 'status' else {'complete': True, 'bridgeRevision': 3, 'sessions': []}
        with patch.object(DeepSeek, 'call', autospec=True, side_effect=call), \
                patch('bridge.clients.lifecycle.launch_deepseek', side_effect=OSError('fixture launch failed')):
            manager.scan()
            with self.assertRaisesRegex(OSError, 'launch failed'):
                manager.connect_deepseek(restart=True)
            state = json.loads(manager.config_path.read_text())['setup']['deepseek']
            self.assertEqual(state['requiredBridgeRevision'], BRIDGE_REVISION)
            self.assertEqual(state['setupStatus'], 'restart-required')
            self.assertEqual((self.old.directory/'connection.json').read_bytes(), before)
            row = next(row for row in manager.clients(refresh=True)['clients'] if row['id'] == 'deepseek')
            self.assertFalse(row['configured'])
            self.assertEqual(row['setupStatus'], 'restart-required')

    def test_confirmed_restart_refuses_active_tasks_or_pending_questions_before_upgrade(self):
        self.legacy()
        manager = self.migration_manager()
        self.new.ensure_installed()
        manager.adapters['deepseek'] = self.new
        source = self.old.directory/'mobile-host.mjs'
        before = source.read_bytes()
        for session in [{'status': 'active'}, {'status': 'idle', 'requests': [{'id': 'pending'}]}]:
            with patch.object(self.new, 'call', side_effect=lambda action: {'connected': True, 'bridgeRevision': 3} if action == 'status' else {'complete': True, 'bridgeRevision': 3, 'sessions': [session]}), \
                    patch('bridge.clients.lifecycle.launch_deepseek') as launch:
                with self.assertRaisesRegex(ValueError, '运行或等待确认'):
                    manager.connect_deepseek(restart=True)
                launch.assert_not_called()
                self.assertEqual(source.read_bytes(), before)


    def test_gateway_activation_updates_stopped_legacy_connector_and_loads_on_first_start(self):
        self.legacy()
        manager = self.migration_manager()
        with patch('bridge.clients.lifecycle.inspect_client', return_value={'running': False, 'pids': [], 'mainPids': [], 'runtimePids': [], 'unknown': False}), \
                patch.object(DeepSeek, 'call', side_effect=BridgeUnavailable('stopped')), \
                patch('bridge.clients.lifecycle.launch_deepseek', return_value={'running': True}) as launch:
            manager.scan()
            launch.assert_not_called()
            manager.connect_deepseek()
            launch.assert_called_once()
            self.assertNotIn('restart', launch.call_args.kwargs)
            self.assertEqual((self.old.directory/'mobile-host.mjs').read_bytes(),
                             Path(__file__).resolve().parents[1].joinpath('bridge/clients/deepseek/host.mjs').read_bytes())
            self.assertEqual(manager.config['setup']['deepseek']['requiredBridgeRevision'], BRIDGE_REVISION)


    def test_passive_discovery_does_not_create_missing_profile_or_connector(self):
        home = self.root/'not-initialized'
        adapter = DeepSeek(self.root/'uncreated-connector', home)
        result = adapter.discover_existing()
        self.assertFalse(result['installed']); self.assertFalse(result['desktopProfileReady'])
        self.assertFalse(home.exists()); self.assertFalse(adapter.directory.exists())

    def test_passive_discovery_reuses_known_old_connector_without_writes(self):
        self.legacy()
        before = {p: (p.read_bytes(), p.stat().st_mtime_ns) for p in self.old.directory.iterdir()}
        result = self.new.discover_existing()
        self.assertTrue(result['installed']); self.assertTrue(result['updateRequired'])
        self.assertEqual(self.new.directory, self.old.directory)
        self.assertEqual(before, {p: (p.read_bytes(), p.stat().st_mtime_ns) for p in before})

    def test_passive_discovery_of_unconfigured_profile_does_not_install(self):
        profile = self.home/'profiles/desktop/cordis.patch.yml'
        profile.write_text('- id: user-settings\n  config: true\n')
        before = profile.read_bytes()
        result = self.new.discover_existing()
        self.assertFalse(result['installed']); self.assertTrue(result['desktopProfileReady'])
        self.assertEqual(profile.read_bytes(), before)
        self.assertFalse(self.new.directory.exists())

    def test_owned_but_replaced_connector_source_is_not_overwritten(self):
        source = self.old.directory/'mobile-host.mjs'
        source.write_text('// user edited connector')
        with self.assertRaisesRegex(ValueError, '尚未修改配置|无法验证'):
            self.old.ensure_installed()
        self.assertEqual(source.read_text(), '// user edited connector')

    def test_loaded_current_connector_clears_stale_in_memory_upgrade_flag(self):
        self.legacy(); self.new.use_existing(self.old.directory)
        self.assertTrue(self.new.legacy_protocol)
        current = Path(__file__).resolve().parents[1]/'bridge/clients/deepseek/host.mjs'
        self.old.update_existing()
        (self.old.directory/'endpoint.json').write_text('{"port":32123,"pid":4321}')
        class Opener:
            def open(self, request, timeout):
                return io.BytesIO(json.dumps({'connected': True, 'configured': True, 'bridgeRevision': BRIDGE_REVISION}).encode())
        with patch('bridge.clients.deepseek.adapter.urllib.request.build_opener', return_value=Opener()):
            self.assertFalse(self.new.call('status')['updateRequired'])
        self.assertFalse(self.new.legacy_protocol)


if __name__ == '__main__':
    unittest.main()
