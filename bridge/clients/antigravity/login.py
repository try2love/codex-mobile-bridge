"""Personal Google enrollment through an isolated, official CLI login."""
import json
import mmap
import select
import time
import os
from pathlib import Path
import subprocess
import sys
import tempfile

from bridge.features.accounts.desktop_login import LoginUnavailable
from .accounts import TOKEN_FILES, identity, safe


def _has_file_storage(binary):
    with binary.open('rb') as stream, mmap.mmap(stream.fileno(), 0, access=mmap.ACCESS_READ) as image:
        return image.find(b'AGY_CLI_FORCE_FILE_TOKEN_STORAGE') >= 0


def command(descriptor, directory):
    if sys.platform != 'darwin':
        raise LoginUnavailable('此系统暂不支持隔离 Google 登录')
    from bridge.platforms.macos.login_process import google_cli, isolated_command
    cli = descriptor.get('installations', {}).get('cli', {})
    candidates = [Path(cli['executable'])] if cli.get('executable') else []
    candidates.extend(Path.home()/item for item in ('.gemini/bin/agy', '.local/bin/agy'))
    for path in dict.fromkeys(candidates):
        if google_cli(path) and _has_file_storage(path):
            return isolated_command(path, directory)
    raise LoginUnavailable('未找到支持独立登录的 Antigravity CLI')


def environment(directory):
    return {'HOME': str(directory), 'CFFIXED_USER_HOME': str(directory), 'TMPDIR': str(directory),
            'XDG_CONFIG_HOME': str(directory/'config'), 'XDG_CACHE_HOME': str(directory/'cache'),
            'PATH': '/usr/bin:/bin:/usr/sbin:/sbin', 'LANG': 'en_US.UTF-8',
            'AGY_CLI_FORCE_FILE_TOKEN_STORAGE': 'true'}


def _new_identity(directory):
    result = None
    for name in TOKEN_FILES:
        path = directory/'.gemini'/name
        safe(path)
        if not path.exists():
            continue
        stat = path.stat()
        if not path.is_file() or stat.st_nlink != 1 or stat.st_uid != os.getuid() or stat.st_size > 65536:
            raise ValueError()
        raw = path.read_text(encoding='utf-8')
        if result is not None and raw != result:
            raise ValueError()
        identity(raw)
        result = raw
    if result is None:
        raise LoginUnavailable('未收到独立 Google 登录，请重试')
    return result


def _call(process, attempt, number, method, params):
    """Only initialization and browser sign-in. No editor tools or session RPC."""
    attempt.check()
    message = {'jsonrpc': '2.0', 'id': number, 'method': method, 'params': params}
    process.stdin.write(json.dumps(message).encode()+b'\n')
    process.stdin.flush()
    deadline = time.monotonic()+15 if method == 'initialize' else attempt.deadline
    buffer = bytearray()
    while time.monotonic() < deadline:
        attempt.check()
        if not select.select([process.stdout], [], [], .25)[0]:
            continue
        data = os.read(process.stdout.fileno(), 16384)
        if not data or len(buffer)+len(data) > 262144:
            break
        buffer.extend(data)
        while b'\n' in buffer:
            raw, _, buffer = buffer.partition(b'\n')
            reply = json.loads(raw)
            if not isinstance(reply, dict) or reply.get('jsonrpc') != '2.0':
                raise ValueError()
            if 'method' in reply and 'id' not in reply:
                continue
            if ('method' in reply or type(reply.get('id')) is not int or reply['id'] != number
                    or 'error' in reply or not isinstance(reply.get('result'), dict)):
                raise ValueError()
            return reply['result']
    raise LoginUnavailable('未收到独立 Google 登录，请重试')


def _initialize(process, attempt):
    hello = _call(process, attempt, 1, 'initialize', {'protocolVersion': 1, 'clientCapabilities': {}})
    methods = hello.get('authMethods') or []
    if hello.get('protocolVersion') != 1 or not any(
            isinstance(m, dict) and m.get('id') == 'oauth-personal' for m in methods):
        raise LoginUnavailable('未找到支持独立登录的 Antigravity CLI')


def authorize(attempt, descriptor, directory):
    base = directory/'sign-in'
    safe(base)
    base.mkdir(mode=0o700, parents=True, exist_ok=True)
    with tempfile.TemporaryDirectory(dir=base, prefix='google-') as folder:
        root = Path(folder)
        prefix = command(descriptor, root)
        env = environment(root)
        check = subprocess.run([*prefix, 'acp', '--help'], stdin=subprocess.DEVNULL, cwd=root, env=env,
                               timeout=10, capture_output=True)
        options = check.stdout+check.stderr
        flags = ['--disable-telemetry', '--gemini-dir', '--app-data-dir']
        if check.returncode or not all(flag.encode() in options for flag in flags):
            raise LoginUnavailable('未找到支持独立登录的 Antigravity CLI')
        attempt.check()
        args = [*prefix, 'acp', '--disable-telemetry', '--gemini-dir', '.gemini',
                '--app-data-dir', 'antigravity-cli']
        # --login expects a human to paste a code into a terminal. The ACP
        # browser method is the interactive flow for an editor without a TTY.
        with subprocess.Popen(args, env=env, cwd=root, stdin=subprocess.PIPE, stdout=subprocess.PIPE,
                              stderr=subprocess.DEVNULL) as process:
            try:
                _initialize(process, attempt)
                attempt.waiting()
                _call(process, attempt, 2, 'authenticate', {'methodId': 'oauth-personal'})
                attempt.checking()
            finally:
                process.stdin.close()
                if process.poll() is None:
                    try:
                        process.wait(timeout=2)
                    except subprocess.TimeoutExpired:
                        process.terminate()
                        try:
                            process.wait(timeout=3)
                        except subprocess.TimeoutExpired:
                            process.kill()
                            process.wait(timeout=3)
        attempt.check()
        return _new_identity(root)
