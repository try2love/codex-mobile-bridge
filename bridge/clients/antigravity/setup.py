"""Isolated Antigravity plugin & hooks installer for Codex Mobile Bridge."""
import json
import os
from pathlib import Path
import shlex
import subprocess
import sys
import tempfile

PLUGIN_DIR_NAME = 'codex-mobile-bridge'
HOOK_NAME = 'codex-mobile-bridge'
PRE_TOOL_MATCHER = (
    'run_command|send_command_input|edit_file|write_file|replace_file_content|'
    'multi_replace_file_content|write_to_file|call_mcp_tool|browser_.*|computer_act|script_run'
)


def _build_hook_command(python_executable, hook_client_path, event, state_dir):
    args = ([str(python_executable), 'antigravity-hook'] if getattr(sys, 'frozen', False) else
            [str(python_executable), str(hook_client_path)]) + [event, '--state-dir', str(state_dir)]
    if os.name == 'nt':
        return subprocess.list2cmdline(args)
    return ' '.join(shlex.quote(part) for part in args)


def build_hooks_manifest(state_dir, *, enabled=True, python_executable=None, hook_client_path=None):
    """Build the Antigravity hooks.json object for the isolated bridge plugin."""
    py_bin = python_executable or sys.executable or 'python3'
    script = Path(hook_client_path or Path(__file__).with_name('hook_client.py')).resolve()
    state_root = Path(state_dir).resolve()

    def cmd(event):
        return _build_hook_command(py_bin, script, event, state_root)

    return {
        HOOK_NAME: {
            'enabled': bool(enabled),
            'SessionStart': [
                {'type': 'command', 'command': cmd('session_start'), 'timeout': 5},
            ],
            'PreToolUse': [
                {
                    'matcher': PRE_TOOL_MATCHER,
                    'hooks': [
                        {'type': 'command', 'command': cmd('pre_tool_use'), 'timeout': 290},
                    ],
                },
            ],
            'PostToolUse': [
                {
                    'matcher': '*',
                    'hooks': [
                        {'type': 'command', 'command': cmd('post_tool_use'), 'timeout': 5},
                    ],
                },
            ],
            'PreInvocation': [
                {'type': 'command', 'command': cmd('pre_invocation'), 'timeout': 5},
            ],
            'PostInvocation': [
                {'type': 'command', 'command': cmd('post_invocation'), 'timeout': 5},
            ],
            'Stop': [
                {'type': 'command', 'command': cmd('stop'), 'timeout': 5},
            ],
        }
    }


def plugin_directory(home=None, *, writable=False):
    base_home = Path(home).expanduser().resolve() if home else Path.home().resolve()
    path = base_home / '.gemini' / 'config' / 'plugins' / PLUGIN_DIR_NAME
    if writable and (path.is_symlink() or path.resolve() != path):
        raise ValueError('Antigravity 插件目录指向其他位置，已保留原配置')
    return path


def inspect_plugin(state_dir, home=None):
    """Inspect whether the isolated bridge plugin is installed and up to date."""
    pdir = plugin_directory(home)
    manifest_path = pdir / 'plugin.json'
    hooks_path = pdir / 'hooks.json'
    if not manifest_path.is_file() or not hooks_path.is_file():
        return {'installed': False, 'enabled': False, 'upToDate': False, 'pluginDir': str(pdir)}
    try:
        hooks_data = json.loads(hooks_path.read_text(encoding='utf-8'))
    except (OSError, ValueError):
        return {'installed': True, 'enabled': False, 'upToDate': False, 'pluginDir': str(pdir)}

    spec = hooks_data.get(HOOK_NAME) if isinstance(hooks_data, dict) else None
    enabled = bool(isinstance(spec, dict) and spec.get('enabled', True) is not False)
    expected = build_hooks_manifest(state_dir, enabled=enabled)
    return {
        'installed': True,
        'enabled': enabled,
        'upToDate': hooks_data == expected,
        'pluginDir': str(pdir),
    }


def _atomic_write_json(path, payload):
    path.parent.mkdir(parents=True, exist_ok=True)
    fd, name = tempfile.mkstemp(dir=path.parent, prefix='.bridge-')
    try:
        with os.fdopen(fd, 'w', encoding='utf-8') as out:
            out.write(json.dumps(payload, ensure_ascii=False, indent=2) + '\n')
        os.replace(name, path)
    finally:
        Path(name).unlink(missing_ok=True)


def _known_hooks(current, state_dir):
    """Match this installation's full generated commands, including older hook sets."""
    spec = current.get(HOOK_NAME) if isinstance(current, dict) else None
    if not isinstance(spec, dict):
        return False
    expected = build_hooks_manifest(state_dir, enabled=spec.get('enabled'))
    if 'PreInvocation' not in spec:
        expected[HOOK_NAME].pop('PreInvocation')
    if current == expected:
        return True
    expected[HOOK_NAME]['PreToolUse'][0]['matcher'] = (
        'run_command|edit_file|write_file|replace_file_content|multi_replace_file_content|write_to_file')
    return current == expected


def ensure_plugin(state_dir, home=None, *, enabled=True, automatic=False):
    """Write or update ~/.gemini/config/plugins/codex-mobile-bridge/{plugin.json,hooks.json}."""
    pdir = plugin_directory(home, writable=True)
    was_present = (pdir / 'plugin.json').is_file() and (pdir / 'hooks.json').is_file()
    plugin_manifest = {
        'name': PLUGIN_DIR_NAME,
        'displayName': 'Codex Mobile Bridge',
        'description': 'Antigravity lifecycle bridge for mobile tool approvals and mid-turn follow-up injection.',
        'version': '1.0.0',
    }
    hooks_manifest = build_hooks_manifest(state_dir, enabled=enabled)

    changes = []
    for target, expected in ((pdir / 'plugin.json', plugin_manifest), (pdir / 'hooks.json', hooks_manifest)):
        conflict = 'Antigravity 插件配置已变化，已保留原配置'
        if target.is_symlink() or (target.exists() and not target.is_file()):
            raise ValueError(conflict)
        current = None
        if target.is_file():
            try:
                current = json.loads(target.read_text(encoding='utf-8'))
            except (OSError, ValueError) as exc:
                raise ValueError(conflict) from exc
            if automatic and current != expected and (target.name != 'hooks.json' or not _known_hooks(current, state_dir)):
                raise ValueError(conflict)
        if current != expected:
            changes.append((target, expected))
    for target, expected in changes:
        _atomic_write_json(target, expected)
    if changes:
        # Report a prepared hook only after re-reading the actual commands.
        installed = inspect_plugin(state_dir, home)
        if (not installed['upToDate'] or installed['enabled'] != bool(enabled)
                or json.loads((pdir / 'plugin.json').read_text(encoding='utf-8')) != plugin_manifest):
            raise ValueError(conflict)

    return {
        'installed': True,
        'enabled': bool(enabled),
        'changed': bool(changes),
        'firstInstall': not was_present,
        'pluginDir': str(pdir),
    }


def disable_plugin(state_dir, home=None):
    """Disable hook handlers in-place without deleting the plugin directory."""
    pdir = plugin_directory(home)
    if not (pdir / 'hooks.json').is_file():
        return {'installed': False, 'enabled': False, 'changed': False, 'pluginDir': str(pdir)}
    return ensure_plugin(state_dir, home=home, enabled=False)
