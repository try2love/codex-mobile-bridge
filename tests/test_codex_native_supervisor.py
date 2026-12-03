"""Native byte pipes, App lifetime and signed-supervisor identity contracts."""
import json
import os
from pathlib import Path
import shutil
import subprocess
import sys
import tempfile
import unittest
from unittest.mock import patch

from bridge.clients.codex import desktop_runtime as runtime
from bridge.platforms.macos import codex_supervisor as supervisor

ROOT = Path(__file__).resolve().parents[1]
SCRIPT = ROOT/'bridge/platforms/macos/codex-supervisor.cjs'


@unittest.skipIf(os.name == 'nt', 'macOS supervisor uses inherited POSIX descriptors')
class NativeSupervisorTests(unittest.TestCase):
    @unittest.skipUnless(sys.platform == 'darwin', 'requires the real macOS exec generation')
    def test_shell_cli_exec_finishes_before_runtime_identity_is_published(self):
        from bridge.platforms.macos.force_exit import Native
        node = shutil.which('node')
        if not node:
            self.skipTest('Node runtime unavailable')
        with tempfile.TemporaryDirectory(dir=ROOT/'.tmp') as folder:
            entry = Path(folder)/'codex'
            entry.write_text('#!/bin/sh\nsleep .15\nexec /bin/cat "$@"\n')
            entry.chmod(0o700)
            expected = str(Path('/bin/cat').resolve())
            with patch.object(supervisor, 'node_runtime', return_value=node), \
                 patch.object(supervisor, '_cli_image', return_value=expected, create=True):
                child = supervisor.spawn('/fixture/App', str(entry), [], SCRIPT,
                    stdin=subprocess.PIPE, stdout=subprocess.PIPE, bufsize=0)
            try:
                published = Native().identity(child.pid)
                self.assertEqual(published['image'], expected)
                child.stdin.write(b'native-ready\n'); child.stdin.flush()
                self.assertEqual(child.stdout.readline(), b'native-ready\n')
                self.assertEqual(Native().identity(child.pid), published)
            finally:
                child.stdin.close()
                child.wait(timeout=5)
                child.stdout.close()

    def test_native_byte_streams_environment_and_eof_keep_the_same_owner(self):
        node = shutil.which('node')
        if not node:
            self.skipTest('Node runtime unavailable')
        code = ('import os,sys,json; print(json.dumps({"pid":os.getpid(),"parent":os.getppid(),'
                '"cli":os.environ["CODEX_CLI_PATH"],"cmb":os.environ.get("CMB_CODEX_DESKTOP_CONFIGURATION")}),'
                'flush=True); data=sys.stdin.buffer.read();sys.stdout.buffer.write(data);sys.stdout.buffer.flush()')
        with patch.object(supervisor, 'node_runtime', return_value=node), \
             patch.object(supervisor, '_wait_for_exec'):
            child = supervisor.spawn('/fixture/App', sys.executable, ['-c',code], SCRIPT,
                env={**os.environ,'CODEX_CLI_PATH':'/bridge/gateway','CMB_CODEX_DESKTOP_CONFIGURATION':'private'},
                stdin=subprocess.PIPE, stdout=subprocess.PIPE, bufsize=0)
        try:
            info=json.loads(child.stdout.readline())
            self.assertEqual(info, {'pid':child.pid,'parent':child.supervisor_pid,'cli':sys.executable,'cmb':None})
            self.assertIsNone(child.poll())
            payload=b'\x00native\xff\r\n{"id":1}\n'
            child.stdin.write(payload); child.stdin.close()
            self.assertEqual(child.stdout.read(),payload)
            self.assertEqual(child.wait(timeout=5),0)
        finally:
            if child.poll() is None:
                child.terminate();child.wait(timeout=5)
            child.stdout.close()

    def test_supervisor_identity_and_generation_are_part_of_each_record_verification(self):
        app={'pid':1,'parent':99,'image':'app'}
        adapter={'pid':2,'parent':1,'image':'gateway'}
        node={'pid':3,'parent':2,'image':'node','birth':[3,1]}
        native={'pid':4,'parent':3,'image':'native'}
        rows={r['pid']:r for r in (app,adapter,node,native)}
        record={'app':app,'adapter':adapter,'supervisor':node,'runtime':native}
        with patch.object(runtime.sys,'platform','darwin'), \
             patch.object(runtime,'process_identity',side_effect=lambda pid:dict(rows[pid])):
            runtime.verify_record(record)
            with self.assertRaisesRegex(ValueError,'supervisor ancestry'):
                runtime.verify_record({**record,'supervisor':{**node,'parent':99}})
            rows[3]={**node,'birth':[3,2]}
            with self.assertRaisesRegex(ValueError,'generation'):
                runtime.verify_record(record)

    def test_missing_or_untrusted_signed_node_fails_before_native_spawn(self):
        with tempfile.TemporaryDirectory(dir=ROOT/'.tmp') as folder:
            app=Path(folder)/'Codex.app/Contents/MacOS/Codex'
            with self.assertRaisesRegex(ValueError,'缺少原生 Node'):
                supervisor.node_runtime(app)
            node=app.parent.parent/'Resources/cua_node/bin/node'
            node.parent.mkdir(parents=True);node.write_bytes(b'not signed');node.chmod(0o700)
            with patch.object(supervisor.subprocess,'run',side_effect=subprocess.CalledProcessError(1,'codesign')), \
                 patch.object(supervisor.subprocess,'Popen') as spawn:
                with self.assertRaisesRegex(ValueError,'签名无法核验'):
                    supervisor.spawn(app,'cli',[],SCRIPT)
                spawn.assert_not_called()


if __name__=='__main__':
    unittest.main()
