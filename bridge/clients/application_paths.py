"""Local desktop program selection. Never change a profile, enablement or login."""
from contextlib import ExitStack
import os
from pathlib import Path
import sys

from bridge.clients.desktop_app import DesktopApp, process_inventory
from bridge.clients.discovery import BUNDLE_IDS, NAMES
from bridge.platforms import discovery
from bridge.platforms.antigravity import installation as antigravity_installation


APPLICATIONS = {(family, ''): name for family, name in NAMES.items()}
APPLICATIONS.update({('antigravity', 'app'): 'Antigravity App', ('antigravity', 'ide'): 'Antigravity IDE',
                     ('antigravity', 'cli'): 'Antigravity CLI'})


def _local(path):
    return (path.is_absolute() and not str(path).startswith(('//', '\\\\'))
            and (sys.platform != 'win32' or discovery('win32').local_application_path(path)))


def validate_application(value, family, surface):
    if (not isinstance(value, str) or not value.strip() or len(value) > 32767
            or any(ord(char) < 32 or ord(char) == 127 for char in value)):
        raise ValueError('请填写本机程序的完整路径')
    try:
        path = Path(value.strip())
        if not _local(path):
            raise ValueError('请填写本机程序的完整路径')
        path = path.resolve(strict=True)
        if not _local(path):
            raise ValueError('请填写本机程序的完整路径')
        native = discovery(sys.platform)
        if surface:
            row = antigravity_installation(path)
            if row and row['surface'] != surface:
                row = None
        elif family == 'zcode':
            from bridge.clients.zcode.installation import installation
            row = installation(path)
        elif sys.platform == 'darwin':
            row = native.candidate(path, BUNDLE_IDS[family])
        elif path.is_file() and native.desktop_application(path, family):
            row = {'executable': str(path)}
        else:
            row = None
        if row:
            image = Path(row['executable'])
            program = Path(row.get('application') or image)
            if path in (image, program) and image.is_file() and os.access(image, os.X_OK):
                return str(program), str(image)
    except (OSError, RuntimeError):
        pass
    raise ValueError('无法核验所选程序，请选择已安装的 '+APPLICATIONS[family, surface])


def _saved(manager, family, surface):
    if family == 'codex':
        index = manager.bridge.accounts.index
        return index.get('desktopExecutable') if index.get('desktopExecutableSource') != 'scan' else ''
    if surface:
        pins = manager.config.get('antigravityApplications') or {}
        if surface in pins:
            return pins[surface]
        legacy = manager.config.get('antigravityApplication')
        if legacy and (antigravity_installation(legacy) or {}).get('surface') == surface:
            return legacy
        return ''
    return manager.config.get(family+'Application', '')


def _current(manager, family, surface):
    row = manager.config.get('discovered', {}).get(family, {})
    return row.get('installations', {}).get(surface, {}) if surface else row


def _available(saved, row):
    if not saved:
        return True
    try:
        selected = Path(saved).resolve(strict=True)
        return any(path and selected == Path(path).resolve(strict=True)
                   for path in (row.get('application'), row.get('executable')))
    except (OSError, RuntimeError, ValueError):
        return False


def applications(manager):
    rows = []
    for (family, surface), name in APPLICATIONS.items():
        if family == 'codex' and not manager.bridge:
            continue
        row = _current(manager, family, surface)
        saved = _saved(manager, family, surface) or ''
        detected = row.get('application') or row.get('executable') or ''
        rows.append({'family': family, 'surface': surface, 'name': name, 'application': saved,
                     'detected': detected, 'missing': not _available(saved, row)})
    return {'applications': rows}


def _change_pin(settings, family, surface, path):
    if surface:
        pins = dict(settings.get('antigravityApplications') or {})
        if path:
            pins[surface] = path
        else:
            pins.pop(surface, None)
        legacy = settings.get('antigravityApplication')
        if legacy and (antigravity_installation(legacy) or {}).get('surface') == surface:
            settings.pop('antigravityApplication')
        settings['antigravityApplications'] = pins
    elif path:
        settings[family+'Application'] = path
    else:
        settings.pop(family+'Application', None)


def _check_running(manager, family, surface, image):
    previous = _current(manager, family, surface).get('executable')
    paths = {previous} if previous else set()
    if family == 'codex':
        selected = manager._codex_executable(manager.bridge.accounts)
        if selected:
            paths.add(selected)
    paths = {Path(path).resolve() for path in paths}
    if image:
        paths.discard(Path(image).resolve())
    if not paths and previous and image:
        return
    connected = family == 'zcode' and ((manager.zcode_pipe and manager.zcode_pipe.owner())
                                        or manager._zcode_official_status().get('connected'))
    if connected or (paths and any(state['pids'] for state in process_inventory(paths).values())):
        raise ValueError('原程序仍在运行，请在正常退出后再更换程序路径')


def select(manager, family, surface, value, *, previous=None):
    from bridge.clients.manager import _closing_gate
    manager._require_client_settings()
    accounts = manager.bridge.accounts if family == 'codex' and manager.bridge else None
    if family == 'codex' and not accounts:
        raise ValueError('Codex 账号管理暂不可用')
    path, image = validate_application(value, family, surface) if value is not None else ('', '')
    with manager.client_lock, manager.locks[family], ExitStack() as stack:
        if accounts:
            stack.enter_context(_closing_gate(accounts.gate, opening=True))
            stack.enter_context(_closing_gate(accounts.lock, opening=True))
            accounts.assert_editable()
            if image:
                DesktopApp(image, accounts.home).validate(accounts.runtime)
                path = image
        manager._require_login_idle(family)
        saved = _saved(manager, family, surface) or ''
        if previous is not None and previous != saved:
            raise ValueError('程序路径已变更，请重新打开后再试')
        if path == saved and previous is not None:
            return
        _check_running(manager, family, surface, image)
        if accounts:
            if not image and previous is None:
                # The legacy account action explicitly scans and reports missing installations.
                path = DesktopApp.scan(accounts.runtime, accounts.home)
            original = dict(accounts.index)
            accounts.index.update(desktopExecutable=path, desktopExecutableSource='manual' if image else 'scan')
            try:
                accounts.save()
            except Exception:
                accounts.index = original
                raise
        else:
            updated = dict(manager.config)
            _change_pin(updated, family, surface, path)
            manager._save_client_settings(updated)
            manager.config = updated
        manager.client_cache = None
    manager.scan(scan_wsl=False, inventory_only=True)


def control(manager, value):
    if sys.platform not in ('darwin', 'win32', 'linux') or value.get('action') != 'client-profiles':
        raise ValueError('当前平台不支持选择程序路径')
    fields = {'action', 'operation'}
    if value.get('operation') == 'applications' and set(value) == fields:
        with manager.client_lock:
            return applications(manager)
    if (value.get('operation') != 'set-application' or set(value) != fields | {'family', 'surface', 'application', 'previous'}
            or not all(isinstance(value[key], str) for key in ('family', 'surface', 'previous'))
            or (value['family'], value['surface']) not in APPLICATIONS):
        raise ValueError('程序路径设置无效')
    select(manager, value['family'], value['surface'], value['application'], previous=value['previous'])
    return {'saved': True}
