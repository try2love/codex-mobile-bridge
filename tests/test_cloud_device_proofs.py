import asyncio
import base64
import tempfile
import copy
import threading
import unittest
import uuid
from pathlib import Path
from types import SimpleNamespace
from unittest.mock import AsyncMock, Mock, patch

from bridge.features.network.cloud_account import CloudError, scope
from bridge.features.network.cloud_connector import Channel, Connector
from bridge.features.network.cloud_crypto import new_key, public_key, pairing_safety_code
from bridge.features.notifications.channels import read_json, write_json


class DeviceProofs(unittest.TestCase):
    def setUp(self):
        root = Path(__file__).resolve().parents[1] / '.tmp'
        self.temp = tempfile.TemporaryDirectory(dir=root)
        self.addCleanup(self.temp.cleanup)
        self.directory = Path(self.temp.name)
        self.connector = Connector(self.directory, None)
        self.addCleanup(self.connector.notifications.close)
        self.config = {'origin': 'https://relay.example.test', 'account_id': str(uuid.uuid4()),
                       'gateway_id': str(uuid.uuid4()), 'login': 'test', 'enabled': True}
        write_json(self.connector.accounts.path, self.config)
        self.connector.config = self.config
        self.connector.secret = {'control_private': base64.b64encode(new_key()).decode(),
                                 'preview_private': base64.b64encode(new_key()).decode(), 'device_token': 't' * 43}
        self.connector.accounts.secret = Mock(return_value=self.connector.secret)
        self.connector.policy_identity = self.connector.account_identity(self.config)
        self.connector.entitlement_deadline = None
        self.connector.ws = SimpleNamespace(closed=False)
        self.binding = str(uuid.uuid4())
        self.mobile = public_key(new_key())
        self.record = {'id': self.binding, 'gateway_id': self.config['gateway_id'], 'installation_id': str(uuid.uuid4()),
                       'gateway_public_key': base64.b64encode(public_key(base64.b64decode(self.connector.secret['control_private']))).decode(),
                       'mobile_public_key': base64.b64encode(self.mobile).decode(), 'status': 'pending', 'device_name': 'Test phone', 'access_revision': 0}
        self.proof = {'kind': 'pair', 'device_name': 'Test phone',
                      'preview_public_key': base64.b64encode(public_key(new_key())).decode()}
        self.connector.accounts.request = Mock(side_effect=self.request)
        self.connector.accounts.device_request = Mock(side_effect=lambda path, method='GET', value=None:
            self.request(self.config['origin'], path, method, value))

    def request(self, origin, path, method='GET', value=None, token=''):
        if path == '/v1/capabilities':
            return {'device_discovery': 'account_directory_v2', 'pairing_method': 'desktop_qr_v1'}
        if path == '/v1/gateway/bindings':
            return {'bindings': [copy.deepcopy(self.record)]}
        if method == 'GET':
            return copy.deepcopy(self.record)
        if path == '/v1/gateway/bindings/' + self.binding + '/access':
            self.record.update(status='active' if value['allowed'] else 'disabled', access_revision=self.record['access_revision'] + 1)
            return copy.deepcopy(self.record)
        raise AssertionError('unexpected cloud operation')

    def allow(self):
        return self.connector.control({'action': 'access', 'binding_id': self.binding, 'allowed': True,
                                       'expected_revision': self.record['access_revision'], 'confirm_pairing': True})

    def scan_through_channel(self, token, *, receipt_error=False, on_receipt=None):
        async def run():
            connector = self.connector
            connector.loop = asyncio.get_running_loop()
            channel = Channel(connector, self.binding, str(uuid.uuid4()), self.mobile)
            async def receipt(value):
                self.assertTrue(value['scan_verified'])
                if on_receipt:
                    on_receipt()
                if receipt_error:
                    raise ConnectionError('scan receipt lost')
            channel.send = AsyncMock(side_effect=receipt)
            connector.channels[channel.channel] = channel
            channel.task = asyncio.create_task(connector.pair(channel, {**self.proof, 'scan_token': token}))
            try:
                if receipt_error:
                    with self.assertRaises(ConnectionError):
                        await channel.task
                else:
                    await channel.task
                tasks = list(connector.pairing_confirmations.values())
                results = await asyncio.gather(*tasks)
                self.assertEqual(connector.pairing_confirmations, {})
                return results
            finally:
                connector.channels.pop(channel.channel, None)
                connector.loop = None
        return asyncio.run(run())

    def access_writes(self):
        return [call for call in self.connector.accounts.request.call_args_list if call.args[2:3] == ('POST',)]

    def test_only_new_verified_proofs_announce_a_scoped_request_without_scan_material(self):
        connector = self.connector
        def notices():
            return connector.control({'action': 'status'}).get('pairing_requests', [])
        self.assertEqual(notices(), [])
        with self.assertRaises(PermissionError):
            connector.record_proof(self.binding, public_key(new_key()), self.proof)
        self.assertEqual(notices(), [])
        proof = connector.record_proof(self.binding, self.mobile, self.proof)
        notice, = notices()
        self.assertEqual(notice, {'binding_id': self.binding, 'expires_at_ms': int(proof['expires_at'] * 1000),
                                  'requested_at_ms': int((proof['expires_at'] - 600) * 1000)})
        connector.record_proof(self.binding, self.mobile, self.proof)
        self.assertEqual(notices(), [notice])
        with patch('bridge.features.network.cloud_connector.time.time', return_value=proof['expires_at']):
            self.assertEqual(notices(), [])
        with patch.object(connector.accounts, 'status', return_value={**self.config, 'connection_generation': 2}):
            self.assertEqual(notices(), [])
        self.assertEqual(self.access_writes(), [])
        self.scan_through_channel(proof['scan_token'])
        self.assertEqual(notices(), [])

    def test_scan_automatically_grants_access_without_a_desktop_action_or_directory_read(self):
        proof = self.connector.record_proof(self.binding, self.mobile, self.proof)
        result, = self.scan_through_channel(proof['scan_token'])
        self.assertTrue(result['remote_access_confirmed'])
        self.assertTrue(result['allowed'])
        self.assertEqual(self.record['status'], 'active')
        self.assertIsNotNone(self.connector.pin(self.binding))
        self.assertEqual(len(self.access_writes()), 1)
        self.assertEqual(self.access_writes()[0].args[3], {
            'allowed': True, 'expected_revision': 0, 'mobile_public_key': self.record['mobile_public_key'],
            'confirm_pairing': True, 'replace_binding_id': ''})

    def test_a_lost_scan_receipt_does_not_cancel_the_verified_grant(self):
        proof = self.connector.record_proof(self.binding, self.mobile, self.proof)
        result, = self.scan_through_channel(proof['scan_token'], receipt_error=True)
        self.assertTrue(result['allowed'])
        self.assertEqual(len(self.access_writes()), 1)

    def test_scan_repeats_and_restart_do_not_replay_an_uncertain_grant(self):
        proof = self.connector.record_proof(self.binding, self.mobile, self.proof)
        def timeout(origin, path, method='GET', value=None, token=''):
            if method == 'POST':
                raise CloudError('network_or_certificate_error')
            return self.request(origin, path, method, value, token)
        self.connector.accounts.request = Mock(side_effect=timeout)
        result, = self.scan_through_channel(proof['scan_token'])
        self.assertFalse(result['allowed'])
        self.assertEqual(self.scan_through_channel(proof['scan_token']), [])
        self.assertEqual(len(self.access_writes()), 1)
        self.assertIsNone(self.connector.pin(self.binding))
        device, = self.connector.control({'action': 'devices'})['devices']
        self.assertFalse(device['pairing_in_progress'])
        self.assertEqual(device['sync_state'], 'unconfirmed')

        original = self.connector
        self.connector = Connector(self.directory, None)
        self.addCleanup(self.connector.notifications.close)
        self.connector.config, self.connector.secret = self.config, original.secret
        self.connector.accounts.secret = original.accounts.secret
        self.connector.accounts.request = original.accounts.request
        self.connector.accounts.device_request = original.accounts.device_request
        self.assertEqual(self.scan_through_channel(proof['scan_token']), [])
        self.assertEqual(len(self.access_writes()), 1)

    def test_concurrent_scan_and_status_reads_submit_only_one_grant(self):
        proof = self.connector.record_proof(self.binding, self.mobile, self.proof)
        reached, release = threading.Event(), threading.Event()
        def delayed(origin, path, method='GET', value=None, token=''):
            if method == 'POST':
                reached.set()
                if not release.wait(5):
                    raise AssertionError('grant was not released')
            return self.request(origin, path, method, value, token)
        self.connector.accounts.request = Mock(side_effect=delayed)
        async def run():
            channel = SimpleNamespace(binding=self.binding, mobile=self.mobile, send=AsyncMock())
            value = {**self.proof, 'scan_token': proof['scan_token']}
            await asyncio.gather(self.connector.pair(channel, value), self.connector.pair(channel, value))
            tasks = list(self.connector.pairing_confirmations.values())
            try:
                self.assertTrue(await asyncio.to_thread(reached.wait, 2))
                device, = self.connector.control({'action': 'devices'})['devices']
                self.assertTrue(device['pairing_in_progress'])
                self.assertFalse(device['allowed'])
                self.assertEqual(len(tasks), 1)
                self.assertEqual(len(self.access_writes()), 1)
            finally:
                release.set()
                await asyncio.gather(*tasks)
        asyncio.run(run())
        self.assertEqual(self.record['status'], 'active')
        self.assertEqual(len(self.access_writes()), 1)

    def test_scan_rechecks_account_and_credentials_before_granting(self):
        for changed in ('account', 'token'):
            with self.subTest(changed=changed):
                proof = self.connector.record_proof(self.binding, self.mobile, self.proof)
                def change():
                    if changed == 'account':
                        write_json(self.connector.accounts.path, {**self.config, 'account_id': str(uuid.uuid4())})
                    else:
                        self.connector.accounts.secret = Mock(return_value={**self.connector.secret, 'device_token': 'other-token'})
                self.scan_through_channel(proof['scan_token'], on_receipt=change)
                self.assertEqual(self.access_writes(), [])
                self.assertEqual(self.record['status'], 'pending')
                write_json(self.connector.accounts.path, self.config)
                self.connector.accounts.secret = Mock(return_value=self.connector.secret)
                self.connector.save_proofs({})

    def test_scan_rejects_wrong_expired_or_changed_identity_without_access_writes(self):
        proof = self.connector.record_proof(self.binding, self.mobile, self.proof)
        with self.assertRaises(PermissionError):
            self.scan_through_channel('wrong-token')
        with patch('bridge.features.network.cloud_connector.time.time', return_value=proof['expires_at']):
            with self.assertRaises(PermissionError):
                self.scan_through_channel(proof['scan_token'])
        self.record['installation_id'] = str(uuid.uuid4())
        with self.assertRaises(PermissionError):
            self.scan_through_channel(proof['scan_token'])
        self.assertEqual(self.access_writes(), [])
        self.assertIsNone(self.connector.pin(self.binding))

    def test_account_change_after_connector_check_is_rejected_before_the_access_fence(self):
        proof = self.connector.record_proof(self.binding, self.mobile, self.proof)
        accounts = self.connector.accounts
        original = accounts.set_binding_access
        def change_before_fence(value, **kwargs):
            write_json(accounts.path, {**self.config, 'account_id': str(uuid.uuid4())})
            return original(value, **kwargs)
        accounts.set_binding_access = Mock(side_effect=change_before_fence)
        self.scan_through_channel(proof['scan_token'])
        self.assertEqual(self.access_writes(), [])
        self.assertFalse(accounts.access.path.exists())
        self.assertEqual(accounts.status()['bindings'], [])

    def test_scan_replaces_only_the_binding_identified_by_the_pairing_request(self):
        old, other = str(uuid.uuid4()), str(uuid.uuid4())
        key = scope(self.config['origin'], self.config['account_id'])
        pin = {'gateway_id': self.config['gateway_id'], 'mobile_public_key': self.record['mobile_public_key'],
               'preview_public_key': self.proof['preview_public_key']}
        write_json(self.directory / 'cloud-bindings.json', {key: {old: pin, other: pin}})
        self.record['replaces_binding_id'] = old
        proof = self.connector.record_proof(self.binding, self.mobile, self.proof)
        self.connector.block_binding = AsyncMock(wraps=self.connector.block_binding)
        result, = self.scan_through_channel(proof['scan_token'])
        self.assertTrue(result['allowed'])
        self.assertEqual(result['replaced_binding_id'], old)
        self.assertEqual(self.access_writes()[0].args[3]['replace_binding_id'], old)
        self.assertIsNone(self.connector.accounts.trusted_pin(self.config, old))
        self.assertEqual(self.connector.accounts.trusted_pin(self.config, other), pin)
        self.assertEqual([call.args[0] for call in self.connector.block_binding.call_args_list], [self.binding, old])

    def test_replacement_cannot_change_after_the_qr_was_created_or_the_scan_was_verified(self):
        proof = self.connector.record_proof(self.binding, self.mobile, self.proof)
        self.record['replaces_binding_id'] = str(uuid.uuid4())
        self.assertEqual(self.connector.control({'action': 'devices'})['devices'], [])
        with self.assertRaisesRegex(PermissionError, 'replacement changed'):
            self.scan_through_channel(proof['scan_token'])
        self.assertEqual(self.access_writes(), [])
        self.record.pop('replaces_binding_id')
        result, = self.scan_through_channel(proof['scan_token'], on_receipt=lambda:
            self.record.update(replaces_binding_id=str(uuid.uuid4())))
        self.assertFalse(result['allowed'])
        self.assertEqual(self.access_writes(), [])
        self.assertIsNone(self.connector.pin(self.binding))

    def test_manual_confirmation_cannot_add_a_replacement_outside_the_scanned_proof(self):
        proof = self.connector.record_proof(self.binding, self.mobile, self.proof)
        self.connector.record_proof(self.binding, self.mobile, {**self.proof, 'scan_token': proof['scan_token']})
        result = self.connector.control({'action': 'access', 'binding_id': self.binding, 'allowed': True,
            'expected_revision': 0, 'confirm_pairing': True, 'replace_binding_id': str(uuid.uuid4())})
        self.assertFalse(result['allowed'])
        self.assertEqual(self.access_writes(), [])

    def test_failed_scan_replacement_keeps_the_old_authorization(self):
        old = str(uuid.uuid4())
        key = scope(self.config['origin'], self.config['account_id'])
        pin = {'gateway_id': self.config['gateway_id'], 'mobile_public_key': self.record['mobile_public_key'],
               'preview_public_key': self.proof['preview_public_key']}
        write_json(self.directory / 'cloud-bindings.json', {key: {old: pin}})
        self.record['replaces_binding_id'] = old
        proof = self.connector.record_proof(self.binding, self.mobile, self.proof)
        def fail(origin, path, method='GET', value=None, token=''):
            if method == 'POST':
                raise CloudError('network_or_certificate_error')
            return self.request(origin, path, method, value, token)
        self.connector.accounts.request = Mock(side_effect=fail)
        self.connector.block_binding = AsyncMock(wraps=self.connector.block_binding)
        result, = self.scan_through_channel(proof['scan_token'])
        self.assertFalse(result['allowed'])
        self.assertEqual(self.connector.accounts.trusted_pin(self.config, old), pin)
        self.assertEqual([call.args[0] for call in self.connector.block_binding.call_args_list], [self.binding])

    def test_verified_proofs_are_durable_but_are_not_permission(self):
        result = self.connector.record_proof(self.binding, self.mobile, self.proof)
        self.assertRegex(result['safety_code'], r'^[0-9A-F]{8}( [0-9A-F]{8}){7}$')
        devices = self.connector.control({'action': 'devices'})['devices']
        self.assertTrue(devices[0]['proof_verified'])
        self.assertFalse(devices[0]['allowed'])
        self.assertIn('expires_at', self.connector.saved_proofs()[self.binding])
        self.assertFalse(devices[0]['scan_verified'])
        self.assertTrue(devices[0]['pairing_code'].endswith(result['scan_token']))
        restored = Connector(self.directory, None)
        self.addCleanup(restored.notifications.close)
        restored.config, restored.secret = self.config, self.connector.secret
        restored.ws = SimpleNamespace(closed=False)
        restored.policy_identity = restored.account_identity(self.config)
        restored.entitlement_deadline = None
        restored.accounts.device_request = self.connector.accounts.device_request
        restored.accounts.secret = self.connector.accounts.secret
        restored.accounts.request = self.connector.accounts.request
        self.assertEqual(restored.control({'action': 'devices'})['devices'], devices)
        self.assertEqual(self.connector.accounts.status()['bindings'], [])

    def test_no_server_record_or_missing_encrypted_proof_can_grant_access(self):
        self.connector.accounts.device_request = Mock(return_value={**self.record, 'mobile_public_key': base64.b64encode(public_key(new_key())).decode()})
        with self.assertRaises(PermissionError):
            self.connector.record_proof(self.binding, self.mobile, self.proof)
        self.assertFalse(self.allow()['allowed'])
        self.assertEqual(self.connector.accounts.status()['bindings'], [])

    def test_approval_rechecks_the_exact_device_and_scan(self):
        result = self.connector.record_proof(self.binding, self.mobile, self.proof)
        self.assertFalse(self.allow()['allowed'])
        with self.assertRaises(PermissionError):
            self.connector.record_proof(self.binding, self.mobile, {**self.proof, 'scan_token': 'incorrect'})
        self.assertEqual(self.connector.accounts.status()['bindings'], [])
        self.connector.record_proof(self.binding, self.mobile, {**self.proof, 'scan_token': result['scan_token']})
        device = self.connector.control({'action': 'devices'})['devices'][0]
        self.assertTrue(device['scan_verified'])
        self.assertEqual(device['pairing_code'], '')
        self.assertTrue(self.allow()['allowed'])
        self.assertEqual(self.connector.accounts.status()['bindings'][0]['device_name'], 'Test phone')

    def test_retired_cloud_actions_are_rejected_without_network_or_data_changes(self):
        result = self.connector.record_proof(self.binding, self.mobile, self.proof)
        before = self.connector.saved_proofs()
        self.connector.accounts.request.reset_mock()
        self.connector.accounts.device_request.reset_mock()
        for action in ('candidates', 'approve', 'reject', 'revoke'):
            with self.assertRaisesRegex(ValueError, 'unsupported cloud operation'):
                self.connector.control({'action': action, 'binding_id': self.binding, 'safety_code': result['safety_code']})
        self.connector.accounts.request.assert_not_called()
        self.connector.accounts.device_request.assert_not_called()
        self.assertEqual(self.connector.accounts.status()['bindings'], [])
        self.assertEqual(self.connector.saved_proofs(), before)

    def test_changed_preview_or_server_binding_cannot_reuse_a_pending_identity(self):
        result = self.connector.record_proof(self.binding, self.mobile, self.proof)
        with self.assertRaises(PermissionError):
            self.connector.record_proof(self.binding, self.mobile, {**self.proof, 'preview_public_key': base64.b64encode(public_key(new_key())).decode()})
        self.record['status'] = 'revoked'
        self.assertFalse(self.allow()['allowed'])

    def test_saved_keys_without_an_access_grant_never_authorize(self):
        key = scope(self.config['origin'], self.config['account_id'])
        write_json(self.directory / 'cloud-bindings.json', {key: {self.binding: {
            'gateway_id': self.config['gateway_id'], 'mobile_public_key': self.record['mobile_public_key'],
            'preview_public_key': self.proof['preview_public_key']}}})
        self.assertIsNone(self.connector.pin(self.binding))
        self.assertFalse(self.connector.accounts.status()['bindings'][0]['allowed'])

    def test_safety_code_matches_both_devices_and_is_bound_to_all_keys(self):
        private = bytes(range(1, 33))
        other = bytes(range(33, 65))
        desktop, mobile = public_key(private), public_key(other)
        dpreview, mpreview = public_key(b'D' * 32), public_key(b'M' * 32)
        gateway = '11111111-1111-4111-8111-111111111111'
        binding = '22222222-2222-4222-8222-222222222222'
        left = pairing_safety_code(self.config['origin'], gateway, binding, private, mobile, desktop, mobile, dpreview, mpreview)
        right = pairing_safety_code(self.config['origin'], gateway, binding, other, desktop, desktop, mobile, dpreview, mpreview)
        self.assertEqual(left, right)
        self.assertNotEqual(left, pairing_safety_code(self.config['origin'], gateway, binding, private, mobile, desktop, mobile, mpreview, dpreview))
        self.assertEqual(left, '49B47ECB D96CF844 161D3BED 6460DFBF 159F38A3 09DE41DF 6EBB82D3 A96A5E78')
