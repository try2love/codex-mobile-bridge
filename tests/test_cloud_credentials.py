"""Cloud credentials use the production desktop entry and synthetic secrets only."""
import base64
import json
import os
import shutil
import tempfile
import time
import unittest
import uuid
from pathlib import Path
from unittest.mock import Mock, patch

from bridge.app.desktop import Desktop
from bridge.features.accounts.local_vault import LocalVault
from bridge.features.network import cloud_account
from bridge.features.network.cloud_account import CloudError, Controller, scope
from bridge.features.network.cloud_crypto import new_key, public_key
from bridge.features.notifications.channels import write_json
from bridge.features.updates import gateway as updater

ROOT = Path(__file__).resolve().parents[1]


@unittest.skipIf(os.name == 'nt', 'Mac private credentials need POSIX permissions')
class MacCloudCredentialsTests(unittest.TestCase):
    def setUp(self):
        root = ROOT / '.tmp' / 'cloud-feedback-20261130' / 'credentials'
        root.mkdir(parents=True, exist_ok=True)
        temporary = tempfile.TemporaryDirectory(dir=root)
        self.addCleanup(temporary.cleanup)
        self.directory = Path(temporary.name)
        self.platform = patch.object(cloud_account.sys, 'platform', 'darwin')
        self.platform.start()
        self.addCleanup(self.platform.stop)
        self.native = Mock()
        self.native.get_password.return_value = None
        self.backend = patch.object(cloud_account, 'backend', return_value=self.native)
        self.backend_mock = self.backend.start()
        self.addCleanup(self.backend.stop)
        self.origin = 'https://relay.example.test'
        self.account = str(uuid.uuid4())
        self.password = 'synthetic-login-password'

    def request(self, origin, path, method='GET', value=None, token=''):
        self.assertEqual(origin, self.origin)
        if path == '/v1/capabilities':
            return {}
        if path == '/v1/auth/login':
            self.assertEqual(value, {'login': 'local-user', 'password': self.password})
            return {'account': {'id': self.account, 'login': 'local-user'},
                    'access_token': 'synthetic-access', 'refresh_token': 'synthetic-refresh',
                    'expires_in': 600}
        if path == '/v1/gateways/enroll':
            return {'account_id': self.account, 'control_public_key': value['control_public_key'],
                    'device_token': 'synthetic-device'}
        if path == '/v1/account/entitlement':
            return {'required': False, 'active': True, 'expires_at': None,
                    'server_time': '2026-11-30T00:00:00Z'}
        self.fail('unexpected synthetic cloud request: ' + path)

    def login(self):
        with patch.object(Controller, 'request', side_effect=self.request):
            return Desktop(self.directory).cloud({'action': 'login', 'origin': self.origin,
                                                 'login': 'local-user', 'password': self.password})

    def legacy_login(self):
        config = {'origin': self.origin, 'account_id': self.account, 'gateway_id': str(uuid.uuid4()),
                  'login': 'local-user', 'enabled': True}
        secret = {**config, 'access_token': 'legacy-access', 'refresh_token': 'legacy-refresh',
                  'device_token': 'legacy-device', 'access_deadline': time.time() + 600,
                  'control_private': base64.b64encode(new_key()).decode(),
                  'preview_private': base64.b64encode(new_key()).decode(),
                  'refresh_request_id': str(uuid.uuid4()), 'future_field': {'kept': True}}
        write_json(self.directory / 'cloud-account.json', config)
        self.native.get_password.return_value = json.dumps(secret)
        return config, secret

    def test_new_login_and_new_controller_restore_without_native_vault(self):
        result = self.login()
        self.assertTrue(result['configured'])
        self.backend_mock.assert_not_called()
        first = Controller(self.directory).secret()
        restored = Controller(self.directory).secret()
        self.assertEqual(restored, first)
        self.assertEqual(restored['access_token'], 'synthetic-access')
        self.assertEqual(restored['refresh_token'], 'synthetic-refresh')
        self.assertEqual(restored['device_token'], 'synthetic-device')
        self.assertEqual(restored['gateway_id'], result['gateway_id'])
        self.assertEqual(len(public_key(base64.b64decode(restored['control_private']))), 32)
        self.assertNotIn('password', restored)
        for path in self.directory.rglob('*'):
            if path.is_file():
                raw = path.read_bytes()
                for secret in (self.password, 'synthetic-access', 'synthetic-refresh',
                               'synthetic-device', first['control_private'], first['preview_private']):
                    self.assertNotIn(secret.encode(), raw, str(path))
        self.backend_mock.assert_not_called()

    def test_legacy_reads_never_probe_keychain_and_explicit_migration_preserves_identity(self):
        config, secret = self.legacy_login()
        write_json(self.directory / 'cloud-bindings.json', {'synthetic-binding': 'unchanged'})
        before = {path.name: path.read_bytes() for path in self.directory.iterdir() if path.is_file()}
        desktop = Desktop(self.directory)
        self.assertTrue(desktop.cloud({'action': 'status'})['credentials_migration_required'])
        with self.assertRaisesRegex(CloudError, 'credential_migration_required'):
            Controller(self.directory).account_request('/v1/account/entitlement')
        self.backend_mock.assert_not_called()
        result = desktop.cloud({'action': 'migrate-credentials'})
        self.assertFalse(result['credentials_migration_required'])
        self.assertEqual(Controller(self.directory).secret(), secret)
        self.assertEqual({name: (self.directory / name).read_bytes() for name in before}, before)
        self.native.get_password.assert_called_once_with(
            cloud_account.service(self.directory) + '.cloud.v1', scope(self.origin, self.account))
        desktop.cloud({'action': 'migrate-credentials'})
        self.assertEqual(self.backend_mock.call_count, 1)
        self.native.set_password.assert_not_called()
        self.native.delete_password.assert_not_called()
        for name, mode in (('.credential-vault', 0o700), ('.credential-vault/key', 0o600),
                           ('.credential-vault/cloud.enc', 0o600), ('cloud-vault.json', 0o600)):
            self.assertEqual((self.directory / name).stat().st_mode & 0o777, mode)

    def test_successful_migration_wakes_the_running_connector_without_restarting(self):
        from bridge.features.network.cloud_connector import Connector
        self.legacy_login()
        connector = Connector(self.directory, None)
        self.addCleanup(connector.notifications.close)
        connector.loop, connector.wake = Mock(), Mock()
        connector.loop.call_soon_threadsafe.side_effect = lambda callback: callback()
        connector.control({'action': 'migrate-credentials'})
        connector.wake.set.assert_called_once_with()
        self.assertEqual(connector.accounts.secret()['device_token'], 'legacy-device')

    def test_failed_legacy_access_leaves_login_and_keys_untouched(self):
        config, secret = self.legacy_login()
        before = (self.directory / 'cloud-account.json').read_bytes()
        for value, error in [(None, 'credential_scope_mismatch'),
                             (json.dumps({**secret, 'gateway_id': str(uuid.uuid4())}), 'credential_scope_mismatch'),
                             (json.dumps({**secret, 'control_private': 'bad'}), 'device_identity_mismatch')]:
            with self.subTest(error=error):
                self.native.get_password.return_value = value
                with self.assertRaisesRegex(CloudError, error):
                    Desktop(self.directory).cloud({'action': 'migrate-credentials'})
                self.assertEqual((self.directory / 'cloud-account.json').read_bytes(), before)
                self.assertFalse((self.directory / '.credential-vault/key').exists())
                self.assertFalse((self.directory / '.credential-vault/cloud.enc').exists())
        self.native.get_password.side_effect = OSError('synthetic Keychain denial')
        with self.assertRaisesRegex(CloudError, 'native_vault_unavailable'):
            Desktop(self.directory).cloud({'action': 'migrate-credentials'})
        self.assertEqual(Controller(self.directory).config(), config)
        self.native.delete_password.assert_not_called()

    def test_migration_refuses_a_foreign_index_change_during_keychain_access(self):
        config, secret = self.legacy_login()
        foreign = {scope(self.origin, str(uuid.uuid4())): 'gateway-v1'}
        def changed(*args):
            write_json(self.directory / 'cloud-vault.json', foreign)
            return json.dumps(secret)
        self.native.get_password.side_effect = changed
        with self.assertRaisesRegex(CloudError, 'local_vault_unavailable'):
            Desktop(self.directory).cloud({'action': 'migrate-credentials'})
        self.assertEqual(Controller(self.directory).config(), config)
        self.assertEqual(json.loads((self.directory / 'cloud-vault.json').read_text()), foreign)
        self.assertFalse((self.directory / '.credential-vault/cloud.enc').exists())
        self.native.delete_password.assert_not_called()

    def test_refresh_retry_after_recreation_reuses_the_durable_request_id(self):
        self.login()
        controller = Controller(self.directory)
        config, secret = controller.config(), controller.secret()
        secret['access_deadline'] = 0
        controller.save_secret(config, secret)
        controller.request = Mock(side_effect=CloudError('network_or_certificate_error'))
        with self.assertRaisesRegex(CloudError, 'network_or_certificate_error'):
            controller.account_request('/v1/account/entitlement')
        attempt = Controller(self.directory).secret()['refresh_request_id']
        calls = []
        def request(origin, path, method='GET', value=None, token=''):
            calls.append((path, value))
            if path == '/v1/auth/refresh':
                self.assertEqual(value, {'refresh_token': 'synthetic-refresh', 'request_id': attempt})
                return {'account': {'id': self.account}, 'access_token': 'rotated-access',
                        'refresh_token': 'rotated-refresh', 'expires_in': 600}
            self.assertEqual(token, 'rotated-access')
            return self.request(origin, path, method, value, token)
        restored = Controller(self.directory)
        restored.request = request
        restored.account_request('/v1/account/entitlement')
        after = Controller(self.directory).secret()
        self.assertEqual([path for path, value in calls], ['/v1/auth/refresh', '/v1/account/entitlement'])
        self.assertNotIn('refresh_request_id', after)
        self.assertEqual(after['refresh_token'], 'rotated-refresh')
        for key in ('gateway_id', 'control_private', 'preview_private', 'device_token'):
            self.assertEqual(after[key], secret[key])
        self.backend_mock.assert_not_called()

    def test_unconfirmed_local_refresh_save_never_sends_and_keeps_its_request_id(self):
        self.login()
        controller = Controller(self.directory)
        config, secret = controller.config(), controller.secret()
        secret['access_deadline'] = 0
        controller.save_secret(config, secret)
        original = LocalVault.replace
        def replace(vault, path, value, **kwargs):
            if path.name == 'cloud-vault.json':
                raise OSError('synthetic failure after ciphertext replacement')
            return original(vault, path, value, **kwargs)
        controller.request = Mock(side_effect=AssertionError('refresh must wait for confirmed storage'))
        with patch.object(LocalVault, 'replace', replace):
            with self.assertRaisesRegex(CloudError, 'local_vault_unavailable'):
                controller.account_request('/v1/account/entitlement')
        controller.request.assert_not_called()
        attempt = Controller(self.directory).secret()['refresh_request_id']
        restored = Controller(self.directory)
        restored.request = Mock(side_effect=CloudError('network_or_certificate_error'))
        with self.assertRaisesRegex(CloudError, 'network_or_certificate_error'):
            restored.account_request('/v1/account/entitlement')
        self.assertEqual(restored.request.call_args.args[3]['request_id'], attempt)
        self.assertEqual(Controller(self.directory).secret()['refresh_request_id'], attempt)
        self.backend_mock.assert_not_called()

    def test_logout_fences_authority_before_network_and_preserves_pairing_keys(self):
        self.login()
        controller = Controller(self.directory)
        config, secret = controller.config(), controller.secret()
        def request(origin, path, method='GET', value=None, token=''):
            self.assertEqual(controller.config(), {})
            self.assertEqual(path, '/v1/auth/logout')
            self.assertEqual(token, 'synthetic-access')
            for key in ('access_token', 'refresh_token', 'device_token'):
                self.assertEqual(Controller(self.directory).secret(config)[key], '')
            return {'logged_out': True}
        with patch.object(Controller, 'request', side_effect=request):
            result = Desktop(self.directory).cloud({'action': 'logout'})
        self.assertTrue(result['remote_logout_confirmed'])
        self.assertFalse(result['configured'])
        for key in ('gateway_id', 'control_private', 'preview_private'):
            self.assertEqual(controller.secret(config)[key], secret[key])
        self.backend_mock.assert_not_called()

    def test_missing_cipher_key_and_tamper_never_rekey_or_read_legacy(self):
        self.login()
        controller = Controller(self.directory)
        config, secret = controller.config(), controller.secret()
        cipher = self.directory / '.credential-vault/cloud.enc'
        key = cipher.with_name('key')
        before, key_before = cipher.read_bytes(), key.read_bytes()
        for problem in ('cipher', 'key', 'tamper'):
            with self.subTest(problem=problem):
                cipher.write_bytes(before)
                key.write_bytes(key_before)
                if problem == 'cipher':
                    cipher.unlink()
                elif problem == 'key':
                    key.unlink()
                else:
                    damaged = bytearray(before)
                    damaged[-1] ^= 1
                    cipher.write_bytes(damaged)
                expected = cipher.read_bytes() if cipher.exists() else None
                for operation in (lambda: Controller(self.directory).secret(),
                                  lambda: Controller(self.directory).save_secret(config, secret),
                                  lambda: Desktop(self.directory).cloud({'action': 'migrate-credentials'})):
                    with self.assertRaisesRegex(CloudError, 'local_vault_unavailable'):
                        operation()
                self.assertEqual(cipher.read_bytes() if cipher.exists() else None, expected)
                if problem == 'key':
                    self.assertFalse(key.exists())
        self.backend_mock.assert_not_called()

    def test_cloud_container_and_index_reject_unsafe_permissions_and_symlinks(self):
        self.login()
        for name in ('.credential-vault/key', '.credential-vault/cloud.enc', 'cloud-vault.json'):
            with self.subTest(name=name):
                path = self.directory / name
                path.chmod(0o644)
                with self.assertRaisesRegex(CloudError, 'local_vault_unavailable'):
                    Controller(self.directory).secret()
                path.chmod(0o600)
                target = path.with_name(path.name + '.kept')
                path.rename(target)
                path.symlink_to(target)
                with self.assertRaisesRegex(CloudError, 'local_vault_unavailable'):
                    Controller(self.directory).secret()
                path.unlink()
                target.rename(path)
        self.backend_mock.assert_not_called()

    def test_account_scopes_keep_their_existing_keys_and_profile_key(self):
        self.login()
        first = Controller(self.directory)
        first_config, first_secret = first.config(), first.secret()
        key = (self.directory / '.credential-vault/key').read_bytes()
        self.account = str(uuid.uuid4())
        second_status = self.login()
        second = Controller(self.directory, second_status['profile_id']).secret()
        self.assertNotEqual(second['gateway_id'], first_secret['gateway_id'])
        self.assertEqual(Controller(self.directory).secret(first_config), first_secret)
        self.assertEqual(Controller(self.directory, scope(self.origin, first_config['account_id'])).secret(), first_secret)
        with self.assertRaisesRegex(CloudError, 'profile_required'):
            Controller(self.directory).secret()
        self.assertEqual((self.directory / '.credential-vault/key').read_bytes(), key)
        self.backend_mock.assert_not_called()

    def test_migrating_one_legacy_profile_keeps_a_second_profiles_local_credentials(self):
        legacy_config, legacy_secret = self.legacy_login()
        legacy_bytes = (self.directory / 'cloud-account.json').read_bytes()
        legacy_id = scope(self.origin, legacy_config['account_id'])
        self.account = str(uuid.uuid4())
        second = self.login()
        second_controller = Controller(self.directory, second['profile_id'])
        second_secret = second_controller.secret()
        key = (self.directory / '.credential-vault/key').read_bytes()
        self.backend_mock.assert_not_called()
        self.assertTrue(Desktop(self.directory).cloud({'action': 'status', 'profile_id': legacy_id})
                        ['credentials_migration_required'])
        with patch.object(cloud_account, 'new_key', side_effect=AssertionError('migration cannot replace keys')):
            result = Desktop(self.directory).cloud({'action': 'migrate-credentials', 'profile_id': legacy_id})
        self.assertFalse(result['credentials_migration_required'])
        self.assertEqual(Controller(self.directory, legacy_id).secret(), legacy_secret)
        self.assertEqual(second_controller.secret(), second_secret)
        self.assertEqual((self.directory / '.credential-vault/key').read_bytes(), key)
        self.assertEqual((self.directory / 'cloud-account.json').read_bytes(), legacy_bytes)
        self.native.get_password.assert_called_once_with(
            cloud_account.service(self.directory) + '.cloud.v1', legacy_id)
        self.native.set_password.assert_not_called()
        self.native.delete_password.assert_not_called()

    def update_payload(self, target_version, intent='switch-version'):
        target = self.directory / 'synthetic-application'
        current = '2.2.3-preview.5'
        write_json(target / 'Contents/Resources/update-version.json',
                   {'version': current, 'dataFormat': updater.DATA_FORMAT})
        return {'target': str(target), 'version': target_version,
                'transition': {'intent': intent, 'from': current, 'to': target_version,
                               'dataFormat': updater.DATA_FORMAT}}

    def test_update_backup_restores_cloud_identity_authority_and_pending_refresh(self):
        self.login()
        controller = Controller(self.directory)
        config, secret = controller.config(), controller.secret()
        secret['refresh_request_id'] = str(uuid.uuid4())
        controller.save_secret(config, secret)
        metadata = {'cloud-bindings.json': {'synthetic-binding': {'gateway_id': config['gateway_id']}},
                    'cloud-device-aliases.json': {'synthetic-binding': 'Work phone'},
                    'cloud-access.json': {'synthetic-binding': {'allowed': True, 'revision': 7}},
                    'cloud-web-access.json': {'synthetic-scope': {'allowed': True, 'revision': 3}},
                    'cloud-profiles/' + scope(config['origin'], config['account_id']) + '/cloud-redemption.json': {
                        'scope': scope(config['origin'], config['account_id']),
                        'request_id': str(uuid.uuid4()), 'digest': 'synthetic-digest'}}
        for name, value in metadata.items():
            write_json(self.directory / name, value)
        result = updater.backup_configuration(self.directory, self.update_payload('2.2.3-preview.6', 'update'))
        backup = Path(result['backup'])
        restored = self.directory / 'synthetic-restore'
        shutil.copytree(backup, restored)
        self.assertEqual(Controller(restored).config(), config)
        self.assertEqual(Controller(restored).secret(), secret)
        self.assertEqual((restored / '.credential-vault/key').read_bytes(),
                         (self.directory / '.credential-vault/key').read_bytes())
        for name, value in metadata.items():
            self.assertEqual(json.loads((restored / name).read_text()), value)
        manifest = json.loads((backup / 'backup.json').read_text())
        for name in ('.credential-vault/key', '.credential-vault/cloud.enc', 'cloud-vault.json',
                     'cloud-profiles.json', *metadata):
            self.assertIn(name, manifest['files'])
            self.assertEqual((backup / name).stat().st_mode & 0o777, 0o600)
        self.backend_mock.assert_not_called()

    def test_cloud_profile_credentials_reject_only_older_version_switches(self):
        self.login()
        before = (self.directory / '.credential-vault/cloud.enc').read_bytes()
        with self.assertRaisesRegex(ValueError, '云.*凭据'):
            updater.backup_configuration(self.directory, self.update_payload('2.2.3-preview.4'))
        self.assertFalse((self.directory / 'update-backups').exists())
        self.assertEqual((self.directory / '.credential-vault/cloud.enc').read_bytes(), before)
        for version in ('2.2.3-preview.5', '2.2.3-preview.6'):
            with self.subTest(version=version):
                result = updater.backup_configuration(self.directory, self.update_payload(version))
                self.assertTrue((Path(result['backup']) / '.credential-vault/cloud.enc').is_file())

    def test_windows_and_linux_cloud_accounts_keep_the_native_backend(self):
        for platform in ('win32', 'linux'):
            with self.subTest(platform=platform), patch.object(cloud_account.sys, 'platform', platform):
                values = {}
                self.native.get_password.side_effect = lambda name, key: values.get((name, key))
                self.native.set_password.side_effect = lambda name, key, value: values.__setitem__((name, key), value)
                self.login()
                self.assertEqual(Controller(self.directory).secret()['refresh_token'], 'synthetic-refresh')
                self.assertFalse(Controller(self.directory).status()['credentials_migration_required'])
        self.assertFalse((self.directory / '.credential-vault').exists())


if __name__ == '__main__':
    unittest.main()
