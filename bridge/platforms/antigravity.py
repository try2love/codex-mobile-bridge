"""Read-only native identity and loopback checks for Antigravity language servers."""
from collections import OrderedDict
import configparser
import hashlib
import json
import os
from pathlib import Path
import plistlib
import re
import shlex
import sys
import subprocess
import threading
import time
from functools import lru_cache

from bridge.platforms import stat_fingerprint
from bridge.platforms.electron import package_manifest


BUNDLE_IDS = {'com.google.antigravity': 'app', 'com.google.antigravity-ide': 'ide'}
CLI_RELEASES = ('https://antigravity-cli-auto-updater-974169037036.us-central1.run.app',
                'https://storage.googleapis.com/antigravity-public/antigravity-cli')
# A Linux payload determines its desktop member and surface. Display names
# are discovery hints only and must not become extra executable names.
_LINUX_PAYLOADS = {
    'antigravity': ('app', ('Antigravity',)),
    'antigravity-app': ('app', ('Antigravity App', 'Antigravity')),
    'antigravity-ide': ('ide', ('Antigravity IDE',)),
}
LINUX_DESKTOP_NAMES = tuple(dict.fromkeys(label for _, labels in _LINUX_PAYLOADS.values() for label in labels))
LINUX_MAINS = ('Antigravity', *_LINUX_PAYLOADS, 'Antigravity IDE')
_WINDOWS_MAINS = ('Antigravity.exe', 'Antigravity IDE.exe', 'antigravity-ide.exe')
_GUI_IMAGE_NAMES = frozenset(_LINUX_PAYLOADS)
_LOGIN_WRITER_NAMES = frozenset(name.casefold() for name in ('agy', 'agy.exe', *LINUX_MAINS, *_WINDOWS_MAINS))
_CHROMIUM_CHILD_TYPES = frozenset({'zygote', 'gpu-process', 'utility', 'renderer',
                                   'crashpad-handler', 'ppapi', 'ppapi-broker', 'broker'})
_FORBIDDEN_EVAL_FLAGS = frozenset({'-e', '-p', '--eval', '--print', '--run', '--expose-internals'})
_FORBIDDEN_EVAL_PREFIXES = ('--eval=', '--print=', '--run=', '--expose-internals=')
_FORBIDDEN_SIDECAR_FLAGS = _FORBIDDEN_EVAL_FLAGS | frozenset({'--user-data-dir', '--profile', '--new-window', '--hub'})
_FORBIDDEN_SIDECAR_PREFIXES = _FORBIDDEN_EVAL_PREFIXES + ('--user-data-dir=', '--profile=', '--new-window=', '--hub=')
_GUI_ENV_KEYS = ('DISPLAY', 'WAYLAND_DISPLAY', 'XDG_RUNTIME_DIR', 'DBUS_SESSION_BUS_ADDRESS',
                 'XAUTHORITY', 'XDG_SESSION_TYPE')
_MAX_UNPACKED_MANIFEST_CACHE = 32
_UNPACKED_MANIFEST_CACHE = OrderedDict()
_UNPACKED_MANIFEST_CACHE_LOCK = threading.Lock()
_MAX_LISTENER_FD_HINT = 32
_LISTENER_FD_HINT = OrderedDict()
_LISTENER_FD_HINT_LOCK = threading.Lock()


def _read_proc_cmdline_raw(path):
    try:
        return (path/'cmdline').read_bytes().decode('utf-8', 'replace').rstrip('\0')
    except OSError:
        return ''


def linux_process_argv(pid):
    """读取同用户 Linux 进程的原始 NUL 分隔命令行参数（保留含空格路径）。"""
    if sys.platform != 'linux':
        return None
    path = Path('/proc')/str(pid)
    try:
        if path.stat().st_uid != os.getuid():
            return None
        raw = (path/'cmdline').read_bytes()
    except OSError:
        return None
    if not raw:
        return None
    return raw.rstrip(b'\0').decode('utf-8', 'replace').split('\0')


def _windows_split_cmdline(command):
    if os.name == 'nt':
        from bridge.platforms.windows.force_exit import _windows_argv
        return _windows_argv(command)
    # Pure-Python Win32 CommandLineToArgvW-compatible parser for non-Windows hosts/tests.
    text = command or ''
    args, current = [], []
    in_quotes = False
    i, length = 0, len(text)
    while i < length:
        while i < length and text[i] in ' \t':
            i += 1
        if i >= length:
            break
        current = []
        while i < length:
            ch = text[i]
            if not in_quotes and ch in ' \t':
                break
            if ch == '\\':
                slashes = 0
                while i < length and text[i] == '\\':
                    slashes += 1
                    i += 1
                if i < length and text[i] == '"':
                    current.append('\\' * (slashes // 2))
                    if slashes % 2 == 1:
                        current.append('"')
                    else:
                        in_quotes = not in_quotes
                    i += 1
                else:
                    current.append('\\' * slashes)
            elif ch == '"':
                if in_quotes and i + 1 < length and text[i + 1] == '"':
                    current.append('"')
                    i += 2
                else:
                    in_quotes = not in_quotes
                    i += 1
            else:
                current.append(ch)
                i += 1
        args.append(''.join(current))
    return tuple(args)


def _linux_argv_tokens(raw_cmdline, *, expected_image=None):
    if not raw_cmdline:
        return ()
    parts = [part for part in raw_cmdline.split('\0') if part != '']
    if len(parts) == 1:
        text = parts[0].strip()
        if expected_image:
            target = os.path.normcase(str(expected_image))
            text_cf = os.path.normcase(text)
            for prefix in (target, '"' + target + '"'):
                if text_cf == prefix:
                    return (str(expected_image),)
                if text_cf.startswith(prefix) and text[len(prefix):len(prefix) + 1].isspace():
                    rest = text[len(prefix):].strip()
                    try:
                        return (str(expected_image), *shlex.split(rest))
                    except ValueError:
                        return (str(expected_image), *rest.split())
        if any(ch.isspace() for ch in text):
            try:
                return tuple(shlex.split(text))
            except ValueError:
                return tuple(text.split())
    return tuple(parts)


def _argv_chromium_child_type(argv):
    if not argv or len(argv) < 2:
        return None
    kinds = []
    for index, argument in enumerate(argv[1:], 1):
        if argument in _FORBIDDEN_EVAL_FLAGS or argument.startswith(_FORBIDDEN_EVAL_PREFIXES):
            return None
        if argument == '--type':
            kinds.append(argv[index + 1] if index + 1 < len(argv) else '')
        elif argument.startswith('--type='):
            kinds.append(argument.partition('=')[2])
    return kinds[0] if len(kinds) == 1 and kinds[0] in _CHROMIUM_CHILD_TYPES else None


def _chromium_child_type(raw_cmdline, *, expected_image=None):
    return _argv_chromium_child_type(_linux_argv_tokens(raw_cmdline, expected_image=expected_image))


def _is_sandbox_helper(comm, raw_cmdline):
    return comm == 'chrome-sandbox' or re.search(r'(?:^|/)chrome-sandbox(?=$|[\0\s])', raw_cmdline or '') is not None


def _verified_linux_gui_root(raw_image, pid):
    """核验可读 /proc/<pid>/exe 指向的 Linux 进程是否为可信 Antigravity 主 GUI。"""
    clean = _clean_proc_path(raw_image)
    if clean is None or clean.name.casefold() not in _GUI_IMAGE_NAMES:
        return False
    raw_cmd = _read_proc_cmdline_raw(Path('/proc')/str(pid))
    if _chromium_child_type(raw_cmd, expected_image=str(clean)) is not None:
        return False
    env = _proc_env(pid, keys=(b'APPIMAGE', b'APPDIR', b'ELECTRON_RUN_AS_NODE'))
    if env.get('ELECTRON_RUN_AS_NODE') == '1':
        return False
    if not raw_image.endswith(' (deleted)'):
        try:
            if _unpacked_installation(clean) is not None:
                return True
        except (OSError, ValueError, TypeError, KeyError):
            pass
    # FUSE 或 EXTRACT_AND_RUN 模式下的主界面进程同样必须归属已签章 AppImage
    host = _appimage_extract_host(pid, clean.parent, require_metadata=False)
    if host is not None:
        _, host_path = host
        if _appimage_metadata(host_path):
            return True
        if clean.parent.is_dir():
            try:
                if _unpacked_installation(clean) is not None:
                    return True
            except (OSError, ValueError, TypeError, KeyError):
                pass
    appimage_raw = env.get('APPIMAGE')
    if appimage_raw:
        try:
            appimage_path = Path(appimage_raw).resolve(strict=True)
            if _appimage_fuse_match(appimage_path, clean.name.casefold(), clean.parent, pid=pid) is not None:
                return True
        except (OSError, RuntimeError):
            pass
    return False


def verified_helper_identity(pid):
    """核验 Linux 不可转储 Electron/Chromium 沙箱子进程并锁定其代际与所属 GUI 根进程。"""
    path = Path('/proc')/str(pid)
    try:
        stat = path.stat()
        before = (path/'stat').read_text().rsplit(')', 1)[1].split()
    except FileNotFoundError:
        if not path.exists():
            raise ProcessLookupError('process exited') from None
        raise PermissionError('Antigravity 进程信息不可读') from None
    if stat.st_uid != os.getuid():
        raise PermissionError('Antigravity 进程用户不匹配')
    if before[0] in ('Z', 'X'):
        raise PermissionError('Antigravity 进程已退出')
    comm = (path/'comm').read_text().strip().casefold()
    raw_cmdline = _read_proc_cmdline_raw(path)
    kind = _chromium_child_type(raw_cmdline)
    if not kind and _is_sandbox_helper(comm, raw_cmdline):
        kind = 'chrome-sandbox'
    if not kind:
        raise PermissionError('无法核验非 Electron 辅助子进程')

    # 沿同用户父进程链向上穿越最多 16 层（仅允许经过同类 Chromium helper / zygote），直达可读且可信的 GUI 主进程
    parent = int(before[1])
    seen = {int(pid)}
    root_pid = None
    for _ in range(16):
        if parent <= 1 or parent in seen:
            break
        seen.add(parent)
        anc = Path('/proc')/str(parent)
        try:
            if anc.stat().st_uid != os.getuid():
                break
            fields = (anc/'stat').read_text().rsplit(')', 1)[1].split()
            if fields[0] in ('Z', 'X'):
                break
            anc_comm = (anc/'comm').read_text().strip().casefold()
            anc_cmd = _read_proc_cmdline_raw(anc)
            try:
                anc_raw = os.readlink(anc/'exe')
            except PermissionError:
                if not (_chromium_child_type(anc_cmd) or _is_sandbox_helper(anc_comm, anc_cmd)):
                    break
                parent = int(fields[1])
                continue
            if _verified_linux_gui_root(anc_raw, parent):
                root_pid = parent
                break
            anc_clean = _clean_proc_path(anc_raw)
            if (anc_clean is not None and anc_clean.name.casefold() in _GUI_IMAGE_NAMES
                    and _chromium_child_type(anc_cmd, expected_image=str(anc_clean))):
                parent = int(fields[1])
                continue
            if _is_sandbox_helper(anc_comm, anc_cmd):
                parent = int(fields[1])
                continue
            break
        except (OSError, ValueError, IndexError):
            break
    if root_pid is None:
        raise PermissionError('无法追溯到可信 Antigravity GUI 主进程')
    after = (path/'stat').read_text().rsplit(')', 1)[1].split()
    if before[19] != after[19]:
        raise ProcessLookupError('process changed')
    return {'pid': int(pid), 'parent': int(after[1]), 'uid': stat.st_uid, 'ruid': stat.st_uid,
            'image': '', 'birth': after[19], 'zombie': False, 'helper': True,
            'root_pid': root_pid, 'kind': kind}


def _exiting_helper_state(pid, expected):
    """在正常退出等待期核验已预审的不可转储子进程：允许父进程先退重挂，但严禁 PID 重用。"""
    path = Path('/proc')/str(pid)
    try:
        stat = path.stat()
        fields = (path/'stat').read_text().rsplit(')', 1)[1].split()
    except FileNotFoundError:
        return 'exited'
    except (OSError, ValueError, IndexError):
        return 'changed'
    if fields[0] in ('Z', 'X'):
        return 'exited'
    if stat.st_uid != expected.get('uid') or fields[19] != expected.get('birth'):
        return 'changed'
    return 'alive'


class IncompleteLoginInventory(ValueError):
    """A process may have exited between enumeration and identity lookup."""


def login_processes(*, exiting_helpers=None):
    """Fresh process inventory covering frontends and servers sharing the login."""
    names = _LOGIN_WRITER_NAMES
    def relevant(image, *, pid=None):
        path = Path(image.removesuffix(' (deleted)'))
        if path.name.casefold() in names:
            return True
        if sys.platform == 'darwin':
            bundle = next((parent for parent in path.parents if parent.suffix == '.app'), None)
            if bundle is not None:
                try:
                    return plistlib.loads((bundle/'Contents/Info.plist').read_bytes()).get('CFBundleIdentifier') in BUNDLE_IDS
                except FileNotFoundError:
                    return 'antigravity' in bundle.name.casefold()
        # A conventional path can block a write during an update, never authorize
        # a connection. A portable server is identified just as it is at connect time.
        return path.name.casefold().startswith('language_server') and (
            any('antigravity' in part.casefold() for part in path.parts) or _trusted_image(image, pid=pid))
    if sys.platform == 'darwin':
        from bridge.platforms.macos.desktop import _process_rows
        return [pid for pid, image in _process_rows() if relevant(image)]
    if sys.platform == 'linux':
        result = []
        for path in Path('/proc').iterdir():
            if not path.name.isdigit():
                continue
            try:
                if path.stat().st_uid != os.getuid():
                    continue
                # A running executable can be unlinked by an updater. Its
                # kernel symlink remains evidence of a live credential writer.
                raw_image = os.readlink(path/'exe')
                pid = int(path.name)
                if relevant(raw_image, pid=pid):
                    result.append(pid)
            except FileNotFoundError:
                try:
                    state = (path/'stat').read_text().rsplit(')', 1)[1].split()[0]
                except FileNotFoundError:
                    continue
                if state not in ('Z', 'X'):
                    raise IncompleteLoginInventory('无法核验同用户进程，请稍后重试账号操作') from None
            except PermissionError:
                # 不可转储进程（如 sd-pam 或 Electron 沙箱子进程）：仅放行可追溯到已核验 GUI 主进程的沙箱子进程
                pid = int(path.name)
                if exiting_helpers and pid in exiting_helpers:
                    state = _exiting_helper_state(pid, exiting_helpers[pid])
                    if state == 'exited':
                        continue
                    if state == 'alive':
                        result.append(pid)
                        continue
                    raise ValueError('Antigravity 进程或安装已变化，尚未切换账号，请重新检查') from None
                try:
                    name = (path/'comm').read_text().strip().casefold()
                except FileNotFoundError:
                    continue
                if name == 'chrome-sandbox' or not name or name in names or name.startswith(('antigravity', 'language_server')):
                    try:
                        verified_helper_identity(pid)
                    except (FileNotFoundError, ProcessLookupError):
                        continue
                    except (PermissionError, ValueError):
                        if name == 'chrome-sandbox':
                            continue
                        raise ValueError('无法核验 Antigravity 进程，请先在原客户端处理') from None
                    result.append(pid)
        return result
    if sys.platform == 'win32':
        # Credential Manager is per user, including CLI processes in other sessions.
        script = ("[Console]::OutputEncoding=[System.Text.UTF8Encoding]::new(); "
                  "$sid=[Security.Principal.WindowsIdentity]::GetCurrent().User.Value; "
                  "$rows=@(Get-CimInstance Win32_Process -ErrorAction Stop | Where-Object {"
                  "$_.Name -match '^(agy|antigravity|antigravity ide|antigravity-ide|language_server.*)\\.exe$'"
                  "} | ForEach-Object {$owner=Invoke-CimMethod -InputObject $_ -MethodName GetOwnerSid -ErrorAction Stop; "
                  "if($owner.ReturnValue -ne 0){throw 'process owner unavailable'}; "
                  "if($owner.Sid -eq $sid){$_ | Select-Object ProcessId,ExecutablePath}}); "
                  "ConvertTo-Json -Compress -InputObject $rows")
        try:
            result = subprocess.run(['powershell.exe', '-NoProfile', '-NonInteractive', '-Command',
                                     "$ErrorActionPreference='Stop'; "+script],
                                    capture_output=True, text=True, encoding='utf-8', check=True, timeout=15,
                                    creationflags=subprocess.CREATE_NO_WINDOW)
        except subprocess.CalledProcessError:
            raise IncompleteLoginInventory('无法核验同用户进程，请稍后重试账号操作') from None
        rows = json.loads(result.stdout)
        if not isinstance(rows, list) or any(
                not isinstance(row, dict) or type(row.get('ProcessId')) is not int or row['ProcessId'] <= 0
                or 'ExecutablePath' not in row or not isinstance(row['ExecutablePath'], (str, type(None)))
                for row in rows):
            raise ValueError('无法核验 Antigravity 进程，请稍后重试账号操作')
        return [row['ProcessId'] for row in rows
                if not row['ExecutablePath'] or relevant(row['ExecutablePath'])]
    raise ValueError('当前系统无法核验 Antigravity 进程')


@lru_cache(maxsize=8)
def _cli_metadata(path, identity, metadata_identity):
    path = Path(path)
    row = json.loads((path.parent/'agy.version.json').read_text(encoding='utf-8'))
    if (row.get('schemaVersion') != 1 or row.get('releaseBaseUrl') not in CLI_RELEASES or
            row.get('size') != identity[2] or row.get('ino') not in (0, identity[1]) or
            abs(row.get('mtimeMs', 0) - identity[3] / 1_000_000) > 2000 or
            not isinstance(row.get('sha512'), str) or not re.fullmatch('[a-fA-F0-9]{128}', row['sha512'])):
        return None
    digest = hashlib.sha512()
    with path.open('rb') as stream:
        for chunk in iter(lambda: stream.read(1024 * 1024), b''):
            digest.update(chunk)
    if (digest.hexdigest() != row['sha512'].lower() or _file_identity(path) != identity or
            _file_identity(path.parent/'agy.version.json') != metadata_identity):
        return None
    return {'application': str(path), 'executable': str(path), 'version': str(row.get('version') or ''),
            'surface': 'cli'}


def _file_identity(path):
    return stat_fingerprint(path.stat())


def _desktop_entry_surface(raw, *, member=None):
    """统一校验 AppImage SquashFS 或已挂载 FUSE 根目录中的 .desktop 元数据。"""
    if not raw or raw.get('type') != 'Application':
        return None
    command = shlex.split(raw.get('exec', ''))
    if not command:
        return None
    version = raw.get('x-appimage-version', '')
    if len(version) > 128 or any(ord(char) < 32 for char in version):
        return None
    name_cf = raw.get('name', '').casefold()
    wm_cf = raw.get('startupwmclass', '').casefold()
    for payload, (surface, labels) in _LINUX_PAYLOADS.items():
        if member and member != payload+'.desktop':
            continue
        if command[0] != 'AppRun' and not _payload_matches(command[0], surface):
            continue
        expected_names = {label.casefold() for label in labels} | {payload}
        if name_cf in expected_names and (wm_cf in expected_names or wm_cf == 'antigravity'):
            return {'surface': surface, 'version': version}
    return None


def _payload_matches(name, surface):
    return name in _LINUX_PAYLOADS and _LINUX_PAYLOADS[name][0] == surface


def _read_mounted_desktop(mount_root, desktop_name):
    """从已挂载的只读目录读取 .desktop，无需依赖外部 unsquashfs 二进制。"""
    target = mount_root/desktop_name
    try:
        if not target.is_file() or target.is_symlink():
            return None
        config = configparser.ConfigParser(interpolation=None)
        config.read_string(target.read_text(encoding='utf-8'))
        entry = {k.lower(): v for k, v in config['Desktop Entry'].items()}
        return _desktop_entry_surface(entry, member=desktop_name)
    except (OSError, ValueError, KeyError, configparser.Error, UnicodeError):
        return None


def _unpacked_installation(path, *, platform='linux'):
    """识别普通解包桌面目录（同时兼容 resources/app/product.json 与 Electron app.asar）。"""
    mains = _WINDOWS_MAINS if platform == 'win32' else LINUX_MAINS
    if path.name.casefold() not in {name.casefold() for name in mains}:
        return None
    product_file = path.parent/'resources/app/product.json'
    if product_file.is_file():
        if product_file.resolve(strict=True) != product_file:
            return None
        product_identity = _file_identity(product_file)
        cache_key = ('product', str(product_file), product_identity)
        product = None
        with _UNPACKED_MANIFEST_CACHE_LOCK:
            cached = _UNPACKED_MANIFEST_CACHE.get(cache_key)
            if cached is not None and cached['reader'] is json.loads:
                _UNPACKED_MANIFEST_CACHE.move_to_end(cache_key)
                product = cached['manifest']
        if product is None:
            product = json.loads(product_file.read_text(encoding='utf-8'))
            if _file_identity(product_file) != product_identity:
                return None
            if isinstance(product, dict):
                with _UNPACKED_MANIFEST_CACHE_LOCK:
                    _UNPACKED_MANIFEST_CACHE[cache_key] = {'reader': json.loads, 'manifest': dict(product)}
                    _UNPACKED_MANIFEST_CACHE.move_to_end(cache_key)
                    while len(_UNPACKED_MANIFEST_CACHE) > _MAX_UNPACKED_MANIFEST_CACHE:
                        _UNPACKED_MANIFEST_CACHE.popitem(last=False)
        elif _file_identity(product_file) != product_identity:
            with _UNPACKED_MANIFEST_CACHE_LOCK:
                _UNPACKED_MANIFEST_CACHE.pop(cache_key, None)
            return None
        if not isinstance(product, dict):
            return None
        name = product.get('applicationName')
        if name in ('antigravity', 'antigravity-ide'):
            return {'application': str(path), 'executable': str(path),
                    'version': str(product.get('ideVersion') or ''),
                    'surface': 'ide' if name.endswith('-ide') else 'app'}
    archive = path.parent/'resources/app.asar'
    if archive.is_file() and archive.resolve(strict=True) == archive:
        archive_identity = _file_identity(archive)
        cache_key = ('asar', str(archive), archive_identity)
        manifest = None
        with _UNPACKED_MANIFEST_CACHE_LOCK:
            cached = _UNPACKED_MANIFEST_CACHE.get(cache_key)
            if cached is not None and cached['reader'] is package_manifest:
                _UNPACKED_MANIFEST_CACHE.move_to_end(cache_key)
                manifest = cached['manifest']
        if manifest is None:
            manifest = package_manifest(archive)
            if _file_identity(archive) != archive_identity:
                return None
            if isinstance(manifest, dict):
                with _UNPACKED_MANIFEST_CACHE_LOCK:
                    _UNPACKED_MANIFEST_CACHE[cache_key] = {'reader': package_manifest, 'manifest': dict(manifest)}
                    _UNPACKED_MANIFEST_CACHE.move_to_end(cache_key)
                    while len(_UNPACKED_MANIFEST_CACHE) > _MAX_UNPACKED_MANIFEST_CACHE:
                        _UNPACKED_MANIFEST_CACHE.popitem(last=False)
        elif _file_identity(archive) != archive_identity:
            with _UNPACKED_MANIFEST_CACHE_LOCK:
                _UNPACKED_MANIFEST_CACHE.pop(cache_key, None)
            return None
        name = manifest.get('name')
        product_name = str(manifest.get('productName') or '')
        if name in ('antigravity', 'antigravity-ide') or (
                not name and product_name.casefold() in ('antigravity', 'antigravity ide')):
            surface = 'ide' if (name == 'antigravity-ide' or 'ide' in product_name.casefold()) else 'app'
            return {'application': str(path), 'executable': str(path),
                    'version': str(manifest.get('version') or ''),
                    'surface': surface}
    return None


def _fuse_installation(appimage_path, mount_root):
    """验证 FUSE 只读挂载目录中的 Antigravity 主程序或桌面元数据（免 unsquashfs）。"""
    for payload_name in _LINUX_PAYLOADS:
        # 优先读取 .desktop 保持与冷启动 _appimage_metadata() 返回的 version/surface 一致
        desktop_info = _read_mounted_desktop(mount_root, payload_name+'.desktop')
        if desktop_info:
            return {'application': str(appimage_path), 'executable': str(appimage_path), **desktop_info}
        exe = mount_root/payload_name
        if exe.is_file() and not exe.is_symlink() and os.access(exe, os.X_OK):
            unpacked = _unpacked_installation(exe)
            if unpacked:
                return unpacked
    return None


def _appimage_metadata(path):
    """核验 Linux Type 2 AppImage 内置桌面元数据是否属于官方 Antigravity。"""
    from bridge.platforms.linux import appimage
    if not os.access(path, os.X_OK) or not appimage.is_type2(path):
        return None
    for payload in _LINUX_PAYLOADS:
        member = payload+'.desktop'
        raw = appimage.metadata(path, member)
        verified = _desktop_entry_surface(raw, member=member)
        if verified:
            return {'application': str(path), 'executable': str(path),
                    **verified, 'packageType': 'appimage',
                    'installationIdentity': list(appimage.file_identity(path))}
    return None


def _extract_run_installation(path, image_identity):
    """Discover an AppImage using its already-running, same-user extract-and-run payload."""
    from bridge.platforms.linux import appimage
    surfaces = {}
    try:
        roots = sorted((row for row in Path('/proc').iterdir() if row.name.isdecimal()),
                       key=lambda row: int(row.name))
    except OSError:
        return None
    for root in roots:
        try:
            pid = int(root.name)
            before = (root/'stat').read_text().rsplit(')', 1)[1].split()
            if before[0] == 'Z' or root.stat().st_uid != os.getuid():
                continue
            raw_image = os.readlink(root/'exe')
            clean_path = _clean_proc_path(raw_image)
            if clean_path is None:
                continue
            # Strictly bind the running process's APPIMAGE to the target path's exact file identity.
            env = _proc_env(pid)
            env_appimage_raw = env.get('APPIMAGE')
            if not env_appimage_raw:
                continue
            env_appimage = Path(env_appimage_raw).resolve(strict=True)
            if appimage.file_identity(env_appimage) != image_identity:
                continue
            unpacked = None
            if clean_path.name.startswith('language_server'):
                if not _trusted_appimage_runtime(raw_image, pid):
                    continue
                unpacked = _unpacked_surface(clean_path)
            elif clean_path.name.casefold() in _GUI_IMAGE_NAMES:
                appdir_raw = env.get('APPDIR')
                appdir_path = _clean_proc_path(appdir_raw) if appdir_raw else None
                if (appdir_path is None or appdir_path.is_symlink() or not appdir_path.is_dir()
                        or not clean_path.is_relative_to(appdir_path)):
                    continue
                if not raw_image.endswith(' (deleted)'):
                    if (clean_path.is_symlink() or not os.access(clean_path, os.X_OK)
                            or not clean_path.resolve(strict=True).is_relative_to(appdir_path.resolve(strict=True))):
                        continue
                host = _appimage_extract_host(
                    pid, appdir_path, appimage_path=env_appimage,
                    expected_identity=image_identity, require_metadata=False,
                )
                if host is None:
                    continue
                info = _unpacked_installation(clean_path)
                if info and Path(info['executable']).parent.resolve(strict=True).is_relative_to(appdir_path.resolve(strict=True)):
                    unpacked = info['surface']
            else:
                continue
            after = (root/'stat').read_text().rsplit(')', 1)[1].split()
            if (before[19] != after[19] or root.stat().st_uid != os.getuid() or
                    os.readlink(root/'exe') != raw_image or
                    not unpacked or appimage.file_identity(path) != image_identity or
                    appimage.file_identity(env_appimage) != image_identity):
                continue
            surfaces.setdefault((unpacked, before[19]), clean_path)
        except (OSError, RuntimeError, ValueError, TypeError, IndexError):
            continue
    product_surfaces = {surface for surface, _ in surfaces}
    if len(product_surfaces) != 1:
        return None
    surface = next(iter(product_surfaces))
    return {'application': str(path), 'executable': str(path), 'version': '', 'surface': surface,
            'packageType': 'appimage', 'installationIdentity': list(image_identity)}


def installation(application, *, platform=None):
    """Inspect official bundles or the CLI installer's matching binary metadata."""
    platform = platform or sys.platform
    try:
        path = Path(application).expanduser().resolve()
        if path.name.casefold() in ('agy', 'agy.exe') and path.is_file():
            return _cli_metadata(str(path), _file_identity(path), _file_identity(path.parent/'agy.version.json'))
        if platform == 'darwin':
            from bridge.platforms.macos.discovery import candidate
            for identifier, surface in BUNDLE_IDS.items():
                row = candidate(path, identifier)
                if row:
                    return {**row, 'surface': surface}
        elif path.is_file():
            if platform == 'linux':
                from bridge.platforms.linux import appimage
                if os.access(path, os.X_OK) and appimage.is_type2(path):
                    identity = appimage.file_identity(path)
                    # 若当前已有 FUSE 挂载运行，优先直读只读挂载目录元信息，避免无 unsquashfs 时冷启动检测失败
                    try:
                        runtimes = appimage.runtime_candidates(path, *_LINUX_PAYLOADS)
                    except OSError:
                        # Installation identity is still available from the
                        # image; a missing/unreadable proc inventory must not
                        # prevent its metadata-based installation discovery.
                        runtimes = []
                    if len(runtimes) == 1:
                        runtime_exe = Path(runtimes[0]['executable'])
                        fuse_info = _fuse_installation(path, runtime_exe.parent)
                        if (fuse_info and _payload_matches(runtime_exe.name.casefold(), fuse_info['surface'])
                                and appimage.file_identity(path) == identity):
                            return {**fuse_info, 'application': str(path), 'executable': str(path),
                                    'packageType': 'appimage', 'installationIdentity': list(identity)}
                    appimage_row = _appimage_metadata(path)
                    if appimage_row:
                        return appimage_row
                    extract_row = _extract_run_installation(path, identity)
                    if extract_row:
                        return extract_row
                    return None
            return _unpacked_installation(path, platform=platform)
    except (OSError, ValueError, TypeError, KeyError, RuntimeError):
        return None
    return None


def profile_lease(path):
    from bridge.platforms.profile_lease import acquire
    return acquire(path, busy='此 Antigravity 用户资料已由另一网关接入，请先停用原接入')


def _proc_env(pid, keys=(b'APPIMAGE', b'APPDIR')):
    """Read only bounded launcher evidence from a stable same-user process."""
    result = {}
    root = Path('/proc')/str(pid)
    try:
        before_stat = root.stat()
        before = (root/'stat').read_text().rsplit(')', 1)[1].split()
        if before_stat.st_uid != os.getuid() or before[0] == 'Z':
            return result
        with (root/'environ').open('rb') as stream:
            raw = stream.read(65537)
        after = (root/'stat').read_text().rsplit(')', 1)[1].split()
        if (len(raw) > 65536 or before[19] != after[19] or
                root.stat().st_uid != os.getuid()):
            return result
    except (OSError, ValueError, IndexError):
        return result
    wanted = None if keys is None else {k.encode('ascii') if isinstance(k, str) else k for k in keys}
    for entry in raw.split(b'\x00'):
        if b'=' not in entry:
            continue
        key, value = entry.split(b'=', 1)
        if wanted is None or key in wanted:
            result[key.decode('ascii', 'replace')] = value.decode('utf-8', 'surrogateescape')
    return result


def linux_gui_environment(pids):
    """从已核验的 Linux 运行进程树提取缺失的图形会话变量（绝不猜测未出现的值）。"""
    collected = {}
    wanted = tuple(key.encode('ascii') for key in _GUI_ENV_KEYS)
    for pid in pids:
        if not pid:
            continue
        env = _proc_env(pid, keys=wanted)
        for key in _GUI_ENV_KEYS:
            if not os.environ.get(key) and key not in collected and env.get(key):
                collected[key] = env[key]
    return collected


def _clean_proc_path(raw):
    text = str(raw).removesuffix(' (deleted)')
    if not text or '..' in Path(text).parts:
        return None
    candidate = Path(os.path.normpath(text))
    return candidate if candidate.is_absolute() else None


def _parent_before(path, *markers):
    """按路径层级定位首个标记目录（如 resources/extensions）的上级根目录。"""
    for marker in markers:
        if marker in path.parts:
            idx = path.parts.index(marker)
            if idx > 0:
                yield path.parents[len(path.parts) - 1 - idx]


def _appimage_extract_host(pid, payload_root, *, appimage_path=None, expected_identity=None, require_metadata=True):
    """沿同用户父进程链追溯解压模式 AppImage 宿主；返回 (host_pid, host_path) 或 None。"""
    from bridge.platforms.linux import appimage
    seen = {int(pid)}
    try:
        cursor_root = Path('/proc')/str(pid)
        if cursor_root.stat().st_uid != os.getuid():
            return None
        parent = int((cursor_root/'stat').read_text().rsplit(')', 1)[1].split()[1])
    except (OSError, ValueError, IndexError):
        return None
    for _ in range(16):
        if parent <= 1 or parent in seen:
            break
        seen.add(parent)
        anc_root = Path('/proc')/str(parent)
        try:
            if anc_root.stat().st_uid != os.getuid():
                break
            fields = (anc_root/'stat').read_text().rsplit(')', 1)[1].split()
            if fields[0] == 'Z':
                break
            anc_raw = os.readlink(anc_root/'exe')
            anc_path = _clean_proc_path(anc_raw)
            if anc_path is None:
                break
            after = (anc_root/'stat').read_text().rsplit(')', 1)[1].split()
            if (fields[19] != after[19] or anc_root.stat().st_uid != os.getuid() or
                    os.readlink(anc_root/'exe') != anc_raw):
                break
            if not anc_raw.endswith(' (deleted)'):
                resolved = anc_path.resolve(strict=True)
                if (appimage_path is None or resolved == appimage_path) and os.access(resolved, os.X_OK) and appimage.is_type2(resolved):
                    if expected_identity is not None and appimage.file_identity(resolved) != expected_identity:
                        break
                    if not require_metadata or _appimage_metadata(resolved):
                        return parent, resolved
            # 中间父进程必须留在同一解包根目录内，防止跨进程树伪造来源
            if payload_root is None or not anc_path.is_relative_to(payload_root):
                break
            parent = int(after[1])
        except (OSError, RuntimeError, ValueError, IndexError):
            break
    return None


def _appimage_fuse_match(appimage_path, payload_name, payload_root, *, pid=None):
    """核验 FUSE 只读挂载 AppImage 运行时是否绑定指定路径/进程。"""
    from bridge.platforms.linux import appimage
    try:
        runtimes = appimage.runtime_candidates(appimage_path, payload_name)
    except (OSError, ValueError):
        return None
    for row in runtimes:
        if (pid is None or row.get('pid') == pid) and Path(row['executable']).parent == payload_root:
            return row
    return None


def appimage_gui_runtime(found, pid, row):
    """核验 Linux Type 2 AppImage 的主 GUI 进程并返回运行时模式与宿主 PID。"""
    if sys.platform != 'linux' or found.get('packageType') != 'appimage':
        return None
    clean = _clean_proc_path(row.get('image', ''))
    if clean is None:
        return None
    payload_name = clean.name.casefold()
    if not _payload_matches(payload_name, found.get('surface')):
        return None
    from bridge.platforms.linux import appimage
    try:
        appimage_path = Path(found['executable']).resolve(strict=True)
        expected_identity = appimage.file_identity(appimage_path)
        if found.get('installationIdentity') and tuple(found['installationIdentity']) != expected_identity:
            return None
    except (OSError, RuntimeError, ValueError):
        return None
    fuse_row = _appimage_fuse_match(appimage_path, payload_name, clean.parent, pid=pid)
    if fuse_row is not None and fuse_row.get('birth') == row.get('birth'):
        return {'mode': 'fuse', 'appimage_pid': fuse_row.get('keeperPid'), 'payload_image': str(clean)}
    host = _appimage_extract_host(
        pid, clean.parent, appimage_path=appimage_path,
        expected_identity=expected_identity, require_metadata=False,
    )
    if host is not None:
        host_pid, _ = host
        return {'mode': 'extract', 'appimage_pid': host_pid, 'payload_image': str(clean)}
    return None


def _has_forbidden_sidecar_flag(args):
    return any(arg in _FORBIDDEN_SIDECAR_FLAGS or arg.startswith(_FORBIDDEN_SIDECAR_PREFIXES) for arg in args)


def is_scoped_electron_helper(pid, *, parent, gui_pid, server_pid, command=None, expected_image=None):
    """核验同一 GUI 树内允许随退出收尾的 Chromium/Sidecar 内部子进程。"""
    if sys.platform == 'linux':
        raw_cmd = _read_proc_cmdline_raw(Path('/proc')/str(pid)) if command is None else command
        tokens = _linux_argv_tokens(raw_cmd, expected_image=expected_image)
        if _argv_chromium_child_type(tokens) is not None:
            return True
        env = _proc_env(pid, keys=(b'ELECTRON_RUN_AS_NODE',))
        if env.get('ELECTRON_RUN_AS_NODE') == '1' and parent in {gui_pid, server_pid}:
            if len(tokens) < 2:
                return False
            # 拒绝交互式命令行/求值/自定义 profile/hub 参数，仅放行 GUI/LS 派生的内部 worker
            return not _has_forbidden_sidecar_flag(tokens[1:])
        return False
    if sys.platform in ('win32', 'darwin'):
        if sys.platform == 'darwin':
            from bridge.platforms.macos.codex_daemon_env import process_arguments
            try:
                tokens = tuple(process_arguments(pid))
            except (OSError, ValueError):
                return False
        elif command is None:
            if os.name != 'nt':
                return False
            from bridge.platforms.windows.zcode_pipe import process_args
            try:
                tokens = tuple(process_args(pid))
            except (OSError, ValueError):
                return False
        else:
            try:
                tokens = _windows_split_cmdline(command)
            except ValueError:
                return False
        if not tokens:
            return False
        if expected_image and sys.platform == 'win32':
            from bridge.platforms.windows.desktop import matches_installation_file
            if not matches_installation_file(tokens[0], expected_image):
                return False
        elif expected_image and os.path.normcase(tokens[0]) != os.path.normcase(str(expected_image)):
            return False
        if _argv_chromium_child_type(tokens) is not None:
            return True
        if parent == server_pid and len(tokens) >= 2 and not _has_forbidden_sidecar_flag(tokens[1:]):
            # 仅放行由语言服务直接派生的非交互式 Node sidecar 脚本，拒绝二次 GUI 或工作区路径
            return any(
                arg.startswith(('--import=', '--require='))
                or arg.casefold().endswith(('.js', '.mjs', '.cjs'))
                for arg in tokens[1:]
            )
        return False
    return False


def _has_antigravity_image_basename(image, *, allow_cli=True):
    """Cheap pure-string pre-filter before touching filesystem or /proc."""
    if not image:
        return False
    base = os.path.basename(str(image).removesuffix(' (deleted)'))
    if base.startswith('language_server'):
        return True
    return allow_cli and base.casefold() in ('agy', 'agy.exe')


_APPIMAGE_TRUST_CACHE_TTL = 5.0
_APPIMAGE_TRUST_CACHE = {}
_APPIMAGE_TRUST_CACHE_LOCK = threading.Lock()


def _appimage_trust_signature():
    appimage_mod = sys.modules.get('bridge.platforms.linux.appimage')
    return (
        Path,
        _proc_env,
        _appimage_metadata,
        _unpacked_surface,
        _fuse_installation,
        getattr(appimage_mod, 'is_type2', None) if appimage_mod is not None else None,
        getattr(appimage_mod, '_mounts', None) if appimage_mod is not None else None,
        getattr(appimage_mod, 'runtime_candidates', None) if appimage_mod is not None else None,
    )


def _trusted_appimage_runtime(image, pid):
    """核验 Linux AppImage 解压或 FUSE 运行时派生出的 language_server 进程。"""
    if sys.platform != 'linux' or pid is None:
        return False
    if not _has_antigravity_image_basename(image, allow_cli=False):
        return False
    clean_path = _clean_proc_path(image)
    if clean_path is None:
        return False
    if not (clean_path.name.startswith('language_server')
            and ('resources' in clean_path.parts or 'extensions' in clean_path.parts)):
        return False

    proc_root = Path('/proc')/str(pid)
    try:
        proc_stat = (proc_root/'stat').read_text().rsplit(')', 1)[1].split()
        if proc_stat[0] == 'Z' or proc_root.stat().st_uid != os.getuid() or os.readlink(proc_root/'exe') != str(image):
            return False
    except (OSError, ValueError, IndexError):
        return False

    cache_key = (int(pid), proc_stat[19], str(image))
    sig = _appimage_trust_signature()
    now = time.monotonic()
    with _APPIMAGE_TRUST_CACHE_LOCK:
        cached = _APPIMAGE_TRUST_CACHE.get(cache_key)
        if cached is not None:
            if (now - cached['verified_at']) >= _APPIMAGE_TRUST_CACHE_TTL or not all(
                a is b for a, b in zip(cached['signature'], sig)
            ):
                _APPIMAGE_TRUST_CACHE.pop(cache_key, None)
                cached = None

    if cached is not None:
        try:
            env_stat = (proc_root/'environ').stat()
            env_stamp = (env_stat.st_ino, env_stat.st_size, env_stat.st_mtime_ns) if env_stat.st_size > 0 else None
            if cached['env_stamp'] != env_stamp:
                raise OSError('environ changed')
            if cached['appimage_path'] is not None and _file_identity(cached['appimage_path']) != cached['appimage_identity']:
                raise OSError('appimage changed')
            if cached['appdir_existed'] and not cached['appdir_path'].is_dir():
                raise OSError('appdir removed')
            if cached['asar_identity'] is not None and _file_identity(cached['asar_path']) != cached['asar_identity']:
                raise OSError('asar changed')
            if cached['unpacked'] and not _unpacked_root_verified(clean_path):
                raise OSError('unpacked installation changed')
            return True
        except OSError:
            with _APPIMAGE_TRUST_CACHE_LOCK:
                if _APPIMAGE_TRUST_CACHE.get(cache_key) is cached:
                    _APPIMAGE_TRUST_CACHE.pop(cache_key, None)

    def process_unchanged():
        try:
            after = (proc_root/'stat').read_text().rsplit(')', 1)[1].split()
            return (proc_stat[19] == after[19] and proc_root.stat().st_uid == os.getuid() and
                    os.readlink(proc_root/'exe') == str(image))
        except (OSError, ValueError, IndexError):
            return False
    env = _proc_env(pid)
    appimage_path = None
    image_identity = None
    if 'APPIMAGE' in env:
        try:
            appimage_path = Path(env['APPIMAGE']).resolve(strict=True)
            from bridge.platforms.linux import appimage
            if not appimage_path.is_file() or not os.access(appimage_path, os.X_OK) or not appimage.is_type2(appimage_path):
                return False
            image_identity = appimage.file_identity(appimage_path)
        except (OSError, RuntimeError):
            return False
    appdir_path = None
    if 'APPDIR' in env:
        appdir_path = _clean_proc_path(env['APPDIR'])
        if (appdir_path is None or appdir_path.is_symlink()
                or not clean_path.is_relative_to(appdir_path)):
            return False

    # 确定解包根目录：language_server 位于 <root>/resources/... 或 APPDIR 内
    payload_root = appdir_path or next(_parent_before(clean_path, 'resources', 'extensions'), None)
    if payload_root is None:
        return False

    def cache_verified(*, unpacked=False):
        try:
            env_stat = (proc_root/'environ').stat()
            env_stamp = (env_stat.st_ino, env_stat.st_size, env_stat.st_mtime_ns) if env_stat.st_size > 0 else None
            appdir_existed = bool(appdir_path is not None and appdir_path.is_dir())
            asar_path = (appdir_path/'resources/app.asar') if appdir_existed else None
            asar_identity = _file_identity(asar_path) if (asar_path is not None and asar_path.is_file()) else None
        except OSError:
            return
        with _APPIMAGE_TRUST_CACHE_LOCK:
            _APPIMAGE_TRUST_CACHE[cache_key] = {
                'verified_at': time.monotonic(),
                'signature': _appimage_trust_signature(),
                'env_stamp': env_stamp,
                'appimage_path': appimage_path,
                'appimage_identity': image_identity,
                'unpacked': unpacked,
                'appdir_path': appdir_path,
                'appdir_existed': appdir_existed,
                'asar_path': asar_path,
                'asar_identity': asar_identity,
            }
            if len(_APPIMAGE_TRUST_CACHE) > 32:
                for stale in list(_APPIMAGE_TRUST_CACHE.keys())[:-16]:
                    if stale != cache_key:
                        _APPIMAGE_TRUST_CACHE.pop(stale, None)

    # 1. APPIMAGE_EXTRACT_AND_RUN=1 模式：沿同用户父进程链追溯，确保解包进程链直达已签章核验的 AppImage 宿主
    seen = {int(pid)}
    try:
        cursor_root = Path('/proc')/str(pid)
        if cursor_root.stat().st_uid != os.getuid():
            return False
        parent = int((cursor_root/'stat').read_text().rsplit(')', 1)[1].split()[1])
    except (OSError, ValueError, IndexError):
        parent = 0
    for _ in range(16):
        if parent <= 1 or parent in seen:
            break
        seen.add(parent)
        anc_root = Path('/proc')/str(parent)
        try:
            if anc_root.stat().st_uid != os.getuid():
                break
            before = (anc_root/'stat').read_text().rsplit(')', 1)[1].split()
            if before[0] == 'Z':
                break
            anc_raw = os.readlink(anc_root/'exe')
            anc_path = _clean_proc_path(anc_raw)
            if anc_path is None:
                break
            def ancestor_unchanged():
                after = (anc_root/'stat').read_text().rsplit(')', 1)[1].split()
                return (before[19] == after[19] and anc_root.stat().st_uid == os.getuid() and
                        os.readlink(anc_root/'exe') == anc_raw)
            if not anc_raw.endswith(' (deleted)'):
                resolved = anc_path.resolve(strict=True)
                if appimage_path is not None and resolved == appimage_path:
                    if _appimage_metadata(resolved) and (appdir_path is None or appdir_path.is_dir() or str(image).endswith(' (deleted)')):
                        if process_unchanged() and ancestor_unchanged():
                            cache_verified()
                            return True
                        return False
                    # With APPIMAGE_EXTRACT_AND_RUN, the temporary tree is a
                    # sibling product image removed during startup. Trust it
                    # only when the executing Type 2 image is the exact
                    # APPIMAGE file and that process tree contains its APPDIR
                    # with a valid Antigravity app.asar manifest.
                    if (appdir_path is not None and appdir_path.is_dir() and image_identity is not None and
                            clean_path.is_relative_to(appdir_path) and
                            _unpacked_surface(clean_path) is not None and
                            appimage.file_identity(resolved) == image_identity):
                        if process_unchanged() and ancestor_unchanged():
                            cache_verified(unpacked=True)
                            return True
                        return False
            # 中间父进程必须留在同一解包根目录内，防止跨进程树伪造来源
            if not anc_path.is_relative_to(payload_root):
                break
            after = (anc_root/'stat').read_text().rsplit(')', 1)[1].split()
            if (before[19] != after[19] or anc_root.stat().st_uid != os.getuid() or
                    os.readlink(anc_root/'exe') != anc_raw):
                break
            parent = int(after[1])
        except (OSError, RuntimeError, ValueError, IndexError):
            break

    # 2. FUSE 挂载模式：核验 APPDIR 为同用户只读 FUSE 挂载，且存在绑定该 AppImage 与 pipe 的真实运行时
    if appimage_path is not None and appdir_path is not None and appdir_path.is_dir():
        from bridge.platforms.linux import appimage
        try:
            # runtime_candidates verifies the read-only mount, user and keeper pipe in one pass.
            runtimes = appimage.runtime_candidates(appimage_path, *_LINUX_PAYLOADS)
            payloads = {Path(row['executable']).name.casefold() for row in runtimes
                        if Path(row['executable']).parent == appdir_path}
            if payloads:
                info = _fuse_installation(appimage_path, appdir_path) or _appimage_metadata(appimage_path)
                if (info and any(_payload_matches(name, info['surface']) for name in payloads)
                        and appimage.file_identity(appimage_path) == image_identity and process_unchanged()):
                    cache_verified()
                    return True
        except (OSError, ValueError):
            return False
    return False


def _unpacked_surface(image):
    """Bind a native server to a main executable and manifest in the same installation."""
    surfaces = set()
    if sys.platform == 'win32':
        from bridge.platforms.windows.discovery import can_execute
        mains = _WINDOWS_MAINS
    else:
        mains = LINUX_MAINS
    for root in _parent_before(image, 'resources', 'extensions'):
        for name in mains:
            candidate = root/name
            try:
                if not candidate.is_file() or candidate.resolve(strict=True) != candidate:
                    continue
                if not (can_execute(candidate) if sys.platform == 'win32' else os.access(candidate, os.X_OK)):
                    continue
                info = _unpacked_installation(candidate, platform=sys.platform)
                if info:
                    surfaces.add(info['surface'])
            except (OSError, RuntimeError, ValueError, TypeError, KeyError):
                continue
    return next(iter(surfaces)) if len(surfaces) == 1 else None


def _unpacked_root_verified(image):
    """Verify an unpacked installation without requiring a conventional root directory name."""
    return _unpacked_surface(image) is not None


def _trusted_directory_image(image):
    raw = str(image)
    if raw.endswith(' (deleted)'):
        return False
    if not _has_antigravity_image_basename(raw):
        return False
    try:
        image = Path(raw)
        if not image.is_absolute() or not image.is_file():
            return False
        image = image.resolve(strict=True)
    except (OSError, RuntimeError, ValueError):
        return False
    if image.name.casefold() in ('agy', 'agy.exe'):
        return installation(image) is not None
    if not image.name.startswith('language_server'):
        return False
    if sys.platform == 'darwin':
        return installation(image) is not None
    return _unpacked_root_verified(image)


def _trusted_image(image, *, pid=None):
    if not _has_antigravity_image_basename(image):
        return False
    if _trusted_directory_image(image):
        # A live AppImage can also look like an ordinary unpacked directory.
        # Its launcher binding must still hold, even with a valid local manifest.
        if (sys.platform != 'linux' or pid is None or not Path(image).name.startswith('language_server')
                or 'APPIMAGE' not in _proc_env(pid, (b'APPIMAGE',))):
            return True
    return _trusted_appimage_runtime(image, pid)


def _identity(pid):
    if sys.platform == 'win32':
        from bridge.platforms.windows.zcode_pipe import identity
        return identity(pid)  # Same user, interactive session, birth and image.
    if sys.platform == 'darwin':
        from bridge.platforms.macos.force_exit import Native
    else:
        from bridge.platforms.linux.force_exit import Native
    native = Native()
    row = (native.identity(pid, allow_deleted=True) if sys.platform == 'linux'
           else native.identity(pid))
    if row['uid'] != os.getuid() or row['zombie']:
        raise PermissionError('Antigravity 进程用户不匹配')
    return row


def _candidates():
    if sys.platform == 'win32':
        from bridge.platforms.windows.desktop import _rows
        from bridge.platforms.windows.zcode_pipe import process_args
        for row in _rows():
            if _trusted_image(row['ExecutablePath']):
                pid = int(row['ProcessId'])
                yield pid, process_args(pid)
    elif sys.platform == 'darwin':
        from bridge.platforms.macos.desktop import _process_rows, commands
        for pid, image in _process_rows():
            if _trusted_image(image):
                # Flags consumed below contain no spaces. The executable comes
                # from the kernel image, never from this display command line.
                yield pid, shlex.split(commands([pid]).get(pid, ''))
    elif sys.platform == 'linux':
        from bridge.platforms.linux.desktop import _process_rows
        for path, image in _process_rows(preserve_deleted_marker=True):
            pid = int(path.name)
            if _trusted_image(image, pid=pid):
                try:
                    raw_cmd = (path/'cmdline').read_bytes()
                except OSError:
                    continue
                yield pid, raw_cmd.decode('utf-8', 'replace').rstrip('\0').split('\0')


def _flag(args, name):
    values = []
    for index, value in enumerate(args):
        if value == name and index + 1 < len(args):
            values.append(args[index + 1])
        elif value.startswith(name + '='):
            values.append(value[len(name) + 1:])
    return values[0] if len(values) == 1 else None


def _listener(pid, port, image):
    if sys.platform in ('darwin', 'win32'):
        if sys.platform == 'darwin':
            from bridge.platforms.macos.loopback import listener_identity
        else:
            from bridge.platforms.windows.loopback import listener_identity
        return listener_identity(port, image)['pid'] == pid
    # Linux exposes socket ownership through /proc without running lsof.
    hex_port = f'{port:04X}'
    needle = f':{hex_port} '
    listeners = []
    for name in ('tcp', 'tcp6'):
        try:
            with (Path('/proc/net')/name).open('r', encoding='utf-8', errors='replace') as stream:
                next(stream, None)
                for line in stream:
                    if needle not in line:
                        continue
                    fields = line.split()
                    if len(fields) < 10 or ':' not in fields[1]:
                        continue
                    address, number = fields[1].split(':', 1)
                    if number == hex_port and fields[3] == '0A':
                        listeners.append((address, fields[9]))
        except FileNotFoundError:
            if name == 'tcp6':
                continue
            raise
    if len(listeners) != 1 or listeners[0][0] != '0100007F':
        return False
    expected_socket = f'socket:[{listeners[0][1]}]'
    fd_dir = Path('/proc')/str(pid)/'fd'
    hint_key = (pid, port)
    with _LISTENER_FD_HINT_LOCK:
        hint_fd = _LISTENER_FD_HINT.get(hint_key)
    if hint_fd:
        try:
            if os.readlink(fd_dir/hint_fd) == expected_socket:
                return True
        except OSError:
            pass
    try:
        with os.scandir(fd_dir) as entries:
            for entry in entries:
                try:
                    if os.readlink(entry.path) == expected_socket:
                        with _LISTENER_FD_HINT_LOCK:
                            _LISTENER_FD_HINT[hint_key] = entry.name
                            _LISTENER_FD_HINT.move_to_end(hint_key)
                            while len(_LISTENER_FD_HINT) > _MAX_LISTENER_FD_HINT:
                                _LISTENER_FD_HINT.popitem(last=False)
                        return True
                except OSError:
                    continue
    except OSError:
        return False
    with _LISTENER_FD_HINT_LOCK:
        _LISTENER_FD_HINT.pop(hint_key, None)
    return False


_PORT_RE = re.compile(r'Language server listening on \w+ port at (\d+) for (?:local )?HTTP\b')
_LOG_HEAD_BYTES = 64 * 1024
_LOG_TAIL_BYTES = 256 * 1024


def _log_ports(log):
    """Extract listening HTTP ports from both log head and tail for large logs."""
    ports = set()
    with log.open('rb') as stream:
        stream.seek(0, os.SEEK_END)
        size = stream.tell()
        stream.seek(0)
        if size <= _LOG_HEAD_BYTES + _LOG_TAIL_BYTES:
            chunks = [stream.read(size)]
        else:
            chunks = [stream.read(_LOG_HEAD_BYTES) + stream.readline(4096)]
            stream.seek(max(0, size - _LOG_TAIL_BYTES))
            chunks.append(stream.read(_LOG_TAIL_BYTES))
    for chunk in chunks:
        text = chunk.decode('utf-8', errors='replace')
        ports.update(int(p) for p in _PORT_RE.findall(text))
    return ports


def _csrf_token(pid, args):
    """Use legacy arguments or the same native process's 2.34 launch token."""
    token = _flag(args, '--csrf_token')
    if token:
        return token
    if sys.platform == 'linux':
        return _proc_env(pid, keys=(b'ANTIGRAVITY_SERVER_CSRF_TOKEN',)).get('ANTIGRAVITY_SERVER_CSRF_TOKEN')
    if sys.platform == 'darwin':
        from bridge.platforms.macos.codex_daemon_env import _environment
        try:
            return _environment(pid, ('ANTIGRAVITY_SERVER_CSRF_TOKEN',)).get('ANTIGRAVITY_SERVER_CSRF_TOKEN')
        except (OSError, ValueError):
            return None
    return None


_MAX_HUB_DISCOVERY_BYTES = 16384


def _daemon_hub_token(home, data_name, pid, *, shared_cli=False):
    """Read a bounded csrfToken for a verified PID; httpPort serves the hub UI."""
    if type(pid) is not int or pid <= 0:
        return None
    surface_dir = Path(home)/'.gemini'/data_name
    daemon_dir = surface_dir/'daemon'
    if surface_dir.is_symlink() or daemon_dir.is_symlink() or not daemon_dir.is_dir():
        return None
    candidates = []
    try:
        for entry in daemon_dir.glob('cli-server.json' if shared_cli else 'hub_*.json'):
            try:
                if entry.is_symlink() or not entry.is_file():
                    continue
                info = entry.stat()
                if hasattr(os, 'getuid') and info.st_uid != os.getuid():
                    continue
                if not 0 < info.st_size <= _MAX_HUB_DISCOVERY_BYTES:
                    continue
                candidates.append((info.st_mtime_ns, entry))
            except OSError:
                continue
    except OSError:
        return None
    candidates.sort(key=lambda item: item[0], reverse=True)
    for _, path in candidates[:16]:
        try:
            with path.open('rb') as stream:
                raw = stream.read(_MAX_HUB_DISCOVERY_BYTES + 1)
            if len(raw) > _MAX_HUB_DISCOVERY_BYTES:
                continue
            data = json.loads(raw.decode('utf-8'))
        except (OSError, UnicodeDecodeError, ValueError):
            continue
        if not isinstance(data, dict) or type(data.get('pid')) is not int or data.get('pid') != pid:
            continue
        token = data.get('csrfToken')
        valid_token = token if (isinstance(token, str) and re.fullmatch(r'[A-Za-z0-9_-]{16,256}', token)) else None
        return valid_token
    return None


_ENDPOINT_CACHE_TTL = 3.0
_ENDPOINT_NEGATIVE_CACHE_TTL = 2.0
_ENDPOINT_CACHE = {}
_ENDPOINT_CACHE_LOCK = threading.Lock()


def _endpoint_runtime_signature():
    """Capture active probe callables/env so test monkeypatches never hit stale cache."""
    desktop_probe = None
    macos_env_probe = None
    if sys.platform == 'linux':
        mod = sys.modules.get('bridge.platforms.linux.desktop')
        desktop_probe = getattr(mod, '_process_rows', None) if mod is not None else None
    elif sys.platform == 'darwin':
        mod = sys.modules.get('bridge.platforms.macos.desktop')
        desktop_probe = getattr(mod, '_process_rows', None) if mod is not None else None
        env_mod = sys.modules.get('bridge.platforms.macos.codex_daemon_env')
        macos_env_probe = getattr(env_mod, '_environment', None) if env_mod is not None else None
    elif sys.platform == 'win32':
        mod = sys.modules.get('bridge.platforms.windows.desktop')
        desktop_probe = getattr(mod, '_rows', None) if mod is not None else None
    home_attr = Path.__dict__.get('home') if isinstance(Path, type) else getattr(Path, 'home', None)
    return (
        (sys.platform, os.environ.get('APPDATA', '') if sys.platform == 'win32' else ''),
        (_candidates, _identity, _listener, _trusted_image, _csrf_token, _daemon_hub_token,
         Path, home_attr, desktop_probe, macos_env_probe),
    )


def _signature_matches(left, right):
    return left[0] == right[0] and all(a is b for a, b in zip(left[1], right[1]))


def invalidate_endpoint_cache(surface=None):
    """Clear cached Antigravity endpoint entries globally or for one surface."""
    with _ENDPOINT_CACHE_LOCK:
        if surface is None:
            _ENDPOINT_CACHE.clear()
        else:
            for key in [k for k in _ENDPOINT_CACHE if k[0] == surface]:
                _ENDPOINT_CACHE.pop(key, None)
    if surface is None:
        with _APPIMAGE_TRUST_CACHE_LOCK:
            _APPIMAGE_TRUST_CACHE.clear()
        with _UNPACKED_MANIFEST_CACHE_LOCK:
            _UNPACKED_MANIFEST_CACHE.clear()
        with _LISTENER_FD_HINT_LOCK:
            _LISTENER_FD_HINT.clear()


def endpoint(surface, home, *, expected_identity=None):
    """Return one same-user, same-surface server, or fail without contacting it."""
    resolved_home = Path(home).resolve()
    if resolved_home != Path.home().resolve():
        raise ValueError('Antigravity 本机控制只支持当前系统用户资料')
    data_name = {'app': 'antigravity', 'ide': 'antigravity-ide', 'cli': 'antigravity-cli'}.get(surface)
    if not data_name:
        raise ValueError('Antigravity 来源无效')

    cache_key = (surface, str(resolved_home))
    sig = _endpoint_runtime_signature()
    now = time.monotonic()
    cached = None
    with _ENDPOINT_CACHE_LOCK:
        entry = _ENDPOINT_CACHE.get(cache_key)
        if entry is not None:
            if not _signature_matches(entry['signature'], sig):
                _ENDPOINT_CACHE.pop(cache_key, None)
            elif entry.get('negative'):
                if expected_identity is None and (now - entry['verified_at']) < _ENDPOINT_NEGATIVE_CACHE_TTL:
                    raise ValueError(entry['error'])
                _ENDPOINT_CACHE.pop(cache_key, None)
            elif (now - entry['verified_at']) < _ENDPOINT_CACHE_TTL and (
                expected_identity is None or entry['identity'] == expected_identity
            ):
                cached = entry
            else:
                _ENDPOINT_CACHE.pop(cache_key, None)

    if cached is not None:
        try:
            pid = cached['pid']
            if (_identity(pid) == cached['identity'] and _trusted_image(cached['identity']['image'], pid=pid)
                    and _listener(pid, cached['port'], cached['identity']['image'])):
                return {
                    'address': cached['address'],
                    'token': cached['token'],
                    'identity': dict(cached['identity']),
                    'surface': cached['surface'],
                }
        except (OSError, ValueError):
            pass
        with _ENDPOINT_CACHE_LOCK:
            if _ENDPOINT_CACHE.get(cache_key) is cached:
                _ENDPOINT_CACHE.pop(cache_key, None)

    matches = []
    for pid, args in _candidates():
        # A standalone CLI server has no App directory flag. Require both
        # its exact server argv and its own PID-bound daemon record.
        shared_cli = surface == 'cli' and args[-2:] == ['server', 'run']
        if not shared_cli and _flag(args, '--app_data_dir') != data_name:
            continue
        try:
            before = _identity(pid)
        except (OSError, ValueError):
            continue
        if not _trusted_image(before['image'], pid=before['pid']):
            continue
        if shared_cli:
            image = Path(before['image'])
            if (image.name.casefold() not in ('agy', 'agy.exe') or
                    args[:-2] not in ([], [str(image)], [image.name])):
                continue
            token = _daemon_hub_token(home, data_name, pid, shared_cli=True)
        else:
            token = _csrf_token(before['pid'], args) or _daemon_hub_token(home, data_name, before['pid'])
        if not token or not re.fullmatch(r'[A-Za-z0-9_-]{16,256}', token):
            continue
        # Read only the matching product's log. A log port alone is never
        # sufficient: the listener must belong to this exact process generation.
        if Path(before['image'].removesuffix(' (deleted)')).name.casefold() in ('agy', 'agy.exe'):
            # The official IDE launches agy --hub with app_data_dir=antigravity.
            # Its hub port serves the UI; use its separately logged native LS
            # HTTP listener and the existing LanguageServerService protocol.
            root = Path(home)/'.gemini'/data_name
            logs = [root/'cli.log', *sorted((root/'log').glob('cli-*.log'), reverse=True)[:3]]
            if shared_cli:
                logs.append(root/'daemon/cli-server.log')
        elif sys.platform == 'darwin':
            logs = [Path(home)/'Library/Logs'/('Antigravity' if surface == 'app' else 'Antigravity IDE')/'language_server.log']
        elif sys.platform == 'win32':
            logs = [Path(os.environ.get('APPDATA', ''))/('Antigravity' if surface == 'app' else 'Antigravity IDE')/'logs/language_server.log']
        else:
            logs = [Path(home)/'.config'/('Antigravity' if surface == 'app' else 'Antigravity IDE')/'logs/language_server.log']
        ports = set()
        for log in logs:
            if log.is_file():
                ports.update(_log_ports(log))
        for port in ports:
            try:
                if 1024 <= port <= 65535 and _listener(pid, port, before['image']) and _identity(pid) == before:
                    matches.append({'address': 'http://127.0.0.1:%d' % port, 'token': token,
                                    'identity': before, 'surface': surface})
            except (OSError, ValueError):
                continue  # An old log port is not a current native endpoint.
    if len(matches) != 1:
        error_msg = '未找到唯一、同用户且属于此来源的 Antigravity 原生服务；请在电脑打开相应应用'
        with _ENDPOINT_CACHE_LOCK:
            _ENDPOINT_CACHE[cache_key] = {
                'negative': True,
                'error': error_msg,
                'verified_at': time.monotonic(),
                'signature': sig,
            }
        raise ValueError(error_msg)
    match = matches[0]
    match_port = int(match['address'].rsplit(':', 1)[1])
    with _ENDPOINT_CACHE_LOCK:
        _ENDPOINT_CACHE[cache_key] = {
            'pid': match['identity']['pid'],
            'identity': dict(match['identity']),
            'port': match_port,
            'token': match['token'],
            'address': match['address'],
            'surface': match['surface'],
            'verified_at': time.monotonic(),
            'signature': sig,
        }
    return {
        'address': match['address'],
        'token': match['token'],
        'identity': dict(match['identity']),
        'surface': match['surface'],
    }


def verify_endpoint(value):
    before = value['identity']
    port = int(value['address'].rsplit(':', 1)[1])
    if (_identity(before['pid']) != before or not _trusted_image(before['image'], pid=before['pid']) or
            not _listener(before['pid'], port, before['image'])):
        raise ValueError('Antigravity 原生服务进程已变化，请重新连接')
