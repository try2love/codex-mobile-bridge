"""Discover installed desktops without launching them or reading credentials."""
import os
import sys
from copy import deepcopy
from pathlib import Path

from bridge.clients.claude.setup import claude_data_home
from bridge.platforms import discovery as native_discovery, discovery_file, stat_fingerprint
from bridge.platforms.windows.discovery_ext import windows_installations
from bridge.platforms.antigravity import installation as antigravity_installation

# Revisit negative and history-only rows once when installation rules change.
DISCOVERY_REVISION = 4

NAMES = {'codex': 'Codex', 'claude': 'Claude Desktop', 'deepseek': 'DeepSeek Harness', 'zcode': 'ZCode'}
BUNDLE_IDS = {'codex': 'com.openai.codex', 'claude': 'com.anthropic.claudefordesktop',
              'deepseek': 'com.deepseek.dsh', 'zcode': 'dev.zcode.app'}
APP_NAMES = {'codex': ('Codex', 'ChatGPT'), 'claude': ('Claude', 'Claude Desktop'),
             'deepseek': ('DSH Desktop', 'DeepSeek Harness', 'DeepSeekHarness', 'deepseek-harness'), 'zcode': ('ZCode',),
             'antigravity': ('Antigravity', 'Antigravity IDE')}


def inventory_preferences(preferences):
    """Installation inputs only; never persist credentials with the inventory."""
    return deepcopy({key: value for key, value in preferences.items()
                     if value and (key.endswith(('Home', 'Application', 'Applications', 'Executable')) or key in ('desktopInstallation', 'claudeInstallation', 'desktopExecutableSource'))})


def inventory_current(config, preferences):
    rows = config.get('discovered')
    if (config.get('discoveryRevision') != DISCOVERY_REVISION or not isinstance(rows, dict) or
            not all(isinstance(rows.get(name), dict) for name in ('codex', 'claude', 'deepseek')) or
            config.get('discoveryPreferences') != inventory_preferences(preferences)):
        return False
    for row in rows.values():
        if not isinstance(row, dict):
            return False
        for native in [row, *row.get('installations', {}).values()]:
            executable = native.get('executable')
            if (native.get('installed', True) and executable and not row.get('pendingInstallation')
                    and not discovery_file(Path(executable))):
                return False
    return (config.get('discoveryFingerprint', {}) == inventory_fingerprint(rows, preferences) and
            config.get('discoveryPackages', {}) == inventory_registration(rows))


def inventory_registration(rows):
    if sys.platform != 'win32':
        return {}
    families = {native['packageFamilyName'] for row in rows.values()
                for native in (row, row.get('pendingInstallation') or {}) if native.get('packageFamilyName')}
    return native_discovery('win32').package_registration_fingerprint(families)


def inventory_fingerprint(rows, preferences):
    """Cheap installation change evidence, never task or process evidence."""
    paths, version_roots = set(), set()
    for row in rows.values():
        paths.update(Path(value) for value in row.get('installationWatchPaths', []))
        pending = row.get('pendingInstallation') or {}
        for native in [row, *row.get('installations', {}).values(), pending, *pending.get('installations', {}).values()]:
            for watch in native.get('missingInstallationPaths', {}).values():
                paths.update(Path(value) for value in watch)
            for key in ('application', 'executable', 'runtime', 'discoveryPath', 'discoveryFile'):
                value = native.get(key)
                if not value:
                    continue
                path = Path(value).expanduser()
                paths.add(path)
                if path.suffix == '.app':
                    paths.add(path/'Contents/Info.plist')
                if key == 'executable':
                    paths.update((path.parent/'resources/app.asar', path.parent/'resources/app/product.json',
                                  path.parent/'agy.version.json'))
                    for parent in path.parents:
                        if parent.suffix == '.app':
                            paths.add(parent/'Contents/Info.plist')
                        if parent.name.startswith('app-') or discovery_file(parent/'AppxManifest.xml'):
                            paths.add(parent.parent)
                            version_roots.add(parent.parent)
                            paths.add(parent/'AppxManifest.xml')
    for key, value in inventory_preferences(preferences).items():
        if key.endswith(('Application', 'Executable')) and isinstance(value, str):
            paths.add(Path(value).expanduser())
        elif key.endswith('Applications') and isinstance(value, dict):
            paths.update(Path(item).expanduser() for item in value.values() if isinstance(item, str))
    result = {}
    for path in sorted(paths):
        try:
            values = path.lstat(), path.stat()
            result[str(path)] = [list(stat_fingerprint(value)) for value in values]
            if path in version_roots:
                # Directory timestamps can collide during a fast side-by-side update.
                # A protected package root may expose stat metadata but deny enumeration.
                try:
                    children = sorted(child.name for child in path.iterdir())
                except OSError:
                    # Keep unavailable directory membership as change evidence;
                    # package registration remains authoritative for Store updates.
                    children = None
                result[str(path)].append(children)
        except FileNotFoundError:
            result[str(path)] = None
        except OSError:
            # An unreadable installation is still change evidence; never fail the scan.
            result[str(path)] = 'unreadable'
    return result


def _path(value, home):
    value = str(value).strip() if value is not None else ''
    if not value:
        return None
    if value == '~' or value.startswith('~/') or value.startswith('~\\'):
        return (home/value[2:]).resolve() if len(value) > 1 else home
    return Path(value).expanduser().resolve()


def _candidate(path, provider, platform, *, automatic=True):
    if platform == 'darwin':
        return native_discovery(platform).candidate(path, BUNDLE_IDS[provider])
    if platform == 'linux':
        return native_discovery(platform).candidate(path, provider, automatic=automatic)
    if provider == 'zcode' and (path.name.lower() != 'zcode.exe' or not discovery_file(path.parent/'resources/app.asar')):
        return None
    if discovery_file(path):
        return {'application': str(path), 'executable': str(path), 'version': ''}
    return None


def _runtime(executable, platform, env=None):
    native = native_discovery(platform)
    for candidate in native.runtime_candidates(Path(executable)):
        try:
            if candidate.is_file() and candidate.resolve() != Path(executable).resolve():
                if platform == 'win32':
                    return str(native.installed_runtime(candidate, env=env) or '')
                return str(candidate)
        except (OSError, RuntimeError):
            continue
    return ''


def discover_clients(preferences=None, *, platform=None, home=None, env=None, applications=None, windows_inventory=None):
    """Return safe installation metadata; absence never creates a new data home.

    ``applications`` overrides macOS application roots for packaged smoke tests.
    Saved application paths take precedence. A rescan performs fresh filesystem
    checks so a client installed since gateway startup is discovered immediately.
    """
    preferences = preferences or {}
    native_windows = env is None
    platform, home, env = platform or sys.platform, Path(home or Path.home()).resolve(), os.environ if env is None else env
    roots = [Path(p) for p in applications] if applications is not None else [Path('/Applications'), home/'Applications']
    homes = {'codex': _path(preferences.get('codexHome') or env.get('CODEX_HOME'), home) or home/'.codex',
             'deepseek': _path(preferences.get('deepseekHome') or env.get('DSH_HOME'), home) or home/'.dsh'}
    native = native_discovery(platform)
    entries = tuple(native.desktop_entries(home, env)) if platform == 'linux' else ()
    if platform == 'win32' and windows_inventory is None:
        windows_inventory = windows_installations() if native_windows else {}
    homes['zcode'] = home/'.zcode/v2'
    homes['claude'] = native.claude_home(home, env)
    result = {}
    for provider, name in NAMES.items():
        if provider == 'zcode' and platform not in ('darwin', 'win32', 'linux'):
            continue
        override = preferences.get(provider+'Application') or preferences.get(provider+'Executable')
        if provider == 'codex':
            override = override or preferences.get('desktopExecutable')
        try:
            explicit = _path(override, home)
        except (OSError, RuntimeError):
            # An unresolved preference cannot establish a replacement's identity.
            explicit = None
        # Legacy Codex executable hints are still useful for discovery, but
        # cannot authorize a different program for an explicit manual selection.
        pinned = override and (provider != 'codex' or preferences.get('desktopExecutableSource') == 'manual')
        candidates = [explicit] if explicit else []
        metadata = {}
        if platform == 'darwin':
            if not pinned:
                candidates.extend(native.candidates(APP_NAMES[provider], roots))
        elif platform == 'win32':
            for row in native.registered_candidates(provider, windows_inventory or {}):
                path = Path(row['executable'])
                if not pinned:
                    candidates.append(path)
                elif explicit and row.get('packageFamilyName'):
                    # The registered path can be a Store junction to the selected image.
                    try:
                        path = path.resolve(strict=True)
                    except (OSError, RuntimeError):
                        continue
                metadata.setdefault(path, {}).update({key: value for key, value in row.items() if key != 'executable'})
            selected = preferences.get('desktopInstallation' if provider == 'codex' else provider+'Installation', {})
            if explicit and selected.get('executable') == str(explicit) and selected.get('packageFamilyName'):
                matches = [path for path, info in metadata.items()
                           if info.get('packageFamilyName') == selected['packageFamilyName']
                           and info.get('applicationUserModelId') and
                           (not selected.get('applicationUserModelId') or
                            info['applicationUserModelId'] == selected['applicationUserModelId'])]
                if len(matches) == 1:
                    candidates.insert(0, matches[0])
            if not pinned:
                candidates.extend(native.candidates(provider, APP_NAMES[provider], home, env))
        elif platform == 'linux' and not pinned:
            candidates += list(native.candidates(provider, APP_NAMES[provider], home, env, metadata=metadata, entries=entries))
        found = next(({**row, **metadata.get(path, {}), 'discoveryPath': str(path)} for path in dict.fromkeys(candidates)
                      if (row := _candidate(path, provider, platform, automatic=path != explicit))), {})
        if explicit and found and found.get('executable') != str(explicit):
            bundle = next((path for path in (explicit, *explicit.parents) if path.suffix == '.app'), None)
            if ((platform == 'darwin' and bundle and found.get('application') == str(bundle)) or
                    (platform == 'win32' and candidates[0] != explicit and found.get('executable') == str(candidates[0]))):
                found['replacesExecutable'] = str(explicit)
        if provider == 'zcode' and not found:
            continue
        if provider == 'claude':
            explicit_home = _path(preferences.get('claudeHome'), home)
            homes['claude'] = explicit_home or (claude_data_home(found['executable'], homes['claude'], platform,
                                                env=env, package_family=found.get('packageFamilyName'),
                                                inspect_running=native_windows or platform != 'win32')
                                                if found else homes['claude'])
        row = {'id': provider, 'name': name, 'installed': bool(found), 'application': '', 'executable': '',
               'dataDirectory': str(homes[provider]), **found}
        if provider == 'codex':
            row['runtime'] = _runtime(row['executable'], platform, env) if found else ''
        elif provider == 'deepseek':
            row['desktopProfileReady'] = (homes[provider]/'profiles/desktop/cordis.patch.yml').is_file()
        elif provider == 'claude':
            row['dataDirectoryExplicit'] = explicit_home is not None
        result[provider] = row
    agy_home = _path(preferences.get('antigravityHome') or env.get('ANTIGRAVITY_HOME'), home) or home
    agy_surfaces = [agy_home/'.gemini/antigravity', agy_home/'.gemini/antigravity-ide', agy_home/'.gemini/antigravity-cli']
    agy_installations = {}
    agy_metadata = {}
    saved = preferences.get('antigravityApplications') or {}
    pinned = {surface: Path(path) for surface, path in saved.items()
              if isinstance(path, str) and path} if isinstance(saved, dict) else {}
    agy_candidates = list(pinned.values())
    if preferences.get('antigravityApplication'):
        agy_candidates.append(Path(preferences['antigravityApplication']))
    if platform == 'darwin':
        agy_candidates.extend(native.candidates(APP_NAMES['antigravity'], roots))
    elif platform == 'win32':
        agy_candidates.extend(native.candidates('antigravity', APP_NAMES['antigravity'], home, env))
    elif platform == 'linux':
        agy_candidates.extend(native.candidates('antigravity', APP_NAMES['antigravity'], home, env,
                                                metadata=agy_metadata, entries=entries))
    suffix = '.exe' if platform == 'win32' else ''
    agy_candidates.extend((agy_home/('.gemini/bin/agy'+suffix), agy_home/('.antigravity/antigravity/bin/agy'+suffix)))
    for path in dict.fromkeys(agy_candidates):
        found = native.candidate(path, 'antigravity') if platform == 'linux' else antigravity_installation(path, platform=platform)
        if found:
            # Each surface has its own pin. Never substitute another program when one disappears.
            if pinned.get(found['surface'], path) != path or (path in pinned.values() and found['surface'] not in pinned):
                continue
            agy_installations.setdefault(found['surface'], {**found, **agy_metadata.get(path, {}), 'discoveryPath': str(path)})
    history = any((s/'conversation_summaries.db').is_file() or (s/'brain').is_dir() for s in agy_surfaces)
    if history or agy_installations:
        selected = next(iter(agy_installations.values()), {})
        result['antigravity'] = {
            'id': 'antigravity', 'name': 'Antigravity', 'installed': True,
            'application': '', 'executable': '', **selected,
            'installations': agy_installations,
            'dataDirectory': str(agy_surfaces[0]),
            'historyAvailable': history,
        }
    return result
