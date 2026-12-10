"""Freeze this isolated fixture on Windows to exercise real retained-adapter pipes.

It uses a synthetic native JSONL server, never an installed Codex or user home.
Build with the existing PyInstaller environment, then run with --area pointing
at a new task-owned directory. Both hosted and legacy metadata routes are used.
"""
import argparse
import json
import os
from pathlib import Path
import queue
import shutil
import subprocess
import sys
import threading

ROOT = Path(__file__).resolve().parents[1]
if not getattr(sys, 'frozen', False):
    sys.path.insert(0, str(ROOT))

from bridge.clients.codex import desktop_runtime as runtime
from bridge.clients.codex import desktop_runtime_windows as windows
from bridge.clients.codex.desktop_host import serve
from bridge.clients.codex.ipc import DesktopIPC
from bridge.platforms.windows import local_service


def native(home):
    for line in sys.stdin.buffer:
        message = json.loads(line)
        if 'id' not in message:
            continue
        result = {'codexHome': home} if message.get('method') == 'initialize' else {'data': []}
        sys.stdout.write(json.dumps({'id': message['id'], 'result': result}) + '\n')
        sys.stdout.flush()
    return 0


def adapter(configuration, route):
    config = runtime._read(Path(configuration))
    first = json.loads(sys.stdin.buffer.readline())
    app = runtime.process_identity(os.getppid())
    env = {**os.environ, 'CODEX_HOME': config['home']}
    arguments = ['--native', config['home']]
    with runtime.exclusive_lock(config['home'], 'runtime'):
        if route == 'hosted':
            return serve(config, app, None, arguments, first, env)
        return windows._serve(config, app, arguments, first, env, local_service)


def query(home, route):
    if route == 'hosted':
        ipc = DesktopIPC('unused', codex_home=home)
        try:
            ipc.connect()
            result = ipc.request('native-metadata', {'method': 'thread/list', 'params': {}}, timeout=5)
            assert result['result']['result']['data'] == [], result
        finally:
            ipc.close()
    else:
        record = runtime._read(runtime.directory(home) / 'active.json')
        client = windows.MetadataClient(runtime.directory(home), record)
        try:
            client.connect()
            assert client.request('thread/list', {}) == {'data': []}
        finally:
            client.close()


def check(area, route):
    home = area / route
    home.mkdir()
    private = runtime.private_directory(runtime.directory(home))
    config = {'version': runtime.VERSION, 'home': str(home), 'cli': sys.executable,
              'application': runtime.process_identity(os.getpid())['image'],
              'command': runtime._runtime_command(home), 'gatewayExecutable': sys.executable}
    config['launcher'] = config['command'][0]
    configuration = private / 'settings.json'
    runtime._write(configuration, json.dumps(config))
    before = configuration.read_bytes()
    log = (area / (route + '.log')).open('w', encoding='utf-8')
    child = subprocess.Popen([config['launcher'], '--adapter', str(configuration), '--route', route],
        stdin=subprocess.PIPE, stdout=subprocess.PIPE, stderr=log, text=True, encoding='utf-8')
    try:
        replies = queue.Queue()
        def output():
            for line in child.stdout:
                replies.put(json.loads(line))
        threading.Thread(target=output, daemon=True).start()
        child.stdin.write(json.dumps({'id': 1, 'method': 'initialize', 'params': {
            'clientInfo': {'name': 'Codex Desktop'}}}) + '\n')
        child.stdin.flush()
        assert replies.get(timeout=15)['id'] == 1
        active = runtime._read(private / 'active.json')
        assert active['ready'] is True
        assert os.path.normcase(active['adapter']['image']) != os.path.normcase(sys.executable)
        query(home, route)

        # No reconfiguration or second writer: the old adapter survives a
        # different installation generation at the exact registered location.
        marker = Path(sys.executable).parent / '_internal/peer-upgrade-fixture'
        marker.write_text(route, encoding='utf-8')
        try:
            query(home, route)
        finally:
            marker.unlink()
        assert configuration.read_bytes() == before
        assert runtime._read(private / 'active.json') == active

        # An identical EXE with changed dependencies at an unrelated path is
        # not an authorized gateway. Then reconnect the legitimate follower.
        other = area / (route + '-untrusted')
        shutil.copytree(Path(sys.executable).parent, other)
        (other / '_internal/peer-tamper-fixture').write_text('not registered', encoding='utf-8')
        rejected = subprocess.run([str(other / Path(sys.executable).name), '--query', str(home),
            '--route', route], stdout=subprocess.PIPE, stderr=subprocess.PIPE, timeout=20)
        assert rejected.returncode == 3, rejected.stderr.decode(errors='replace')
        shutil.rmtree(other)
        query(home, route)
        assert child.poll() is None
        return {'route': route, 'differentPaths': True, 'read': True, 'upgrade': True,
                'untrustedRejected': True, 'reconnect': True, 'configurationPreserved': True}
    finally:
        child.stdin.close()
        try:
            child.wait(timeout=20)
        except subprocess.TimeoutExpired:
            child.terminate()  # Only the fixture child created above.
            child.wait(timeout=10)
        log.close()


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument('--area')
    parser.add_argument('--native')
    parser.add_argument('--adapter')
    parser.add_argument('--query')
    parser.add_argument('--route', choices=('hosted', 'legacy'), default='hosted')
    args = parser.parse_args()
    if sys.platform != 'win32' or not getattr(sys, 'frozen', False):
        parser.error('Run the Windows frozen fixture; source-only checks cannot validate this regression.')
    if args.native:
        return native(args.native)
    if args.adapter:
        return adapter(args.adapter, args.route)
    if args.query:
        try:
            query(args.query, args.route)
        except Exception:
            return 3
        return 0
    if not args.area:
        parser.error('--area is required')
    area = Path(args.area).resolve()
    area.mkdir()  # Refuse to reuse user data or a previous run.
    results = [check(area, route) for route in ('hosted', 'legacy')]
    (area / 'result.json').write_text(json.dumps(results, indent=2), encoding='utf-8')
    print(json.dumps(results))
    return 0


if __name__ == '__main__':
    raise SystemExit(main())
