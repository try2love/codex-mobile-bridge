"""Per-user ordinary GUI dispatch; no App files, accounts or tasks are changed."""
import ctypes
from ctypes import wintypes
import hashlib
import os
from pathlib import Path

from . import local_service
from .discovery_ext import application_user_model_id, process_application_user_model_id


KEY = 'CODEX_CLI_PATH'


def abandoned_reservation(record):
    """An old dispatcher can exit before publishing its native child PID.

    Windows preserves the creator PID after exit. Only a complete process
    snapshot taken *after* every launch owner is gone can exclude a child
    created in the gap between CreateProcess and publishing its identity.
    """
    from .codex_daemon_env import recorded_process_absent
    from .force_exit import _Native
    if (record.get('version') != 1 or record.get('ready') is not False or 'runtime' not in record
            or record['runtime'] is not None or 'app' not in record or 'adapter' not in record):
        return False
    try:
        chain = [record[key] for key in ('app', 'host', 'dispatcher', 'adapter') if key in record]
        if (len({p['pid'] for p in chain}) != len(chain)
                or any(type(p['pid']) is not int or type(p['created']) is not int for p in chain)
                or any(child['parent'] != parent['pid'] or child['created'] < parent['created']
                       or child['session'] != parent['session'] for parent, child in zip(chain, chain[1:]))):
            return False
        if not all(recorded_process_absent(p['pid'], {'processStartTime':str(p['created'])}) for p in chain):
            return False
        return chain[-1]['pid'] not in _Native().process_parents().values()
    except (OSError, ValueError, TypeError, KeyError):
        return False


def get_environment():
    snapshot = capture_environment()
    if snapshot is None:
        return None
    import winreg
    value, kind = snapshot['value'], snapshot['kind']
    return os.path.expandvars(value) if kind == winreg.REG_EXPAND_SZ else value


def capture_environment():
    import winreg
    with winreg.OpenKey(winreg.HKEY_CURRENT_USER, 'Environment') as key:
        try:
            value, kind = winreg.QueryValueEx(key, KEY)
        except FileNotFoundError:
            return None
    if kind not in (winreg.REG_SZ, winreg.REG_EXPAND_SZ) or not isinstance(value, str):
        raise ValueError('已有 Codex 启动环境无法核验')
    return {'value':value, 'kind':kind}


def set_environment(value, *, kind=None):
    import winreg
    with winreg.CreateKeyEx(winreg.HKEY_CURRENT_USER, 'Environment', 0, winreg.KEY_SET_VALUE) as key:
        if value is None:
            try:
                winreg.DeleteValue(key, KEY)
            except FileNotFoundError:
                pass
        else:
            winreg.SetValueEx(key, KEY, 0, winreg.REG_SZ if kind is None else kind, str(value))
    send = ctypes.WinDLL('user32', use_last_error=True).SendMessageTimeoutW
    send.argtypes = [wintypes.HWND, wintypes.UINT, ctypes.c_size_t, wintypes.LPCWSTR,
                     wintypes.UINT, wintypes.UINT, ctypes.POINTER(ctypes.c_size_t)]
    send.restype = ctypes.c_ssize_t
    result = ctypes.c_size_t()
    # Shell reloads user environment; do not restart Explorer or other apps.
    send(0xffff, 0x1a, 0, 'Environment', 2, 2000, ctypes.byref(result))


def restore_environment(expected, original):
    current = capture_environment()
    if current is None or current['value'] != expected:
        return False
    if original is None:
        set_environment(None)
    else:
        set_environment(original['value'], kind=original['kind'])
    return True


def owned_launcher(path, root):
    path, root = Path(path).resolve(), Path(root).resolve()
    return path.name == 'codex-launcher.exe' and path.parent.parent == root/'gui'


def install(root, value, helper, command, *, register_environment=True):
    root = local_service.directory(root)
    for previous in (get_environment(), os.environ.get(KEY)) if register_environment else ():
        if previous and not owned_launcher(previous, root):
            raise ValueError('已有其他 Codex 启动配置，保留原配置；可使用手动初始化连接')
    application, cli = Path(value['application']), Path(value['cli'])
    entry = application_user_model_id(application)
    if value.get('sandboxFamily') and entry.partition('!')[0] != value['sandboxFamily']:
        # A live, superseded package must not erase the stable Store identity.
        raise ValueError('无法核验 Codex 安装包身份；尚未改变原生连接设置')
    helper = Path(helper)
    raw = helper.read_bytes()
    digest = hashlib.sha256(raw).hexdigest()
    gui = local_service.directory(root/'gui', create=True)
    generation = local_service.directory(gui/digest, create=True)
    launcher = generation/'codex-launcher.exe'
    if launcher.exists():
        handle = local_service._open(launcher)
        try:
            local_service._check(handle, directory=False)
        finally:
            local_service._native().close(handle)
        if launcher.read_bytes() != raw:
            raise ValueError('普通启动组件身份已变化')
    else:
        local_service.write_private(launcher, raw)
    try:
        relative = str(cli.relative_to(application.parent))
    except ValueError:
        relative = None  # The native App also uses its downloaded CLI cache.
    record = {**value, 'command': list(command), 'dispatcher': str(launcher),
              'cliRelative': relative, 'applicationUserModelId': entry}
    local_service.write_record(root/'ordinary-launch.json', record)
    if register_environment:
        set_environment(launcher)
    return str(launcher)


def bundled_cli(application, relative=None):
    from .discovery import installed_runtime
    root = Path(application).resolve().parent
    candidates = ([root/relative] if relative else []) + [
        root/'resources/codex.exe', root/'resources/codex-cli/bin/codex.exe']
    for path in candidates:
        resolved = path.resolve()
        if resolved.is_relative_to(root) and resolved != Path(application).resolve() and resolved.is_file():
            selected = installed_runtime(resolved)
            if selected:
                return str(selected)
            raise PermissionError('系统拒绝执行 Codex 运行时，请先从原 App 完成更新')
    raise ValueError('调用 App 的原生 Codex CLI 不可用')


def registered_cli(record):
    """Auxiliary callers inherit the override but never become Desktop owners."""
    if record.get('cliRelative') is not None:
        return bundled_cli(record['application'], record['cliRelative'])
    from .discovery import cached_runtime_candidates, is_cached_runtime
    # An automatically discovered download is not an explicit native override.
    # Prefer this App's runtime; downloads remain a fallback for cache-only Apps.
    if is_cached_runtime(record['cli']):
        try:
            return bundled_cli(record['application'])
        except ValueError:
            pass
    candidates = cached_runtime_candidates(record['cli'])
    cli = candidates[0] if candidates else Path(record['cli'])
    if not cli.is_file():
        raise ValueError('已登记 App 的原生 Codex CLI 不可用')
    return str(cli.resolve())


def selected_application(application, record, *, pid=None):
    application = Path(application).resolve()
    identity = record.get('applicationUserModelId')
    # Separate launch modes can share the same image, including after an update.
    if identity and pid is not None and process_application_user_model_id(pid) != identity:
        return False
    if os.path.normcase(str(application)) == record['application']:
        return True
    return bool(identity and application_user_model_id(application) == identity)
