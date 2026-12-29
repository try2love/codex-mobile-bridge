"""Windows user, Squirrel and Store installation paths."""
from functools import lru_cache
import hashlib
import os
import re
import stat
from pathlib import Path
from .discovery_ext import (registered_candidates, windows_installations, launch_windows_desktop,
                            package_registration_fingerprint)


def local_application_path(path):
    """Reject device namespaces, alternate streams and mapped network drives."""
    import ctypes
    if not re.fullmatch('[A-Za-z]:', path.drive) or ':' in str(path)[2:]:
        return False
    drive_type = ctypes.WinDLL('kernel32').GetDriveTypeW
    drive_type.argtypes = [ctypes.c_wchar_p]
    drive_type.restype = ctypes.c_uint
    return drive_type(path.anchor) in (2, 3)  # DRIVE_REMOVABLE, DRIVE_FIXED


def desktop_application(path, provider):
    from .discovery_ext import PRODUCT_NAMES, application_user_model_id
    from .executable import product_version
    if path.name.casefold() not in {name.casefold()+'.exe' for name in PRODUCT_NAMES[provider]}:
        return False
    # The CLI and Store launcher can have the same basename as the GUI.
    if not any(member.is_file() and member.resolve(strict=True).is_relative_to(path.parent)
               for member in (path.parent/'resources/app.asar', path.parent/'resources/app/package.json')):
        return False
    if any((root/'AppxManifest.xml').is_file() for root in path.parents) and not application_user_model_id(path):
        return False
    return bool(product_version(path))


def _version_key(path):
    return tuple(int(part) if part.isdigit() else part.casefold()
                 for part in re.split(r'(\d+)', path.name))


def candidates(provider, app_names, home, env):
    local = Path(env.get('LOCALAPPDATA') or home/'AppData/Local')
    roots = [local/'Programs', local]
    roots += [Path(env[key]) for key in ('ProgramFiles', 'ProgramFiles(x86)') if env.get(key)]
    roots += [Path(env['ProgramFiles'])/'WindowsApps'] if env.get('ProgramFiles') else []
    for root in roots:
        for name in app_names:
            folder = root/name
            yield folder/(name+'.exe')
            if provider == 'deepseek':
                yield folder/'DeepSeek Harness.exe'
            if provider == 'claude':
                yield folder/'claude.exe'
            try:
                # Squirrel keeps the current executable in a versioned directory.
                for version in sorted(folder.glob('app-*'), key=_version_key, reverse=True):
                    yield version/(name+'.exe')
            except OSError:
                continue
    if provider == 'codex':
        # The Store installation has a separate CLI; never select that as the GUI.
        root = Path(env.get('ProgramFiles') or 'C:/Program Files')/'WindowsApps'
        try:
            for folder in sorted(root.glob('OpenAI.Codex_*'), key=_version_key, reverse=True):
                yield folder/'app/ChatGPT.exe'
                yield folder/'app/Codex.exe'
        except OSError:
            pass


def codex_candidates(runtime):
    if is_cached_runtime(runtime):
        # The download directory is not an installation. Bind a cache hit to
        # the GUI that shipped these bytes, never a nearby namesake.
        rows = list(registered_candidates('codex', windows_installations()))
        registered = {row.get('packageFamilyName') for row in rows if row.get('applicationUserModelId')}
        matches = set()
        for row in rows:
            if row.get('packageFamilyName') in registered and not row.get('applicationUserModelId'):
                continue  # Store shims can live next to the registered GUI.
            app = Path(row['executable'])
            if app.is_file() and any(p != app and p.is_file() and matching_runtime(p, selected=runtime)
                                     for p in runtime_candidates(app)):
                matches.add(app.resolve())
        if len(matches) == 1:
            yield matches.pop()
        return
    for parent in list(runtime.parents)[:4]:
        yield parent/'ChatGPT.exe'
    for parent in list(runtime.parents)[:4]:
        yield parent/'Codex.exe'


def runtime_candidates(executable):
    for folder in (executable.parent/'resources', executable.parent):
        for name in ('codex.exe', 'codex-cli/bin/codex.exe'):
            yield folder/name


def can_execute(path):
    """Check FILE_EXECUTE without running a program. Windows X_OK tests existence."""
    if os.name != 'nt':
        return Path(path).is_file()  # Cross-platform inventory fixtures.
    import ctypes
    from ctypes import wintypes
    api = ctypes.WinDLL('kernel32', use_last_error=True)
    api.CreateFileW.argtypes = [wintypes.LPCWSTR, wintypes.DWORD, wintypes.DWORD, ctypes.c_void_p,
                               wintypes.DWORD, wintypes.DWORD, wintypes.HANDLE]
    api.CreateFileW.restype = wintypes.HANDLE
    api.CloseHandle.argtypes = [wintypes.HANDLE]
    handle = api.CreateFileW(str(path), 0x20, 7, None, 3, 0, None)
    if handle == ctypes.c_void_p(-1).value:
        return False
    api.CloseHandle(handle)
    return True


def _stamp(path):
    info = path.lstat()
    if not stat.S_ISREG(info.st_mode) or getattr(info, 'st_file_attributes', 0) & stat.FILE_ATTRIBUTE_REPARSE_POINT:
        raise ValueError('Codex 运行时文件身份已变化')
    return info.st_size, info.st_dev, info.st_ino, info.st_mtime_ns, info.st_ctime_ns


@lru_cache(maxsize=64)
def _digest(path, stamp):
    digest = hashlib.sha256()
    with path.open('rb') as stream:
        for block in iter(lambda: stream.read(1024 * 1024), b''):
            digest.update(block)
    if _stamp(path) != stamp:
        raise ValueError('Codex 运行时文件身份已变化')
    return digest.digest()


RUNTIME_COMPANIONS = ('codex-code-mode-host.exe', 'codex-windows-sandbox-setup.exe', 'codex-command-runner.exe')


def matching_runtime(source, *, env=None, selected=None):
    """An installed but protected package can have a native, executable mirror.

    Timestamps alone cannot bind a download to this installation. Compare the
    CLI and the companion programs shipped with it, including after an update.
    """
    companions = {n for n in RUNTIME_COMPANIONS if source.with_name(n).is_file()}
    for path in ([selected] if selected else cached_runtime_candidates(env=env)):
        try:
            if (not is_cached_runtime(path, env=env) or path.resolve(strict=True) != path.absolute()
                    or not can_execute(path)):
                continue
            if companions != {n for n in RUNTIME_COMPANIONS if path.with_name(n).exists()}:
                continue
            pairs = [(source.with_name(n), path.with_name(n)) for n in sorted(companions)] + [(source, path)]
            stamps = {p: _stamp(p) for pair in pairs for p in pair}
            if (all(stamps[a][0] == stamps[b][0] for a, b in pairs)
                    and all(_digest(a, stamps[a]) == _digest(b, stamps[b]) for a, b in pairs)
                    and all(_stamp(p) == stamp for p, stamp in stamps.items())):
                return path
        except (OSError, ValueError, RuntimeError):
            continue
    return None


def installed_runtime(path, *, env=None):
    if not path.is_file():
        return None
    return path if can_execute(path) else matching_runtime(path, env=env)


def runtime_cache_root(env=None):
    env=os.environ if env is None else env
    local=Path(env.get('LOCALAPPDATA', str(Path.home()/'AppData/Local')))
    return local/'OpenAI/Codex/bin'


def is_cached_runtime(selected, *, env=None):
    selected=Path(selected)
    return selected.parent.parent==runtime_cache_root(env) and selected.name.casefold()=='codex.exe'


def cached_runtime_candidates(selected=None, *, env=None):
    """Fallback downloads, never evidence of the runtime a live App selected."""
    root=runtime_cache_root(env)
    if selected is not None and not is_cached_runtime(selected, env=env):
        return []
    versions=[]
    for path in root.glob('*/codex.exe'):
        try:
            if path.is_file():versions.append((path.stat().st_mtime,path))
        except OSError:continue
    return [path for _,path in sorted(versions,reverse=True)]


def codex_runtime_stamp(executable, previous=None, env=None):
    """Watch cached CLI versions, keeping the previous stamp on query failure."""
    if not executable:
        return None
    executable = Path(executable)
    root = runtime_cache_root(env)
    if not is_cached_runtime(executable, env=env):
        return None
    try:
        value = root.stat()
        directory = value.st_dev, value.st_ino, value.st_size, value.st_mtime_ns, value.st_ctime_ns
        versions = []
        for folder in sorted(root.iterdir()):
            if not folder.is_dir():
                continue
            try:
                identity = tuple(_stamp(p) if p.exists() else None for p in
                                 (folder/name for name in ('codex.exe', *RUNTIME_COMPANIONS)))
            except (FileNotFoundError, ValueError):
                identity = None
            versions.append((folder.name, identity))
        return directory, tuple(versions)
    except OSError:
        return previous


def claude_home(home, env):
    return Path(env.get('APPDATA') or home/'AppData/Roaming')/'Claude'
