"""Opt-in native Desktop runtime sharing; never take over an existing writer.

The original App launches the CLI adapter and owns its lifetime. A Bridge only
opens a separate connection to that same runtime for explicit metadata writes.
"""
import json
import os
import shlex
import stat
import sys
import hashlib
import subprocess
import time
import uuid
import shutil
from contextlib import contextmanager
from pathlib import Path

from bridge.clients.codex.app_server import CodexAppServer, AppServerUnavailable
from bridge.resources import project_root


VERSION = 1
# Independent of the on-disk schema. Bump only when a running writer needs
# replacement. UI-only gateway releases can keep a compatible writer alive.
HOST_REVISION = 1


def directory(home):
    root = Path(home).resolve() / 'bridge-desktop-runtime'
    return root / 'records' if sys.platform == 'win32' else root


def private_directory(root):
    if sys.platform == 'win32':
        from bridge.platforms.windows import local_service
        local_service.directory(root.parent, create=True)
        return local_service.directory(root, create=True)
    root.mkdir(mode=0o700, exist_ok=True)
    info = root.lstat()
    if not stat.S_ISDIR(info.st_mode) or info.st_uid != os.getuid() or info.st_mode & 0o077:
        raise ValueError('共享接入目录权限无法确认')
    return root


def socket_path(home, generation):
    uuid.UUID(generation)
    # Darwin limits Unix socket paths to 104 bytes. Independent test homes and
    # non-ASCII home paths can exceed that before the filename is even added.
    digest = hashlib.sha256(str(Path(home).resolve()).encode()).hexdigest()[:16]
    root = Path('/tmp') / f'cmb-codex-{os.getuid()}-{digest}'
    return root / (generation + '.sock')


def _daemon_directory():
    # Matches Codex's private UDS root; TMPDIR and CODEX_HOME do not select it.
    return Path('/tmp').resolve() / f'codex-daemon-{os.geteuid()}'


def verified_socket(endpoint):
    """Verify either a private socket or Codex's exact protected-socket alias."""
    endpoint = Path(endpoint)
    parent = endpoint.parent.lstat()
    if (not stat.S_ISDIR(parent.st_mode) or parent.st_uid != os.geteuid() or
            stat.S_IMODE(parent.st_mode) != 0o700):
        raise ValueError('Shared runtime socket directory is not private')
    advertised = endpoint.lstat()
    if advertised.st_uid != os.geteuid():
        raise ValueError('Shared runtime socket owner changed')
    target = endpoint
    if stat.S_ISLNK(advertised.st_mode):
        # Canonicalize only the parent, not the final symlink. The native CLI
        # hashes these OS path bytes and creates the alias itself.
        digest = hashlib.sha256(os.fsencode(endpoint.parent.resolve() / endpoint.name)).hexdigest()
        root = _daemon_directory()
        target = root / digest
        if os.readlink(endpoint) != str(target):
            raise ValueError('Shared runtime socket alias changed')
        protected = root.lstat()
        if (not stat.S_ISDIR(protected.st_mode) or protected.st_uid != os.geteuid() or
                stat.S_IMODE(protected.st_mode) != 0o700):
            raise ValueError('Native runtime socket directory is not private')
    info = target.lstat()
    if (not stat.S_ISSOCK(info.st_mode) or info.st_uid != os.geteuid() or
            stat.S_IMODE(info.st_mode) != 0o600):
        raise ValueError('Shared runtime socket is not private')
    return (str(target), info.st_dev, info.st_ino, advertised.st_dev, advertised.st_ino)


class DesktopRuntimeBusy(ValueError):
    """Another verified lifecycle operation still owns this runtime lock."""


class DesktopRuntimeOutdated(ValueError):
    """Valid shared settings refer to a replaced App or gateway launcher."""


@contextmanager
def exclusive_lock(home, name, *, timeout=0):
    if sys.platform == 'win32':
        from bridge.platforms.windows.codex_daemon_env import _operation_lock
        root = private_directory(directory(home))
        deadline = time.monotonic() + timeout
        while True:
            with _operation_lock(root / (name + '.lock'), create=True) as acquired:
                if acquired:
                    yield
                    return
            remaining = deadline - time.monotonic()
            if remaining <= 0:
                raise DesktopRuntimeBusy('共享接入仍在使用或退出中，请稍后重试')
            time.sleep(min(.25, remaining))
    import fcntl
    root = private_directory(directory(home))
    fd = os.open(root / (name + '.lock'), os.O_CREAT | os.O_RDWR | os.O_NOFOLLOW, 0o600)
    try:
        info = os.fstat(fd)
        if not stat.S_ISREG(info.st_mode) or info.st_uid != os.getuid() or info.st_mode & 0o077:
            raise ValueError('共享接入锁身份无法确认')
        deadline = time.monotonic() + timeout
        while True:
            try:
                fcntl.flock(fd, fcntl.LOCK_EX | fcntl.LOCK_NB)
                break
            except BlockingIOError as exc:
                remaining = deadline - time.monotonic()
                if remaining <= 0:
                    raise DesktopRuntimeBusy('共享接入仍在使用或退出中，请稍后重试') from exc
                time.sleep(min(.25, remaining))
        yield
    finally:
        os.close(fd)


def initialization_lock(home):
    return exclusive_lock(home, 'initialize')


RECORD_LIMIT = 65536


def _read(path):
    if sys.platform == 'win32':
        from bridge.platforms.windows.local_service import read_record
        # A quit receipt binds the identities of every renderer and writer.
        if path.name == 'normal-quit.json':
            return read_record(path, max_bytes=RECORD_LIMIT)
        return read_record(path)
    info = path.lstat()
    if (not stat.S_ISREG(info.st_mode) or info.st_uid != os.getuid() or
            info.st_mode & 0o077 or info.st_size > RECORD_LIMIT):
        raise ValueError('共享接入文件身份无法确认')
    return json.loads(path.read_text(encoding='utf-8'))


def _write(path, value, mode=0o600):
    if sys.platform == 'win32':
        from bridge.platforms.windows.local_service import write_record
        return write_record(path, json.loads(value))
    # Same-directory atomic publication; never follow a preexisting temporary file.
    import tempfile
    fd, temporary = tempfile.mkstemp(dir=path.parent, prefix=path.name + '-')
    try:
        with os.fdopen(fd, 'w', encoding='utf-8') as stream:
            stream.write(value)
            stream.flush()
            os.fsync(stream.fileno())
        os.chmod(temporary, mode)
        os.replace(temporary, path)
    finally:
        Path(temporary).unlink(missing_ok=True)


def settings(home):
    path = directory(home) / 'settings.json'
    if not path.exists() and not path.is_symlink():
        return None
    value = _read(path)
    if (not isinstance(value, dict) or value.get('version') != VERSION or
            value.get('home') != str(Path(home).resolve())):
        raise ValueError('共享接入配置不匹配，请重新初始化')
    return value


def legacy_cli_paths(home, application):
    """Snapshot exact gateway paths from this App/home's private launch records."""
    paths = set()
    for name in ('settings.json', 'ordinary-launch.json'):
        path = directory(home)/name
        if not path.exists() and not path.is_symlink():
            continue
        value = _read(path)
        if (value.get('version') != VERSION or value.get('home') != str(Path(home).resolve()) or
                value.get('application') != os.path.normcase(str(Path(application).resolve()))):
            continue
        command = value.get('command') or []
        for candidate in (value.get('launcher'), command[0] if command else None):
            if isinstance(candidate, str) and Path(candidate).name in ('codex-mobile-gateway','codex-mobile-gateway.exe'):
                paths.add(os.path.normcase(os.path.normpath(candidate)))
    return paths


def owned_cli_override(home, value, prior_paths):
    if os.path.normcase(os.path.normpath(value)) in prior_paths:
        return True
    path = Path(value)
    root = directory(home)
    if sys.platform != 'win32' and path == root/'codex-cli':
        try:
            info = path.lstat()
            configured = settings(home)
            return bool(configured and stat.S_ISREG(info.st_mode) and info.st_uid == os.getuid()
                        and not info.st_mode & 0o077 and info.st_size <= RECORD_LIMIT
                        and _owned_shell(home, configured, path.read_text()))
        except (OSError, ValueError):
            return False
    if path.parent.parent != root/'gui' or path.name not in ('codex-launcher','codex-launcher.exe'):
        return False
    digest = path.parent.name
    if len(digest) != 64 or any(c not in '0123456789abcdef' for c in digest):
        return False
    try:
        if sys.platform == 'win32':
            from bridge.platforms.windows import local_service
            local_service.directory(path.parent)
            handle = local_service._open(path)
            try:
                local_service._check(handle, directory=False)
            finally:
                local_service._native().close(handle)
        else:
            for item in (path, path.parent):
                info = item.lstat()
                if stat.S_ISLNK(info.st_mode) or info.st_uid != os.getuid() or info.st_mode & 0o077:
                    return False
        return hashlib.sha256(path.read_bytes()).hexdigest() == digest
    except (OSError, ValueError):
        return False


def remove_owned_cli_overrides(text, owned):
    """Clear owned native-tool overrides before the App rebuilds its config."""
    import copy
    import re
    try:
        import tomllib
    except ImportError:
        from bridge.vendor import wsl_tomli as tomllib
    before = tomllib.loads(text)
    wanted = {name for name in ('node_repl','cua_repl')
              if isinstance((before.get('mcp_servers',{}).get(name) or {}).get('env'), dict)
              and isinstance(before['mcp_servers'][name]['env'].get('CODEX_CLI_PATH'), str)
              and owned(before['mcp_servers'][name]['env']['CODEX_CLI_PATH'])}
    if not wanted:
        return text
    section = None
    changed = set()
    result = []
    value_line = re.compile(r'''^(\s*CODEX_CLI_PATH\s*=\s*)("(?:[^"\\\r\n]|\\.)*"|'[^'\r\n]*')(\s*(?:#[^\r\n]*)?)(\r?\n?)$''')
    for line in text.splitlines(keepends=True):
        if line.lstrip().startswith('['):
            match = re.fullmatch(r'\s*\[\s*mcp_servers\.(node_repl|cua_repl)\.env\s*\]\s*(?:#.*)?', line.rstrip('\r\n'))
            section = match.group(1) if match else None
        if section in wanted:
            match = value_line.fullmatch(line)
            if match and tomllib.loads('value='+match.group(2))['value'] == before['mcp_servers'][section]['env']['CODEX_CLI_PATH']:
                line = re.match(r'\s*', match.group(1)).group()+match.group(3)+match.group(4)
                changed.add(section)
        result.append(line)
    if changed != wanted:
        raise ValueError('无法精确迁移原生工具的旧 CLI 配置，已保留原文件')
    updated = ''.join(result)
    expected = copy.deepcopy(before)
    for name in wanted:
        del expected['mcp_servers'][name]['env']['CODEX_CLI_PATH']
    if tomllib.loads(updated) != expected:
        raise ValueError('原生工具 CLI 配置迁移校验失败，已保留原文件')
    return updated


def takeover_state(home):
    path = directory(home)/'takeover.json'
    if not path.exists() and not path.is_symlink():
        return None
    value = _read(path)
    if (value.get('version') != VERSION or value.get('home') != str(Path(home).resolve())
            or type(value.get('enabled')) is not bool):
        raise ValueError('Codex 桌面接管状态无法核验')
    return value


def takeover_disabled(home):
    state = takeover_state(home)
    return state is not None and state['enabled'] is False


def _record_environment(home, platform, launcher):
    state = takeover_state(home)
    if state:
        state.pop('storeUpdateGeneration', None)
    if state is None or 'originalEnvironment' not in state:
        original = platform.capture_environment()
        previous = platform.get_environment()
        if previous and platform.owned_launcher(previous, directory(home)):
            original = None  # Legacy versions did not record an earlier value.
        state = {'version':VERSION, 'home':str(Path(home).resolve()), 'enabled':True,
                 'originalEnvironment':original}
    _write(directory(home)/'takeover.json', json.dumps({**state,'installedEnvironment':str(launcher)}))


def reconcile_store_runtime(home, target, *, cancelled=lambda: False):
    """Follow the registered Store package without touching a live writer."""
    entry, application = target.get('applicationUserModelId'), target.get('executable')
    if (sys.platform != 'win32' or cancelled() or not application or not entry
            or not target.get('dataDirectory') or Path(target['dataDirectory']) != Path(home)):
        return
    state = takeover_state(home)
    if (not state or not state['enabled'] or
            target.get('runtime') and 'storeUpdateGeneration' not in state):
        return
    from bridge.platforms.windows import codex_launch, discovery
    app = Path(application)
    if not app.is_file():
        return
    for candidate in discovery.runtime_candidates(app):
        if candidate != app and candidate.is_file():
            available = discovery.installed_runtime(candidate)
            if bool(available) != ('storeUpdateGeneration' in state):
                return  # Already registered, or still waiting for the native download.
            if cancelled() or codex_launch.application_user_model_id(app) != entry or cancelled():
                return
            if not available:
                prepare_store_update(home, entry)
            else:
                _resume_store_launch(home, entry, state)
            return


def _resume_store_launch(home, entry, state):
    """Re-arm only the verified dispatcher that yielded to the native App."""
    from bridge.platforms.windows import codex_launch
    with exclusive_lock(home, 'ordinary-launch'):
        if takeover_state(home) != state or not state['enabled'] or state.get('originalEnvironment') is not None:
            return
        expected = state.get('installedEnvironment')
        record = _read(directory(home)/'ordinary-launch.json')
        if (not expected or record.get('dispatcher') != expected or record.get('enabled') is False
                or record.get('home') != state['home'] or record.get('applicationUserModelId') != entry
                or not owned_cli_override(home, expected, ())):
            return
        value = settings(home)
        if not value or not owns_registration(value) or value.get('sandboxFamily') != entry.partition('!')[0]:
            return
        if record.get('command') != _windows_dispatch_command(home, value):
            _staged_windows_dispatch(home, value, record, record.get('launcher'))
        if codex_launch.capture_environment() is not None:
            return
        codex_launch.set_environment(expected)
        _record_environment(home, codex_launch, expected)


def prepare_store_update(home, entry):
    """Let the Store App populate its own runtime on its next ordinary launch.

    Only restore our exact user override. Do not disable sharing, mutate
    installation files, or stop/restart the App that owns the current writer.
    """
    if sys.platform != 'win32' or not entry or not directory(home).is_dir():
        return False
    from bridge.platforms.windows import codex_launch
    with exclusive_lock(home, 'ordinary-launch'):
        state = takeover_state(home)
        if not state or not state['enabled']:
            return False
        expected = state.get('installedEnvironment')
        if not expected or not codex_launch.owned_launcher(expected, directory(home)):
            return False
        record = _read(directory(home)/'ordinary-launch.json')
        if (record.get('applicationUserModelId') != entry or record.get('dispatcher') != expected
                or record.get('home') != state.get('home') or record.get('enabled') is False):
            return False
        active = directory(home)/'active.json'
        generation = _read(active).get('generation') if active.exists() else None
        if not codex_launch.restore_environment(expected, state.get('originalEnvironment')):
            return False
        _write(directory(home)/'takeover.json', json.dumps({**state,'storeUpdateGeneration':generation}))
        return True


def waiting_for_store_update(home, state):
    # Older gateways could hand off on opening the Store even if no upgrade
    # followed. Only recover this generation if the same registered App and
    # its own executable runtime are both still available.
    generation = (state or {}).get('storeUpdateGeneration')
    path = directory(home)/'active.json'
    if not generation or not path.exists() or _read(path).get('generation') != generation:
        return False
    from bridge.platforms.windows import codex_launch
    record = _read(directory(home)/'ordinary-launch.json')
    entry = record.get('applicationUserModelId')
    if (not entry or record.get('home') != state.get('home') or record.get('enabled') is False
            or record.get('dispatcher') != state.get('installedEnvironment')
            or codex_launch.application_user_model_id(record['application']) != entry):
        return True
    try:
        return Path(codex_launch.registered_cli(record)) != Path(record['cli'])
    except (OSError, ValueError):
        return True


def release_takeover(home):
    """Disable future takeover without stopping the App or its current writer."""
    if sys.platform not in ('darwin','win32'):
        raise ValueError('此系统尚未提供解除 Codex 桌面接管')
    if sys.platform == 'darwin':
        from bridge.platforms.macos import codex_launch as platform
    else:
        from bridge.platforms.windows import codex_launch as platform
    with initialization_lock(home), exclusive_lock(home,'ordinary-launch'):
        state = takeover_state(home) or {'version':VERSION,'home':str(Path(home).resolve())}
        # Publish the user's choice before external mutation. An interrupted
        # release must never allow another gateway/login job to reinstall it.
        state = {**state,'enabled':False}
        _write(directory(home)/'takeover.json', json.dumps(state))
        record_path = directory(home)/'ordinary-launch.json'
        if record_path.exists() or record_path.is_symlink():
            record = _read(record_path)
            _write(record_path,json.dumps({**record,'enabled':False}))
        previous = platform.get_environment()
        expected = state.get('installedEnvironment')
        if expected is None and previous and platform.owned_launcher(previous,directory(home)):
            expected = previous
        restored = bool(expected and platform.restore_environment(expected,state.get('originalEnvironment')))
        removed = platform.remove_login_environment(directory(home)) if sys.platform == 'darwin' else False
        return {'environmentRestored':restored,'environmentPreserved':bool(previous and not restored),
                'loginRemoved':removed}


def preparation(home):
    """Caller holds initialization_lock; all gateways share this write receipt."""
    path = directory(home) / 'preparation.json'
    if not path.exists() and not path.is_symlink():
        return None
    value = _read(path)
    if (not isinstance(value, dict) or value.get('version') != VERSION or value.get('home') != str(Path(home).resolve())
            or value.get('state') not in ('pending', 'complete') or not isinstance(value.get('requestId'), str)):
        raise ValueError('原生连接准备记录无法核验，请在账号管理中检查')
    return value


def record_preparation(home, request_id, *, complete=False, upgrade_from=None):
    root = private_directory(directory(home))
    _write(root / 'preparation.json', json.dumps({'version': VERSION, 'home': str(Path(home).resolve()),
        'requestId': request_id, 'state': 'complete' if complete else 'pending',
        **({'upgradeFrom': upgrade_from} if upgrade_from else {})}))


def configure(home, application, cli):
    """Called only after the lifecycle owner has verified idle and normal exit."""
    if sys.platform not in ('darwin', 'win32', 'linux'):
        raise ValueError('此系统尚未验证 Codex 共享接入')
    # GUI exit precedes the adapter's cooperative proxy/native shutdown.
    with exclusive_lock(home, 'runtime', timeout=35):
        _configure(home, application, cli)
        if takeover_disabled(home):
            _write(directory(home)/'takeover.json', json.dumps({'version':VERSION,
                'home':str(Path(home).resolve()),'enabled':True}))


def wait_stopped(home, *, timeout=35):
    """Wait only during an explicit lifecycle operation; never terminate a process."""
    if not directory(home).exists():
        return
    with exclusive_lock(home, 'runtime', timeout=timeout):
        active = directory(home) / 'active.json'
        if active.exists() or active.is_symlink():
            require_inactive(_read(active))


def _configure(home, application, cli):
    root = private_directory(directory(home))
    active = root / 'active.json'
    if active.exists():
        old = _read(active)
        require_inactive(old)
        active.unlink()
    value = {'version': VERSION, 'home': str(Path(home).resolve()),
             'application': os.path.normcase(str(Path(application).resolve())), 'cli': str(Path(cli).resolve())}
    if getattr(sys, 'frozen', False):
        # Bind the replaceable installation separately from its retained reader.
        # A later upgrade at this location must not retire the App-owned writer.
        value['gatewayExecutable'] = str(Path(sys.executable).resolve())
    if sys.platform == 'win32':
        value.update(launcher_settings(application))
        value['command'] = _runtime_command(home)
        value['launcher'] = value['command'][0]
        _write(root / 'settings.json', json.dumps(value))
        return
    launcher = root / 'codex-cli'
    value['command'] = _runtime_command(home)
    _write(launcher, _shell_launcher_script(home, value['cli'], command=value['command']), 0o700)
    _write(root / 'settings.json', json.dumps(value))


def _runtime_command(home):
    if not getattr(sys, 'frozen', False):
        return [sys.executable, str(project_root() / 'desktop.py')]
    from .desktop_runtime_bundle import install
    with exclusive_lock(home, 'gateway-bundle', timeout=35):
        root = private_directory(directory(home) / 'bundles')
        return [str(install(root, sys.executable, private_directory))]


def _windows_runtime_command(home, value):
    launcher = Path(value['launcher'])
    command = value.get('command')
    if command is not None:
        from .desktop_runtime_bundle import verify
        if command != [str(launcher)]:
            raise DesktopRuntimeOutdated('共享运行时启动参数已变化，请重新初始化 Codex 原生连接')
        verify(directory(home) / 'bundles', launcher, private_directory)
        return list(command)
    # Legacy registrations remain usable only while the original executable
    # still matches; reading them must not migrate an active App's runtime.
    if not launcher.is_file() or launcher.resolve() != Path(sys.executable).resolve():
        raise DesktopRuntimeOutdated('网关程序已变化，请重新初始化 Codex 原生连接')
    return [sys.executable] + ([] if getattr(sys, 'frozen', False) else [str(project_root() / 'desktop.py')])


def _windows_dispatch_command(home, value):
    return _windows_runtime_command(home, value) + [
        'codex-desktop-launch', '--configuration', str(directory(home)/'settings.json'), '--']


def _staged_windows_dispatch(home, value, record, executable):
    updated = {**value, 'command': [executable], 'launcher': executable}
    if (not executable or not value.get('gatewayExecutable') or
            Path(executable).name != Path(value['gatewayExecutable']).name or
            any(record.get(key) != value.get(key) for key in ('home', 'gatewayExecutable', 'sandboxFamily')) or
            record.get('launcher') != executable or record.get('command') != _windows_dispatch_command(home, updated)):
        raise DesktopRuntimeOutdated('普通启动接入组件不匹配')
    return updated


def _shell_launcher_script(home, cli, *, command=None):
    command = list(command) if command is not None else (
        [sys.executable] if getattr(sys, 'frozen', False) else
        [sys.executable, str(project_root() / 'desktop.py')])
    command += ['codex-desktop-runtime', '--configuration', str(directory(home) / 'settings.json'), '--']
    script = '#!/bin/sh\n'
    if sys.platform == 'linux':
        script += 'if [ ! -x '+shlex.quote(command[0])+' ]; then exec '+shlex.quote(cli)+' "$@"; fi\n'
    return script+'exec ' + shlex.join(command) + ' "$@"\n'


def _owned_shell(home, config, script):
    if script == _shell_launcher_script(home, config['cli'], command=config.get('command')):
        return True
    # A future launch may already point at a newer retained generation. Never
    # infer ownership just from the filename, directory or part of the script.
    if not config.get('gatewayExecutable') or not script.strip():
        return False
    parts = shlex.split(script.splitlines()[-1])
    if len(parts) < 2 or Path(parts[1]).name != Path(config['gatewayExecutable']).name:
        return False
    command = [parts[1]]
    if script != _shell_launcher_script(home, config['cli'], command=command):
        return False
    _peer_adapter({**config, 'command': command})
    return True


def owns_registration(config):
    """Only the installation that initialized this home may advance its launchers."""
    source = config.get('gatewayExecutable')
    if source is not None:
        return bool(isinstance(source, str) and source and getattr(sys, 'frozen', False) and
                    os.path.normcase(source) == os.path.normcase(str(Path(sys.executable).resolve())))
    # Older retained bundles did not record an installation. Their authority
    # extends only to an identical complete bundle.
    if isinstance(config.get('command'), list) and len(config['command']) == 1:
        try:
            require_gateway_image(config, {'image': str(Path(sys.executable).resolve())})
        except (OSError, ValueError):
            return False
    return True


def _next_launch(home, value, cancelled):
    """Stage only future launches. Active peer checks continue to use settings.json."""
    if not value.get('gatewayExecutable') or not value.get('command'):
        return value
    if (preparation(home) or {}).get('state') != 'complete':
        return value
    if sys.platform == 'win32':
        _windows_runtime_command(home, value)
    else:
        _peer_adapter(value)
    command = _runtime_command(home)
    if cancelled() or takeover_disabled(home) or settings(home) != value:
        raise DesktopRuntimeBusy('原生接入配置已变化，稍后自动重试')
    if sys.platform == 'win32':
        return {**value, 'command': command, 'launcher': command[0]}
    launcher = directory(home)/'codex-cli'
    if not owned_cli_override(home, str(launcher), set()):
        raise ValueError('已有其他 Codex 启动配置，保留原配置；当前连接不受影响')
    script = _shell_launcher_script(home, value['cli'], command=command)
    if launcher.read_text() != script:
        _write(launcher, script, 0o700)
    return {**value, 'command': command}


def _verified_running_adapter(value, record):
    # Older launchers could advance the running bundle without rewriting
    # settings.json. Verify the actual retained image, not a directory name.
    image = record['adapter']['image']
    if Path(image).name != Path(value['gatewayExecutable']).name:
        raise ValueError('原生接入进程与已登记网关不匹配')
    require_adapter_image({**value, 'command': [image]}, record['adapter'])


def update_target(home, value, ipc):
    """Bind a staged update to a verified running writer and its owning installation."""
    if (not value or not value.get('gatewayExecutable') or not owns_registration(value)
            or getattr(ipc, 'hosted', False) is not True):
        return None
    revision = getattr(ipc, 'component_revision', None)
    if type(revision) is not int or not 0 <= revision < HOST_REVISION:
        return None
    # The first configurable hosts predate the revision field. Their
    # negotiated capabilities already satisfy this generation's contract.
    if (HOST_REVISION == 1 and revision == 0 and getattr(ipc, 'composer_predictions', False) is True
            and getattr(ipc, 'prediction_options', False) is True):
        return None
    hosted = hosted_endpoint(home)
    if not hosted or hosted['generation'] != ipc.hosted_generation:
        raise ValueError('原生接入进程已变化，稍后自动重试')
    record = hosted['record']
    _verified_running_adapter(value, record)
    target, = _runtime_command(home)
    if (os.path.normcase(target) == os.path.normcase(record['adapter']['image'])
            or (preparation(home) or {}).get('state') != 'complete'):
        return None
    return (hosted['generation'], record['app'], target)


def upgraded(ipc, previous):
    revision = getattr(ipc, 'component_revision', None)
    return (getattr(ipc, 'hosted', False) is True and ipc.hosted_generation
            and ipc.hosted_generation != previous and type(revision) is int
            and revision >= HOST_REVISION and ipc.composer_predictions is True)


def check_update_target(home, value, target):
    generation, app, command = target
    hosted = hosted_endpoint(home)
    if (not hosted or hosted['generation'] != generation or hosted['record']['app'] != app
            or settings(home) != value or not owns_registration(value)
            or (preparation(home) or {}).get('state') != 'complete'
            or _runtime_command(home) != [command]):
        raise ValueError('原生接入组件已变化，尚未重启 Codex')
    _verified_running_adapter(value, hosted['record'])


def launched_generation(home, value, *, dispatch=None):
    """Validate the staged executable against its exact private launch entry."""
    if not getattr(sys, 'frozen', False) or not value.get('gatewayExecutable'):
        return value
    executable = str(Path(sys.executable).resolve())
    if value.get('command') == [executable]:
        return value
    if Path(executable).name != Path(value['gatewayExecutable']).name:
        raise DesktopRuntimeOutdated('共享接入程序名称不匹配')
    if dispatch is not None:
        updated = _staged_windows_dispatch(home, value, dispatch, executable)
    else:
        updated = {**value, 'command': [executable]}
        _peer_adapter(updated)
        launcher = directory(home)/'codex-cli'
        if (not owned_cli_override(home, str(launcher), set()) or
                launcher.read_text() != _shell_launcher_script(home, value['cli'], command=[executable])):
            raise DesktopRuntimeOutdated('普通启动接入组件不匹配')
    if settings(home) != value or takeover_disabled(home):
        raise DesktopRuntimeOutdated('共享接入配置已变化')
    return updated


def _peer_adapter(config):
    command = config.get('command')
    if command is not None and (not isinstance(command, list) or len(command) not in (1, 2)
                                or not all(isinstance(part, str) and part for part in command)):
        raise ValueError('原生接入启动命令无法核验')
    adapter = Path(command[0] if command else config.get('launcher') or sys.executable)
    if command is not None and len(command) == 1:
        from .desktop_runtime_bundle import verify
        verify(directory(config['home']) / 'bundles', adapter, private_directory)
    return adapter


def require_adapter_image(config, peer):
    """Shared retained-role proof; native transport additionally checks PID/birth."""
    adapter = _peer_adapter(config)
    if os.path.normcase(peer['image']) != os.path.normcase(str(adapter.resolve())):
        raise ValueError('原生接入进程与登记的运行时副本不匹配')


def require_gateway_image(config, peer):
    """Allow the registered installation or an identical complete generation."""
    adapter = _peer_adapter(config)
    image = Path(peer['image'])
    if (not image.is_file() or image.is_symlink() or
            os.path.normcase(str(image.resolve())) != os.path.normcase(str(image))):
        raise ValueError('网关进程程序路径已变化')
    command = config.get('command')
    if command is None or len(command) != 1:
        if os.path.normcase(str(image)) != os.path.normcase(str(adapter.resolve())):
            raise ValueError('网关进程与原生接入来源不匹配')
        return
    source = config.get('gatewayExecutable')
    if source and os.path.normcase(str(image)) == os.path.normcase(source):
        return  # Exact installation authority survives an in-place upgrade.
    # Legacy records have no installation authority. Prove all dependencies,
    # without migrating settings or copying a new bundle during a read.
    from .desktop_runtime_bundle import require_matching_bundle
    require_matching_bundle(adapter, image)


def launcher_settings(application):
    """Check Windows launch prerequisites before quitting the original App."""
    if sys.platform == 'linux':
        from bridge.platforms.linux.codex_launch import supported
        if not supported(application):
            raise ValueError('此 Linux Codex 安装布局尚未核验原生初始化，请继续使用原有接入')
        return {}
    if sys.platform == 'darwin':
        from bridge.platforms.macos.codex_supervisor import node_runtime
        node_runtime(application)
        return {}
    if sys.platform != 'win32':
        return {}
    if not getattr(sys, 'frozen', False):
        raise ValueError('请使用已编译的网关 App 初始化 Windows 原生连接')
    from bridge.platforms.windows.discovery_ext import application_user_model_id, application_execution_alias
    identity = application_user_model_id(application)
    packaged = any((parent / 'AppxManifest.xml').is_file() for parent in Path(application).parents)
    if packaged and not identity:
        raise ValueError('无法核验 Codex 安装包身份；尚未改变原生连接设置')
    if packaged and application_execution_alias(application) is None:
        raise ValueError('无法核验 Codex 应用启动别名；尚未改变原生连接设置')
    return {'launcher': str(Path(sys.executable).resolve()), 'sandboxFamily': identity.split('!')[0]}


def validate_runtime(cli):
    """Read native capabilities before any App exit; no model or daemon starts."""
    if not cli:
        raise ValueError('未找到可用的 Codex 运行时，请先从原 App 完成更新')
    # Windows owns the native stdio stream, including the legacy metadata
    # adapter. Only the POSIX fallback uses a Unix socket and app-server proxy.
    checks = ((['app-server', '--help'], ('stdio://', '--stdio')),) if sys.platform == 'win32' else (
        (['app-server', '--help'], ('unix://',)), (['app-server', 'proxy', '--help'], ('--sock',)))
    try:
        for arguments, required in checks:
            options = {'creationflags': subprocess.CREATE_NO_WINDOW} if sys.platform == 'win32' else {}
            result = subprocess.run([str(cli), *arguments], stdin=subprocess.DEVNULL,
                                    stdout=subprocess.PIPE, stderr=subprocess.PIPE,
                                    encoding='utf-8', errors='replace', timeout=10, check=True, **options)
            if not any(token in result.stdout for token in required):
                raise ValueError('此 Codex 版本不支持共享接入，请先更新原 App')
    except PermissionError as exc:
        raise ValueError('系统拒绝执行 Codex 运行时，请先从原 App 完成更新') from exc
    except FileNotFoundError as exc:
        raise ValueError('未找到可用的 Codex 运行时，请先从原 App 完成更新') from exc
    except subprocess.TimeoutExpired as exc:
        raise ValueError('Codex 共享接入能力核验超时，原 App 保持不变') from exc
    except (OSError, subprocess.SubprocessError) as exc:
        raise ValueError('无法核验 Codex 共享接入能力，原 App 保持不变') from exc


def launch_environment(home, application):
    if takeover_disabled(home):
        return {}
    value = settings(home) if sys.platform in ('darwin', 'win32', 'linux') else None
    if value is None:
        return {}
    if value['application'] != os.path.normcase(str(Path(application).resolve())):
        raise DesktopRuntimeOutdated('Codex 程序已变化，请重新初始化共享接入')
    if sys.platform == 'win32':
        from bridge.platforms.windows.codex_launch import install
        if not owns_registration(value):
            return {}
        if not value.get('gatewayExecutable'):
            _windows_runtime_command(home, value)
        with exclusive_lock(home, 'ordinary-launch'):
            if takeover_disabled(home):
                return {}
            if getattr(sys, 'frozen', False) and Path(sys.executable).is_file():
                value = _next_launch(home, value, lambda: False)
            command = _windows_dispatch_command(home, value)
            launcher = install(directory(home), value, ordinary_launch_helper(), command, register_environment=False)
        return {'CODEX_CLI_PATH': str(launcher),
                'CODEX_APP_SERVER_WS_URL': '', 'CODEX_APP_SERVER_FORCE_CLI': '0'}
    launcher = directory(home) / 'codex-cli'
    info = launcher.lstat()
    if not stat.S_ISREG(info.st_mode) or info.st_uid != os.getuid() or info.st_mode & 0o077:
        raise ValueError('共享接入启动器身份无法确认')
    return {'CODEX_CLI_PATH': str(launcher), 'CODEX_APP_SERVER_WS_URL': '',
            'CODEX_APP_SERVER_FORCE_CLI': '0'}


def ordinary_launch_helper():
    root = project_root()
    if not getattr(sys, 'frozen', False):
        root = root / 'dist'
    return root / 'client-helpers' / ('codex-launcher.exe' if sys.platform == 'win32' else 'codex-launcher')


def enable_ordinary_launch(home, application, *, cancelled=lambda: False):
    """Prepare normal GUI opening without changing the App or restarting it."""
    if cancelled() or takeover_disabled(home):
        return False
    if sys.platform not in ('darwin', 'linux', 'win32'):
        return False
    value = settings(home)
    if value is None or not owns_registration(value):
        return False
    if value['application'] != os.path.normcase(str(Path(application).resolve())):
        raise DesktopRuntimeOutdated('Codex 程序已变化，请重新初始化共享接入')
    if sys.platform == 'win32':
        from bridge.platforms.windows import codex_launch
        with exclusive_lock(home, 'ordinary-launch'):
            if takeover_disabled(home):
                return False
            if waiting_for_store_update(home, takeover_state(home)):
                return False
            for previous in (codex_launch.get_environment(), os.environ.get(codex_launch.KEY)):
                if previous and not codex_launch.owned_launcher(previous,directory(home)):
                    raise ValueError('已有其他 Codex 启动配置，保留原配置；当前连接不受影响')
            value = _next_launch(home, value, cancelled)
            command = _windows_dispatch_command(home, value)
            # Capture the original registry value/type before first install.
            launcher = codex_launch.install(directory(home), value, ordinary_launch_helper(), command,
                                            register_environment=False)
            _record_environment(home,codex_launch,launcher)
            codex_launch.set_environment(launcher)
        return True
    if sys.platform == 'linux':
        from bridge.platforms.linux.codex_launch import install
        with exclusive_lock(home, 'ordinary-launch'):
            _next_launch(home, value, cancelled)
            install(application, home, directory(home)/'codex-cli')
        return True
    from bridge.platforms.macos import codex_launch
    root = private_directory(directory(home))
    helper = ordinary_launch_helper()
    if not helper.is_file():
        raise ValueError('普通启动接入组件尚未编译')
    with exclusive_lock(home, 'ordinary-launch'):
        if takeover_disabled(home):
            return False
        previous = codex_launch.get_environment()
        if cancelled():
            return False
        gui = private_directory(root / 'gui')
        if previous and not (Path(previous).parent.parent == gui and Path(previous).name == 'codex-launcher'):
            raise ValueError('已有其他 Codex 启动配置，保留原配置；当前连接不受影响')
        digest = hashlib.sha256(helper.read_bytes()).hexdigest()
        generation = private_directory(gui / digest)
        launcher = generation / 'codex-launcher'
        if launcher.is_symlink():
            raise ValueError('普通启动接入组件身份已变化')
        if not launcher.exists():
            shutil.copyfile(helper, launcher, follow_symlinks=False)
            launcher.chmod(0o700)
        elif launcher.is_symlink() or hashlib.sha256(launcher.read_bytes()).hexdigest() != digest:
            raise ValueError('普通启动接入组件身份已变化')
        value = _next_launch(home, value, cancelled)
        command = list(value.get('command') or _runtime_command(home))
        command += ['codex-desktop-runtime', '--configuration', str(root / 'settings.json'), '--']
        record = {**value, 'command': command, 'launcher': str(launcher)}
        target = root / 'ordinary-launch.json'
        if cancelled():
            return False
        if not target.exists() or _read(target) != record:
            _write(target, json.dumps(record))
        _record_environment(home,codex_launch,launcher)
        # Retire the old loaded job before the final environment write. An old
        # pre-lock dispatcher may otherwise put its generation back mid-update.
        codex_launch.install_login_environment(launcher)
        current = codex_launch.get_environment()
        if current and not codex_launch.owned_launcher(current, root):
            raise ValueError('已有其他 Codex 启动配置，保留原配置；当前连接不受影响')
        if current != str(launcher):
            codex_launch.set_environment(launcher)
        return True


def ordinary_launch_status(home):
    """A saved receipt is diagnostic history, never current readiness."""
    path = directory(home) / 'ordinary-launch-status.json'
    if not path.exists() and not path.is_symlink():
        return {'state': 'unchecked'}
    value = _read(path)
    if (not isinstance(value, dict) or value.get('version') != VERSION or
            value.get('home') != str(Path(home).resolve()) or
            type(value.get('checkedAt')) not in (int, float) or
            value.get('state') not in ('ready', 'failed') or
            value.get('lastError') is not None and not isinstance(value['lastError'], str)):
        raise ValueError('普通启动登记记录无法核验')
    return {'state': 'unchecked', 'lastCheckedAt': value.get('checkedAt'),
            'lastError': value.get('lastError')}


def current_launch_status(home):
    """Read actual App-owned attachment evidence, independently of registration."""
    try:
        if takeover_disabled(home):
            return {'state': 'disabled'}
        value = settings(home)
        if value is None:
            return {'state': 'unconfigured'}
        active = directory(home) / 'active.json'
        if not active.exists() and not active.is_symlink():
            return {'state': 'not-loaded'}
        record = _read(active)
        if (record.get('version') != VERSION or record.get('home') != value['home'] or
                record.get('cli') != value['cli'] or record['app']['image'] != value['application']):
            raise ValueError('Shared attachment configuration changed')
        if record.get('ready') is not True:
            for kind in ('app', 'host', 'adapter'):
                if kind in record and process_identity(record[kind]['pid']) != record[kind]:
                    raise ValueError('Starting attachment process changed')
            return {'state': 'starting'}
        verify_record(record)
        endpoint = socket_path(home, record['generation'])
        if record.get('socket') != str(endpoint):
            raise ValueError('Shared attachment endpoint changed')
        identity = verified_socket(endpoint)
        if _read(active) != record or verified_socket(endpoint) != identity:
            raise ValueError('Shared attachment changed during verification')
        return {'state': 'loaded', 'appPid': record['app']['pid'],
                'adapterPid': record['adapter']['pid'], 'runtimePid': record['runtime']['pid']}
    except (OSError, ValueError, KeyError, TypeError, AttributeError):
        # No endpoint token, command arguments, chat data or process environment.
        return {'state': 'unavailable'}


def record_ordinary_launch_status(home, *, ready=False, error=None):
    """Keep the last failure across gateway restarts, without saving credentials."""
    root = private_directory(directory(home))
    path = root / 'ordinary-launch-status.json'
    previous = ordinary_launch_status(home)
    result = {'state': 'ready' if ready else 'failed', 'checkedAt': time.time(),
              'error': error, 'lastError': error or previous.get('lastError')}
    value = {'version': VERSION, 'home': str(Path(home).resolve()), **result}
    # A status receipt is cheap, but stable maintenance need not write every 30s.
    old = _read(path) if path.exists() else {}
    if (any(old.get(key) != value[key] for key in ('state', 'error', 'lastError')) or
            result['checkedAt'] - old.get('checkedAt', 0) >= 300):
        _write(path, json.dumps(value))
    return result


def repair_ordinary_launch(home, application, cli, *, cancelled=lambda: False):
    """Repair only a completed registration, independently of live tasks.

    This never configures a runtime or completes/replays an initialization.
    The caller's existing maintenance loop supplies the retry cadence.
    """
    if sys.platform not in ('darwin', 'linux', 'win32') or cancelled():
        return None
    configured = directory(home) / 'settings.json'
    if not configured.exists() and not configured.is_symlink():
        return None
    with initialization_lock(home):
        if cancelled():
            return None
        try:
            if takeover_disabled(home):
                return None
            value, receipt = settings(home), preparation(home)
            if value is None or receipt is None or receipt['state'] != 'complete' or not owns_registration(value):
                return None
            if (value['application'] != os.path.normcase(str(Path(application).resolve())) or
                    value['cli'] != str(Path(cli).resolve())):
                raise DesktopRuntimeOutdated('Codex 程序已变化，普通启动登记尚未更新')
            ready = enable_ordinary_launch(home, application, cancelled=cancelled)
            if cancelled():
                return None
            return record_ordinary_launch_status(home, ready=ready,
                error=None if ready else '普通启动自动接入尚未登记')
        except (OSError, ValueError, TypeError, KeyError, subprocess.SubprocessError) as exc:
            return record_ordinary_launch_status(home, error=str(exc))


def process_identity(pid):
    # Keep the protocol independent of the platform identity implementation.
    if sys.platform == 'win32':
        from bridge.platforms.windows.zcode_pipe import _identity
        return _identity(pid, parent=True)
    if sys.platform == 'linux':
        from bridge.platforms.linux.codex_runtime import identity
        return identity(pid)
    from bridge.platforms.macos.force_exit import Native
    value = Native().identity(pid)
    if value['uid'] != os.getuid() or value['ruid'] != os.getuid() or value['zombie']:
        raise ValueError('共享运行时进程身份无法确认')
    return {key: (list(item) if isinstance(item, tuple) else item) for key, item in value.items()}


def spawn_native(config, arguments, **options):
    if sys.platform == 'darwin':
        from bridge.platforms.macos.codex_supervisor import spawn
        script = project_root()/'bridge/platforms/macos/codex-supervisor.cjs'
        return spawn(config['application'], config['cli'], arguments, script, **options)
    return subprocess.Popen([config['cli'], *arguments], **options)


def bind_supervisor(record, child):
    if getattr(child, 'supervisor_pid', None) is not None:
        identity = process_identity(child.supervisor_pid)
        from bridge.platforms.macos.codex_supervisor import node_runtime
        if identity['parent'] != record['adapter']['pid'] or identity['image'] != node_runtime(record['app']['image']):
            raise ValueError('原生监督进程身份已变化')
        record['supervisor'] = identity


def desktop_owner(parent, application):
    """Bind either the original App or its bundled utility host to that App."""
    if parent['image'] == application:
        if sys.platform not in ('win32', 'linux'):
            return parent, None
        try:
            ancestor = process_identity(parent['parent'])
        except (OSError, ValueError):
            return parent, None  # A verified main App need not retain its launcher.
        if ancestor['image'] != application:
            return parent, None
        if process_identity(parent['pid']) != parent:
            raise ValueError('Desktop host generation changed')
        return ancestor, parent
    if sys.platform != 'darwin':
        raise ValueError('Desktop runtime parent is not the selected App')
    frameworks = Path(application).parent.parent / 'Frameworks'
    if frameworks not in Path(parent['image']).parents:
        raise ValueError('Desktop runtime host is outside the selected App')
    app = process_identity(parent['parent'])
    if app['image'] != application or process_identity(parent['pid']) != parent:
        raise ValueError('Desktop runtime host owner changed')
    return app, parent


def verify_record(record):
    """Recheck every process generation, including the optional utility host."""
    parent = record.get('host', record['app'])
    dispatcher = record.get('dispatcher')
    if dispatcher is not None and (sys.platform != 'win32' or dispatcher['parent'] != parent['pid']):
        raise ValueError('Shared runtime dispatcher ancestry changed')
    supervisor = record.get('supervisor')
    if supervisor is not None and (sys.platform != 'darwin' or
            supervisor['parent'] != record['adapter']['pid']):
        raise ValueError('Shared runtime supervisor ancestry changed')
    if (record['adapter']['parent'] != (dispatcher or parent)['pid'] or
            record['runtime']['parent'] != (supervisor or record['adapter'])['pid']):
        raise ValueError('Shared runtime process ancestry changed')
    if 'host' in record and desktop_owner(record['host'], record['app']['image']) != (record['app'], record['host']):
        raise ValueError('Shared runtime host changed')
    for kind in ('app', 'host', 'dispatcher', 'adapter', 'supervisor', 'runtime'):
        if kind in record and process_identity(record[kind]['pid']) != record[kind]:
            raise ValueError('Shared runtime generation changed')


def runtime_alive(identity):
    if sys.platform == 'win32':
        from bridge.platforms.windows.codex_daemon_env import recorded_process_absent
        # A terminated Windows process can retain a PID/handle while image
        # queries already fail. The recorded birth and wait state prove exit.
        if recorded_process_absent(identity['pid'], {'processStartTime': str(identity['created'])}):
            return False
    try:
        current = process_identity(identity['pid'])
    except ProcessLookupError:
        return False
    # If an adapter exits before native shutdown completes, macOS reparents the
    # child. A changed parent alone never permits starting a second writer.
    keys = ('pid', 'created', 'session', 'image') if sys.platform == 'win32' else ('pid', 'birth', 'started', 'image', 'uid', 'ruid')
    return all(current[key] == identity[key] for key in keys)


def require_inactive(record):
    """A failed launch is not permission to create an untracked second writer."""
    identity = record.get('runtime')
    if not identity:
        if sys.platform == 'win32':
            from bridge.platforms.windows.codex_launch import abandoned_reservation
            if abandoned_reservation(record):
                return
        raise ValueError('原共享运行时启动结果待核对，请在电脑端检查；不会重复启动')
    if record.get('ready') is True or sys.platform == 'win32':
        alive = runtime_alive(identity)
    else:
        try:
            current = process_identity(identity['pid'])
        except ProcessLookupError:
            alive = False
        else:
            # A native shell launcher may exec its bundled binary before the
            # handshake; the process generation remains the same across exec.
            alive = (current['birth'][0] == identity['birth'][0] and
                     all(current[key] == identity[key]
                         for key in ('pid', 'started', 'uid', 'ruid')))
    if alive:
        raise ValueError('原共享运行时尚未退出，请稍后重新检查')


def connect(home, cli):
    """None means never configured; configured but unavailable must fail closed."""
    try:
        if takeover_disabled(home):
            return None
        value = settings(home) if sys.platform in ('darwin', 'win32', 'linux') else None
        if value is None:
            return None
        record = _read(directory(home) / 'active.json')
        if (record.get('version') != VERSION or record.get('ready') is not True or
                record.get('home') != value['home'] or
                record.get('cli') != value['cli'] or value['cli'] != str(Path(cli).resolve()) or
                record['app']['image'] != value['application'] or
                record['adapter']['parent'] != record.get('dispatcher', record.get('host', record['app']))['pid'] or
                record['runtime']['parent'] != record.get('supervisor', record['adapter'])['pid']):
            raise ValueError('Shared runtime owner mismatch')
        verify_record(record)
        if record.get('transport') == 'desktop-stdio':
            from bridge.clients.codex.desktop_host import MetadataClient
            client = MetadataClient(home)
            client.connect()
            return client
        if sys.platform == 'win32':
            from bridge.clients.codex.desktop_runtime_windows import MetadataClient
            client = MetadataClient(directory(home), record)
            client.connect()
            return client
        expected = socket_path(home, record['generation'])
        if record['socket'] != str(expected):
            raise ValueError('Shared runtime socket mismatch')
        endpoint_identity = verified_socket(expected)
        client = CodexAppServer(expected, cli=value['cli'])
        try:
            result = client.connect()
            if Path(result['codexHome']).resolve() != Path(home).resolve():
                raise ValueError('Shared runtime configuration changed')
            for kind in ('app', 'adapter', 'runtime'):
                if process_identity(record[kind]['pid']) != record[kind]:
                    raise ValueError('Shared runtime generation changed during handshake')
            if verified_socket(expected) != endpoint_identity:
                raise ValueError('Shared runtime socket changed during handshake')
            return client
        except Exception:
            client.close()
            raise
    except (OSError, KeyError, TypeError, ValueError, AppServerUnavailable) as exc:
        raise AppServerUnavailable('Codex 原生共享连接尚未就绪，可在账号管理中查看自动准备状态；不会另起运行时重试写入') from exc


def launcher_absent(home, app):
    """Confirm the audited App is still running and no shared writer can own it."""
    if (takeover_disabled(home) or (settings(home) or {}).get('application') != app['image']
            or process_identity(app['pid']) != app):
        return False
    active = directory(home) / 'active.json'
    if active.exists() or active.is_symlink():
        # A forced external exit can leave a record behind. A bad handshake
        # does not prove absence: require positive evidence of the old exit.
        old = _read(active)
        if (old.get('home') != str(Path(home).resolve()) or old.get('version') != VERSION
                or not old.get('runtime') or old.get('app') == app):
            return False
        require_inactive(old)
        if _read(active) != old:
            return False
    return process_identity(app['pid']) == app


def hosted_endpoint(home):
    """An authenticated, live hosted record selects the new control transport."""
    if takeover_disabled(home):
        return None
    return _retained_endpoint(home)


def restore_live_takeover(home, app, cli):
    """Explicit initialization only, under initialization_lock. Never replace a live writer."""
    from bridge.clients.codex.ipc import DesktopIPC, IPCError

    state = takeover_state(home)
    if not state or state['enabled']:
        return False
    config = settings(home)
    if not config or not (directory(home) / 'active.json').exists():
        return False
    error = '原生连接已变化，请核对电脑上的 Codex；当前任务未受影响'
    enabled = {'version': VERSION, 'home': str(Path(home).resolve()), 'enabled': True}
    path = directory(home)/'takeover.json'
    armed = False
    try:
        record = _read(directory(home) / 'active.json')
        if record.get('app') != app:
            # A stale receipt from an earlier App can only fall through to
            # normal initialization once the old writer is proven gone.
            require_inactive(record)
            return False
        retained = _retained_endpoint(home)
        if not retained:
            return False
        if (retained['record']['app'] != app or config['cli'] != str(Path(cli).resolve()) or
                config['application'] != app['image']):
            raise ValueError(error)
        def arm():
            # Existing adapters reject even initialize while disabled. Only arm
            # following peer verification, under the shared initialization lock.
            nonlocal armed
            if (takeover_state(home) != state or settings(home) != config or
                    _retained_endpoint(home) != retained):
                raise ValueError(error)
            _write(path, json.dumps(enabled))
            armed = True

        DesktopIPC.probe_retained(home, retained, arm)
        if (not armed or takeover_state(home) != enabled or settings(home) != config or
                _retained_endpoint(home) != retained):
            raise ValueError(error)
        armed = False
    except (OSError, IPCError, KeyError, TypeError, ValueError) as exc:
        raise ValueError(error) from exc
    finally:
        if armed and takeover_state(home) == enabled:
            _write(path, json.dumps(state))
    return True


def _retained_endpoint(home):
    value = settings(home) if sys.platform in ('darwin', 'win32', 'linux') else None
    if value is None:
        return None
    active = directory(home) / 'active.json'
    if not active.exists():
        return None
    record = _read(active)
    if record.get('transport') != 'desktop-stdio':
        return None
    if (record.get('version') != VERSION or record.get('ready') is not True or
            record.get('home') != value['home'] or record.get('cli') != value['cli'] or
            record['app']['image'] != value['application']):
        raise ValueError('原生桌面接入记录尚未就绪或归属已变化')
    verify_record(record)
    expected = (r'\\.\pipe\cmb-codex-desktop-' + record['generation'] if sys.platform == 'win32'
                else str(socket_path(home, record['generation'])))
    if record.get('socket') != expected or not isinstance(record.get('controlToken'), str) or len(record['controlToken']) != 64:
        raise ValueError('原生桌面接入端点身份不匹配')
    identity = verified_socket(expected) if sys.platform != 'win32' else None
    return {'path': expected, 'generation': record['generation'], 'controlToken': record['controlToken'],
            'record': record, 'identity': identity}


def verify_hosted_peer(stream, hosted):
    """Bind a Windows pipe to the recorded adapter before sending its secret."""
    if sys.platform != 'win32':
        return  # POSIX already verifies the private socket and its inode.
    from bridge.platforms.windows import local_service
    record = hosted['record']
    value = settings(record['home'])
    if value is None:
        raise ValueError('原生接入配置已变化')
    local_service.require_peer(stream, server=False, expected=record['adapter'],
        verify_image=lambda peer: require_adapter_image(value, peer))


def server_arguments(arguments, socket_path):
    """Select only the Desktop stdio server, preserving every native override."""
    args = list(arguments)
    try:
        i = args.index('app-server')
    except ValueError:
        return None
    # Keep global feature/config additions before the unchanged subcommand.
    # One-shot native invocations never consume a Desktop initialize message.
    if any(token in ('--help', '-h', '--version', '-V') for token in args[:i]):
        return None
    result = args[:i + 1]
    i += 1
    auxiliary_position = True
    while i < len(args):
        token = args[i]
        if token in ('-c', '--config') and i + 1 < len(args):
            result.extend(args[i:i + 2]); i += 2
        elif token.startswith('--config=') or token == '--analytics-default-enabled':
            result.append(token); i += 1
        elif token in ('--plugin-mcp-launch-cwd', '--mcp-launch-cwd'):
            if i + 3 >= len(args):
                return None
            result.extend(args[i:i + 4]); i += 4
        elif token == '--stdio':
            i += 1
        elif token == '--listen' and i + 1 < len(args) and args[i + 1] == 'stdio://':
            i += 2
        elif token == '--listen=stdio://':
            i += 1
        elif (token == '--listen' or token.startswith('--listen=') or
              token in ('--print-startup-config', '--startup-oauth', '--startup-sign-out',
                        '--help', '-h', '--version', '-V') or
              auxiliary_position and token in ('proxy', 'daemon', 'generate-ts', 'generate-json-schema')):
            # Startup actions finish without initialize, even while App stdin
            # stays open. Match actions, not metadata such as --startup-client-info.
            return None  # Auxiliary commands and explicit other transports stay native.
        else:
            # Feature additions may add startup flags while keeping the same
            # stdio/initialize contract. Preserve them for the native parser;
            # the App's primary initialize and owner proof still gate sharing.
            # A value after an unknown flag may itself spell "proxy"/"daemon".
            auxiliary_position = False
            result.append(token); i += 1
    return [*result, '--listen', 'unix://' + str(socket_path)]
