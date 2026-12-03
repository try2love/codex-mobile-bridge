"""One user GUI-session variable; account and runtime policy stay with callers."""
import subprocess
import os
import plistlib
import stat
import tempfile
from pathlib import Path

KEY = 'CODEX_CLI_PATH'
LABEL = 'io.github.try2love.codexmobilebridge.codex-launch'


def get_environment():
    value = subprocess.run(['/bin/launchctl', 'getenv', KEY], capture_output=True,
                           text=True, timeout=5)
    if value.returncode not in (0, 3):
        raise ValueError('无法读取 Codex 的普通启动配置')
    return value.stdout.rstrip('\n') or None


def set_environment(launcher):
    command = (['/bin/launchctl', 'unsetenv', KEY] if launcher is None else
               ['/bin/launchctl', 'setenv', KEY, str(launcher)])
    subprocess.run(command, check=True,
                   stdout=subprocess.DEVNULL, stderr=subprocess.DEVNULL, timeout=5)
    if get_environment() != (None if launcher is None else str(launcher)):
        raise ValueError('Codex 普通启动配置尚未生效')


def owned_launcher(path, root):
    path, root = Path(path), Path(root)
    return path.name == 'codex-launcher' and path.parent.parent == root/'gui'


def capture_environment():
    return get_environment()


def restore_environment(expected, original):
    if get_environment() != expected:
        return False
    set_environment(original)
    return True


def remove_login_environment(root):
    target = Path.home()/'Library/LaunchAgents'/(LABEL+'.plist')
    if not target.exists() and not target.is_symlink():
        return False
    info = target.lstat()
    if not stat.S_ISREG(info.st_mode) or info.st_uid != os.getuid() or info.st_mode & 0o077:
        raise ValueError('Codex 登录启动配置身份已变化，已保留')
    raw = target.read_bytes()
    value = plistlib.loads(raw)
    arguments = value.get('ProgramArguments') if isinstance(value, dict) else None
    if (not isinstance(value, dict) or value.get('Label') != LABEL or not isinstance(arguments, list) or len(arguments) != 2
            or arguments[1] != '--register-environment' or not isinstance(arguments[0], str)
            or not owned_launcher(arguments[0], root)):
        raise ValueError('Codex 登录启动配置已被其他程序更改，已保留')
    if target.lstat() != info or target.read_bytes() != raw:
        raise ValueError('Codex 登录启动配置正在变化，已保留')
    target.unlink()
    return True


def install_login_environment(launcher):
    directory = Path.home()/'Library/LaunchAgents'
    directory.mkdir(parents=True, exist_ok=True)
    info = directory.lstat()
    if not stat.S_ISDIR(info.st_mode) or info.st_uid != os.getuid() or info.st_mode & 0o022:
        raise ValueError('无法核验 Codex 登录启动配置目录')
    target = directory/(LABEL+'.plist')
    value = {'Label': LABEL, 'ProgramArguments': [str(launcher), '--register-environment'],
             'RunAtLoad': True, 'LimitLoadToSessionType': 'Aqua', 'ProcessType': 'Background'}
    if target.exists() or target.is_symlink():
        previous = target.lstat()
        if not stat.S_ISREG(previous.st_mode) or previous.st_uid != os.getuid() or previous.st_mode & 0o077:
            raise ValueError('Codex 登录启动配置身份已变化')
        old = plistlib.loads(target.read_bytes())
        if not isinstance(old, dict):
            raise ValueError('已有其他 Codex 登录启动配置，保留原配置')
        arguments = old.get('ProgramArguments') or []
        if (old.get('Label') != LABEL or not isinstance(arguments, list) or len(arguments) != 2
                or not all(isinstance(argument, str) for argument in arguments)
                or arguments[1] != '--register-environment'
                or Path(arguments[0]).parent.parent != Path(launcher).parent.parent):
            raise ValueError('已有其他 Codex 登录启动配置，保留原配置')
        if old == value:
            return
    fd, temporary = tempfile.mkstemp(dir=directory, prefix=LABEL+'-')
    try:
        with os.fdopen(fd, 'wb') as stream:
            stream.write(plistlib.dumps(value))
            stream.flush(); os.fsync(stream.fileno())
        os.replace(temporary, target)
    finally:
        Path(temporary).unlink(missing_ok=True)
