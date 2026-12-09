"""Retained adapters authorize an installation, not arbitrary matching filenames."""
import os
from pathlib import Path
import shutil
import tempfile
import unittest
from unittest.mock import patch

from bridge.clients.codex import desktop_runtime as runtime
from bridge.clients.codex import desktop_runtime_bundle as bundles
from bridge.platforms.windows import local_service

ROOT = Path(__file__).resolve().parents[1]


class RuntimePeerTests(unittest.TestCase):
    def setUp(self):
        temporary = tempfile.TemporaryDirectory(dir=ROOT / '.tmp')
        self.addCleanup(temporary.cleanup)
        self.area = Path(temporary.name).resolve()
        self.home = self.area / 'home'
        self.home.mkdir()
        runtime.private_directory(runtime.directory(self.home))
        self.source = self.area / 'installation/gateway'
        (self.source / '_internal').mkdir(parents=True)
        self.executable = self.source / 'codex-mobile-gateway.exe'
        self.executable.write_bytes(b'gateway-one')
        (self.source / '_internal/dependency').write_bytes(b'dependency-one')
        self.root = runtime.private_directory(runtime.directory(self.home) / 'bundles')
        self.adapter = bundles.install(self.root, self.executable, runtime.private_directory)
        self.config = {'home': str(self.home), 'command': [str(self.adapter)],
                       'gatewayExecutable': str(self.executable)}

    def require(self, path, config=None):
        runtime.require_gateway_image(config or self.config, {'image': str(path)})

    def test_registered_installation_can_upgrade_without_replacing_the_adapter(self):
        self.require(self.executable)
        self.executable.write_bytes(b'gateway-two')
        (self.source / '_internal/dependency').write_bytes(b'dependency-two')
        self.require(self.executable)
        self.assertEqual(self.adapter.read_bytes(), b'gateway-one')
        self.assertEqual(len(list(self.root.iterdir())), 1)

    def test_legacy_registration_accepts_only_a_complete_equal_bundle(self):
        legacy = {key: value for key, value in self.config.items() if key != 'gatewayExecutable'}
        before = dict(legacy)
        self.require(self.executable, legacy)
        (self.source / '_internal/dependency').write_bytes(b'changed')
        with self.assertRaises(ValueError):
            self.require(self.executable, legacy)
        self.assertEqual(legacy, before)

    def test_unregistered_peer_must_match_dependencies_not_just_the_executable(self):
        other = self.area / 'other'
        shutil.copytree(self.source, other)
        self.require(other / self.executable.name)
        (other / '_internal/dependency').write_bytes(b'not authorized')
        with self.assertRaises(ValueError):
            self.require(other / self.executable.name)

    def test_registered_path_does_not_bypass_corrupt_adapter_verification(self):
        (self.adapter.parent / '_internal/dependency').write_bytes(b'changed')
        with self.assertRaisesRegex(ValueError, '运行时副本'):
            self.require(self.executable)

    def test_wrong_home_and_missing_peer_are_rejected(self):
        with self.assertRaises(ValueError):
            self.require(self.executable, {**self.config, 'home': str(self.area / 'other-home')})
        self.executable.unlink()
        with self.assertRaises((OSError, ValueError)):
            self.require(self.executable)

    @unittest.skipIf(os.name == 'nt', 'Symlink fixture requires POSIX permissions')
    def test_registered_installation_cannot_be_replaced_with_a_link(self):
        other = self.area / 'other'
        shutil.copytree(self.source, other)
        shutil.rmtree(self.source)
        self.source.symlink_to(other, target_is_directory=True)
        with self.assertRaises(ValueError):
            self.require(self.executable)

    def test_expected_adapter_is_bound_to_configured_bundle(self):
        peer = {'image': str(self.adapter)}
        runtime.require_adapter_image(self.config, peer)
        with self.assertRaises(ValueError):
            runtime.require_adapter_image(self.config, {'image': str(self.executable)})
        (self.adapter.parent / '_internal/dependency').write_bytes(b'changed')
        with self.assertRaises(ValueError):
            runtime.require_adapter_image(self.config, peer)


class WindowsPeerPolicyTests(unittest.TestCase):
    def test_hosted_client_rejects_wrong_pipe_owner_before_sending_control_token(self):
        from bridge.clients.codex import ipc
        from unittest.mock import Mock
        expected = {'pid': 21, 'created': 2, 'session': 4, 'image': 'adapter.exe'}
        hosted = {'path': 'fixture-pipe', 'generation': 'fixture-generation', 'controlToken': 'secret',
                  'record': {'home': 'fixture-home', 'adapter': expected}}
        stream = Mock()
        client = ipc.DesktopIPC('legacy-pipe', codex_home='fixture-home')
        with patch.object(runtime.sys, 'platform', 'win32'), \
                patch.object(runtime, 'hosted_endpoint', return_value=hosted), \
                patch.object(runtime, 'settings', return_value={'fixture': True}), \
                patch.object(ipc, 'connect_stream', return_value=stream), \
                patch.object(ipc, 'endpoint_identity', return_value=None), \
                patch.object(local_service, 'peer_pid', return_value=22), \
                patch.object(local_service, 'identity', return_value={**expected, 'pid': 22}):
            with self.assertRaisesRegex(ipc.IPCError, '对端身份'):
                client.connect()
        stream.sendall.assert_not_called()
        stream.close.assert_called_once()

    def test_default_same_image_rule_is_unchanged(self):
        own = {'pid': 1, 'created': 1, 'session': 4, 'image': 'installed.exe'}
        peer = {**own, 'pid': 2, 'image': 'retained.exe'}
        with patch.object(local_service, 'peer_pid', return_value=2), \
                patch.object(local_service, 'identity', side_effect=lambda pid: peer if pid == 2 else own):
            with self.assertRaises(PermissionError):
                local_service.require_peer(object(), server=True)
            with self.assertRaises(PermissionError):
                local_service.require_peer(object(), server=False, expected=peer)

    def test_explicit_policy_keeps_expected_generation_and_live_identity_checks(self):
        peer = {'pid': 2, 'created': 1, 'session': 4, 'image': 'retained.exe'}
        from unittest.mock import Mock
        verify = Mock()
        with patch.object(local_service, 'peer_pid', return_value=2), \
                patch.object(local_service, 'identity', return_value=peer) as identity:
            self.assertEqual(local_service.require_peer(object(), server=False, expected=peer,
                                                       verify_image=verify), peer)
            verify.assert_called_once_with(peer)
            with self.assertRaises(PermissionError):
                local_service.require_peer(object(), server=False, expected={**peer, 'created': 2},
                                           verify_image=verify)
            identity.side_effect = [peer, {**peer, 'created': 3}]
            with self.assertRaises(PermissionError):
                local_service.require_peer(object(), server=True, verify_image=verify)


if __name__ == '__main__':
    unittest.main()
