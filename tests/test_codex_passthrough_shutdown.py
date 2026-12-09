"""Real fixture subprocesses preserve IO and exit with an open upstream pipe."""
import json
import os
from pathlib import Path
import subprocess
import sys
import unittest

ROOT = Path(__file__).resolve().parents[1]


@unittest.skipIf(os.name == 'nt', 'macOS/POSIX auxiliary runtime entry')
class PassthroughShutdownTests(unittest.TestCase):
    def run_fixture(self, code, payload=None):
        script = ('import resource,sys\nresource.setrlimit(resource.RLIMIT_CORE,(0,0))\n'
                  'from bridge.clients.codex import desktop_runtime_host as host\n' + code)
        child = subprocess.Popen([sys.executable, '-B', '-c', script], cwd=ROOT,
            stdin=subprocess.PIPE, stdout=subprocess.PIPE, stderr=subprocess.PIPE)
        try:
            if payload is not None:
                try:
                    child.stdin.write(payload); child.stdin.flush()
                except BrokenPipeError:
                    pass
            # Keep our upstream open. communicate() would hide the shutdown bug.
            code = child.wait(timeout=10)
            return code, child.stdout.read(), child.stderr.read()
        finally:
            if child.poll() is None:
                child.kill(); child.wait(timeout=3)
            for stream in (child.stdin, child.stdout, child.stderr):
                stream.close()

    def test_native_exit_while_app_holds_stdin_does_not_abort_interpreter(self):
        code, output, error = self.run_fixture(
            'sys.exit(host._passthrough(sys.executable, ["-B", "-c", '
            '"import sys; sys.stdin.buffer.readline(); print(123,flush=True)"], b"first\\n"))\n')
        self.assertEqual(code, 0, error.decode(errors='replace'))
        self.assertEqual(output, b'123\n')
        self.assertNotIn(b'_enter_buffered_busy', error)

    def test_first_read_retains_additional_binary_bytes_and_native_exit_code(self):
        payload = b'first\n' + bytes(range(256)) * 700
        # Avoid filling the output pipe before the fixture has a reader.
        # This fixture sends a small report after checking all forwarded bytes.
        native = ('import hashlib,json,sys; value=sys.stdin.buffer.read(' + str(len(payload)) +
                  '); print(json.dumps({"size":len(value),"sha":hashlib.sha256(value).hexdigest()}),flush=True); sys.exit(7)')
        code = ('stream=host.DesktopInput()\nfirst=stream.readline(1024)\n'
                'sys.exit(host._passthrough(sys.executable, ["-B", "-c", ' + repr(native) +
                '], first, input_stream=stream))\n')
        result, output, error = self.run_fixture(code, payload)
        self.assertEqual(result, 7, error.decode(errors='replace'))
        import hashlib
        self.assertEqual(json.loads(output), {'size': len(payload), 'sha': hashlib.sha256(payload).hexdigest()})
