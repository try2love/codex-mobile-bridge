"""Explicit lifecycle operations on a verified Antigravity installation."""
import math
import os
from pathlib import Path
import shlex
import signal
import subprocess
import sys
import time

from bridge.platforms import desktop
from bridge.platforms.antigravity import (
    IncompleteLoginInventory,
    _candidates,
    _daemon_hub_token,
    _exiting_helper_state,
    _file_identity,
    _flag,
    _identity,
    _proc_env,
    appimage_gui_runtime,
    installation,
    is_scoped_electron_helper,
    linux_gui_environment,
    linux_process_argv,
    login_processes,
    verified_helper_identity,
)


CHANGED = 'Antigravity 进程或安装已变化，尚未切换账号，请重新检查'
UNSCOPED = '请先正常退出独立的 Antigravity CLI、其他实例或自定义入口，再切换账号'
_APPIMAGE_UNSET_ENV = ('ELECTRON_RUN_AS_NODE', 'APPIMAGE', 'APPDIR', 'ARGV0', 'TARGET_APPIMAGE')
# 仅放行纯图形显示与输入法参数，绝不主动重放 --no-sandbox 等降级安全标志
_LINUX_SAFE_FLAGS = frozenset({'--enable-wayland-ime'})


def _valid_scale_factor(value):
    try:
        parsed = float(value)
    except ValueError:
        return False
    return math.isfinite(parsed) and 0.5 <= parsed <= 8.0


_LINUX_SAFE_VALUE_FLAGS = {
    '--ozone-platform': lambda value: value in ('wayland', 'x11', 'auto'),
    '--ozone-platform-hint': lambda value: value in ('auto', 'wayland', 'x11'),
    '--wayland-text-input-version': lambda value: value in ('1', '2', '3', 'auto'),
    '--force-device-scale-factor': _valid_scale_factor,
}


def _validate_linux_flag_tokens(tokens, *, ignore_appimage_sandbox=False):
    validated = []
    index = 0
    while index < len(tokens):
        token = tokens[index]
        if ignore_appimage_sandbox and token == '--no-sandbox':
            index += 1
            continue
        if token in _LINUX_SAFE_FLAGS:
            validated.append(token)
            index += 1
            continue
        if '=' in token:
            flag, value = token.split('=', 1)
        elif token in _LINUX_SAFE_VALUE_FLAGS and index + 1 < len(tokens):
            flag, value = token, tokens[index + 1]
            index += 1
        else:
            return None
        validator = _LINUX_SAFE_VALUE_FLAGS.get(flag)
        if validator is None or not validator(value):
            return None
        validated.append(f'{flag}={value}')
        index += 1
    return tuple(validated)


def _strip_expected_command_prefix(command, expected_image):
    """确认命令行首段匹配已核验的可执行路径，并返回其后的纯参数文本。"""
    text = (command or '').strip()
    target = os.path.normcase(str(expected_image))
    text_cf = os.path.normcase(text)
    for prefix in (target, '"' + target + '"'):
        if text_cf == prefix:
            return ''
        if text_cf.startswith(prefix) and text[len(prefix):len(prefix) + 1].isspace():
            return text[len(prefix):].strip()
    return None


def _linux_argv0_matches(argv0, expected_image):
    target = os.path.normcase(str(expected_image))
    if os.path.normcase(argv0) == target:
        return True
    try:
        candidate = Path(argv0)
        if candidate.is_absolute() and candidate.is_symlink():
            return os.path.normcase(str(candidate.resolve(strict=True))) == target
    except (OSError, RuntimeError):
        pass
    return False


def _linux_launch_arguments(command, expected_image, *, pid=None, ignore_appimage_sandbox=False):
    """优先使用原始 NUL 分隔 argv 验证安全显示参数，兼容 Chromium setproctitle 单串格式，拒绝 --no-sandbox 重放。"""
    raw_argv = linux_process_argv(pid) if pid is not None else None
    if (raw_argv and _linux_argv0_matches(raw_argv[0], expected_image)
            and ' '.join(raw_argv).strip() == (command or '').strip()):
        return _validate_linux_flag_tokens(raw_argv[1:], ignore_appimage_sandbox=ignore_appimage_sandbox)
    rest = _strip_expected_command_prefix(command, expected_image)
    if rest is None:
        return None
    if not rest:
        return ()
    try:
        tokens = shlex.split(rest)
    except ValueError:
        return None
    return _validate_linux_flag_tokens(tokens, ignore_appimage_sandbox=ignore_appimage_sandbox)


def _match_linux_appimage_candidate(found, pid, row):
    if _proc_env(pid, keys=(b'ELECTRON_RUN_AS_NODE',)).get('ELECTRON_RUN_AS_NODE') == '1':
        return None
    runtime = appimage_gui_runtime(found, pid, row)
    if runtime is None:
        return None
    commands = desktop(sys.platform).commands([pid])
    # AppImage 官方 AppRun 内部会向解包 payload 注入 --no-sandbox；此处仅容许 payload 出现并剥离，外层重开绝不主动传递
    payload_args = _linux_launch_arguments(
        commands.get(pid, ''), runtime['payload_image'], pid=pid, ignore_appimage_sandbox=True
    )
    if payload_args is None:
        return None
    app_pid = runtime.get('appimage_pid')
    relaunch_args = payload_args
    if app_pid:
        app_cmd = desktop(sys.platform).commands([app_pid]).get(app_pid, '')
        if not app_cmd:
            return None
        app_args = _linux_launch_arguments(app_cmd, Path(found['executable']).resolve(), pid=app_pid)
        if app_args is None:
            return None
        relaunch_args = app_args
    launch_env = linux_gui_environment([app_pid, pid])
    app_env = _proc_env(app_pid, keys=(b'APPIMAGE_EXTRACT_AND_RUN',)) if app_pid else {}
    gui_env = _proc_env(pid, keys=(b'APPIMAGE_EXTRACT_AND_RUN',))
    if (runtime['mode'] == 'extract'
            or app_env.get('APPIMAGE_EXTRACT_AND_RUN') == '1'
            or gui_env.get('APPIMAGE_EXTRACT_AND_RUN') == '1'):
        launch_env['APPIMAGE_EXTRACT_AND_RUN'] = '1'
    return {
        'pid': pid,
        'installation': found,
        'arguments': relaunch_args,
        'environment': launch_env,
        'environment_unset': _APPIMAGE_UNSET_ENV,
        'runtime_mode': runtime['mode'],
    }


def _installation_intact(plan, *, allow_unmounted_appimage=False):
    found = plan['installation']
    if _file_identity(Path(found['executable'])) != plan['imageIdentity']:
        return False
    current = installation(found['application'])
    if current == found:
        return True
    # 无 unsquashfs 的发行版在 FUSE/解压运行退出后冷检测不到 AppImage 元数据；仅在退出完成后凭文件身份与 AI02 魔数复核
    if (allow_unmounted_appimage and current is None and sys.platform == 'linux'
            and found.get('packageType') == 'appimage' and plan.get('runtimeMode') in ('fuse', 'extract')):
        from bridge.platforms.linux import appimage as linux_appimage
        return linux_appimage.is_type2(found['executable'])
    return False


def identity(pid):
    if sys.platform == 'win32':
        from bridge.platforms.windows.zcode_pipe import _identity as windows_identity
        return windows_identity(pid, parent=True)
    if sys.platform == 'linux':
        try:
            return _identity(pid)
        except PermissionError:
            return verified_helper_identity(pid)
    return _identity(pid)


def _same_exiting_process(pid, expected):
    """正常退出等待期内校验同代进程：允许父进程先退引起的内核重挂，但拒绝 PID 重用与映像变更。"""
    if sys.platform == 'linux' and expected.get('helper'):
        return _exiting_helper_state(pid, expected) in ('exited', 'alive')
    try:
        current = identity(pid)
    except (FileNotFoundError, ProcessLookupError):
        return True
    except PermissionError:
        return False
    ignore = ('parent', 'root_pid')
    return ({k: v for k, v in current.items() if k not in ignore} ==
            {k: v for k, v in expected.items() if k not in ignore})


def selected_installation(descriptor, surface):
    configured = descriptor.get('installations', {}).get(surface, {})
    found = installation(configured.get('discoveryPath') or configured.get('application', ''))
    if (not found or found.get('surface') != surface or not found.get('executable')
            or found['executable'] != configured.get('executable')):
        raise ValueError('Antigravity 安装已变化，请重新扫描')
    return found


def cli_service(found, action, target=None):
    """Control only the standalone local server, never a terminal or embedded hub."""
    executable = Path(found['executable'])
    if action == 'stop':
        server = target['identity']
        if (Path(server['image']).resolve() != executable.resolve()
                or _daemon_hub_token(Path.home(), 'antigravity-cli', server['pid'], shared_cli=True) != target['token']
                or _identity(server['pid']) != server):
            raise ValueError('无法核验独立的 CLI 服务，请在电脑端处理')
    elif action != 'start':
        raise ValueError('Antigravity 操作无效')
    try:
        options = dict(cwd=Path.home(), stdin=subprocess.DEVNULL, stderr=subprocess.DEVNULL,
                       creationflags=getattr(subprocess, 'CREATE_NO_WINDOW', 0))
        if action == 'start':
            # Older CLIs may interpret an unknown subcommand as a prompt.
            help_text = subprocess.run([str(executable), '--help'], timeout=5,
                                       stdout=subprocess.PIPE, **options)
            if help_text.returncode or not any(
                    line.split()[:1] == [b'server'] and b'start' in line and b'stop' in line
                    for line in help_text.stdout.splitlines()):
                raise ValueError('CLI 服务操作失败，请在电脑检查登录和本地服务支持')
        result = subprocess.run([str(executable), 'server', action], timeout=20, stdout=subprocess.DEVNULL, **options)
    except (OSError, subprocess.SubprocessError):
        raise ValueError('未能确认 CLI 服务状态，请刷新后检查') from None
    if result.returncode:
        raise ValueError('CLI 服务操作失败，请在电脑检查登录和本地服务支持')


def launch(found):
    if found['surface'] == 'cli':
        return cli_service(found, 'start')
    options = {'environment_unset': _APPIMAGE_UNSET_ENV} if sys.platform == 'linux' else {}
    desktop(sys.platform).start(Path(found['executable']), Path.home(), {}, **options)


def prepare(descriptor, *, surface=None):
    """A login switch requires all writers. An explicit quit targets one GUI tree."""
    pids = login_processes()
    if not pids:
        return None
    rows = {pid: identity(pid) for pid in pids}
    candidates = []
    for configured in descriptor.get('installations', {}).values():
        found = installation(configured.get('application', ''))
        if not found or found['surface'] not in ('app', 'ide') or surface and found['surface'] != surface:
            continue
        if sys.platform == 'linux' and found.get('packageType') == 'appimage':
            for pid, row in rows.items():
                if row.get('helper') or not row.get('image'):
                    continue
                matched = _match_linux_appimage_candidate(found, pid, row)
                if matched is not None:
                    candidates.append(matched)
            continue
        image = os.path.normcase(str(Path(found['executable']).resolve()))
        matching_pids = [pid for pid, row in rows.items() if not row.get('helper') and row['image'] == image]
        if not matching_pids:
            continue
        commands_by_pid = desktop(sys.platform).commands(matching_pids)
        for pid in matching_pids:
            command = commands_by_pid.get(pid, '')
            if sys.platform == 'linux':
                if _proc_env(pid, keys=(b'ELECTRON_RUN_AS_NODE',)).get('ELECTRON_RUN_AS_NODE') == '1':
                    continue
                relaunch_args = _linux_launch_arguments(command, image, pid=pid)
                if relaunch_args is None:
                    continue
                launch_env = linux_gui_environment([pid])
                runtime_mode = 'unpacked'
            else:
                # Never silently replace a custom profile, project or launch mode
                # with the default profile on restart. Helpers have arguments too.
                if os.path.normcase(command.strip()) not in (image, '"' + image + '"'):
                    continue
                relaunch_args, launch_env, runtime_mode = (), {}, ''
            candidates.append({
                'pid': pid,
                'installation': found,
                'arguments': relaunch_args,
                'environment': launch_env,
                'environment_unset': (),
                'runtime_mode': runtime_mode,
            })
    if len(candidates) != 1:
        raise ValueError(UNSCOPED)
    chosen = candidates[0]
    pid, found = chosen['pid'], chosen['installation']
    if surface:
        # Independent applications may stay open. Only the GUI and its
        # descendants can be bound to the service used for the idle check.
        scoped = {pid}
        while True:
            more = {p for p, row in rows.items() if row.get('parent') in scoped} - scoped
            if not more:
                break
            scoped.update(more)
        pids = scoped
    for writer in pids:
        current, seen = writer, set()
        while current != pid:
            if current <= 1 or current in seen or len(seen) >= 64:
                raise ValueError(UNSCOPED)
            seen.add(current)
            if current not in rows:
                rows[current] = identity(current)
            row = rows[current]
            parent_pid = row['parent']
            if sys.platform == 'win32' and 'created' in row:
                if parent_pid not in rows and parent_pid > 1:
                    rows[parent_pid] = identity(parent_pid)
                parent_row = rows.get(parent_pid)
                if parent_row and 'created' in parent_row and row['created'] < parent_row['created']:
                    raise ValueError(UNSCOPED)
            current = parent_pid
    plan = {'pid': pid, 'installation': found, 'processes': rows,
            'writers': set(pids), 'imageIdentity': _file_identity(Path(found['executable'])),
            'arguments': chosen['arguments'], 'environment': chosen['environment'],
            'environmentUnset': chosen['environment_unset'], 'runtimeMode': chosen['runtime_mode']}
    if surface:
        plan['otherWriters'] = set(rows) - scoped
    verify(plan)
    return plan


def verify(plan):
    if not _installation_intact(plan):
        raise ValueError(CHANGED)
    if set(login_processes()) != plan['writers'] | plan.get('otherWriters', set()):
        raise ValueError(CHANGED)
    for pid, row in plan['processes'].items():
        if identity(pid) != row:
            raise ValueError(CHANGED)


def bind_server(plan, target):
    """A terminal CLI may descend from a GUI too; ancestry alone is not scope."""
    server = target['identity']
    if server['pid'] == plan['pid'] or server['pid'] not in plan['writers']:
        raise ValueError(UNSCOPED)
    extra = set(plan['writers']) - {plan['pid'], server['pid']}
    if extra:
        gui_image = plan['processes'].get(plan['pid'], {}).get('image', '')
        win_commands = desktop('win32').commands(sorted(extra)) if sys.platform == 'win32' else {}
        for writer_pid in extra:
            row = plan['processes'].get(writer_pid, {})
            if row.get('helper') and row.get('root_pid') == plan['pid']:
                continue
            if (sys.platform in ('linux', 'win32', 'darwin') and gui_image and row.get('image') == gui_image
                    and is_scoped_electron_helper(
                        writer_pid,
                        parent=row.get('parent'),
                        gui_pid=plan['pid'],
                        server_pid=server['pid'],
                        command=win_commands.get(writer_pid) if sys.platform == 'win32' else None,
                        expected_image=gui_image,
                    )):
                continue
            raise ValueError(UNSCOPED)
    if Path(server['image']).name.casefold() in ('agy', 'agy.exe'):
        # The IDE's official hub is an embedded server, not an interactive CLI.
        args = next((args for pid, args in _candidates() if pid == server['pid']), [])
        expected = {'app': 'antigravity', 'ide': 'antigravity-ide'}[plan['installation']['surface']]
        if '--hub' not in args or _flag(args, '--app_data_dir') != expected:
            raise ValueError(UNSCOPED)
    verify(plan)


def stop(plan):
    """Submit exactly one normal quit, then require every scoped writer to exit."""
    verify(plan)
    pid, found = plan['pid'], plan['installation']
    native = desktop(sys.platform)
    if sys.platform == 'darwin':
        native.quit_application(found['executable'], pids=[pid])
    elif sys.platform == 'win32':
        # CloseMainWindow is cooperative. A hidden/tray-only app may refuse or
        # keep running; neither case is permission to terminate its process.
        native.quit_process(pid)
    elif sys.platform == 'linux':
        from bridge.platforms.linux.force_exit import Native
        binder = Native()
        expected = plan['processes'][pid]
        allow_deleted = sys.platform == 'linux' and str(expected.get('image', '')).endswith(' (deleted)')
        handle = binder.open(expected, allow_deleted=True) if allow_deleted else binder.open(expected)
        try:
            verify(plan)
            signal.pidfd_send_signal(handle, signal.SIGTERM)
        finally:
            binder.close(handle)
    else:
        raise ValueError('当前系统不支持 Antigravity 正常退出')
    exiting_helpers = {p: row for p, row in plan['processes'].items() if row.get('helper')}
    deadline = time.monotonic() + 12
    while True:
        try:
            remaining = set(login_processes(exiting_helpers=exiting_helpers) if exiting_helpers else login_processes())
        except IncompleteLoginInventory:
            # During teardown /proc and CIM can lose a process mid-query. Only
            # retry the read, and require a complete empty inventory to proceed.
            if time.monotonic() >= deadline:
                raise
            time.sleep(.2)
            continue
        remaining -= plan.get('otherWriters', set())
        if not remaining:
            return
        if remaining - plan['writers']:
            raise ValueError(CHANGED)
        for current in remaining:
            if not _same_exiting_process(current, plan['processes'][current]):
                raise ValueError(CHANGED)
        if time.monotonic() >= deadline:
            raise ValueError('Antigravity 尚未正常退出，账号未修改；请处理原客户端的保存或退出提示后重试')
        time.sleep(.2)


def restart(plan):
    """Reopen only the GUI that this operation stopped, using its existing data."""
    found = plan['installation']
    if login_processes() or not _installation_intact(plan, allow_unmounted_appimage=True):
        raise ValueError(CHANGED)
    # No new-instance flag, guessed desktop environment, launch script, profile
    # replacement, Singleton deletion, credential argument or inherited stdin.
    kwargs = {}
    arguments = plan.get('arguments') or ()
    if arguments:
        kwargs['arguments'] = arguments
    unset = plan.get('environmentUnset') or ()
    if unset:
        kwargs['environment_unset'] = unset
    desktop(sys.platform).start(Path(found['executable']), Path.home(), plan.get('environment') or {}, **kwargs)
