"""Control only the selected GUI executable, never the bundled agent runtime."""
import os
import subprocess
import sys
import time
from pathlib import Path

from bridge.platforms import desktop as native_desktop, discovery as native_discovery


def _native():
    return native_desktop(sys.platform)


def process_inventory(executables):
    """One uncached display snapshot; control operations perform fresh checks."""
    if sys.platform == 'win32':
        return _native().process_inventory(executables, strict=True)
    result = {Path(executable): {'pids': [], 'commands': {}} for executable in executables}
    targets = {os.path.normcase(str(path)): value for path, value in result.items()}
    if not targets:
        return result

    def match(executable):
        return targets.get(os.path.normcase(str(Path(executable).resolve())))

    _native().inventory(result, match)
    return result


class DesktopApp:
    def __init__(self, executable, home):
        self.executable = Path(executable).expanduser().resolve()
        if self.executable.suffix == '.app':
            try:
                self.executable = native_discovery('darwin').bundle_executable(self.executable)
            except (OSError, ValueError, KeyError):
                raise ValueError('请选择有效的 Codex / ChatGPT 应用程序包') from None
        self.home = Path(home).resolve()

    @staticmethod
    def discover(runtime):
        if not runtime:
            return ''
        runtime = Path(runtime).resolve()
        if any(parent.suffix == '.app' for parent in runtime.parents):
            return native_discovery('darwin').codex_from_runtime(runtime)
        candidates = ()
        if sys.platform == 'win32':
            candidates = native_discovery('win32').codex_candidates(runtime)
        elif sys.platform == 'linux':
            candidates = native_discovery('linux').codex_candidates(runtime)
        return next((str(p) for p in candidates if p.is_file() and
                     (str(p.resolve()).casefold() != str(runtime).casefold() if sys.platform == 'win32'
                      else p.resolve() != runtime)), '')

    @staticmethod
    def scan(runtime, home):
        # An explicit scan resolves the current installation before consulting
        # an older bundled runtime which may survive an application update.
        candidate = ''
        if sys.platform == 'win32':
            from bridge.clients.discovery import discover_clients
            desktop = discover_clients({'codexHome': str(home)})['codex']
            candidate = desktop.get('executable', '') if desktop.get('installed') else ''
        candidate = candidate or DesktopApp.discover(runtime)
        if candidate:
            app = DesktopApp(candidate, home)
            app.validate(runtime)
            return str(app.executable)
        if sys.platform == 'darwin':
            for bundle in native_discovery('darwin').codex_bundles(Path.home()):
                app = DesktopApp(bundle, home)
                app.validate(runtime)
                return str(app.executable)
        raise ValueError('未找到 Codex 桌面程序，请选择已安装的应用程序包或可执行文件')

    def validate(self, runtime):
        if not self.executable.is_file() or not os.access(self.executable, os.X_OK):
            raise ValueError('请选择已安装的 Codex / ChatGPT 桌面程序')
        if runtime and (str(self.executable).casefold() == str(Path(runtime).resolve()).casefold()
                        if sys.platform == 'win32' else self.executable == Path(runtime).resolve()):
            raise ValueError('桌面程序不能选择内置 Codex 命令行运行时')
        # Launch scripts cannot be matched reliably to the resulting GUI process.
        with self.executable.open('rb') as stream:
            script = stream.read(2) == b'#!'
        if script:
            raise ValueError('请选择桌面程序的实际可执行文件，而不是启动脚本')

    def processes(self):
        native = _native()
        key = native.image_key if sys.platform == 'win32' else os.path.normcase
        expected = key(str(self.executable))
        return native.processes(lambda path: key(str(Path(path).resolve())) == expected)

    def stop(self, *, runtime_pids=(), gui_pids=None, provider=None, selected_pids=None):
        if sys.platform == 'win32' and provider in ('codex', 'zcode'):
            from bridge.platforms.windows.codex_quit import stop_codex, stop_zcode
            quit_app = stop_zcode if provider == 'zcode' else stop_codex
            return quit_app(self, gui_pids=gui_pids)
        pids = self.processes()
        if selected_pids is not None:
            pids = [pid for pid in pids if pid in selected_pids]
        main = pids if gui_pids is None else [pid for pid in gui_pids if pid in pids]
        native = _native()
        if main and sys.platform == 'darwin':
            native.quit_application(self.executable, pids=main)
        for pid in main:
            if sys.platform == 'darwin':
                continue
            if pid not in self.processes():
                continue
            native.quit_process(pid)
        # Only a caller that verified the native host's complete idle state may
        # include it here. Never force-kill or terminate unrelated profiles.
        for pid in runtime_pids:
            if pid not in pids or pid not in self.processes():
                continue
            native.terminate(pid)
        deadline = time.monotonic() + 25
        while set(self.processes()) & set(pids):
            if time.monotonic() >= deadline:
                raise ValueError('桌面程序尚未退出，请在电脑上关闭后重试；尚未强制结束进程')
            time.sleep(.25)

    def launch(self, *, cancelled=None, **options):
        if sys.platform == 'win32':
            from bridge.platforms.windows.discovery_ext import launch_windows_desktop
            return launch_windows_desktop(self.executable, cancelled=cancelled, **options)
        return subprocess.Popen([str(self.executable)], **options)

    def start(self, *, allow_unprepared=False):
        environment = {'CODEX_HOME': str(self.home)}
        environment_unset = ()
        if sys.platform in ('darwin', 'win32', 'linux'):
            from bridge.clients.codex.desktop_runtime import launch_environment, wait_stopped, DesktopRuntimeOutdated
            try:
                shared = launch_environment(self.home, self.executable)
            except DesktopRuntimeOutdated:
                if not allow_unprepared:
                    raise
                # Explicit opening may use the native App after an upgrade, but
                # never while an old shared writer is alive or unaccounted for.
                wait_stopped(self.home)
                shared = {}
                environment_unset = ('CODEX_CLI_PATH', 'CMB_CODEX_DESKTOP_CONFIGURATION',
                                     'CODEX_APP_SERVER_WS_URL', 'CODEX_APP_SERVER_FORCE_CLI')
            if shared:
                wait_stopped(self.home)
            environment.update(shared)
        if sys.platform == 'darwin':
            _native().start(self.executable, self.home, environment,
                            **({'environment_unset': environment_unset} if environment_unset else {}))
            return
        if sys.platform == 'win32':
            inherited = {key: value for key, value in os.environ.items() if key not in environment_unset}
            self.child = self.launch(require_environment=bool(shared or environment_unset), cwd=self.home, env={**inherited, **environment},
                                     stdin=subprocess.DEVNULL, stdout=subprocess.DEVNULL,
                                     stderr=subprocess.DEVNULL,
                                     creationflags=subprocess.CREATE_NEW_PROCESS_GROUP, close_fds=True)
            return
        else:
            from bridge.platforms.posix import desktop as native
        self.child = native.start(self.executable, self.home, environment)
