"""Linux executable, shell-launcher and desktop-entry discovery."""
import configparser
import os
import shlex
import shutil
from pathlib import Path

BINARIES = {'codex': ('ChatGPT', 'chatgpt', 'Codex', 'codex-desktop', 'codex'),
            'claude': ('claude-desktop', 'Claude', 'claude'),
            'zcode': ('zcode', 'ZCode'),
            'deepseek': ('deepseek-harness', 'DeepSeek Harness', 'DeepSeekHarness', 'dsh-desktop'),
            'antigravity': ('Antigravity.AppImage', 'Antigravity', 'antigravity', 'antigravity-app', 'antigravity-ide', 'Antigravity IDE')}
_WRAPPER_EXECUTABLES = frozenset({'env', 'sh', 'bash'})
_RESOLVED_WRAPPERS = _WRAPPER_EXECUTABLES | frozenset({'dash'})


def candidate(path, provider):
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
                        return candidate(sibling, provider)
            return None
        if provider == 'zcode':
            from bridge.platforms.linux.zcode_pipe import installation
            return installation(path)
        if provider == 'antigravity':
            from bridge.platforms.antigravity import installation
            return installation(path, platform='linux')
        # A PATH codex/claude command can be a standalone CLI. Only accept
        # these ambiguous names when an Electron desktop package is present.
        if path.name in ('codex', 'claude') and not (path.parent/'resources/app.asar').is_file():
            return None
    except (OSError, RuntimeError):
        return None
    if path.is_file():
        return {'application': str(path), 'executable': str(path), 'version': ''}
    return None


def candidates(provider, app_names, home, env, *, metadata=None):
    names = BINARIES[provider]
    folders = ('/opt', '/usr/lib', '/usr/local/lib', '/usr/share', str(home/'.local/share')) if provider == 'antigravity' else ('/opt', '/usr/lib', '/usr/local/lib', str(home/'.local/share'))
    for folder in folders:
        for name in (*app_names, *names):
            for binary in names:
                yield Path(folder)/name/binary
    if provider == 'antigravity':
        # 常见 Linux AppImage 存放目录 ~/Applications
        for binary in names:
            yield home/'Applications'/binary
    for name in names:
        executable = shutil.which(name, path=env.get('PATH', ''))
        if executable:
            yield Path(executable)
    # Desktop entries also cover AppImages and nonstandard install locations.
    directories = [Path(env.get('XDG_DATA_HOME') or home/'.local/share')]
    directories += [Path(p) for p in env.get('XDG_DATA_DIRS', '/usr/local/share:/usr/share').split(':') if p]
    accepted = {name.casefold() for name in (*app_names, *names)}
    for directory in directories:
        try:
            entries = (directory/'applications').glob('*.desktop')
            for path in entries:
                config = configparser.ConfigParser(interpolation=None, strict=False)
                try:
                    config.read(path, encoding='utf-8')
                    entry = config['Desktop Entry']
                    if entry.get('Name', '').casefold() not in accepted or entry.get('Type') != 'Application':
                        continue
                    parts = shlex.split(entry.get('Exec', ''))
                    if not parts or Path(parts[0]).name in _WRAPPER_EXECUTABLES:
                        continue
                    executable = parts[0] if Path(parts[0]).is_absolute() else shutil.which(parts[0], path=env.get('PATH', ''))
                    if executable and Path(executable).name not in _WRAPPER_EXECUTABLES:
                        if metadata is not None:
                            metadata.setdefault(Path(executable), {}).setdefault('discoveryFile', str(path))
                        yield Path(executable)
                except (OSError, ValueError, KeyError, configparser.Error):
                    continue
        except OSError:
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
