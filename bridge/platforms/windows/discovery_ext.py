"""Read Windows installation metadata without launching apps or reading profiles."""
import json
import os
import re
import struct
import subprocess
import xml.etree.ElementTree as ET
from pathlib import Path, PureWindowsPath

from bridge.platforms import discovery_file


PRODUCT_NAMES = {'codex': ('Codex', 'ChatGPT'), 'claude': ('Claude', 'Claude Desktop'),
                 'deepseek': ('DSH Desktop', 'DeepSeek Harness', 'DeepSeekHarness', 'deepseek-harness'), 'zcode': ('ZCode',)}
PACKAGE_NAMES = {'openai.codex': 'codex', 'claude': 'claude'}

# Appx registration is readable even when enumerating WindowsApps is forbidden.
# Each source can fail independently; a portable running app needs no registration.
# Do not use CIM command lines here: installation discovery needs only GUI paths.
INVENTORY_SCRIPT = r'''
[Console]::OutputEncoding = [System.Text.UTF8Encoding]::new()
$ErrorActionPreference = 'SilentlyContinue'
$result = @{packages=@(); uninstall=@(); appPaths=@(); processes=@()}
try {
    $result.packages = @(Get-AppxPackage -ErrorAction Stop |
        Where-Object {$_.Name -in @('OpenAI.Codex', 'Claude')} |
        Select-Object Name,InstallLocation,PackageFamilyName)
} catch {}
$product = '^(Codex|ChatGPT|Claude( Desktop)?|DSH Desktop|DeepSeek Harness|DeepSeekHarness|deepseek-harness|ZCode)(\s+\d[\w. -]*)?$'
$binary = '^(Codex|ChatGPT|Claude( Desktop)?|DSH Desktop|DeepSeek Harness|DeepSeekHarness|deepseek-harness|ZCode)\.exe$'
foreach ($base in @('HKCU:\Software', 'HKLM:\Software', 'HKCU:\Software\WOW6432Node', 'HKLM:\Software\WOW6432Node')) {
    try {
        $result.uninstall += @(Get-ItemProperty -Path ($base + '\Microsoft\Windows\CurrentVersion\Uninstall\*') |
            Where-Object {$_.DisplayName -match $product} |
            Select-Object DisplayName,InstallLocation,DisplayIcon)
    } catch {}
    try {
        $result.appPaths += @(Get-ChildItem -Path ($base + '\Microsoft\Windows\CurrentVersion\App Paths') |
            Where-Object {$_.PSChildName -match $binary} | ForEach-Object {
                @{Name=$_.PSChildName; Path=$_.GetValue('')}
            })
    } catch {}
}
try {
    $session = (Get-Process -Id $PID).SessionId
    $result.processes = @(Get-Process | Where-Object {
        $_.SessionId -eq $session -and $_.ProcessName -match $product -and $_.Path
    } | Select-Object ProcessName,Path)
} catch {}
$result | ConvertTo-Json -Compress -Depth 4
'''


def windows_installations():
    """Take one bounded, uncached snapshot for all supported desktop products."""
    options = {'creationflags': subprocess.CREATE_NO_WINDOW} if os.name == 'nt' else {}
    try:
        response = subprocess.run(['powershell.exe', '-NoProfile', '-NonInteractive', '-Command', INVENTORY_SCRIPT],
                                  capture_output=True, text=True, encoding='utf-8', timeout=12, **options)
        value = json.loads(response.stdout or '{}')
        return value if isinstance(value, dict) else {}
    except (OSError, ValueError, subprocess.SubprocessError):
        return {}


def package_registration_fingerprint(families):
    """Read only the current user's requested package families, without a scan.

    An empty package list means a successful native query found no registration.
    Native failures propagate so they cannot be mistaken for an uninstall.
    """
    families = set(families)
    if any(not isinstance(family, str) or not re.fullmatch(r'[A-Za-z0-9._-]+', family)
           for family in families):
        raise ValueError('Invalid package family name')
    if not families:
        return {}
    if os.name != 'nt':
        raise OSError('Package registration requires Windows')
    import ctypes
    query = ctypes.WinDLL('kernel32', use_last_error=True).GetPackagesByPackageFamily
    query.argtypes = [ctypes.c_wchar_p, ctypes.POINTER(ctypes.c_uint32), ctypes.POINTER(ctypes.c_wchar_p),
                      ctypes.POINTER(ctypes.c_uint32), ctypes.c_wchar_p]
    query.restype = ctypes.c_long
    result = {}
    for family in sorted(families):
        count, length = ctypes.c_uint32(), ctypes.c_uint32()
        status = query(family, ctypes.byref(count), None, ctypes.byref(length), None)
        if status not in (0, 122):  # ERROR_SUCCESS / ERROR_INSUFFICIENT_BUFFER
            raise ctypes.WinError(status)
        if status == 0 and count.value == 0:
            result[family] = []
            continue
        for attempt in range(2):
            names = (ctypes.c_wchar_p * count.value)()
            buffer = ctypes.create_unicode_buffer(length.value)
            status = query(family, ctypes.byref(count), names, ctypes.byref(length), buffer)
            if status == 0:
                result[family] = sorted(names[:count.value])
                break
            if status != 122 or attempt:
                raise ctypes.WinError(status)
    return result


def _rows(inventory, key):
    value = inventory.get(key, [])
    if isinstance(value, dict):
        value = [value]
    return (row for row in value if isinstance(row, dict)) if isinstance(value, list) else ()


def _product(name, provider):
    if not isinstance(name, str):
        return False
    return any(re.fullmatch(re.escape(alias) + r'(?:\s+\d[\w. -]*)?', name.strip(), re.IGNORECASE)
               for alias in PRODUCT_NAMES[provider])


def _path(value, *, icon=False):
    if not isinstance(value, str) or not value.strip():
        return None
    value = value.strip()
    if icon:
        value = re.sub(r',\s*-?\d+\s*$', '', value)
    value = os.path.expandvars(value.strip().strip('"'))
    path = Path(value)
    return path if path.is_absolute() else None


def _electron(path):
    # codex.exe/claude.exe also name CLIs. Only accept GUI installation evidence.
    return discovery_file(path.parent/'resources/app.asar') or discovery_file(path.parent/'resources/app/package.json')


def legacy_package_application(executable, current):
    """Recover identity for a removed Store GUI saved before source tracking."""
    old, new = Path(executable), Path(current.get('executable', ''))
    family = current.get('packageFamilyName', '')
    aumid = current.get('applicationUserModelId', '')
    # Only confirmed removal permits recovery. Access denied is inconclusive.
    try:
        old.lstat()
    except FileNotFoundError:
        pass
    except OSError:
        return None
    else:
        return None
    if not discovery_file(new) or not _electron(new) or not aumid.startswith(family+'!'):
        return None

    def package(path):
        for folder in path.parents:
            match = re.fullmatch(r'(.+)_(\d+\.\d+\.\d+\.\d+)_(x86|x64|arm|arm64|neutral)_([^_]*)_([a-z0-9]{13})', folder.name)
            if match:
                name, _, architecture, resource, publisher = match.groups()
                return folder, name+'_'+publisher, architecture, resource, path.relative_to(folder)
        return None

    previous, registered = package(old), package(new)
    if not previous or not registered:
        return None
    before, after = previous[0], registered[0]
    if (previous[1:] != registered[1:] or registered[1] != family or
            str(before.parent).casefold() != str(after.parent).casefold()):
        return None
    return {'executable': str(old), 'packageFamilyName': family, 'applicationUserModelId': aumid}


def _has_parameters(element):
    # Application and extension parameters can use different manifest namespaces.
    return any(key.rsplit('}', 1)[-1] == 'Parameters' and value.strip()
               for key, value in element.attrib.items())


def _package_entries(folder, binaries):
    """Resolve one default activation per GUI image, independent of XML order."""
    try:
        with (folder/'AppxManifest.xml').open('rb') as stream:
            content = stream.read(1024 * 1024 + 1)
        if len(content) > 1024 * 1024:
            return
        manifest = ET.fromstring(content)
        names = {name.casefold() for name in binaries}
        defaults = {}
        for app in manifest.findall('{*}Applications/{*}Application'):
            visual = app.find('{*}VisualElements')
            if visual is None or visual.get('AppListEntry', '').casefold() == 'none' or _has_parameters(app):
                continue
            relative = PureWindowsPath(app.get('Executable', ''))
            if (relative.drive or relative.root or '..' in relative.parts or
                    relative.name.casefold() not in names):
                continue
            candidate = folder.joinpath(*relative.parts)
            if _electron(candidate):
                defaults.setdefault(relative, set()).add(app.get('Id', ''))
        # An executable path alone cannot disambiguate multiple default entries.
        for relative, identifiers in defaults.items():
            if len(identifiers) == 1:
                yield folder.joinpath(*relative.parts), next(iter(identifiers))
    except (OSError, ValueError, ET.ParseError):
        return


def application_user_model_id(executable):
    """Resolve only the selected GUI's registered package and manifest entry."""
    executable = Path(executable).resolve()
    if not any((folder/'AppxManifest.xml').is_file() for folder in executable.parents):
        return ''
    matches = set()
    for row in _rows(windows_installations(), 'packages'):
        provider = PACKAGE_NAMES.get(str(row.get('Name', '')).casefold())
        folder, family = _path(row.get('InstallLocation')), row.get('PackageFamilyName')
        if not provider or not folder or not isinstance(family, str) or not re.fullmatch(r'[A-Za-z0-9._-]+', family):
            continue
        if not executable.is_relative_to(folder.resolve()):
            continue
        for candidate, identifier in _package_entries(folder, tuple(name+'.exe' for name in PRODUCT_NAMES[provider])):
            if candidate.resolve() == executable and re.fullmatch(r'[A-Za-z0-9._-]+', identifier):
                matches.add(family+'!'+identifier)
    return next(iter(matches)) if len(matches) == 1 else ''


def process_application_user_model_id(pid):
    """Read the actual package activation without inspecting the command line."""
    import ctypes
    from ctypes import wintypes
    kernel = ctypes.WinDLL('kernel32', use_last_error=True)
    kernel.OpenProcess.argtypes = [wintypes.DWORD, wintypes.BOOL, wintypes.DWORD]
    kernel.OpenProcess.restype = wintypes.HANDLE
    kernel.CloseHandle.argtypes = [wintypes.HANDLE]
    query = kernel.GetApplicationUserModelId
    query.argtypes = [wintypes.HANDLE, ctypes.POINTER(ctypes.c_uint32), wintypes.LPWSTR]
    query.restype = wintypes.LONG
    handle = kernel.OpenProcess(0x1000, False, pid)  # PROCESS_QUERY_LIMITED_INFORMATION
    if not handle:
        return ''
    try:
        length = ctypes.c_uint32()
        if query(handle, ctypes.byref(length), None) != 122 or not length.value:  # ERROR_INSUFFICIENT_BUFFER
            return ''
        value = ctypes.create_unicode_buffer(length.value)
        return value.value if query(handle, ctypes.byref(length), value) == 0 else ''
    finally:
        kernel.CloseHandle(handle)


def _read_app_execution_link(path):
    """Read the OS alias target without resolving or executing its launch shim."""
    import ctypes
    kernel = ctypes.WinDLL('kernel32', use_last_error=True)
    kernel.CreateFileW.argtypes = [ctypes.c_wchar_p, ctypes.c_uint32, ctypes.c_uint32, ctypes.c_void_p,
                                  ctypes.c_uint32, ctypes.c_uint32, ctypes.c_void_p]
    kernel.CreateFileW.restype = ctypes.c_void_p
    kernel.DeviceIoControl.argtypes = [ctypes.c_void_p, ctypes.c_uint32, ctypes.c_void_p, ctypes.c_uint32,
                                      ctypes.c_void_p, ctypes.c_uint32, ctypes.POINTER(ctypes.c_uint32), ctypes.c_void_p]
    kernel.DeviceIoControl.restype = ctypes.c_int
    kernel.CloseHandle.argtypes = [ctypes.c_void_p]
    handle = kernel.CreateFileW(str(path), 0, 7, None, 3, 0x00200000 | 0x02000000, None)
    if handle == ctypes.c_void_p(-1).value:
        raise ctypes.WinError(ctypes.get_last_error())
    try:
        buffer, length = ctypes.create_string_buffer(16384), ctypes.c_uint32()
        if not kernel.DeviceIoControl(handle, 0x000900a8, None, 0, buffer, len(buffer), ctypes.byref(length), None):
            raise ctypes.WinError(ctypes.get_last_error())
        return buffer.raw[:length.value]
    finally:
        kernel.CloseHandle(handle)


def _execution_link_identity(data):
    """Accept only the observed Windows AppExecLink v3 target representation."""
    if len(data) < 14:
        return None
    tag, size, _, version = struct.unpack('<IHHI', data[:12])
    if tag != 0x8000001b or version != 3 or size + 8 != len(data):
        return None
    try:
        values = data[12:].decode('utf-16-le').split('\0')
    except UnicodeError:
        return None
    if len(values) != 5 or values[-1] or not all(values[:3]):
        return None
    return values[:3]


def application_execution_alias(executable):
    """Require registration, manifest and the actual alias to name the selected GUI."""
    executable = Path(executable).resolve()
    app_id = application_user_model_id(executable)
    local = os.environ.get('LOCALAPPDATA')
    if not app_id or not local or not Path(local).is_absolute():
        return None
    family, identifier = app_id.split('!', 1)
    matches = set()
    for folder in executable.parents:
        try:
            with (folder/'AppxManifest.xml').open('rb') as stream:
                content = stream.read(1024 * 1024 + 1)
            if len(content) > 1024 * 1024:
                continue
            manifest = ET.fromstring(content)
            for app in manifest.findall('{*}Applications/{*}Application'):
                relative = PureWindowsPath(app.get('Executable', ''))
                if (app.get('Id') != identifier or _has_parameters(app)
                        or relative.drive or relative.root or '..' in relative.parts
                        or folder.joinpath(*relative.parts).resolve() != executable):
                    continue
                for extension in app.findall('{*}Extensions/{*}Extension'):
                    target = PureWindowsPath(extension.get('Executable', app.get('Executable', '')))
                    if (extension.get('Category') != 'windows.appExecutionAlias' or target != relative
                            or _has_parameters(extension)):
                        continue
                    for entry in extension.findall('{*}AppExecutionAlias/{*}ExecutionAlias'):
                        name = entry.get('Alias', '')
                        if not re.fullmatch(r'[A-Za-z0-9_.-]+\.exe', name, re.I):
                            continue
                        alias = Path(local)/'Microsoft/WindowsApps'/name
                        try:
                            identity = _execution_link_identity(_read_app_execution_link(alias))
                        except OSError:
                            continue
                        if (identity and identity[:2] == [family, app_id] and Path(identity[2]).is_absolute()
                                and Path(identity[2]).resolve() == executable):
                            matches.add(alias)
        except (OSError, ValueError, ET.ParseError):
            continue
    return next(iter(matches)) if len(matches) == 1 else None


def launch_windows_desktop(executable, *, cancelled=None, require_environment=False, **options):
    """Preserve direct-launch environments, falling back for protected Store apps."""
    def check_cancelled():
        if cancelled is not None and cancelled.is_set():
            raise ValueError('已取消桌面程序启动')
    check_cancelled()
    if require_environment:
        launcher = executable
        if any((folder/'AppxManifest.xml').is_file() for folder in Path(executable).parents):
            launcher = application_execution_alias(executable)
            if launcher is None:
                raise ValueError('无法核验应用启动别名，尚未启动；请检查应用安装与执行别名设置')
        check_cancelled()
        # Activate through the alias without making it argv[0]: the native shell
        # uses that name for its window profile and single-instance identity.
        return subprocess.Popen([str(executable)], executable=str(launcher), **options)
    try:
        return subprocess.Popen([str(executable)], **options)
    except OSError as exc:
        if getattr(exc, 'winerror', None) != 5:
            raise
        app_id = application_user_model_id(executable)
        if not app_id:
            raise
        check_cancelled()
        explorer = Path(os.environ.get('WINDIR') or os.environ.get('SystemRoot') or 'C:/Windows')/'explorer.exe'
        return subprocess.Popen([str(explorer), 'shell:AppsFolder\\'+app_id], **options)


def registered_candidates(provider, inventory):
    """Yield GUI candidates with their safe package metadata, in source order."""
    binaries = tuple(name + '.exe' for name in PRODUCT_NAMES[provider])
    for row in _rows(inventory, 'packages'):
        if PACKAGE_NAMES.get(str(row.get('Name', '')).casefold()) != provider:
            continue
        folder = _path(row.get('InstallLocation'))
        if folder:
            metadata = {'packageFamilyName': row['PackageFamilyName']} if isinstance(row.get('PackageFamilyName'), str) else {}
            for path, identifier in _package_entries(folder, binaries):
                entry = {'executable': str(path), **metadata}
                family = metadata.get('packageFamilyName', '')
                if re.fullmatch(r'[A-Za-z0-9._-]+', family) and re.fullmatch(r'[A-Za-z0-9._-]+', identifier):
                    entry['applicationUserModelId'] = family+'!'+identifier
                yield entry
            # Current Codex Store packages also contain a small Codex.exe shim;
            # ChatGPT.exe is the Electron GUI identified by the package manifest.
            package_binaries = ('ChatGPT.exe', 'Codex.exe') if provider == 'codex' else binaries
            for root in (folder/'app', folder):
                for binary in package_binaries:
                    yield {'executable': str(root/binary), **metadata}
    for row in _rows(inventory, 'uninstall'):
        if not _product(row.get('DisplayName'), provider):
            continue
        location, icon = _path(row.get('InstallLocation')), _path(row.get('DisplayIcon'), icon=True)
        folders = ([location] if location else []) + ([icon.parent] if icon else [])
        for folder in dict.fromkeys(folders):
            for binary in binaries:
                path = folder/binary
                if _electron(path):
                    yield {'executable': str(path)}
    for key, name in (('appPaths', 'Name'), ('processes', 'ProcessName')):
        for row in _rows(inventory, key):
            product = row.get(name, '')
            if key == 'appPaths' and isinstance(product, str):
                product = re.sub(r'\.exe$', '', product, flags=re.IGNORECASE)
            if not _product(product, provider):
                continue
            path = _path(row.get('Path'))
            if path and path.name.casefold() in {binary.casefold() for binary in binaries} and _electron(path):
                yield {'executable': str(path)}
