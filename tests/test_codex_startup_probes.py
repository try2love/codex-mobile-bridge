"""One-shot Desktop probes never wait for the App's long-lived stdin."""
import json
import os
from pathlib import Path
import subprocess
import sys
import tempfile
import unittest

from bridge.clients.codex import desktop_runtime as runtime


ROOT = Path(__file__).resolve().parents[1]
CLIENT = ['--startup-client-info', '{"name":"codex_desktop","title":"Codex Desktop"}']
PROBES = [
    ['--print-startup-config', *CLIENT],
    ['--print-startup-config', *CLIENT, '--startup-sign-out'],
    ['--startup-oauth', *CLIENT],
    ['--startup-sign-out', *CLIENT],
]


class StartupProbeClassificationTests(unittest.TestCase):
    def test_native_startup_actions_are_not_shared_servers(self):
        for probe in PROBES:
            with self.subTest(probe=probe):
                arguments = ['-c', 'features.code_mode_host=true', 'app-server', *probe]
                self.assertIsNone(runtime.server_arguments(arguments, '/fixture/control.sock'))

    def test_startup_metadata_and_unrelated_future_flags_still_share_stdio(self):
        for tail in [CLIENT, ['--future-setting', 'enabled'],
                     ['-c', 'label="--startup-oauth"'],
                     ['--plugin-mcp-launch-cwd', '--startup-oauth', 'server', '/project']]:
            with self.subTest(tail=tail):
                arguments = ['app-server', *tail]
                self.assertEqual(runtime.server_arguments(arguments, '/fixture/control.sock'),
                                 [*arguments, '--listen', 'unix:///fixture/control.sock'])


class StartupProbeExecutionTests(unittest.TestCase):
    def test_open_stdin_does_not_delay_native_probe_or_change_its_io(self):
        # Run the real platform adapter entry, substituting only the ownership
        # fixture and Windows CRT availability when this test runs on POSIX.
        # The parent deliberately does not close or write stdin before exit.
        routes = ['windows'] if os.name == 'nt' else ['darwin', 'linux', 'windows']
        with tempfile.TemporaryDirectory(dir=ROOT / '.tmp') as temporary:
            home = Path(temporary).resolve()
            native = home / 'native_probe.py'
            native.write_text(
                'import json,os,sys\n'
                'sys.stdout.buffer.write(b"native stdout\\x00\\n")\n'
                'sys.stdout.buffer.write(json.dumps(sys.argv[1:]).encode()+b"\\n")\n'
                'if os.environ.get("CMB_PROBE_STDIN")=="1":\n'
                '    sys.stdout.buffer.write(sys.stdin.buffer.readline())\n'
                'sys.stderr.buffer.write(b"native stderr\\x00\\n")\n'
                'sys.exit(23)\n', encoding='utf-8')
            wrapper = home / 'adapter.py'
            wrapper.write_text('''import json,os,sys
from pathlib import Path
from types import SimpleNamespace
from unittest.mock import patch
from bridge.clients.codex import desktop_runtime as runtime
from bridge.clients.codex import desktop_runtime_host as host
from bridge.clients.codex import desktop_runtime_windows as windows

route,home_text,encoded=sys.argv[1:]
home=Path(home_text).resolve()
configuration=home/'settings.json'
arguments=json.loads(encoded)
config={'version':1,'home':str(home),'application':'fixture-app',
        'cli':sys.executable,'launcher':str(Path(sys.executable).resolve())}
os.environ['CODEX_HOME']=str(home)
os.environ.pop('CODEX_SQLITE_HOME',None)
with patch.object(runtime,'takeover_disabled',return_value=False), \\
     patch.object(runtime,'desktop_owner',return_value=({'pid':1},None)):
    if route=='windows':
        if os.name!='nt':
            sys.modules['msvcrt']=SimpleNamespace(setmode=lambda *args:None)
        with patch.object(windows,'_read',return_value=config), \\
             patch.object(windows,'directory',return_value=home), \\
             patch.object(windows,'process_identity',return_value={'pid':1}), \\
             patch.object(windows.os,'O_BINARY',getattr(os,'O_BINARY',0),create=True), \\
             patch.object(windows.subprocess,'CREATE_NO_WINDOW',getattr(windows.subprocess,'CREATE_NO_WINDOW',0),create=True):
            sys.exit(windows.run(configuration,arguments))
    else:
        with patch.object(host,'_read',return_value=config), \\
             patch.object(host,'directory',return_value=home), \\
             patch.object(host,'process_identity',return_value={'pid':1}), \\
             patch.object(host.sys,'platform',route):
            sys.exit(host.run(configuration,arguments))
''', encoding='utf-8')
            cases = [(PROBES[1], None), (PROBES[2], None),
                     (PROBES[2], 'native stdin\x00中文\n'.encode())]
            for route in routes:
                for probe, incoming in cases:
                    with self.subTest(route=route, probe=probe, incoming=incoming):
                        arguments = [str(native), 'app-server', *probe]
                        env = {**os.environ, 'PYTHONPATH': str(ROOT), 'PYTHONDONTWRITEBYTECODE': '1',
                               'CMB_PROBE_STDIN': '1' if incoming is not None else '0'}
                        with subprocess.Popen([sys.executable, '-B', str(wrapper), route, str(home),
                                               json.dumps(arguments)], env=env, stdin=subprocess.PIPE,
                                              stdout=subprocess.PIPE, stderr=subprocess.PIPE) as child:
                            if incoming is not None:
                                child.stdin.write(incoming)
                                child.stdin.flush()
                            try:
                                child.wait(timeout=5)
                            except subprocess.TimeoutExpired:
                                child.kill()
                                child.communicate()
                                self.fail('one-shot native probe waited for Desktop stdin')
                            output, errors = child.communicate()
                        self.assertEqual(child.returncode, 23, errors.decode(errors='replace'))
                        self.assertEqual(output, b'native stdout\x00\n' +
                                         json.dumps(arguments[1:]).encode() + b'\n' + (incoming or b''))
                        self.assertEqual(errors, b'native stderr\x00\n')


if __name__ == '__main__':
    unittest.main()
