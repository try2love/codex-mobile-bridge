"""Only owned native-tool CLI overrides may change during explicit preparation."""
import hashlib
import json
import os
from pathlib import Path
import tempfile
import subprocess
import sys
import unittest

from bridge.clients.codex.desktop_runtime import remove_owned_cli_overrides
from bridge.clients.codex import desktop_runtime as runtime

ROOT=Path(__file__).resolve().parents[1]


class NativeCliEnvironmentTests(unittest.TestCase):
    def test_real_ssh_payloads_load_without_tomllib_or_an_installed_bridge(self):
        from bridge.clients.codex.remote import RemoteCatalog, RemoteCliModels
        runner = r'''
import builtins, json, pathlib, shutil, sys
from unittest.mock import patch
original_import = builtins.__import__
def isolated_import(name, *args, **kwargs):
    if name == 'tomllib' or name == 'bridge' or name.startswith('bridge.'):
        raise ModuleNotFoundError('Isolated SSH host has no ' + name)
    return original_import(name, *args, **kwargs)
builtins.__import__ = isolated_import
def guard(event, args):
    if event in ('subprocess.Popen','os.system','os.exec','os.posix_spawn','socket.connect','socket.bind'):
        raise AssertionError('Payload performed an operation: ' + event)
sys.addaudithook(guard)
with patch.object(pathlib.Path, 'home', return_value=pathlib.Path.cwd()), patch.object(shutil, 'which', return_value='/fixture/codex'):
    namespace = {'__name__':'isolated_payload','__file__':str(pathlib.Path.cwd()/'payload.py')}
    exec(json.load(sys.stdin), namespace)
    assert namespace['magpie_managed']({'model_provider':'magpie'})
    assert not namespace['magpie_managed']({'model_provider':'custom'})
print('isolated-ssh-compatible')
'''
        for name, source in (('catalog',RemoteCatalog('fixture')._source()),
                             ('cli-models',RemoteCliModels._source())):
            with self.subTest(payload=name), tempfile.TemporaryDirectory(dir=ROOT/'.tmp') as folder:
                result = subprocess.run([sys.executable,'-I','-S','-B','-c',runner], input=json.dumps(source),
                    cwd=folder, capture_output=True, text=True, timeout=10)
                self.assertEqual(result.returncode, 0, result.stdout+result.stderr)
                self.assertEqual(result.stdout.strip(), 'isolated-ssh-compatible')

    def test_only_owned_builtin_value_changes_with_comments_and_crlf_preserved(self):
        original=('model_provider = "my-provider" # keep\r\n'
            '[mcp_servers.node_repl.env]\r\n'
            "CODEX_CLI_PATH = '/bridge/gateway' # keep override comment\r\n"
            'OTHER = "keep"\r\n'
            '[mcp_servers.custom.env]\r\nCODEX_CLI_PATH = "/bridge/gateway"\r\n')
        updated=remove_owned_cli_overrides(original,lambda value:value=='/bridge/gateway')
        self.assertEqual(updated,original.replace("CODEX_CLI_PATH = '/bridge/gateway'",'',1))

    def test_unknown_override_and_native_values_keep_exact_bytes(self):
        original='[mcp_servers.node_repl.env]\nCODEX_CLI_PATH="/custom/codex"\n'
        self.assertEqual(remove_owned_cli_overrides(original,lambda value:False),original)

    def test_unrecognized_inline_layout_is_preserved_instead_of_reformatted(self):
        text='[mcp_servers.node_repl]\nenv={CODEX_CLI_PATH="/owned/gateway"}\n'
        with self.assertRaisesRegex(ValueError,'精确迁移'):
            remove_owned_cli_overrides(text,lambda value:True)

    def test_record_identity_and_launcher_hash_are_required_for_ownership(self):
        if os.name=='nt':
            self.skipTest('POSIX private record fixture')
        with tempfile.TemporaryDirectory(dir=ROOT/'.tmp') as folder:
            home=Path(folder);root=runtime.directory(home);root.mkdir(mode=0o700)
            app=home/'Codex.app/Contents/MacOS/Codex'
            prior='/previous/Codex Mobile Bridge/resources/gateway/codex-mobile-gateway'
            record=root/'settings.json'
            record.write_text(json.dumps({'version':1,'home':str(home.resolve()),'application':str(app),'launcher':prior}));record.chmod(0o600)
            known=runtime.legacy_cli_paths(home,app)
            self.assertTrue(runtime.owned_cli_override(home,prior,known))
            self.assertFalse(runtime.owned_cli_override(home,'/custom/codex-mobile-gateway',known))
            self.assertEqual(runtime.legacy_cli_paths(home,home/'Other.app'),set())
            data=b'immutable launcher fixture';digest=hashlib.sha256(data).hexdigest()
            launcher=root/'gui'/digest/'codex-launcher';launcher.parent.mkdir(parents=True,mode=0o700);launcher.write_bytes(data);launcher.chmod(0o700)
            self.assertTrue(runtime.owned_cli_override(home,str(launcher),()))
            launcher.write_bytes(b'replaced')
            self.assertFalse(runtime.owned_cli_override(home,str(launcher),()))
            record.write_text(json.dumps({'version':1,'home':str(home.resolve()),'application':str(app),'cli':'/official/codex'}))
            shell=root/'codex-cli';shell.write_text(runtime._shell_launcher_script(home,'/official/codex'));shell.chmod(0o700)
            self.assertTrue(runtime.owned_cli_override(home,str(shell),()))
            shell.write_text('#!/bin/sh\nexec /custom/cli "$@"\n')
            self.assertFalse(runtime.owned_cli_override(home,str(shell),()))


if __name__=='__main__':
    unittest.main()
