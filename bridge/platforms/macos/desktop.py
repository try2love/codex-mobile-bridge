"""macOS process inventory and Launch Services operations."""
import errno
import json
import os
import re
import subprocess
from pathlib import Path

from bridge.platforms.posix.desktop import terminate


def frontmost_bundle():
    """Return the frontmost application's bundle identifier, or None if unknown.

    Used by automatic Claude recovery to refuse foreground injection while a
    different application is active. Any lookup failure is treated as unknown,
    which keeps the automatic path off instead of stealing focus.
    """
    try:
        front = subprocess.run(['/usr/bin/lsappinfo', 'front'], capture_output=True, text=True,
                               encoding='utf-8', timeout=2)
        fields = front.stdout.split()
        if front.returncode != 0 or not fields:
            return None
        info = subprocess.run(['/usr/bin/lsappinfo', 'info', '-only', 'bundleid', fields[-1]],
                              capture_output=True, text=True, encoding='utf-8', timeout=2)
        match = re.search(r'bundleID="([^"]+)"', info.stdout)
        return match.group(1) if match else None
    except (OSError, subprocess.SubprocessError):
        return None


def _process_rows():
    output = subprocess.run(['ps', '-ww', '-u', str(os.getuid()), '-o', 'pid=,comm='],
                            capture_output=True, text=True, encoding='utf-8', check=True, timeout=10,
                            env={**os.environ, 'LC_ALL': 'en_US.UTF-8'}).stdout
    native = None
    for line in output.splitlines():
        fields = line.strip().split(None, 1)
        if len(fields) == 2:
            pid, executable = int(fields[0]), fields[1]
            if not executable.startswith('/'):
                # Electron may replace ps comm with its display name. Resolve the
                # same-user kernel image instead of mistaking a running App for closed.
                from bridge.platforms.macos.force_exit import Native
                native = native or Native()
                try:
                    identity = native.identity(pid)
                except (OSError, ValueError):
                    continue  # Process exited during enumeration.
                if identity['uid'] != os.getuid() or identity['zombie']:
                    continue
                executable = identity['image']
            yield pid, executable


def inventory(result, match):
    for pid, executable in _process_rows():
        state = match(executable)
        if state is not None:
            state['pids'].append(pid)
    pids = [pid for state in result.values() for pid in state['pids']]
    if pids:
        values = commands(pids)
        for state in result.values():
            state['commands'] = {pid: values[pid] for pid in state['pids'] if pid in values}


def processes(matches):
    return [pid for pid, executable in _process_rows() if matches(executable)]


def commands(pids):
    if not pids:
        return {}
    result = subprocess.run(['ps', '-ww', '-p', ','.join(map(str, pids)), '-o', 'pid=,args='],
                            capture_output=True, text=True, encoding='utf-8', timeout=10,
                            env={**os.environ, 'LC_ALL': 'en_US.UTF-8'})
    if result.returncode not in (0, 1):
        result.check_returncode()
    return {int(parts[0]): parts[1] for line in result.stdout.splitlines()
            if len(parts := line.strip().split(None, 1)) == 2}


def _bundle(executable):
    bundle = next((p for p in executable.parents if p.suffix == '.app'), None)
    if bundle is None:
        raise ValueError('macOS 桌面程序必须位于应用程序包中')
    return bundle


def verify_relaunch(executable, previous, current, environment):
    """Verify one same-user signed App generation without activating it."""
    from bridge.platforms.macos.force_exit import Native
    from bridge.platforms.macos.codex_daemon_env import read_process_environment
    changed = '独立客户端重启后的原生身份无法确认'
    native = Native()
    try:
        native.identity(previous['pid'])
    except OSError as exc:
        if exc.errno != errno.ESRCH:
            raise ValueError(changed) from None
    else:
        # Even a recycled PID is not evidence that this is the intended restart.
        raise ValueError(changed)
    before = native.identity(current['pid'])
    identity = current['identity']
    if (before['uid'] != os.getuid() or before['ruid'] != os.getuid() or before['zombie']
            or before['image'] != str(executable.resolve())
            or list(before['birth']) != identity.get('birth')
            or list(before['started']) != identity.get('started')):
        raise ValueError(changed)
    record = {'processIdentity': {'uniqueId': before['birth'][0],
                                 'startSeconds': before['started'][0], 'startMicroseconds': before['started'][1]}}
    try:
        values, _ = read_process_environment(current['pid'], record, executable, environment)
    except (OSError, ValueError):
        raise ValueError(changed) from None
    if values != environment:
        raise ValueError('独立客户端重启后的配置环境不一致')
    try:
        subprocess.run(['/usr/bin/codesign', '--verify', '--strict', '-R=anchor apple generic', str(_bundle(executable))],
                       check=True, stdout=subprocess.DEVNULL, stderr=subprocess.DEVNULL, timeout=10)
    except (OSError, subprocess.SubprocessError):
        raise ValueError('无法核验独立客户端的应用签名') from None
    if native.identity(current['pid']) != before:
        raise ValueError(changed)


_QUIT_SCRIPT = '''ObjC.import('AppKit');
function run(argv) {
  const app = $.NSRunningApplication.runningApplicationWithProcessIdentifier(Number(argv[0]));
  if (!app || app.isNil() || app.terminated) return JSON.stringify({state:'exited'});
  const url = app.executableURL;
  if (!url || url.isNil() || ObjC.unwrap(url.URLByResolvingSymlinksInPath.path) !== argv[1])
    return JSON.stringify({state:'changed'});
  return JSON.stringify({state:app.terminate ? 'submitted' : 'rejected'});
}'''


def quit_application(executable, *, pids=None):
    """Request normal exit from the verified running instance, never by app name.

    AppKit's terminate is cooperative and asynchronous, not a process signal.
    The shared caller still waits for actual exit and respects cancellation.
    """
    executable = Path(executable).resolve()
    _bundle(executable)
    if pids is None:
        pids = processes(lambda path: Path(path).resolve() == executable)
    if not pids:
        return 'exited'
    if len(pids) != 1 or type(pids[0]) is not int or pids[0] <= 0:
        raise ValueError('客户端进程已变化，请重新检查后再关闭（quit: changed）')
    try:
        result = subprocess.run(['/usr/bin/osascript', '-l', 'JavaScript', '-e', _QUIT_SCRIPT,
                                 str(pids[0]), str(executable)],
                                capture_output=True, text=True, timeout=10)
    except subprocess.TimeoutExpired:
        raise ValueError('macOS 退出请求结果未知，请检查客户端状态；尚未强制结束进程（quit: timeout）') from None
    except OSError:
        raise ValueError('无法发送 macOS 退出请求，请检查系统运行环境（quit: unavailable）') from None
    if result.returncode:
        # Do not return the native script, arguments or private stderr over HTTP.
        raise ValueError('macOS 退出请求失败，请检查客户端状态（quit: native-error; code: '+str(result.returncode)+'）')
    try:
        receipt = json.loads(result.stdout)
        state = receipt.get('state') if isinstance(receipt, dict) else None
    except (ValueError, TypeError):
        state = None
    if state in ('submitted', 'exited'):
        return state
    if state == 'changed':
        raise ValueError('客户端进程已变化，请重新检查后再关闭（quit: changed）')
    if state == 'rejected':
        raise ValueError('客户端未接受退出请求，请检查客户端提示；尚未强制结束进程（quit: rejected）')
    raise ValueError('无法核验 macOS 退出请求结果，请检查客户端状态（quit: invalid-response）')


def start(executable, home, environment, *, arguments=(), new_instance=False, environment_unset=()):
    # Keep Launch Services' GUI privacy identity without activating the app or
    # stealing focus from the user's current app / screen saver. The client may
    # still present its own first-run, login or system permission prompts.
    args = ['/usr/bin/open', '-g', '-a', str(_bundle(executable))]
    if new_instance:
        args.insert(2, '-n')
    # Launch Services merges its environment. Explicit empty values also mask
    # launchd's inherited authentication inputs, without changing global state.
    for name, value in {**dict.fromkeys(environment_unset, ''), **environment}.items():
        args += ['--env', name+'='+str(value)]
    if arguments:
        args += ['--args', *arguments]
    options = {'env': {key: value for key, value in os.environ.items() if key not in environment_unset}} if environment_unset else {}
    subprocess.run(args, check=True, stdout=subprocess.DEVNULL, stderr=subprocess.DEVNULL, timeout=25, **options)
