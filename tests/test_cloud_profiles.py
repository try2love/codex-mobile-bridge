"""Concurrent cloud profiles use synthetic credentials and isolated loopback listeners."""
import asyncio
import base64
import concurrent.futures
import http.client
import json
import tempfile
import threading
import time
import unittest
import uuid
from pathlib import Path
from types import SimpleNamespace
from unittest.mock import AsyncMock, Mock, patch

from bridge.app.cloud import create_cloud_server
from bridge.features.auth.auth import Auth
from bridge.features.auth.pairing import Pairing
from bridge.features.network.cloud_account import CloudError, Controller, scope
from bridge.features.network.cloud_connector import Connector
from bridge.features.network.cloud_crypto import new_key, public_key
from bridge.features.network.cloud_profiles import CloudConnectors, CloudProfiles, ProfileStore
from bridge.features.network.cloud_web import WebScope
from bridge.features.notifications.channels import read_json, write_json
from bridge.features.notifications.cloud import CloudNotifications
from bridge.features.sessions.display_preferences import DisplayPreferences
from bridge.features.updates.gateway import configuration_snapshot


ROOT = Path(__file__).resolve().parents[1]


class Vault:
    def __init__(self):
        self.values = {}

    def get_password(self, name, key):
        return self.values.get((name, key))

    def set_password(self, name, key, value):
        self.values[name, key] = value


class CloudProfilesFixture(unittest.TestCase):
    def setUp(self):
        parent = ROOT / '.tmp' / 'cloud-profiles'
        parent.mkdir(parents=True, exist_ok=True)
        temporary = tempfile.TemporaryDirectory(dir=parent)
        self.addCleanup(temporary.cleanup)
        self.directory = Path(temporary.name)
        self.vault = Vault()
        vault_patch = patch.object(Controller, '_vault', return_value=(self.vault, 'synthetic-cloud'))
        vault_patch.start()
        self.addCleanup(vault_patch.stop)
        self.origin = 'https://relay.example.test'
        self.other = 'https://selfhost.example.test'
        first, second = str(uuid.uuid4()), str(uuid.uuid4())
        self.identities = {(self.origin, 'first'): first, (self.origin, 'second'): second,
                           (self.other, 'first'): first}
        request_patch = patch.object(Controller, 'request', side_effect=self.request)
        self.requests = request_patch.start()
        self.addCleanup(request_patch.stop)
        self.profiles = CloudProfiles(self.directory)

    def request(self, origin, path, method='GET', value=None, token=''):
        if path == '/v1/capabilities':
            return {'web_client': {'enabled': True}, 'device_discovery': 'account_directory_v2',
                    'pairing_method': 'desktop_qr_v1'}
        if path == '/v1/auth/login':
            login = value['login']
            return {'account': {'id': self.identities[origin, login], 'login': login},
                    'access_token': 'synthetic-access-' + login, 'refresh_token': 'synthetic-refresh-' + login,
                    'expires_in': 600}
        if path == '/v1/gateways/enroll':
            login = token.removeprefix('synthetic-access-')
            return {'account_id': self.identities[origin, login],
                    'control_public_key': value['control_public_key'], 'device_token': 'synthetic-device-' + login}
        if path == '/v1/account/entitlement':
            return {'required': False, 'active': True, 'expires_at': None, 'server_time': '2026-12-01T00:00:00Z'}
        if path == '/v1/auth/logout':
            return {'logged_out': True}
        raise AssertionError('unexpected synthetic cloud request ' + path)

    def login(self, login='first', origin=None):
        return self.profiles.control({'action': 'login', 'origin': origin or self.origin,
                                      'login': login, 'password': 'synthetic-password'})

    def matrix(self):
        return [self.login(), self.login('second'), self.login(origin=self.other)]

    def controller(self, profile):
        return Controller(self.directory, profile['profile_id'], profiles=True)

    def enabled(self, profile, value):
        return self.profiles.control({'action': 'set-enabled', 'profile_id': profile['profile_id'], 'enabled': value})

    def connector(self, profile):
        connector = Connector(self.directory, None, profile_id=profile['profile_id'])
        connector.config = connector.accounts.config()
        connector.secret = connector.accounts.secret()
        self.addCleanup(connector.notifications.close)
        return connector


class CloudProfilesTests(CloudProfilesFixture):
    def test_expiry_refresh_only_updates_the_selected_profile_display(self):
        first, second = self.login(), self.login('second')
        connector = self.connector(first)
        connector.loop = Mock()
        context = connector.authority_context()
        self.requests.side_effect = None
        self.requests.return_value = {'required': True, 'active': True, 'server_time': '2026-12-31T05:00:00Z',
                                      'expires_at': '2035-03-24T08:41:35Z'}
        connector.control({'action': 'entitlement'})
        self.assertTrue(connector.authority_matches(context))
        connector.loop.call_soon_threadsafe.assert_not_called()
        disabled = self.enabled(second, False)
        self.requests.reset_mock()
        result = self.profiles.control({'action': 'entitlement', 'profile_id': second['profile_id']})
        self.requests.assert_called_once_with(self.origin, '/v1/account/entitlement', 'GET', None, 'synthetic-access-second')
        self.assertEqual(result['profile_id'], second['profile_id'])
        self.assertEqual(result['connection_generation'], disabled['connection_generation'])
        current = self.profiles.status(second['profile_id'])
        self.assertEqual(current['entitlement']['expires_at'], '2035-03-24T08:41:35+00:00')
        self.assertEqual(current['runtime'], {'state': 'disabled'})
        self.assertFalse(current['enabled'])
        self.assertEqual(current['web_access'], disabled['web_access'])

    def test_three_connections_are_explicit_and_public_actions_have_no_profile(self):
        profiles = self.matrix()
        result = self.profiles.status()
        self.assertEqual(len(result['profiles']), 3)
        self.assertFalse(result['configured'])
        self.assertTrue(result['enabled'])
        self.assertEqual(result['profile_id'], '')
        self.assertNotIn('origin', result)
        for profile in profiles:
            current = self.profiles.control({'action': 'status', 'profile_id': profile['profile_id']})
            self.assertEqual(current['profile_id'], scope(profile['origin'], profile['account_id']))
            self.assertNotIn('profiles', current)
            self.assertGreaterEqual(current['connection_generation'], 1)
        self.requests.reset_mock()
        for action in ('logout', 'devices', 'migrate-credentials', 'entitlement'):
            with self.subTest(action=action), self.assertRaisesRegex(CloudError, 'profile_required'):
                self.profiles.control({'action': action})
        self.requests.assert_not_called()
        with self.assertRaisesRegex(ValueError, 'invalid cloud operation'):
            self.profiles.control({'action': 'capabilities', 'origin': self.origin,
                                   'profile_id': profiles[0]['profile_id']})
        self.assertIn('web_client', self.profiles.control({'action': 'capabilities', 'origin': self.origin}))

    def test_legacy_true_and_false_migrate_without_losing_identity_or_unknown_receipts(self):
        for old_enabled in (True, False):
            with self.subTest(enabled=old_enabled):
                directory = self.directory / str(old_enabled)
                directory.mkdir()
                legacy = Controller(directory)
                config = {'origin': self.origin, 'account_id': str(uuid.uuid4()), 'gateway_id': str(uuid.uuid4()),
                          'login': 'legacy', 'enabled': old_enabled}
                identifier = scope(config['origin'], config['account_id'])
                secret = {**config, 'device_token': 'legacy-device', 'refresh_token': 'legacy-refresh',
                          'refresh_request_id': str(uuid.uuid4()), 'future_field': {'preserved': True}}
                legacy.save_secret(config, secret)
                write_json(legacy.path, config)
                write_json(directory / 'cloud-status.json',
                           {'scope': identifier, 'gateway_id': config['gateway_id'], 'state': 'connected', 'pid': 71})
                write_json(directory / 'cloud-entitlement.json',
                           {'scope': identifier, 'gateway_id': config['gateway_id'],
                            'entitlement': self.request(self.origin, '/v1/account/entitlement'),
                            'code': '', 'checked_at': time.time()})
                receipt = {'scope': identifier, 'digest': 'synthetic-digest', 'request_id': str(uuid.uuid4())}
                write_json(directory / 'cloud-redemption.json', receipt)
                legacy.web_access.save(identifier, config['gateway_id'], False, 9)
                write_json(directory / 'cloud-bindings.json', {identifier: {'saved-binding': {
                    'gateway_id': config['gateway_id'], 'mobile_public_key': 'synthetic-pin'}}})
                before = {path.name: path.read_bytes() for path in directory.iterdir()}
                profiles = CloudProfiles(directory)
                self.assertTrue(profiles.status()['profiles'][0]['enabled'])
                self.assertEqual(profiles.status()['runtime'], {'state': 'connected', 'pid': 71})
                self.assertFalse((directory / 'cloud-profiles.json').exists())
                self.assertEqual({path.name: path.read_bytes() for path in directory.iterdir()}, before)
                result = profiles.control({'action': 'set-enabled', 'enabled': True})
                self.assertTrue(result['enabled'])
                self.assertFalse(result['web_access']['allowed'])
                self.assertEqual(result['web_access']['revision'], 9)
                self.assertEqual(result['bindings'][0]['mobile_public_key'], 'synthetic-pin')
                self.assertEqual(Controller(directory, identifier).secret(), secret)
                self.assertEqual(read_json(directory / 'cloud-profiles' / identifier / 'cloud-redemption.json', {}), receipt)
                for name, raw in before.items():
                    self.assertEqual((directory / name).read_bytes(), raw)
                self.assertEqual(CloudProfiles(directory).status()['gateway_id'], config['gateway_id'])

    def test_existing_null_or_malformed_index_never_revives_legacy(self):
        write_json(self.directory / 'cloud-account.json',
                   {'origin': self.origin, 'account_id': str(uuid.uuid4()), 'gateway_id': str(uuid.uuid4()),
                    'login': 'legacy', 'enabled': True})
        path = self.directory / 'cloud-profiles.json'
        for text in ('null', '[]', '{}', 'invalid json'):
            with self.subTest(text=text):
                path.write_text(text)
                with self.assertRaisesRegex(CloudError, 'invalid_local_configuration'):
                    self.profiles.status()
                with self.assertRaisesRegex(CloudError, 'invalid_local_configuration'):
                    self.profiles.control({'action': 'set-enabled', 'enabled': True})
                self.assertEqual(path.read_text(), text)
        path.unlink()
        path.symlink_to(self.directory / 'missing-index')
        with self.assertRaisesRegex(CloudError, 'invalid_local_configuration'):
            self.profiles.status()
        with self.assertRaisesRegex(CloudError, 'invalid_local_configuration'):
            Controller(self.directory).config()

    def test_relogin_preserves_keys_bindings_web_denial_and_other_connections(self):
        first, second, third = self.matrix()
        account = self.controller(first)
        keys = account.secret()
        account.web_access.save(first['profile_id'], first['gateway_id'], False, 7)
        pins = {first['profile_id']: {'saved-binding': {'gateway_id': first['gateway_id'],
                                                     'mobile_public_key': 'synthetic-pin'}}}
        write_json(self.directory / 'cloud-bindings.json', pins)
        before_other = [{key: value for key, value in self.profiles.status(row['profile_id']).items()
                         if key != 'profiles_generation'} for row in (second, third)]
        result = self.login()
        self.assertEqual(result['profile_id'], first['profile_id'])
        self.assertEqual(result['gateway_id'], first['gateway_id'])
        self.assertGreater(result['connection_generation'], first['connection_generation'])
        self.assertEqual(result['web_access'], {'allowed': False, 'revision': 7, 'error': ''})
        self.assertEqual(read_json(self.directory / 'cloud-bindings.json', {}), pins)
        for key in ('control_private', 'preview_private', 'gateway_id'):
            self.assertEqual(account.secret()[key], keys[key])
        self.assertEqual([{key: value for key, value in self.profiles.status(row['profile_id']).items()
                           if key != 'profiles_generation'} for row in (second, third)], before_other)

    def test_failed_added_login_keeps_other_index_secrets_and_permissions(self):
        self.login()
        before = (self.directory / 'cloud-profiles.json').read_bytes()
        secrets = dict(self.vault.values)
        permissions = (self.directory / 'cloud-web-access.json').read_bytes()
        def fail(origin, path, method='GET', value=None, token=''):
            if path == '/v1/gateways/enroll':
                raise CloudError('network_or_certificate_error')
            return self.request(origin, path, method, value, token)
        self.requests.side_effect = fail
        with self.assertRaisesRegex(CloudError, 'network_or_certificate_error'):
            self.login('second')
        self.assertEqual((self.directory / 'cloud-profiles.json').read_bytes(), before)
        self.assertEqual((self.directory / 'cloud-web-access.json').read_bytes(), permissions)
        self.assertEqual(self.vault.values, secrets)

    def test_refresh_and_redemption_lost_replies_keep_independent_request_ids(self):
        profiles = self.matrix()
        controllers = [self.controller(profile) for profile in profiles]
        for controller in controllers:
            config, secret = controller.config(), controller.secret()
            secret['access_deadline'] = 0
            controller.save_secret(config, secret)
        attempts = {}
        def refresh(origin, path, method='GET', value=None, token=''):
            if path == '/v1/auth/refresh':
                attempts.setdefault((origin, value['refresh_token']), []).append(value['request_id'])
                raise CloudError('network_or_certificate_error')
            raise AssertionError('unconfirmed refresh cannot spend an access token')
        self.requests.side_effect = refresh
        for _ in range(2):
            for controller in controllers:
                with self.assertRaises(CloudError):
                    controller.account_request('/v1/account/entitlement')
        self.assertEqual(len(attempts), 3)
        self.assertEqual(len({values[0] for values in attempts.values()}), 3)
        self.assertTrue(all(values[0] == values[1] for values in attempts.values()))
        for controller in controllers:
            config, secret = controller.config(), controller.secret()
            secret['access_deadline'] = time.time() + 600
            controller.save_secret(config, secret)
        receipts = {}
        def redeem(origin, path, method='GET', value=None, token=''):
            self.assertEqual(path, '/v1/account/redeem')
            receipts.setdefault((origin, token), []).append(value['request_id'])
            raise CloudError('network_or_certificate_error')
        self.requests.side_effect = redeem
        for _ in range(2):
            for profile in profiles:
                with self.assertRaises(CloudError):
                    self.profiles.control({'action': 'redeem', 'profile_id': profile['profile_id'],
                                           'code': 'same-synthetic-code'})
        self.assertEqual(len(receipts), 3)
        self.assertEqual(len({values[0] for values in receipts.values()}), 3)
        self.assertTrue(all(values[0] == values[1] for values in receipts.values()))
        self.assertFalse((self.directory / 'cloud-redemption.json').exists())
        for profile in profiles:
            raw = (self.directory / 'cloud-profiles' / profile['profile_id'] / 'cloud-redemption.json').read_text()
            self.assertNotIn('same-synthetic-code', raw)

    def test_toggle_and_relogin_fence_old_web_relay_status_and_401_results(self):
        asyncio.run(self._check_toggle_and_relogin_fences())

    async def _check_toggle_and_relogin_fences(self):
        first, second, _ = self.matrix()
        stale, other = self.connector(first), self.connector(second)
        context = stale.authority_context()
        web = WebScope(stale)
        web.config, web.token = dict(stale.config), stale.secret['device_token']
        web.revision = stale.accounts.web_access_state()['revision']
        self.assertTrue(web.current())
        self.enabled(first, False)
        self.requests.reset_mock()
        with self.assertRaisesRegex(CloudError, 'connection_disabled'):
            self.profiles.control({'action': 'devices', 'profile_id': first['profile_id']})
        with self.assertRaisesRegex(CloudError, 'connection_disabled'):
            stale.accounts.device_request('/v1/gateway/bindings')
        with self.assertRaisesRegex(CloudError, 'connection_disabled'):
            stale.accounts.device_directory()
        self.requests.assert_not_called()
        self.assertEqual(self.profiles.status(first['profile_id'])['runtime'], {'state': 'disabled'})
        reopened = self.enabled(first, True)
        fresh = self.connector(reopened)
        fresh.status('connected')
        self.assertFalse(stale.relay_current())
        self.assertFalse(stale.relay_current(context[0]))
        self.assertFalse(stale.authority_matches(context))
        self.assertFalse(web.current())
        self.assertTrue(fresh.relay_current())
        self.assertTrue(other.relay_current())
        path = fresh.accounts.metadata_path('cloud-status.json')
        before = path.read_bytes()
        stale.status('unavailable', 'login_required')
        self.assertEqual(path.read_bytes(), before)
        async def old_rejection():
            stale.stop_authority = AsyncMock()
            stale.drain_notifications = Mock(side_effect=CloudError('login_required', 401))
            await stale.recheck_access()
            stale.stop_authority.assert_not_awaited()
        await old_rejection()
        first_secret = fresh.accounts.secret()
        self.profiles.control({'action': 'logout', 'profile_id': first['profile_id']})
        relogin = self.login()
        self.assertGreater(relogin['connection_generation'], reopened['connection_generation'])
        self.assertEqual(relogin['gateway_id'], first_secret['gateway_id'])
        self.assertFalse(fresh.relay_current())
        self.assertTrue(other.relay_current())

    def test_parallel_profile_and_web_writes_preserve_all_rows_and_revisions(self):
        profiles = self.matrix()
        barrier = threading.Barrier(3)
        def update(profile):
            barrier.wait(timeout=3)
            for revision in range(1, 6):
                self.profiles.control({'action': 'web-access', 'profile_id': profile['profile_id'],
                                       **{key: profile[key] for key in ('origin', 'account_id', 'gateway_id')},
                                       'allowed': False, 'expected_revision': revision})
                self.enabled(profile, False)
                self.enabled(profile, True)
        with concurrent.futures.ThreadPoolExecutor(max_workers=3) as workers:
            futures = [workers.submit(update, profile) for profile in profiles]
            for future in futures:
                future.result(timeout=15)
        self.assertEqual(len(ProfileStore(self.directory).load()['profiles']), 3)
        for profile in profiles:
            current = self.profiles.status(profile['profile_id'])
            self.assertEqual(current['web_access'], {'allowed': False, 'revision': 6, 'error': ''})
            self.assertTrue(current['enabled'])
            self.assertEqual(self.controller(profile).secret()['account_id'], profile['account_id'])

    def test_late_device_directory_response_cannot_restore_state_after_toggle(self):
        first, second, _ = self.matrix()
        controller = self.controller(first)
        pending, release = threading.Event(), threading.Event()
        errors = []
        def request(origin, path, method='GET', value=None, token=''):
            if path == '/v1/gateway/bindings':
                pending.set()
                if not release.wait(5):
                    raise AssertionError('test response was never released')
                return {'bindings': []}
            return self.request(origin, path, method, value, token)
        controller.request = request
        def work():
            try:
                controller.device_directory()
            except Exception as error:
                errors.append(error)
        thread = threading.Thread(target=work)
        thread.start()
        try:
            self.assertTrue(pending.wait(3))
            self.enabled(first, False)
            self.enabled(first, True)
        finally:
            release.set()
            thread.join(5)
        self.assertFalse(thread.is_alive())
        self.assertEqual(len(errors), 1)
        self.assertEqual(errors[0].code, 'credential_scope_mismatch')
        self.assertTrue(self.profiles.status(second['profile_id'])['enabled'])

    def test_scoped_metadata_backup_and_bad_status_stay_local_to_one_profile(self):
        profiles = self.matrix()
        for profile in profiles:
            config = self.controller(profile).config()
            write_json(self.profiles.store.metadata_path(config, 'cloud-redemption.json'),
                       {'scope': profile['profile_id'], 'request_id': str(uuid.uuid4()), 'digest': 'synthetic-digest'})
        snapshot = configuration_snapshot(self.directory)
        self.assertIn('cloud-profiles.json', snapshot)
        for profile in profiles:
            for name in ('cloud-entitlement.json', 'cloud-redemption.json'):
                self.assertIn('cloud-profiles/' + profile['profile_id'] + '/' + name, snapshot)
        first, second, _ = profiles
        bad = self.profiles.store.metadata_path(self.controller(first).config(), 'cloud-status.json')
        bad.parent.mkdir(parents=True, exist_ok=True)
        bad.write_text('null')
        self.assertTrue(self.profiles.status(second['profile_id'])['web_access']['allowed'])
        bad.write_text('invalid json')
        result = self.profiles.status()
        damaged = next(profile for profile in result['profiles'] if profile['profile_id'] == first['profile_id'])
        self.assertFalse(damaged['web_access']['allowed'])
        self.assertTrue(next(profile for profile in result['profiles']
                             if profile['profile_id'] == second['profile_id'])['web_access']['allowed'])

    def test_aggregate_generation_is_bound_to_its_starting_snapshot(self):
        first, second, third = self.matrix()
        initial = self.profiles.status()
        generation = initial['profiles_generation']
        self.assertTrue(all(profile['profiles_generation'] == generation for profile in initial['profiles']))
        changed = self.enabled(first, False)
        self.assertGreater(changed['profiles_generation'], generation)
        self.assertEqual(self.profiles.status(second['profile_id'])['connection_generation'],
                         second['connection_generation'])
        manager = CloudConnectors(self.directory, None)
        self.addCleanup(manager.close)
        def late_status(value):
            self.enabled(first, True)
            return self.profiles.status(first['profile_id'])
        manager.children[first['profile_id']] = Mock(control=Mock(side_effect=late_status))
        result = manager.control({'action': 'status'})
        self.assertEqual(result['profiles_generation'], changed['profiles_generation'])
        self.assertGreater(self.profiles.status()['profiles_generation'], result['profiles_generation'])
        self.assertEqual(result['profiles'][1]['connection_generation'], second['connection_generation'])
        self.assertEqual(result['profiles'][2]['connection_generation'], third['connection_generation'])

    def test_profile_metadata_symlinks_are_rejected_by_management_and_backup(self):
        profile = self.login()
        directory = self.directory / 'cloud-profiles' / profile['profile_id']
        target = self.directory / 'synthetic-external'
        directory.rename(target)
        directory.symlink_to(target, target_is_directory=True)
        with self.assertRaisesRegex(CloudError, 'invalid_local_configuration'):
            self.profiles.store.metadata_path(self.controller(profile).config(), 'cloud-redemption.json')
        with self.assertRaisesRegex(ValueError, '符号链接'):
            configuration_snapshot(self.directory)


class CloudRuntimeProfilesTests(CloudProfilesFixture):
    @classmethod
    def setUpClass(cls):
        try:
            import noise.connection  # noqa: F401
        except ImportError:
            raise unittest.SkipTest("requires requirements-relay.txt")

    def gateway(self):
        auth = Auth({'mode': 'none'})
        origins = set()
        return SimpleNamespace(
            bridge=Mock(), web_dir=ROOT / 'web', auth=auth, origins=origins,
            pairing=Pairing(auth, origins), hosts=set(), secure_hosts=set(), instance_id='synthetic-direct',
            transfer_directory=self.directory, mobile_updates=Mock(), notifications=None,
            display_preferences=DisplayPreferences(self.directory),
            desktop_sessions=None, desktop_uploads=Mock(), harness=Mock(),
            ui_language_path=self.directory / 'ui-language.json',
            slots=threading.BoundedSemaphore(48), terminal_sockets=threading.BoundedSemaphore(8))

    @staticmethod
    def http(server, method='GET', path='/api/auth', headers=None, body=None):
        connection = http.client.HTTPConnection('127.0.0.1', server.server_port, timeout=3)
        try:
            connection.request(method, path, headers={'Connection': 'close', **(headers or {})}, body=body)
            response = connection.getresponse()
            return response.status, json.loads(response.read())
        finally:
            connection.close()

    def test_three_private_listeners_toggle_logout_and_direct_http_remain_independent(self):
        profiles = self.matrix()
        gateway = self.gateway()
        direct = create_cloud_server(gateway)
        direct.auth = gateway.auth
        serving = threading.Thread(target=direct.serve_forever, daemon=True)
        serving.start()
        manager = CloudConnectors(self.directory, gateway)
        started = []
        async def idle(child):
            child.config, child.secret = child.accounts.config(), child.accounts.secret()
            child.status('connected')
            started.append(child)
            while not child.closed.is_set():
                await asyncio.sleep(.01)
        with patch.object(Connector, 'run', idle), patch.object(Connector, 'disconnect', new=AsyncMock()):
            try:
                manager.start(lambda: create_cloud_server(gateway))
                deadline = time.monotonic() + 3
                while len(started) < 3 and time.monotonic() < deadline:
                    time.sleep(.01)
                self.assertEqual(len(started), 3)
                children = [manager.children[profile['profile_id']] for profile in profiles]
                self.assertEqual(len({child.server.server_port for child in children}), 3)
                self.assertEqual(len({id(child.server.auth) for child in children}), 3)
                binding = str(uuid.uuid4())
                tokens = []
                for child in children:
                    token, session = child.server.auth.new_session('127.0.0.1', 'synthetic')
                    child.sessions[binding] = token, session
                    child.channels['same-channel-id'] = SimpleNamespace(binding=binding, task=None, p2p=False)
                    tokens.append((token, session))
                first, second, third = children
                direct_token, _ = direct.auth.new_session('127.0.0.1', 'synthetic-direct')
                first.drain_notifications = Mock(side_effect=CloudError('login_required', 401))
                asyncio.run_coroutine_threadsafe(first.recheck_access(), first.loop).result(timeout=3)
                self.assertIsNone(first.server.auth.get(tokens[0][0]))
                self.assertIsNotNone(second.server.auth.get(tokens[1][0]))
                self.assertEqual(self.http(second.server)[0], 200)
                self.assertEqual(self.http(direct)[0], 200)
                manager.control({'action': 'set-enabled', 'profile_id': profiles[0]['profile_id'], 'enabled': False})
                self.assertTrue(first.closed.is_set())
                self.assertEqual(first.server.socket.fileno(), -1)
                self.assertFalse(second.closed.is_set())
                self.assertFalse(third.closed.is_set())
                self.assertIsNotNone(second.server.auth.get(tokens[1][0]))
                self.assertEqual(set(second.channels), {'same-channel-id'})
                self.assertEqual(self.http(second.server)[0], 200)
                self.assertEqual(self.http(third.server)[0], 200)
                self.assertEqual(self.http(direct)[0], 200)
                self.assertIsNotNone(direct.auth.get(direct_token))
                token, session = tokens[1]
                headers = {'Cookie': second.server.auth.cookie_name + '=' + token,
                           'Origin': second.local_origin, 'Content-Type': 'application/json',
                           'X-CSRF-Token': session['csrf']}
                self.assertEqual(self.http(second.server, 'POST', '/api/logout', headers, b'{}')[0], 200)
                manager.control({'action': 'logout', 'profile_id': profiles[2]['profile_id']})
                self.assertTrue(third.closed.is_set())
                self.assertEqual(self.http(second.server)[0], 200)
                self.assertEqual(self.http(direct)[0], 200)
                result = manager.control({'action': 'set-enabled', 'profile_id': profiles[0]['profile_id'],
                                          'enabled': True})
                reopened = manager.children[result['profile_id']]
                self.assertIsNot(reopened, first)
                self.assertEqual(reopened.sessions, {})
                self.assertEqual(self.controller(profiles[0]).secret()['gateway_id'], profiles[0]['gateway_id'])
                gateway.mobile_updates.close.assert_not_called()
                gateway.harness.close.assert_not_called()
            finally:
                manager.close()
                direct.shutdown()
                serving.join(3)
                direct.server_close()
        self.assertTrue(all(not child.thread.is_alive() for child in started))

    def test_failed_first_listener_does_not_block_other_profiles_or_busy_retry(self):
        profiles = self.matrix()
        manager = CloudConnectors(self.directory, None)
        self.addCleanup(manager.close)
        children = []
        class FakeConnector:
            def __init__(self, directory, gateway, profile_id):
                self.profile_id = profile_id
                children.append(self)

            def start(self, factory):
                if self.profile_id == profiles[0]['profile_id']:
                    raise OSError('synthetic first listener failure')

            def close(self):
                pass
        with patch('bridge.features.network.cloud_connector.Connector', FakeConnector):
            manager.start(Mock())
            self.assertTrue(manager.thread.is_alive())
            self.assertEqual(set(manager.children), {profile['profile_id'] for profile in profiles[1:]})
            self.assertEqual(len(children), 3)
            for _ in range(5):
                manager.reconcile()
            self.assertEqual(len(children), 3)
            self.assertEqual(self.profiles.status(profiles[0]['profile_id'])['runtime']['code'], 'connection_failed')
            with patch('bridge.features.network.cloud_profiles.time.monotonic', return_value=time.monotonic() + 6):
                manager.reconcile()
            self.assertEqual(len(children), 4)

    def test_constructor_and_close_failure_leave_other_profiles_running_and_closable(self):
        profiles = self.matrix()
        manager = CloudConnectors(self.directory, None)
        closed = []
        class FakeConnector:
            def __init__(self, directory, gateway, profile_id):
                self.profile_id = profile_id
                if profile_id == profiles[0]['profile_id']:
                    raise OSError('synthetic construction failure')

            def start(self, factory):
                pass

            def close(self):
                closed.append(self.profile_id)
                if self.profile_id == profiles[1]['profile_id']:
                    raise OSError('synthetic close failure')
        with patch('bridge.features.network.cloud_connector.Connector', FakeConnector):
            try:
                manager.start(Mock())
                self.assertTrue(manager.thread.is_alive())
                self.assertEqual(set(manager.children), {profile['profile_id'] for profile in profiles[1:]})
            finally:
                manager.close()
        self.assertEqual(set(closed), {profile['profile_id'] for profile in profiles[1:]})
        self.assertFalse(manager.thread.is_alive())

    def test_invalid_cloud_index_does_not_abort_gateway_start_and_can_recover(self):
        profile = self.login()
        path = self.directory / 'cloud-profiles.json'
        valid = path.read_bytes()
        path.write_text('null')
        manager = CloudConnectors(self.directory, None)
        self.addCleanup(manager.close)
        class FakeConnector:
            def __init__(self, directory, gateway, profile_id):
                self.profile_id = profile_id

            def start(self, factory):
                pass

            def close(self):
                pass
        with patch('bridge.features.network.cloud_connector.Connector', FakeConnector):
            manager.start(Mock())
            self.assertTrue(manager.thread.is_alive())
            self.assertTrue(manager.configuration_error)
            self.assertEqual(manager.children, {})
            path.write_bytes(valid)
            manager.refresh()
            self.assertFalse(manager.configuration_error)
            self.assertEqual(set(manager.children), {profile['profile_id']})
            manager.close()

    def test_same_binding_notification_receipts_and_connections_are_isolated(self):
        profiles = self.matrix()
        now = [1_800_000_000]
        outboxes = [CloudNotifications(self.directory, clock=lambda: now[0]) for _ in profiles]
        for outbox in outboxes:
            self.addCleanup(outbox.close)
        private, preview = new_key(), new_key()
        binding = str(uuid.uuid4())
        mobile = base64.b64encode(public_key(new_key())).decode()
        record = {'id': binding, 'status': 'active', 'push_enabled': True,
                  'mobile_public_key': mobile, 'endpoint_revision': str(uuid.uuid4())}
        snapshots = {'streamId': 'same-stream-id', 'cursor': 1, 'enabled': True, 'events': []}
        def event(sequence):
            return {'id': 'same-event-' + str(sequence), 'kind': 'completion', 'sequence': sequence,
                    'createdAt': now[0], 'title': 'Synthetic', 'body': 'Synthetic'}
        snapshots['events'] = [event(1)]
        pins = [{'gateway_id': profile['gateway_id'], 'mobile_public_key': mobile,
                 'preview_public_key': base64.b64encode(public_key(preview)).decode()} for profile in profiles]
        calls = [[] for _ in profiles]
        for profile, outbox, pin, sent in zip(profiles, outboxes, pins, calls):
            outbox.drain(profile, [record], lambda _: pin, private, snapshots, lambda *args: sent.append(args))
        snapshots['cursor'] = 2
        snapshots['events'].append(event(2))
        def lost(sent):
            def send(*args):
                sent.append(args)
                raise TimeoutError('synthetic lost push response')
            return send
        scopes = []
        for profile, outbox, pin, sent in zip(profiles, outboxes, pins, calls):
            scopes.append(outbox.decorate(profile, binding, pin, private, snapshots)['notification_scope'])
            outbox.drain(profile, [record], lambda _: pin, private, snapshots, lost(sent))
        self.assertEqual(len(set(scopes)), 3)
        self.assertEqual(len({sent[0][1]['envelope']['notification_id'] for sent in calls}), 3)
        outboxes[0].disable(profiles[0], binding)
        outboxes[0].close()
        now[0] += 5
        for profile, outbox, pin, sent in zip(profiles[1:], outboxes[1:], pins[1:], calls[1:]):
            outbox.drain(profile, [record], lambda _: pin, private, snapshots, lambda *args: sent.append(args))
            self.assertEqual(sent[0], sent[1])
            account = CloudNotifications._account(profile)
            row = outbox.database.execute(
                "SELECT status FROM events WHERE account=? AND event='same-event-2'", (account,)).fetchone()
            self.assertEqual(row['status'], 'accepted')


if __name__ == '__main__':
    unittest.main()
