"""One user GUI-session variable; account and runtime policy stay with callers."""
import subprocess
import os
import plistlib
import re
import stat
import tempfile
from pathlib import Path

KEY = 'CODEX_CLI_PATH'
LABEL = 'io.github.try2love.codexmobilebridge.codex-launch'
REGISTRATION_INTERVAL = 30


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


def _login_service(target, root):
    """Only the exact private job may be replaced or unloaded."""
    result = subprocess.run(['/bin/launchctl', 'print', f'gui/{os.getuid()}/{LABEL}'],
                            capture_output=True, text=True, timeout=5)
    if result.returncode == 113:
        return None
    if result.returncode:
        raise ValueError('无法核验 Codex 登录登记任务')
    output = result.stdout
    path = re.search(r'(?m)^\tpath = (.+)$', output)
    program = re.search(r'(?m)^\tprogram = (.+)$', output)
    arguments = re.search(r'(?ms)^\targuments = \{\n(.*?)^\t\}', output)
    args = [line.strip() for line in arguments[1].splitlines()] if arguments else []
    if (path is None or path[1] != str(target) or program is None or
            not owned_launcher(program[1], root) or args != [program[1], '--register-environment']):
        raise ValueError('已有其他 Codex 登录登记任务，保留原配置')
    interval = re.search(r'(?m)^\trun interval = (\d+) seconds$', output)
    return {'program': program[1], 'interval': int(interval[1]) if interval else None}


def _sync_login_environment(target, launcher, service):
    domain = f'gui/{os.getuid()}'
    if service and service == {'program': str(launcher), 'interval': REGISTRATION_INTERVAL}:
        return
    if service:
        subprocess.run(['/bin/launchctl', 'bootout', domain + '/' + LABEL], check=True,
                       capture_output=True, timeout=5)
    subprocess.run(['/bin/launchctl', 'bootstrap', domain, str(target)], check=True,
                   capture_output=True, timeout=5)
    loaded = _login_service(target, Path(launcher).parent.parent.parent)
    if loaded != {'program': str(launcher), 'interval': REGISTRATION_INTERVAL}:
        raise ValueError('Codex 登录登记任务尚未加载，请重试')


def remove_login_environment(root):
    target = Path.home()/'Library/LaunchAgents'/(LABEL+'.plist')
    if not target.exists() and not target.is_symlink():
        service = _login_service(target, root)
        if service:
            subprocess.run(['/bin/launchctl', 'bootout', f'gui/{os.getuid()}/{LABEL}'],
                           check=True, capture_output=True, timeout=5)
            return True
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

    def verify_unchanged():
        # The verification read can update atime without changing the job.
        current = target.lstat()
        fields = ('st_dev', 'st_ino', 'st_mode', 'st_nlink', 'st_uid', 'st_gid', 'st_size', 'st_mtime_ns', 'st_ctime_ns')
        if any(getattr(current, k) != getattr(info, k) for k in fields) or target.read_bytes() != raw:
            raise ValueError('Codex 登录启动配置正在变化，已保留')

    verify_unchanged()
    service = _login_service(target, root)
    if service:
        subprocess.run(['/bin/launchctl', 'bootout', f'gui/{os.getuid()}/{LABEL}'],
                       check=True, capture_output=True, timeout=5)
    verify_unchanged()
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
             'RunAtLoad': True, 'StartInterval': REGISTRATION_INTERVAL,
             'LimitLoadToSessionType': 'Aqua', 'ProcessType': 'Background'}
    root = Path(launcher).parent.parent.parent
    service = _login_service(target, root)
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
            _sync_login_environment(target, launcher, service)
            return
    fd, temporary = tempfile.mkstemp(dir=directory, prefix=LABEL+'-')
    try:
        with os.fdopen(fd, 'wb') as stream:
            stream.write(plistlib.dumps(value))
            stream.flush(); os.fsync(stream.fileno())
        os.replace(temporary, target)
    finally:
        Path(temporary).unlink(missing_ok=True)
    _sync_login_environment(target, launcher, service)
