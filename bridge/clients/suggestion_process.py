"""One explicitly requested local CLI completion, separate from every running session."""
from functools import lru_cache
import os
from pathlib import Path
import re
import subprocess
import sys
import tempfile

UNSUPPORTED = '当前客户端版本缺少独立生成所需的功能，请更新原客户端'
UNAVAILABLE = '当前接入未能独立生成建议，未向会话发送消息'


def environment(home):
    # No provider overrides, plugin configuration, proxy secrets or inherited
    # project shell. A session bus can be required by the OS credential store.
    env = {k: os.environ[k] for k in ('SystemRoot', 'WINDIR', 'SystemDrive', 'DBUS_SESSION_BUS_ADDRESS',
                                     'XDG_RUNTIME_DIR') if os.environ.get(k)}
    env.update(PATH=os.defpath, LANG='en_US.UTF-8', HOME=str(home), CFFIXED_USER_HOME=str(home),
               USERPROFILE=str(home), TMPDIR=str(home), TMP=str(home), TEMP=str(home),
               XDG_CONFIG_HOME=str(home/'config'), XDG_CACHE_HOME=str(home/'cache'),
               APPDATA=str(home/'roaming'), LOCALAPPDATA=str(home/'local'))
    return env


def local_install(binary):
    # A path from the service's PATH may point into a checkout. Only consider
    # native install locations for clients without a macOS signing requirement.
    home = Path.home()
    folders = {home/'.local/bin', home/'.gemini/bin'}
    if binary.parent == home/'.local/share/claude/versions':
        folders.add(binary.parent)
    if sys.platform == 'win32':
        for base in (os.environ.get('ProgramFiles'), os.environ.get('LOCALAPPDATA')):
            if base:
                for name in ('Claude Code', 'Antigravity'):
                    folders.update((Path(base)/name, Path(base)/'Programs'/name))
        return binary.parent in folders
    if sys.platform != 'linux' or binary.parent not in folders | {Path('/usr/bin'), Path('/usr/local/bin')}:
        return False
    for path in (binary, *binary.parents):
        stat = path.stat()
        if stat.st_uid not in (0, os.getuid()) or stat.st_mode & 0o022:
            return False
    return True


def _stamp(binary):
    stat = binary.stat()
    return stat.st_dev, stat.st_ino, stat.st_size, stat.st_mtime_ns, stat.st_ctime_ns


@lru_cache(maxsize=12)
def _flags(binary, stamp):
    with tempfile.TemporaryDirectory(prefix='bridge-help-') as folder:
        env = environment(Path(folder))
        env.update(AGY_CLI_FORCE_FILE_TOKEN_STORAGE='true', CLAUDE_CONFIG_DIR=folder, CLAUDE_CODE_SAFE_MODE='1')
        result = subprocess.run([str(binary), '--help'], cwd=folder, env=env, timeout=8,
                                stdin=subprocess.DEVNULL, stdout=subprocess.PIPE, stderr=subprocess.STDOUT)
    if result.returncode or stamp != _stamp(binary):
        raise ValueError(UNSUPPORTED)
    return frozenset(re.findall(r'(?m)^\s*(?:-\w, )?(--[a-z-]+)\b', result.stdout.decode('utf-8', 'replace')))


@lru_cache(maxsize=12)
def _capabilities(binary, stamp, trusted):
    if trusted(binary):
        return _flags(binary, stamp)
    return None


def _select(binaries, trusted, options):
    # Probes have no prompt or account access. Select once before there is
    # anything to bill, even if the user has two different CLI installations.
    required = {arg.partition('=')[0] for arg in options if arg.startswith('--')}
    verified = False
    for path in binaries:
        try:
            binary = Path(path).resolve(strict=True)
            stamp = _stamp(binary)
            flags = _capabilities(binary, stamp, trusted)
        except (OSError, ValueError, subprocess.SubprocessError):
            continue
        if flags is not None:
            verified = True
            if required <= flags:
                return binary, stamp
    raise ValueError(UNSUPPORTED if verified else '当前接入程序无法核验，未生成建议')


def complete(binaries, trusted, options, payload, prepare, verify):
    """Never replay on failure. Pass private text on stdin, not the command line."""
    try:
        binary, stamp = _select(binaries, trusted, options)
        with tempfile.TemporaryDirectory(prefix='bridge-suggestion-') as folder:
            home = Path(folder)
            work = home/'work'
            work.mkdir(mode=0o700)
            env = environment(home)
            prepare(home, env)
            verify()
            if stamp != _stamp(binary):
                raise ValueError(UNSUPPORTED)
            result = subprocess.run([str(binary), *options], cwd=work, env=env, timeout=45,
                                    input=payload.encode('utf-8'), stdout=subprocess.PIPE, stderr=subprocess.DEVNULL,
                                    creationflags=getattr(subprocess, 'CREATE_NO_WINDOW', 0))
        if result.returncode or len(result.stdout) > 4 * 1024 * 1024:
            raise ValueError(UNAVAILABLE)
        return result.stdout.decode('utf-8', 'strict')
    except (OSError, UnicodeError, subprocess.SubprocessError):
        raise ValueError(UNAVAILABLE) from None
