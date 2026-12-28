"""One failed Codex task audit authorizes one explicitly confirmed normal quit."""
import hashlib
import json
import os
import secrets
import time
from contextlib import contextmanager
from pathlib import Path

from bridge.clients.codex import desktop_runtime as runtime
from bridge.clients import lifecycle
from bridge.platforms import QuitNotDispatched


CHANGED = 'Codex 退出目标或配置已变化，请重新检查后再确认退出'
EXPIRED = 'Codex 退出确认已过期或已使用，请重新检查'
PENDING = '上次 Codex 正常退出结果尚未确认，请先在电脑端检查；不会再次发送退出命令'


class ConfirmationRequired(Exception):
    def __init__(self, value):
        self.value = value


def _digest(path):
    try:
        return hashlib.sha256(path.read_bytes()).hexdigest()
    except FileNotFoundError:
        return None


def assert_no_pending_quit(home, target=None):
    """Other lifecycle entries must not replay a submitted, unresolved quit."""
    path = runtime.directory(home) / 'normal-quit.json'
    if not path.exists() and not path.is_symlink():
        return
    value = runtime._read(path)
    if (not isinstance(value, dict) or value.get('version') != 1 or value.get('phase') != 'submitted'
            or not isinstance(value.get('target'), dict) or not value['target'].get('processes')):
        raise ValueError(PENDING)
    if (value['target'] == target
            or any(runtime.runtime_alive(process) for process in value['target']['processes'].values())):
        raise ValueError(PENDING)


class QuitConfirmation:
    def __init__(self, home, settings_path):
        self.home = Path(home)
        self.settings_path = Path(settings_path)
        self.pending = None

    @property
    def receipt_path(self):
        return runtime.directory(self.home) / 'normal-quit.json'

    def snapshot(self, descriptor):
        state = lifecycle.inspect_client(descriptor)
        app = lifecycle._app(descriptor)
        if state['unknown'] or len(state['mainPids']) != 1 or not state['running']:
            raise ValueError(CHANGED)
        commands = lifecycle._commands(app, state['pids'])
        if set(commands) != set(state['pids']):
            raise ValueError(CHANGED)
        value = {'executable': str(app.executable), 'home': str(app.home), 'state': state,
                 'commands': {str(pid): hashlib.sha256(command.encode()).hexdigest() for pid, command in commands.items()}}
        # Keep birth/owner/ancestor identities, not just reusable PID numbers.
        value['processes'] = {str(pid): runtime.process_identity(pid) for pid in state['pids']}
        image = os.path.normcase(str(app.executable))
        if any(os.path.normcase(process['image']) != image for process in value['processes'].values()):
            raise ValueError(CHANGED)
        executable = Path(value['executable'])
        info = executable.stat()
        value['executableIdentity'] = [info.st_dev, info.st_ino, info.st_size, info.st_mtime_ns, info.st_ctime_ns]
        value['configuration'] = {name: _digest(self.home / name) for name in ('config.toml', 'auth.json')}
        root = runtime.directory(self.home)
        for name in ('settings.json', 'active.json'):
            path = root / name
            value[name] = runtime._read(path) if path.exists() or path.is_symlink() else None
        if value['active.json'] is not None:
            record = value['active.json']
            if (record.get('ready') is not True or record.get('home') != str(self.home.resolve())
                    or record.get('app', {}).get('image') != image):
                raise ValueError(CHANGED)
            runtime.verify_record(record)
            if record.get('transport') == 'desktop-stdio':
                runtime.hosted_endpoint(self.home)
        try:
            settings = json.loads(self.settings_path.read_text(encoding='utf-8-sig'))
        except FileNotFoundError:
            settings = {}
        selected = settings.get('discovered', {}).get('codex', {})
        value['clientSettings'] = {'enabled': settings.get('enabled', {}).get('codex'),
            'installation': {key: selected.get(key) for key in ('executable', 'dataDirectory', 'installed')}}
        return value

    @staticmethod
    def target(snapshot):
        main = snapshot['state']['mainPids'][0]
        processes = dict(snapshot['processes'])
        active = snapshot.get('active.json') or {}
        for kind in ('app', 'host', 'dispatcher', 'adapter', 'supervisor', 'runtime'):
            if kind in active:
                processes[str(active[kind]['pid'])] = active[kind]
        return {'executable': snapshot['executable'], 'home': snapshot['home'],
                'app': snapshot['processes'][str(main)], 'processes': processes}

    def check_submitted(self, snapshot):
        assert_no_pending_quit(self.home, self.target(snapshot))

    def prepare(self, snapshot, reason):
        self.check_submitted(snapshot)
        token = secrets.token_hex(24)
        self.pending = {'token': token, 'expires': time.monotonic() + 300,
                        'snapshot': snapshot, 'reason': reason}
        return {'token': token, 'reason': reason, 'expiresAt': time.time() + 300}

    def take(self, token):
        pending = self.pending
        if (not pending or not isinstance(token, str)
                or not secrets.compare_digest(token, pending['token'])):
            raise ValueError(EXPIRED)
        self.pending = None
        if time.monotonic() >= pending['expires']:
            raise ValueError(EXPIRED)
        return pending

    def submit(self, snapshot):
        self.check_submitted(snapshot)
        runtime.private_directory(self.receipt_path.parent)
        receipt = {'version': 1, 'phase': 'submitted', 'target': self.target(snapshot)}
        raw = json.dumps(receipt)
        if len(raw) > runtime.RECORD_LIMIT:
            raise ValueError(CHANGED)
        runtime._write(self.receipt_path, raw)
        return receipt

    @contextmanager
    def submitting(self, snapshot):
        # Held under the shared initialization lock. A new attempt must still
        # recheck tasks and identity and cannot reuse the consumed confirmation.
        receipt = self.submit(snapshot)
        try:
            yield
        except QuitNotDispatched:
            if runtime._read(self.receipt_path) != receipt:
                raise ValueError(PENDING) from None
            self.receipt_path.unlink()
            raise
