"""Desktop cloud snapshots reconcile synthetic account scopes with the live gateway."""
import copy
import hashlib
import tempfile
import unittest
from pathlib import Path
from unittest.mock import Mock, patch

from bridge.app.desktop import Desktop
from bridge.features.network.cloud_account import scope
from bridge.features.network.cloud_profiles import CloudProfiles
from bridge.features.notifications.channels import write_json


ROOT = Path(__file__).resolve().parents[1]


class DesktopCloudProfilesTests(unittest.TestCase):
    def setUp(self):
        root = ROOT / '.tmp' / 'desktop-cloud-profiles'
        root.mkdir(parents=True, exist_ok=True)
        temporary = tempfile.TemporaryDirectory(dir=root)
        self.addCleanup(temporary.cleanup)
        self.directory = Path(temporary.name)
        self.desktop = Desktop(self.directory)
        self.profiles = Mock()
        replacement = patch('bridge.features.network.cloud_profiles.CloudProfiles', return_value=self.profiles)
        self.factory = replacement.start()
        self.addCleanup(replacement.stop)
        self.first = self.profile('1', '3')
        self.second = self.profile('2', '4')
        self.gateway = {'running': True, 'pid': 301}

    @staticmethod
    def profile(account, gateway):
        account_id = f'{account * 8}-{account * 4}-{account * 4}-{account * 4}-{account * 12}'
        gateway_id = f'{gateway * 8}-{gateway * 4}-{gateway * 4}-{gateway * 4}-{gateway * 12}'
        origin = 'https://relay.example.test'
        return {
            'profile_id': hashlib.sha256((origin + '\0' + account_id).encode()).hexdigest(),
            'origin': origin, 'account_id': account_id, 'gateway_id': gateway_id,
            'connection_generation': int(account),
            'login': 'synthetic-' + account, 'configured': True, 'enabled': True,
            'runtime': {'state': 'connected', 'pid': 301},
            'web_access': {'allowed': True, 'revision': 7, 'error': ''},
        }

    @staticmethod
    def aggregate(*profiles):
        value = {
            'configured': False, 'enabled': any(profile['enabled'] for profile in profiles), 'profile_id': '',
            'runtime': {'state': 'stopped'},
            'web_access': {'allowed': False, 'revision': 0, 'error': ''},
        }
        if len(profiles) == 1:
            value.update(copy.deepcopy(profiles[0]))
        value['profiles'] = copy.deepcopy(list(profiles))
        return value

    def snapshot(self, saved, observed, runtime=None):
        self.profiles.status.return_value = copy.deepcopy(saved)
        with patch('bridge.app.desktop.request_pairing', return_value=observed) as request:
            result = self.desktop.cloud_status(self.gateway if runtime is None else runtime)
        return result, request

    def assert_unavailable(self, profile):
        self.assertEqual(profile['web_access'], {
            'allowed': False, 'revision': 0, 'error': 'web_access_unavailable',
        })

    def test_pairing_hints_require_the_live_process_and_same_connection_generation(self):
        hint = {'binding_id': '55555555-5555-4555-8555-555555555555', 'requested_at_ms': 1000, 'expires_at_ms': 601000}
        observed = {**self.second, 'pairing_requests': [{**hint, 'scan_token': 'must-not-cross-IPC'}]}
        saved = self.aggregate(self.first, self.second)
        for changes in ({}, {'connection_generation': 99}, {'runtime': {'pid': 101}}, {'gateway_id': 'other'}):
            with self.subTest(changes=changes):
                result, _ = self.snapshot(saved, self.aggregate(self.first, {**observed, **changes}))
                first, second = result['profiles']
                self.assertNotIn('pairing_requests', first)
                self.assertEqual(second.get('pairing_requests'), None if changes else [hint])

    def test_stopped_cloud_control_forwards_profile_without_starting_services(self):
        value = {'action': 'status', 'profile_id': self.second['profile_id']}
        self.profiles.control.return_value = {'synthetic': 'scoped result'}
        with patch('bridge.app.desktop.read_record', return_value=None), \
                patch.object(self.desktop, 'local_services', side_effect=AssertionError('agent activation')), \
                patch('bridge.app.desktop.request_pairing') as request:
            self.assertEqual(self.desktop.cloud(value), {'synthetic': 'scoped result'})
        self.factory.assert_called_once_with(self.directory)
        self.profiles.control.assert_called_once_with(value)
        request.assert_not_called()

    def test_live_cloud_control_keeps_exact_profile_and_never_falls_back_after_timeout(self):
        value = {'action': 'enabled', 'profile_id': self.second['profile_id'], 'enabled': False}
        with patch('bridge.app.desktop.read_record', return_value={'cloudManagement': True}), \
                patch.object(self.desktop, 'status', return_value={'running': True}), \
                patch('bridge.app.desktop.request_pairing', side_effect=TimeoutError('unknown result')) as request:
            with self.assertRaisesRegex(TimeoutError, 'unknown result'):
                self.desktop.cloud(value)
        request.assert_called_once_with(self.directory, {'action': 'cloud', 'value': value}, timeout=90)
        self.factory.assert_not_called()

    def test_stale_control_owner_or_missing_capability_cannot_write_offline(self):
        for running, record in (
                (False, {'cloudManagement': True}),
                (True, {'cloudManagement': False})):
            with self.subTest(running=running, record=record), \
                    patch('bridge.app.desktop.read_record', return_value=record), \
                    patch.object(self.desktop, 'status', return_value={'running': running}), \
                    patch('bridge.app.desktop.request_pairing') as request:
                with self.assertRaisesRegex(ValueError, 'Restart'):
                    self.desktop.cloud({'action': 'logout', 'profile_id': self.first['profile_id']})
                request.assert_not_called()
        self.factory.assert_not_called()

    def test_non_mapping_cloud_control_fails_before_profile_or_gateway_access(self):
        for value in (None, [], 'status'):
            with self.subTest(value=value), self.assertRaisesRegex(ValueError, 'Invalid cloud operation'):
                self.desktop.cloud(value)
        self.factory.assert_not_called()

    def test_single_profile_updates_legacy_top_level_from_its_live_state(self):
        saved = self.aggregate(self.first)
        observed = copy.deepcopy(self.first)
        observed['web_access'] = {'allowed': False, 'revision': 8, 'error': ''}
        result, request = self.snapshot(saved, self.aggregate(observed))
        self.assertEqual(result['profiles'][0]['web_access'], observed['web_access'])
        self.assertEqual(result['web_access'], observed['web_access'])
        self.assertEqual(result['profile_id'], self.first['profile_id'])
        self.assertEqual(result['runtime'], self.first['runtime'])
        request.assert_called_once_with(
            self.directory, {'action': 'cloud', 'value': {'action': 'status'}}, timeout=2)

    def test_live_merge_preserves_the_original_profiles_generation(self):
        for profiles in ((self.first,), (self.first, self.second)):
            with self.subTest(profile_count=len(profiles)):
                saved, observed = self.aggregate(*profiles), self.aggregate(*profiles)
                saved['profiles_generation'] = 4
                observed['profiles_generation'] = 8
                for profile in observed['profiles']:
                    profile['profiles_generation'] = 8
                result, _ = self.snapshot(saved, observed)
                self.assertEqual(result['profiles_generation'], 4)

    def test_multiple_profiles_match_by_id_and_keep_an_unselected_top_level(self):
        first, second = copy.deepcopy(self.first), copy.deepcopy(self.second)
        first['web_access'] = {'allowed': False, 'revision': 9, 'error': ''}
        second['web_access'] = {'allowed': True, 'revision': 12, 'error': ''}
        result, request = self.snapshot(self.aggregate(self.first, self.second),
                                        self.aggregate(second, first))
        self.assertEqual(result['profiles'][0]['web_access'], first['web_access'])
        self.assertEqual(result['profiles'][1]['web_access'], second['web_access'])
        self.assertFalse(result['configured'])
        self.assertTrue(result['enabled'])
        self.assertEqual(result['profile_id'], '')
        self.assertNotIn('account_id', result)
        self.assertEqual(result['runtime'], {'state': 'stopped'})
        request.assert_called_once()

    def test_disabled_profile_cannot_keep_connected_runtime_or_live_web_permission(self):
        for enabled in (True, False):
            with self.subTest(live_enabled=enabled):
                first = {**self.first, 'enabled': False,
                         'runtime': {**self.first['runtime'], 'online': True, 'web_applied': True}}
                observed = {**self.first, 'enabled': enabled}
                result, _ = self.snapshot(self.aggregate(first, self.second),
                                          self.aggregate(observed, self.second))
                self.assertEqual(result['profiles'][0]['runtime'], {'state': 'disabled'})
                self.assert_unavailable(result['profiles'][0])
                self.assertEqual(result['profiles'][1]['runtime'], self.second['runtime'])
                self.assertEqual(result['profiles'][1]['web_access'], self.second['web_access'])

    def test_stopped_disabled_profile_keeps_disabled_state_and_saved_web_preference(self):
        first = {**self.first, 'enabled': False}
        result, request = self.snapshot(self.aggregate(first), None, {'running': False})
        self.assertEqual(result['runtime'], {'state': 'disabled'})
        self.assertEqual(result['web_access'], first['web_access'])
        request.assert_not_called()

    def test_live_disabled_profile_cannot_confirm_saved_enabled_web_permission(self):
        observed = {**self.first, 'enabled': False}
        result, _ = self.snapshot(self.aggregate(self.first), self.aggregate(observed))
        self.assert_unavailable(result)

    def test_missing_live_profile_denies_only_that_accounts_web_access(self):
        second = copy.deepcopy(self.second)
        second['web_access'] = {'allowed': True, 'revision': 13, 'error': ''}
        result, _ = self.snapshot(self.aggregate(self.first, self.second), self.aggregate(second))
        self.assert_unavailable(result['profiles'][0])
        self.assertEqual(result['profiles'][1]['web_access'], second['web_access'])

    def test_mismatched_profile_identity_cannot_keep_a_saved_web_grant(self):
        changes = {
            'profile_id': 'f' * 64, 'origin': 'https://other.example.test',
            'account_id': self.second['account_id'], 'gateway_id': self.second['gateway_id'],
            'connection_generation': 9,
        }
        for name, value in changes.items():
            with self.subTest(field=name):
                observed = {**self.first, name: value}
                result, _ = self.snapshot(self.aggregate(self.first, self.second),
                                          self.aggregate(observed, self.second))
                self.assert_unavailable(result['profiles'][0])
                self.assertEqual(result['profiles'][1]['web_access'], self.second['web_access'])

    def test_missing_connection_generation_cannot_confirm_web_access(self):
        for missing in ('saved', 'live'):
            with self.subTest(missing=missing):
                saved, observed = copy.deepcopy(self.first), copy.deepcopy(self.first)
                (saved if missing == 'saved' else observed).pop('connection_generation')
                result, _ = self.snapshot(self.aggregate(saved), self.aggregate(observed))
                self.assert_unavailable(result)

    def test_each_runtime_pid_is_checked_and_a_stale_profile_cannot_use_live_permission(self):
        first = {**self.first, 'runtime': {'state': 'connected', 'pid': 900}}
        result, _ = self.snapshot(self.aggregate(first, self.second),
                                  self.aggregate(self.first, self.second))
        self.assertEqual(result['profiles'][0]['runtime'], {'state': 'stopped'})
        self.assert_unavailable(result['profiles'][0])
        self.assertEqual(result['profiles'][1]['runtime'], self.second['runtime'])
        self.assertEqual(result['profiles'][1]['web_access'], self.second['web_access'])

    def test_live_permission_from_another_process_is_unavailable(self):
        observed = {**self.first, 'runtime': {'state': 'connected', 'pid': 900}}
        result, _ = self.snapshot(self.aggregate(self.first), self.aggregate(observed))
        self.assert_unavailable(result['profiles'][0])
        self.assert_unavailable(result)

    def test_a_running_gateway_without_a_pid_cannot_confirm_web_access(self):
        first = {**self.first, 'runtime': {'state': 'connected'}}
        result, request = self.snapshot(self.aggregate(first), self.aggregate(first),
                                        {'running': True})
        self.assertEqual(result['runtime'], {'state': 'stopped'})
        self.assert_unavailable(result)
        request.assert_not_called()

    def test_live_failure_or_legacy_empty_response_clears_all_unconfirmed_grants(self):
        for observed in (None, {}, {'configured': False}, {'profiles': None},
                         {'profiles': [None]}, {'profiles': [{}]}):
            with self.subTest(observed=observed):
                result, _ = self.snapshot(self.aggregate(self.first, self.second), observed)
                for profile in result['profiles']:
                    self.assert_unavailable(profile)
        for error in (TimeoutError('unavailable'), OSError('unavailable'), ValueError('unavailable')):
            with self.subTest(error=error):
                self.profiles.status.return_value = self.aggregate(self.first, self.second)
                with patch('bridge.app.desktop.request_pairing', side_effect=error) as request:
                    result = self.desktop.cloud_status(self.gateway)
                for profile in result['profiles']:
                    self.assert_unavailable(profile)
                request.assert_called_once()

    def test_missing_live_web_state_cannot_retain_a_disk_grant(self):
        for web in (None, {}, {'revision': 7}, {'allowed': True},
                    {'allowed': 'true', 'revision': 7}, {'allowed': True, 'revision': True},
                    {'allowed': True, 'revision': -1}, {'allowed': True, 'revision': 2**53}):
            with self.subTest(web=web):
                observed = {**self.first, 'web_access': web}
                result, _ = self.snapshot(self.aggregate(self.first), self.aggregate(observed))
                self.assert_unavailable(result)
        observed = copy.deepcopy(self.first)
        observed.pop('web_access')
        result, _ = self.snapshot(self.aggregate(self.first), self.aggregate(observed))
        self.assert_unavailable(result)

    def test_stopped_gateway_masks_every_profile_runtime_without_a_live_request(self):
        result, request = self.snapshot(self.aggregate(self.first, self.second), None,
                                        {'running': False})
        for profile in result['profiles']:
            self.assertEqual(profile['runtime'], {'state': 'stopped'})
            self.assertEqual(profile['web_access'], self.first['web_access'])
        request.assert_not_called()

    def test_empty_legacy_status_stays_compatible_without_a_live_request(self):
        empty = {'configured': False, 'enabled': False, 'runtime': {'state': 'stopped'}}
        result, request = self.snapshot(empty, None)
        self.assertEqual(result, empty)
        request.assert_not_called()


class DesktopCloudProfileStorageTests(unittest.TestCase):
    def test_snapshot_reconciles_actual_profile_storage_without_choosing_an_account(self):
        root = ROOT / '.tmp' / 'desktop-cloud-profiles'
        root.mkdir(parents=True, exist_ok=True)
        with tempfile.TemporaryDirectory(dir=root) as temporary:
            directory = Path(temporary)
            rows, web = {}, {}
            for account, gateway in (('1', '3'), ('2', '4')):
                profile = DesktopCloudProfilesTests.profile(account, gateway)
                identifier = scope(profile['origin'], profile['account_id'])
                config = {key: profile[key] for key in ('origin', 'account_id', 'gateway_id', 'login', 'enabled')}
                rows[identifier] = {'config': config, 'connection_enabled': True,
                                    'connection_generation': profile['connection_generation']}
                write_json(directory / 'cloud-profiles' / identifier / 'cloud-status.json', {
                    **profile['runtime'], 'scope': identifier, 'gateway_id': profile['gateway_id'],
                    'connection_generation': profile['connection_generation'],
                })
                web[identifier + ':' + profile['gateway_id']] = {'allowed': True, 'revision': 7}
            write_json(directory / 'cloud-profiles.json', {'version': 1, 'generation': 2, 'profiles': rows})
            write_json(directory / 'cloud-web-access.json', web)
            observed = CloudProfiles(directory).status()
            observed['profiles'].reverse()
            observed['profiles'][0]['web_access'] = {'allowed': False, 'revision': 8, 'error': ''}
            with patch('bridge.app.desktop.request_pairing', return_value=observed):
                result = Desktop(directory).cloud_status({'running': True, 'pid': 301})
            self.assertFalse(result['configured'])
            self.assertTrue(result['enabled'])
            self.assertEqual(result['profile_id'], '')
            self.assertNotIn('account_id', result)
            self.assertEqual([profile['web_access']['allowed'] for profile in result['profiles']], [True, False])
            self.assertEqual([profile['runtime']['pid'] for profile in result['profiles']], [301, 301])


if __name__ == '__main__':
    unittest.main()
