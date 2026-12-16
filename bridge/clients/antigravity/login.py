"""Personal Google enrollment through an isolated, official CLI login."""
import mmap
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
        flags = ['--login', '--disable-telemetry', '--gemini-dir', '--app-data-dir']
        if check.returncode or not all(flag.encode() in options for flag in flags):
            raise LoginUnavailable('未找到支持独立登录的 Antigravity CLI')
        attempt.check()
        args = [*prefix, 'acp', '--login', '--disable-telemetry', '--gemini-dir', '.gemini',
                '--app-data-dir', 'antigravity-cli']
        process = subprocess.Popen(args, env=env, cwd=root, stdin=subprocess.DEVNULL,
                                   stdout=subprocess.DEVNULL, stderr=subprocess.DEVNULL)
        try:
            attempt.waiting()
            while process.poll() is None:
                attempt.wait(.35)
            attempt.checking()
            if process.returncode:
                raise LoginUnavailable('未收到独立 Google 登录，请重试')
            return _new_identity(root)
        finally:
            if process.poll() is None:
                process.terminate()
                try:
                    process.wait(timeout=3)
                except subprocess.TimeoutExpired:
                    process.kill()
                    process.wait(timeout=3)
