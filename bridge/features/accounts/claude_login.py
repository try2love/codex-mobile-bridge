"""Interactive Claude Code sign-in owned by the local desktop controller."""
import json
import subprocess
from pathlib import Path
import threading
import time
import uuid

from bridge.clients.claude.cli_session import managed_api_env


class ClaudeLogin:
    def __init__(self, manager):
        self.manager = manager
        self.state = {}
        self.cancelled = threading.Event()
        self.thread = None
        self.closed = False

    @property
    def pending(self):
        return self.state.get('phase') in ('starting', 'waiting', 'checking')

    def start(self, native, name, method='browser'):
        with self.manager.lock:
            if method not in ('browser', 'sso', 'console'):
                raise ValueError('登录方式未通过验证')
            if self.pending or self.closed:
                raise ValueError('请先完成或取消正在进行的登录')
            if not native:
                raise ValueError('未找到 Claude Code CLI')
            identifier = uuid.uuid4().hex
            root = self.manager.root/'claude-logins'
            if root.is_symlink() or self.manager.root.is_symlink():
                raise ValueError('CLI 接入目录不能是符号链接')
            directory = root/identifier
            directory.mkdir(mode=0o700, parents=True)
            self.cancelled = threading.Event()
            self.state = {'id': identifier, 'phase': 'starting', 'name': name, 'loginMethod': method}
            self.thread = threading.Thread(target=self._run, args=(native['binary'], directory, method), daemon=True)
            self.thread.start()
            return dict(self.state)

    def cancel(self, identifier):
        with self.manager.lock:
            if identifier != self.state.get('id'):
                raise ValueError('登录已过期，请重新登录')
            if self.pending:
                self.cancelled.set()
            return dict(self.state)

    def close(self):
        with self.manager.lock:
            self.closed = True
            self.cancelled.set()
            thread = self.thread
        if thread and thread.is_alive():
            thread.join(timeout=3)

    def _run(self, binary, directory, method):
        # CLI opens the browser and handles its own callback. Never relay CLI output,
        # read browser credentials, write the default profile or launch a shell.
        from bridge.features.accounts.cli_sync import LocalCliSync
        process = None
        outcome = 'failed'
        try:
            env = managed_api_env()
            env['CLAUDE_CONFIG_DIR'] = str(directory)
            if self.cancelled.is_set():
                return
            # Refuse to overwrite a shared sign-in on versions or hosts that
            # resolve an existing identity even for a fresh profile.
            before = subprocess.run([binary, 'auth', 'status', '--json'], env=env, cwd=directory,
                                    stdin=subprocess.DEVNULL, capture_output=True, timeout=10)
            status = json.loads(before.stdout)
            if (self.cancelled.is_set() or before.returncode not in (0, 1) or not isinstance(status, dict)
                    or status.get('loggedIn') is not False or status.get('authMethod', 'none') != 'none'
                    or not isinstance(status.get('configDirectory', ''), str)
                    or Path(status.get('configDirectory', str(directory))).resolve() != directory.resolve()):
                return
            args = {'browser': [], 'sso': ['--sso'], 'console': ['--console']}[method]
            process = subprocess.Popen([binary, 'auth', 'login', *args], env=env, cwd=directory,
                                       stdin=subprocess.DEVNULL, stdout=subprocess.DEVNULL, stderr=subprocess.DEVNULL)
            with self.manager.lock:
                self.state['phase'] = 'waiting'
            deadline = time.monotonic()+600
            while process.poll() is None:
                if self.cancelled.wait(.25) or time.monotonic() >= deadline:
                    return
            if process.returncode or self.cancelled.is_set():
                return
            with self.manager.lock:
                self.state['phase'] = 'checking'
            if directory.is_symlink() or not directory.is_dir():
                return
            LocalCliSync._claude_auth(directory, None, isolated=True)
            with self.manager.lock:
                if self.cancelled.is_set() or directory.is_symlink() or not directory.is_dir():
                    return
                row = {'id': self.state['id'], 'name': self.state['name'], 'kind': 'native',
                       'directory': str(directory), 'originBase': 'native:'+str(directory), 'isolated': True}
                self.manager.index['claude'].append(row)
                try:
                    self.manager._save()
                except Exception:
                    self.manager.index['claude'].remove(row)
                    raise
                self.state['phase'] = outcome = 'complete'
        except (OSError, ValueError, subprocess.SubprocessError):
            pass
        finally:
            if process is not None and process.poll() is None:
                try:
                    process.terminate()
                    process.wait(timeout=2)
                except (OSError, subprocess.SubprocessError):
                    pass
            if outcome != 'complete':
                # Only remove an empty, newly-created folder. A partial sign-in may
                # own native credentials or settings that must be left intact.
                try:
                    directory.rmdir()
                except OSError:
                    pass
                with self.manager.lock:
                    self.state['phase'] = 'cancelled' if self.cancelled.is_set() else 'failed'
                    if directory.is_dir():
                        self.state['directory'] = str(directory)
