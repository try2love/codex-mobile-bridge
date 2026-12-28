"""Windows process inventory and graceful desktop lifecycle primitives."""
import ctypes
import json
import os
import re
import subprocess
from ctypes import wintypes
from pathlib import Path


def image_key(path):
    """Compare resolved Win32 and CIM images without changing the launch path."""
    name = os.fspath(path)
    # CIM can preserve the extended drive prefix that the native query drops.
    # Removing it unconditionally can change the meaning of a path on Windows.
    if re.match(r'^\\\\\?\\[A-Za-z]:\\', name):
        try:
            if os.path.samefile(name, name[4:]):
                name = name[4:]
        except OSError:
            pass
    return os.path.normcase(name)


def matches_installation_file(argument, selected):
    """Match an argv path to an already selected file, not a process by name.

    A worker's installation directory matters (relative resources, profiles).
    Accept a verified local alias, not a different tree containing a hard link.
    """
    if os.fspath(argument) == os.fspath(selected):
        return True
    try:
        left, right = Path(argument), Path(selected)
        if not left.is_absolute() or not right.is_absolute():
            return False
        if os.name == 'nt' and any(not re.match(r'^(?:\\\\\?\\)?[A-Za-z]:\\', str(p)) for p in (left, right)):
            return False
        return (image_key(left.resolve(strict=True)) == image_key(right.resolve(strict=True))
                and os.path.samefile(left, right))
    except (OSError, ValueError, RuntimeError):
        return False


def _process_ids(kernel):
    capacity = 1024
    used = wintypes.DWORD()
    while True:
        pids = (wintypes.DWORD * capacity)()
        size = ctypes.sizeof(pids)
        if not kernel.K32EnumProcesses(pids, size, ctypes.byref(used)):
            raise ctypes.WinError(ctypes.get_last_error())
        # A full buffer can be truncated without an error.
        if used.value < size:
            return pids[:used.value // ctypes.sizeof(wintypes.DWORD)]
        capacity *= 2


def _process_api():
    kernel = ctypes.WinDLL('kernel32', use_last_error=True)
    dword_ptr = ctypes.POINTER(wintypes.DWORD)
    kernel.K32EnumProcesses.argtypes = [dword_ptr, wintypes.DWORD, dword_ptr]
    kernel.ProcessIdToSessionId.argtypes = [wintypes.DWORD, dword_ptr]
    kernel.OpenProcess.argtypes = [wintypes.DWORD, wintypes.BOOL, wintypes.DWORD]
    kernel.OpenProcess.restype = wintypes.HANDLE
    kernel.QueryFullProcessImageNameW.argtypes = [wintypes.HANDLE, wintypes.DWORD, wintypes.LPWSTR, dword_ptr]
    kernel.GetExitCodeProcess.argtypes = [wintypes.HANDLE, dword_ptr]
    kernel.CloseHandle.argtypes = [wintypes.HANDLE]
    return kernel


def _process_paths():
    """Fresh PID and image pairs for this desktop session, without command lines."""
    try:
        kernel = _process_api()
    except AttributeError as error:
        raise OSError('Windows 进程查询接口不可用') from error
    current = os.getpid()
    own_session, session = wintypes.DWORD(), wintypes.DWORD()
    if not kernel.ProcessIdToSessionId(current, ctypes.byref(own_session)):
        raise ctypes.WinError(ctypes.get_last_error())
    image = ctypes.create_unicode_buffer(32768)
    paths = {}
    for pid in _process_ids(kernel):
        if not pid:
            continue
        # PROCESS_QUERY_INFORMATION. Limited query rights can expose elevated
        # images whose ExecutablePath was unavailable to the CIM caller.
        handle = kernel.OpenProcess(0x0400, False, pid)
        try:
            if not handle or not kernel.ProcessIdToSessionId(pid, ctypes.byref(session)):
                raise ctypes.WinError(ctypes.get_last_error())
            if session.value != own_session.value:
                continue
            length = wintypes.DWORD(len(image))
            if not kernel.QueryFullProcessImageNameW(handle, 0, image, ctypes.byref(length)):
                error = ctypes.get_last_error()
                # An image may disappear while its process handle is still valid.
                # Never treat a generic failure on a live process as proof of exit.
                if error == 31:  # ERROR_GEN_FAILURE
                    code = wintypes.DWORD()
                    if kernel.GetExitCodeProcess(handle, ctypes.byref(code)) and code.value != 259:  # STILL_ACTIVE
                        continue
                raise ctypes.WinError(error)
            paths[pid] = image.value
        except OSError as error:
            # Protected processes and processes that exited during enumeration have no usable path.
            if getattr(error, 'winerror', None) not in (5, 6, 87, 299, 1168):
                raise
        finally:
            if handle:
                kernel.CloseHandle(handle)
    if current not in paths:
        raise OSError('无法核验当前进程清单')
    return paths


def _rows(commands=False, timeout=15):
    """Shared by desktop matching and Antigravity's direct candidate discovery."""
    if commands:
        return _cim_rows(commands=True, timeout=timeout)
    try:
        paths = _process_paths()
    except OSError:
        return _cim_rows(timeout=timeout)
    return [{'ProcessId': pid, 'ExecutablePath': image} for pid, image in paths.items()]


def _cim_rows(commands=False, timeout=15):
    fields = 'ProcessId,ExecutablePath' + (',CommandLine' if commands else '')
    script = ('[Console]::OutputEncoding=[System.Text.UTF8Encoding]::new(); $s=(Get-Process -Id $PID).SessionId; '
              'Get-CimInstance Win32_Process | Where-Object {$_.SessionId -eq $s -and $_.ExecutablePath} | '
              'Select-Object '+fields+' | ConvertTo-Json -Compress')
    response = subprocess.run(['powershell.exe', '-NoProfile', '-NonInteractive', '-Command', script],
                              capture_output=True, text=True, encoding='utf-8', timeout=timeout,
                              creationflags=subprocess.CREATE_NO_WINDOW, check=True)
    rows = json.loads(response.stdout or '[]')
    return [rows] if isinstance(rows, dict) else rows


def process_inventory(executables, *, timeout=None, strict=False):
    """Use one CIM snapshot. Display callers require a fully readable inventory."""
    result = {Path(path): {'pids': [], 'commands': {}} for path in executables}
    if not result:
        return result
    targets = {}
    for path, state in result.items():
        targets.setdefault(image_key(path.resolve()), []).append(state)
    for row in _rows(commands=True, timeout=15 if timeout is None else timeout):
        try:
            for state in targets.get(image_key(Path(row['ExecutablePath']).resolve()), ()):
                pid = int(row['ProcessId'])
                state['pids'].append(pid)
                state['commands'][pid] = row.get('CommandLine') or ''
        except (KeyError, TypeError, ValueError, OSError):
            if strict:
                raise
    return result


def processes(matches):
    return [int(row['ProcessId']) for row in _rows() if matches(row['ExecutablePath'])]


def commands(pids):
    script = ('[Console]::OutputEncoding=[System.Text.UTF8Encoding]::new(); '
              '$s=(Get-Process -Id $PID).SessionId; Get-CimInstance Win32_Process | '
              'Where-Object {$_.SessionId -eq $s} | Select-Object ProcessId,CommandLine | ConvertTo-Json -Compress')
    result = subprocess.run(['powershell.exe', '-NoProfile', '-NonInteractive', '-Command', script],
                            capture_output=True, text=True, encoding='utf-8', check=True, timeout=15,
                            creationflags=subprocess.CREATE_NO_WINDOW)
    rows = json.loads(result.stdout or '[]')
    if isinstance(rows, dict): rows = [rows]
    return {int(row['ProcessId']): row.get('CommandLine') or '' for row in rows if int(row['ProcessId']) in pids}


def quit_process(pid):
    script = '$p=Get-Process -Id ([int]$env:CMB_GUI_PID) -ErrorAction Stop; if (-not $p.CloseMainWindow()) {exit 2}'
    subprocess.run(['powershell.exe', '-NoProfile', '-NonInteractive', '-Command', script],
                   env={**os.environ, 'CMB_GUI_PID': str(pid)}, check=True,
                   stdout=subprocess.DEVNULL, stderr=subprocess.DEVNULL,
                   timeout=10, creationflags=subprocess.CREATE_NO_WINDOW)


def terminate(pid):
    subprocess.run(['taskkill.exe', '/PID', str(pid)], check=True,
                   stdout=subprocess.DEVNULL, stderr=subprocess.DEVNULL,
                   timeout=10, creationflags=subprocess.CREATE_NO_WINDOW)


def start(executable, home, environment, *, arguments=(), new_instance=False, environment_unset=()):
    launcher = executable
    if new_instance and any(folder.name.casefold() == 'windowsapps' or (folder/'AppxManifest.xml').is_file()
                            for folder in Path(executable).parents):
        from .discovery_ext import application_execution_alias
        # Resolve the OS registration in the gateway's real environment first.
        # Explorer activation would discard the private environment/arguments
        # and can activate the default instance instead of creating this one.
        launcher = application_execution_alias(executable)
        if launcher is None:
            raise ValueError('无法确认所选应用的独立启动别名，尚未启动默认配置')
    removed = {name.upper() for name in environment_unset}
    inherited = {key: value for key, value in os.environ.items() if key.upper() not in removed}
    return subprocess.Popen([str(launcher), *arguments], cwd=home,
                            env={**inherited, **environment},
                            stdin=subprocess.DEVNULL, stdout=subprocess.DEVNULL,
                            stderr=subprocess.DEVNULL,
                            creationflags=subprocess.CREATE_NEW_PROCESS_GROUP, close_fds=True)
