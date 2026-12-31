"""Trusted installs, legacy recovery and loaded-generation checks, without DSH."""
import copy
import io
import json
import os
from pathlib import Path
import tempfile
import unittest
from unittest.mock import patch

from bridge.clients.deepseek.adapter import BRIDGE_REVISION, DeepSeek
from bridge.clients.deepseek import provenance
from bridge.clients.deepseek.recovery import DeepSeekRecovery
from bridge.clients.errors import ResumePreflightBlocked

ROOT = Path(__file__).resolve().parents[1]


class ProvenanceTests(unittest.TestCase):
    def setUp(self):
        self.temp = tempfile.TemporaryDirectory(dir=ROOT/'.tmp')
        self.addCleanup(self.temp.cleanup)
        self.root = Path(self.temp.name).resolve()
        self.home = self.root/'home'
        self.profile = self.home/'profiles/desktop/cordis.patch.yml'
        self.profile.parent.mkdir(parents=True)
        self.profile.write_text('# retained user settings\n[]\n')
        self.adapter = DeepSeek(self.root/'stable/desktop-sessions/deepseek', self.home)
        self.adapter.ensure_installed()
        self.peer = DeepSeek(self.root/'preview/desktop-sessions/deepseek', self.home)
        self.receipt = provenance.receipt_path(self.home, self.adapter.directory)
        self.source = self.adapter.directory/'mobile-host.mjs'
        self.config = self.adapter.directory/'connection.json'
        self.endpoint = self.adapter.directory/'endpoint.json'
        self.endpoint.write_text(json.dumps({'port': 32123, 'pid': 1234, 'generation': 'original'}))
        self.request_ledger = self.adapter.directory.parent/'requests.sqlite'
        self.request_ledger.write_bytes(b'original request receipts')
        self.calls = []

    def snapshot(self):
        return {str(p.relative_to(self.root)): (p.read_bytes(), p.stat().st_mtime_ns)
                for p in self.root.rglob('*') if p.is_file()}

    def artifact(self):
        return (ROOT/'tests/fixtures/deepseek/revision11-host.mjs').read_bytes()

    def trusted_previous_install(self):
        # This models an earlier installer recording its own real artifact.
        # Production does not load these fixtures or authorize Git snapshots.
        artifact = self.artifact()
        self.source.write_bytes(artifact)
        previous = provenance.read_receipt(self.home, self.adapter.directory)
        with patch.object(provenance, 'packaged_source', return_value=(artifact, {'protocol': 1, 'revision': 11})):
            self.adapter._record_installation(artifact, previous=previous)

    def response(self, revision=BRIDGE_REVISION, after_status=None):
        owner = self
        class Opener:
            def open(self, request, timeout):
                action = json.loads(request.data)['action']
                owner.calls.append(action)
                if action == 'status' and after_status:
                    after_status()
                return io.BytesIO(json.dumps({'connected': True, 'configured': True, 'bridgeRevision': revision}).encode())
        return patch('bridge.clients.deepseek.adapter.urllib.request.build_opener', return_value=Opener())

    def recovery(self):
        state = {'executable': '/fixture/DSH', 'home': str(self.home), 'identities': {}, 'unrecognized': [],
                 'state': {'running': False, 'pids': [], 'mainPids': [], 'runtimePids': [], 'unknown': False}}
        probe = patch('bridge.clients.deepseek.recovery._snapshot', side_effect=lambda _: copy.deepcopy(state))
        probe.start(); self.addCleanup(probe.stop)
        return DeepSeekRecovery(), state

    def test_scan_of_receiptless_current_install_is_read_only_and_explicit_checkpoint_is_durable(self):
        self.receipt.unlink()
        before = self.snapshot()
        self.peer.discover_existing()
        self.assertEqual(before, self.snapshot())
        recorded = self.peer.checkpoint_installation()
        after = self.snapshot()
        self.assertEqual({k: v for k, v in after.items() if k in before}, before)
        self.assertEqual(set(after)-set(before), {str(self.receipt.relative_to(self.root))})
        self.assertEqual(self.peer.checkpoint_installation(), recorded)
        self.assertEqual(after, self.snapshot())

    def test_source_changes_in_next_gateway_do_not_invalidate_trusted_install_or_id(self):
        self.trusted_previous_install()
        before = self.snapshot()
        identity = json.loads(self.receipt.read_bytes())['installationId']
        self.assertFalse(self.peer.discover_existing()['updateRequired'])
        with self.response(revision=11):
            self.assertFalse(self.peer.call('status')['updateRequired'])
            self.peer.call('send', 'isolated', {'text': 'fixture only'})
        self.assertEqual(self.calls, ['status', 'status', 'send'])
        self.assertEqual(before, self.snapshot())
        self.assertEqual(json.loads(self.receipt.read_bytes())['installationId'], identity)
        self.assertEqual(self.peer.receipts_path, self.request_ledger)

    def test_receipt_in_plugin_directory_cannot_self_authorize_unknown_source(self):
        forged = self.receipt.read_bytes()
        self.receipt.unlink()
        self.source.write_bytes(self.artifact())
        (self.adapter.directory/'provenance.json').write_bytes(forged)
        before = self.snapshot()
        with self.assertRaisesRegex(ValueError, '缺少来源记录'), self.response():
            self.peer.discover_existing()
        self.assertEqual(self.calls, [])
        self.assertEqual(before, self.snapshot())

    def test_receipt_cannot_be_rebound_to_another_credential(self):
        value = json.loads(self.config.read_bytes()); value['token'] = 'another-owner'
        self.config.write_text(json.dumps(value))
        before = self.snapshot()
        with self.assertRaisesRegex(ValueError, '身份或凭据已变化'):
            self.peer.discover_existing()
        self.assertEqual(before, self.snapshot())

    @unittest.skipIf(os.name == 'nt', 'POSIX file permissions')
    def test_public_or_symlinked_receipt_is_not_a_trust_anchor(self):
        self.receipt.chmod(0o644)
        with self.assertRaisesRegex(ValueError, '权限'):
            self.peer.discover_existing()
        self.receipt.chmod(0o600)
        other = self.receipt.with_suffix('.saved'); self.receipt.rename(other)
        self.receipt.symlink_to(other)
        with self.assertRaisesRegex(ValueError, '链接'):
            self.peer.discover_existing()

    def test_verified_upgrade_handoff_never_rewrites_source_or_binding(self):
        self.receipt.unlink()
        before = self.snapshot()
        files = {'desktop-sessions/settings.json': json.dumps({'deepseekAdapterDirectory': str(self.adapter.directory),
                                                               'deepseekHome': str(self.home)}).encode()}
        records = provenance.checkpoint_configurations(files, self.root/'stable')
        self.assertTrue(records[0]['recorded'])
        self.assertNotIn('token', json.dumps(records))
        self.assertEqual(before, {k: v for k, v in self.snapshot().items() if k in before})
        self.source.write_bytes(self.artifact())
        self.assertFalse(provenance.checkpoint_configurations(files, self.root/'stable')[0]['recorded'])

    def test_confirmed_legacy_repair_keeps_credentials_patch_endpoint_and_receipts(self):
        self.source.write_bytes(self.artifact()); self.receipt.unlink()
        recovery, state = self.recovery()
        before = {p: p.read_bytes() for p in (self.profile, self.config, self.endpoint, self.request_ledger)}
        preview = recovery.preview({}, self.peer)
        self.assertTrue(preview['canRecover']); self.assertTrue(preview['sourceRepair'])
        self.assertEqual(preview['oldDirectory'], preview['newDirectory'])
        with self.assertRaisesRegex(ValueError, '明确确认'):
            recovery.confirm({}, self.peer, {'token': preview['token'], 'confirmed': True})
        self.assertEqual(self.source.read_bytes(), self.artifact())
        recovery.confirm({}, self.peer, {'token': preview['token'], 'confirmed': True, 'confirmConfigurationRepair': True})
        self.assertEqual(before, {p: p.read_bytes() for p in before})
        self.assertEqual(self.source.read_bytes(), provenance.packaged_source()[0])
        self.assertEqual(next(self.adapter.directory.glob('source-before-repair-*/mobile-host.mjs')).read_bytes(), self.artifact())
        self.assertEqual(self.peer.directory, self.adapter.directory)
        self.assertTrue(self.receipt.is_file())

    def test_repair_rejects_source_change_since_preview(self):
        self.source.write_bytes(self.artifact()); self.receipt.unlink()
        recovery, _ = self.recovery(); preview = recovery.preview({}, self.peer)
        self.source.write_bytes(b'// changed after preview')
        before = self.snapshot()
        with self.assertRaisesRegex(ValueError, '预览后变化'):
            recovery.confirm({}, self.peer, {'token': preview['token'], 'confirmed': True, 'confirmConfigurationRepair': True})
        self.assertEqual(before, self.snapshot())

    def test_repair_is_unavailable_when_process_inventory_is_unknown_or_running(self):
        self.source.write_bytes(self.artifact()); self.receipt.unlink()
        recovery, state = self.recovery()
        for key in ('unknown', 'running'):
            state['state'][key] = True
            self.assertFalse(recovery.preview({}, self.peer)['canRecover'])
            state['state'][key] = False

    def test_component_fix_on_same_protocol_preserves_identity_and_cannot_downgrade(self):
        old = json.loads(self.receipt.read_bytes())
        old['source'].pop('revision', None)
        self.source.write_bytes(self.artifact())
        old['source']['sha256'] = provenance.source_digest(self.source.read_bytes())
        self.receipt.write_text(json.dumps(old))
        self.peer.use_existing()
        self.assertEqual(self.peer.checkpoint_installation(), old)
        pending = self.peer.pending_upgrade()
        self.assertIsNotNone(pending)
        self.assertTrue(self.peer.update_existing(expected=pending)['changed'])
        self.assertIsNone(self.peer.pending_upgrade())
        self.assertEqual(self.peer.installation['installationId'], old['installationId'])
        with self.response():
            self.assertTrue(self.peer.call('status')['updateRequired'])
        future = json.loads(self.receipt.read_bytes())
        future['source']['revision'] += 1
        self.receipt.write_text(json.dumps(future))
        self.peer.use_existing()
        self.assertIsNone(self.peer.pending_upgrade())
        with self.assertRaises(provenance.ProvenanceError):
            self.peer.update_existing()

    def test_disk_update_blocks_old_generation_even_with_same_revision(self):
        self.trusted_previous_install()
        original_id = json.loads(self.receipt.read_bytes())['installationId']
        self.adapter.update_existing()
        with self.response():
            self.assertTrue(self.adapter.call('status')['updateRequired'])
            with self.assertRaises(ResumePreflightBlocked):
                self.adapter.call('send', 'isolated', {'text': 'never sent'})
            self.assertEqual(self.calls, ['status', 'status'])
            self.endpoint.write_text(json.dumps({'port': 32123, 'pid': 1235, 'generation': 'reloaded'}))
            self.adapter.call('send', 'isolated', {'text': 'fixture only'})
        self.assertEqual(self.calls[-2:], ['status', 'send'])
        self.assertEqual(json.loads(self.receipt.read_bytes())['installationId'], original_id)

    def test_unknown_runtime_revision_blocks_write_before_send(self):
        with self.response(revision=99), self.assertRaises(ResumePreflightBlocked):
            self.adapter.call('send', 'isolated', {})
        self.assertEqual(self.calls, ['status'])

    def test_endpoint_change_after_handshake_is_not_replayed(self):
        def change():
            self.endpoint.write_text(json.dumps({'port': 32124, 'pid': 1235, 'generation': 'another'}))
        with self.response(after_status=change), self.assertRaises(ResumePreflightBlocked):
            self.adapter.call('send', 'isolated', {})
        self.assertEqual(self.calls, ['status'])

    def test_source_change_after_handshake_is_not_sent(self):
        with self.response(after_status=lambda: self.source.write_bytes(b'// modified')), self.assertRaises(ResumePreflightBlocked):
            self.adapter.call('send', 'isolated', {})
        self.assertEqual(self.calls, ['status'])
