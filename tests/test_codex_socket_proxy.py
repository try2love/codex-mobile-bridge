import os
import socket
import struct
import tempfile
import unittest
from pathlib import Path
from unittest.mock import patch

from bridge.platforms.linux import codex_socket_proxy as proxy


class NativeAppServerProxyIdentityTests(unittest.TestCase):
    def setUp(self):
        self.temp = tempfile.TemporaryDirectory()
        self.root = Path(self.temp.name)
        self.home = self.root / 'codex-home'
        self.home.mkdir()
        self.proc = self.root / 'proc'
        self.process = self.proc / '1234'
        self.process.mkdir(parents=True)
        self.executable = self.root / 'codex'
        self.executable.write_bytes(b'codex fixture')
        self.command = [str(self.executable), '-c', 'features.code_mode_host=true',
                        'app-server', '--listen', 'unix://']
        (self.process / 'cmdline').write_bytes(b'\0'.join(os.fsencode(value) for value in self.command) + b'\0')
        (self.process / 'exe').symlink_to(self.executable)
        uid = os.getuid() if hasattr(os, 'getuid') else 1000
        euid = os.geteuid() if hasattr(os, 'geteuid') else uid
        self.identity = (456, (uid, euid, euid, euid),
                         str(self.executable.resolve()))
        self.patches = []

    def tearDown(self):
        for active in reversed(self.patches):
            active.stop()
        self.temp.cleanup()

    def verify(self, *, identities=None, executable=None, environment=None):
        if executable is not None:
            self.command[0] = str(executable)
            (self.process / 'cmdline').write_bytes(
                b'\0'.join(os.fsencode(value) for value in self.command) + b'\0')
        selected_identity = self.identity
        with patch.object(proxy.control, 'PROC', self.proc), \
             patch.object(proxy.control, '_identity', side_effect=identities or [selected_identity, selected_identity]), \
             patch.object(proxy.control, '_boot', return_value='00000000-0000-0000-0000-000000000001'), \
             patch.object(proxy.os, 'getuid', return_value=selected_identity[1][0], create=True), \
             patch.object(proxy.os, 'geteuid', return_value=selected_identity[1][1], create=True), \
             patch.object(proxy, 'read_process_environment', return_value=(
                 environment or {'CODEX_HOME': str(self.home)}, (1234, 456, str(self.executable)))):
            return proxy._verify_app_server(self.home, 1234)

    def test_accepts_same_home_app_server_without_managed_daemon_record(self):
        with patch.object(proxy.control, '_native_record', side_effect=AssertionError('must not require a daemon record')):
            self.assertEqual(self.verify(), self.identity)

    def test_rejects_an_app_server_from_another_codex_home(self):
        other_home = self.root / 'other-home'
        other_home.mkdir()
        with self.assertRaises(proxy.control.ControlError):
            self.verify(environment={'CODEX_HOME': str(other_home)})

    def test_rejects_non_unix_listener(self):
        self.command[-1] = 'tcp://127.0.0.1:1234'
        (self.process / 'cmdline').write_bytes(
            b'\0'.join(os.fsencode(value) for value in self.command) + b'\0')
        with self.assertRaises(proxy.control.ControlError):
            self.verify()

    def test_rejects_process_replacement_during_identity_check(self):
        replacement = (789, self.identity[1], self.identity[2])
        with self.assertRaises(proxy.control.ControlError):
            self.verify(identities=[self.identity, replacement])

    def test_rejects_socket_peer_from_another_user(self):
        if not hasattr(socket, 'SO_PEERCRED'):
            self.skipTest('SO_PEERCRED is Linux-specific')
        peer = type('Peer', (), {'getsockopt': lambda *_args: struct.pack('3i', 1234, os.getuid() + 1, 0)})()
        with patch.object(proxy.os, 'getuid', return_value=1000), patch.object(proxy.os, 'geteuid', return_value=1000):
            with self.assertRaises(proxy.control.ControlError):
                proxy._peer_pid(peer)


if __name__ == '__main__':
    unittest.main()
