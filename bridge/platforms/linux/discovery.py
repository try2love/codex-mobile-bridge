"""Linux executable, shell-launcher and desktop-entry discovery."""
import configparser
import os
import shlex
import shutil
from pathlib import Path

from bridge.platforms import antigravity

BINARIES = {'codex': ('ChatGPT', 'chatgpt', 'Codex', 'codex-desktop', 'codex'),
            'claude': ('claude-desktop', 'Claude', 'claude'),
            'zcode': ('zcode', 'ZCode'),
            'deepseek': ('deepseek-harness', 'DeepSeek Harness', 'DeepSeekHarness', 'dsh-desktop'),
            'antigravity': ('Antigravity.AppImage', *antigravity.LINUX_MAINS)}
_WRAPPER_EXECUTABLES = frozenset({'env', 'sh', 'bash'})
_RESOLVED_WRAPPERS = _WRAPPER_EXECUTABLES | frozenset({'dash'})


def candidate(path, provider, *, automatic=True):
    # PATH and desktop entries often point at a shell launcher. Match the
    # actual GUI binary so /proc process detection and lifecycle agree.
    try:
        original_name = Path(path).name
        path = path.resolve()
        if original_name in _WRAPPER_EXECUTABLES or path.name in _RESOLVED_WRAPPERS:
            return None
        if not path.is_file() or not os.access(path, os.X_OK):
            return None
        with path.open('rb') as stream:
            script = stream.read(2) == b'#!'
        if script:
            for name in BINARIES[provider]:
                sibling = path.parent/name
                if sibling.resolve() == path or not sibling.is_file() or not os.access(sibling, os.X_OK):
                    continue
                with sibling.open('rb') as stream:
                    if stream.read(4) == b'\x7fELF':
                        found = candidate(sibling, provider, automatic=automatic)
                        if found:
                            return found
            return None
        if provider == 'zcode':
            from bridge.platforms.linux.zcode_pipe import installation
            return installation(path)
        if provider == 'antigravity':
            return antigravity.installation(path, platform='linux')
        # A menu label or symlink can point at an unrelated utility. Type 2
        # identifies a renamed package as a candidate only, never as an RPC peer.
        if automatic and path.name not in BINARIES[provider]:
            from bridge.platforms.linux import appimage
            if not appimage.is_type2(path):
                return None
        # A PATH codex/claude command can be a standalone CLI. Only accept
        # these ambiguous names when an Electron desktop package is present.
        if path.name in ('codex', 'claude') and not (path.parent/'resources/app.asar').is_file():
            return None
    except (OSError, RuntimeError):
        return None
    if path.is_file():
        return {'application': str(path), 'executable': str(path), 'version': ''}
    return None


def desktop_application(path, provider):
    """Only accept the actual desktop image, never a shell or .desktop launcher."""
    from bridge.platforms.linux import appimage
    with path.open('rb') as stream:
        if stream.read(4) != b'\x7fELF':
            return False
    if appimage.is_type2(path):
        return any((appimage.metadata(path, name+'.desktop') or {}).get('name', '').casefold() in
                   {alias.casefold() for alias in BINARIES[provider]} for name in BINARIES[provider])
    return path.name in BINARIES[provider] and any(
        member.is_file() and member.resolve(strict=True).is_relative_to(path.parent)
        for member in (path.parent/'resources/app.asar', path.parent/'resources/app/package.json'))


def desktop_entries(home, env):
    """Read the XDG menu once for this discovery pass. Never execute or persist Exec."""
    directories = [Path(env.get('XDG_DATA_HOME') or home/'.local/share')]
    directories += [Path(p) for p in env.get('XDG_DATA_DIRS', '/usr/local/share:/usr/share').split(':') if p]
    for directory in dict.fromkeys(directories):
        try:
            for path in (directory/'applications').glob('*.desktop'):
                config = configparser.ConfigParser(interpolation=None, strict=False)
                try:
                    if not path.is_file():
                        continue
                    config.read(path, encoding='utf-8')
                    entry = config['Desktop Entry']
                    if entry.get('Type') == 'Application':
                        yield entry.get('Name', '').casefold(), entry.get('Exec', ''), path
                except (OSError, ValueError, KeyError, configparser.Error):
                    continue
        except OSError:
            continue


def candidates(provider, app_names, home, env, *, metadata=None, entries=None):
    names = BINARIES[provider]
    folders = ('/opt', '/usr/lib', '/usr/local/lib')
    if provider == 'antigravity':
        folders += ('/usr/share',)
        app_names = (*app_names, *antigravity.LINUX_DESKTOP_NAMES)
    labels = tuple(dict.fromkeys((*app_names, *names)))
    for folder in (*folders, home/'.local/share'):
        for name in labels:
            for binary in names:
                yield Path(folder)/name/binary
    if provider == 'antigravity':
        for binary in names:
            yield home/'Applications'/binary
    for name in names:
        executable = shutil.which(name, path=env.get('PATH', ''))
        if executable:
            yield Path(executable)
    accepted = {name.casefold() for name in labels}
    if entries is None:
        entries = desktop_entries(home, env)
    for label, command, path in entries:
        if label not in accepted:
            continue
        try:
            parts = shlex.split(command)
            if not parts or Path(parts[0]).name in _WRAPPER_EXECUTABLES:
                continue
            executable = parts[0] if Path(parts[0]).is_absolute() else shutil.which(parts[0], path=env.get('PATH', ''))
            if executable and Path(executable).name not in _WRAPPER_EXECUTABLES:
                if metadata is not None:
                    metadata.setdefault(Path(executable), {}).setdefault('discoveryFile', str(path))
                yield Path(executable)
        except (OSError, ValueError):
            continue


def codex_candidates(runtime):
    for parent in list(runtime.parents)[:4]:
        for name in ('chatgpt', 'ChatGPT', 'codex-desktop', 'codex'):
            yield parent/name


def runtime_candidates(executable):
    for folder in (executable.parent/'resources', executable.parent):
        for name in ('codex-cli/bin/codex', 'codex'):
            yield folder/name


def claude_home(home, env):
    return Path(env.get('XDG_CONFIG_HOME') or home/'.config')/'Claude'
