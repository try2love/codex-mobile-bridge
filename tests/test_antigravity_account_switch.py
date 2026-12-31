import io
import os
import sys
import tempfile
import threading
import unittest
from contextlib import nullcontext
from pathlib import Path
from types import SimpleNamespace
from unittest.mock import Mock, patch

from bridge.clients.antigravity.account_switch import switch_account
from bridge.clients.antigravity.cli_session import AntigravityCli
from bridge.clients.antigravity.hook_ipc import HookIPCServer
from bridge.clients.errors import BridgeUnavailable
from bridge.platforms import antigravity_lifecycle as native


class CliServiceTests(unittest.TestCase):
    def test_launch_only_if_the_cli_advertises_service_commands(self):
        with patch.object(native.subprocess, 'run') as run:
            run.return_value = SimpleNamespace(returncode=0, stdout=b'--no-server Start and stop local server')
            with self.assertRaises(ValueError):
                native.cli_service({'executable': 'agy'}, 'start')
            self.assertEqual([call.args[0] for call in run.call_args_list], [['agy', '--help']])
            run.return_value.stdout = b'  server  Manage CLI server (start, status, stop, restart, run)'
            native.cli_service({'executable': 'agy'}, 'start')
            self.assertEqual(run.call_args.args[0], ['agy', 'server', 'start'])


class NativeIdleTests(unittest.TestCase):
    def setUp(self):
        self.cli = AntigravityCli()
        self.rpc = Mock()
        self.cli.call_ls_rpc = self.rpc

    def test_every_child_and_pending_state_blocks(self):
        for row in ({'status': 'CASCADE_RUN_STATUS_RUNNING'}, {}, None,
                    *({'status': 'CASCADE_RUN_STATUS_IDLE', key: value} for key, value in (
                        ('waitingSteps', [{}]), ('notFullyIdle', True), ('hasActiveChildren', True),
                        ('hasRunningSubagents', True), ('backgroundTaskCount', 1)))):
            self.rpc.return_value = {'trajectorySummaries': {
                'parent': {'status': 'CASCADE_RUN_STATUS_IDLE'}, 'child': row}}
            with self.subTest(row=row), self.assertRaises(ValueError):
                self.cli.assert_idle('app', {'pid': 41})

    def test_missing_or_invalid_inventory_never_means_idle(self):
        for result in ({'error': 'unavailable'}, {'trajectorySummaries': None}, {'trajectorySummaries': []},
                       {'trajectorySummaries': {}, 'nextPageToken': 'more'}):
            self.rpc.return_value = result
            with self.subTest(result=result), self.assertRaises(ValueError):
                self.cli.assert_idle('app', {'pid': 41})

    def test_explicit_complete_empty_inventory_and_idle_are_accepted(self):
        self.rpc.return_value = {}  # Native protobuf JSON omits an empty map.
        self.cli.assert_idle('app', {'pid': 41})
        for rows in ({}, {'chat': {'status': 'CASCADE_RUN_STATUS_IDLE', 'notFullyIdle': False}}):
            self.rpc.return_value = {'trajectorySummaries': rows}
            self.cli.assert_idle('ide', {'pid': 42})
        self.rpc.assert_called_with('GetAllCascadeTrajectories', {'exclude_subtrajectories': False},
                                    surface='ide', expected_identity={'pid': 42})

    def test_replaced_runtime_is_rejected_before_http_request(self):
        cli = AntigravityCli()
        cli._opener = Mock()
        with patch('bridge.clients.antigravity.cli_session.endpoint', return_value={'identity': {'pid': 99}}):
            with self.assertRaises(BridgeUnavailable):
                cli.assert_idle('app', {'pid': 41})
        cli._opener.open.assert_not_called()

    def test_only_json_empty_object_not_empty_http_body_can_mean_idle(self):
        target = {'identity': {'pid': 42}, 'address': 'http://127.0.0.1:1', 'token': 'fixture'}
        cli = AntigravityCli()
        cli._opener = Mock()
        with patch('bridge.clients.antigravity.cli_session.endpoint', return_value=target), \
                patch('bridge.clients.antigravity.cli_session.verify_endpoint'):
            cli._opener.open.return_value = io.BytesIO(b'')
            with self.assertRaises(BridgeUnavailable):
                cli.assert_idle('app', target['identity'])
            cli._opener.open.return_value = io.BytesIO(b'{}')
            cli.assert_idle('app', target['identity'])

    def test_pending_hook_and_queue_are_preserved_when_switch_is_blocked(self):
        hooks = HookIPCServer.__new__(HookIPCServer)
        hooks._lock = threading.Lock()
        for pending, queued in (({'request': object()}, {}), ({}, {'chat': ['draft']})):
            hooks._pending, hooks._queues = pending.copy(), queued.copy()
            with self.assertRaises(ValueError):
                hooks.assert_account_idle()
            self.assertEqual(hooks._pending, pending)
            self.assertEqual(hooks._queues, queued)


class SwitchTests(unittest.TestCase):
    def setUp(self):
        self.store = Mock()
        self.store.lock = threading.RLock()
        self.store.restore.return_value = {'accounts': [], 'activeIds': [], 'message': 'applied'}
        self.store.public.return_value = {'accounts': [], 'activeIds': []}
        self.adapter = SimpleNamespace(home=Path.home(),
                                       cli=Mock(_lock=threading.RLock(), assert_idle=Mock()),
                                       hooks=Mock(assert_account_idle=Mock()))
        self.plan = {'writers': {41, 42}, 'installation': {'surface': 'app'}}
        self.patches = [patch('bridge.clients.antigravity.account_switch.'+name) for name in
                        ('native', 'endpoint', 'verify_endpoint')]
        self.native, self.endpoint, self.verify = [p.start() for p in self.patches]
        for p in self.patches:
            self.addCleanup(p.stop)
        self.native.prepare.return_value = self.plan
        self.endpoint.return_value = {'identity': {'pid': 42}}

    def run_switch(self):
        return switch_account(self.store, self.adapter, {}, 'saved')

    def test_invalid_saved_account_does_not_exit_anything(self):
        self.store.validate_saved.side_effect = ValueError('invalid snapshot')
        with self.assertRaises(ValueError):
            self.run_switch()
        self.native.prepare.assert_not_called()
        self.native.stop.assert_not_called()

    def test_unowned_server_or_unknown_tasks_do_not_stop_or_restore(self):
        for failure in ('server', 'tasks', 'queue'):
            with self.subTest(failure=failure):
                self.endpoint.return_value = {'identity': {'pid': 99 if failure == 'server' else 42}}
                self.native.bind_server.side_effect = ValueError('unowned') if failure == 'server' else None
                self.adapter.cli.assert_idle.side_effect = ValueError('unknown') if failure == 'tasks' else None
                self.adapter.hooks.assert_account_idle.side_effect = ValueError('queue') if failure == 'queue' else None
                with self.assertRaises(ValueError):
                    self.run_switch()
        self.native.stop.assert_not_called()
        self.store.restore.assert_not_called()

    def test_exit_timeout_keeps_credentials_and_never_restarts(self):
        self.native.stop.side_effect = ValueError('still running')
        with self.assertRaises(ValueError):
            self.run_switch()
        self.store.restore.assert_not_called()
        self.native.restart.assert_not_called()

    def test_restore_failure_never_restarts_uncertain_credentials(self):
        self.store.restore.side_effect = ValueError('rollback retained')
        with self.assertRaises(ValueError):
            self.run_switch()
        self.native.restart.assert_not_called()

    def test_restart_failure_keeps_applied_snapshot_without_replay(self):
        self.native.restart.side_effect = OSError('launch refused')
        result = self.run_switch()
        self.assertIn('未确认', result['message'])
        self.store.restore.assert_called_once_with('saved')
        self.native.restart.assert_called_once_with(self.plan)
        self.assertEqual(result['activeIds'], [])

    def test_stopped_client_is_never_started_by_switch(self):
        self.native.prepare.return_value = None
        self.run_switch()
        self.native.stop.assert_not_called()
        self.native.restart.assert_not_called()
        self.store.restore.assert_called_once()

    def test_new_login_only_confirmed_by_native_metadata(self):
        self.assertIn('尚未确认', self.run_switch()['message'])
        self.store.public.return_value = {'accounts': [], 'activeIds': ['saved']}
        self.assertIn('确认当前登录', self.run_switch()['message'])

    def test_shared_manager_routes_switch_and_preserves_configuration(self):
        from bridge.clients.manager import DesktopSessions
        configuration = {'enabled': {'antigravity': True}, 'phoneBinding': 'keep', 'draft': 'keep'}
        self.store.public.return_value = {'accounts': [{'id': 'saved'}], 'activeIds': ['saved']}
        self.store.reminder_identity.return_value = 'antigravity:fixture'
        monitor = Mock()
        monitor.quota_marker.return_value = {'quotaNumber': 7}
        manager = SimpleNamespace(adapters={'antigravity': self.adapter},
                                  bridge=SimpleNamespace(accounts=SimpleNamespace(monitor=monitor)),
                                  account_stores={('antigravity', str(self.adapter.home)): self.store},
                                  client_lock=threading.RLock(), _changing=lambda *a: nullcontext(),
                                  _descriptor=Mock(return_value={'installations': {}}),
                                  client_cache={'old': True}, gateway_running=True, config=configuration.copy())
        manager._account_store = DesktopSessions._account_store.__get__(manager)
        manager._require_login_idle = Mock()
        value = DesktopSessions.client_accounts(manager, 'antigravity', {'operation': 'switch', 'id': 'saved'})
        self.assertEqual(value['provider'], 'antigravity')
        monitor.quota_marker.assert_called_once_with('antigravity:fixture')
        self.assertEqual(value['accounts'], [{'id': 'saved', 'quotaNumber': 7}])
        self.assertEqual(value['activeIds'], ['saved'])
        self.store.restore.assert_called_once_with('saved')
        self.native.stop.assert_called_once_with(self.plan)
        self.assertIsNone(manager.client_cache)
        self.assertEqual(manager.config, configuration)


class ProcessScopeTests(unittest.TestCase):
    def setUp(self):
        self.directory = tempfile.TemporaryDirectory(dir=Path(__file__).resolve().parents[1]/'.tmp')
        self.addCleanup(self.directory.cleanup)
        self.exe = Path(self.directory.name).resolve()/'Antigravity'
        self.exe.write_bytes(b'fixture')
        self.install = {'application': str(self.exe), 'executable': str(self.exe), 'surface': 'app'}
        self.rows = {41: {'pid': 41, 'parent': 1, 'image': os.path.normcase(str(self.exe)), 'birth': 'one'},
                     42: {'pid': 42, 'parent': 41, 'image': 'language_server', 'birth': 'two'}}
        self.pids = [41, 42]
        self.platform = Mock()
        self.platform.commands.return_value = {41: str(self.exe)}
        patches = [patch.object(native, 'installation', return_value=self.install),
                   patch.object(native, 'login_processes', side_effect=lambda: list(self.pids)),
                   patch.object(native, 'identity', side_effect=lambda pid: dict(self.rows[pid])),
                   patch.object(native, 'desktop', return_value=self.platform)]
        for p in patches:
            p.start()
            self.addCleanup(p.stop)
        self.descriptor = {'installations': {'app': self.install}}

    def prepare(self):
        return native.prepare(self.descriptor)

    def test_mac_same_image_sidecar_is_scoped_but_terminal_and_profile_are_not(self):
        from bridge.platforms.macos import codex_daemon_env
        self.rows[43] = {'pid': 43, 'parent': 42, 'image': self.rows[41]['image'], 'birth': 'three'}
        self.pids.append(43)
        with patch.object(native.sys, 'platform', 'darwin'), \
                patch.object(codex_daemon_env, 'process_arguments') as arguments:
            plan = self.prepare()
            arguments.return_value = [str(self.exe), '--import=file:///fixture/register.js', 'worker.mjs']
            native.bind_server(plan, {'identity': self.rows[42]})
            for extra in (['-e', 'anything()'], ['--user-data-dir=/fixture/profile'], ['--hub']):
                arguments.return_value = [str(self.exe), 'worker.mjs', *extra]
                with self.subTest(extra=extra), self.assertRaisesRegex(ValueError, '独立'):
                    native.bind_server(plan, {'identity': self.rows[42]})
            arguments.return_value = [str(self.exe), '/fixture/workspace']
            with self.assertRaisesRegex(ValueError, '独立'):
                native.bind_server(plan, {'identity': self.rows[42]})
            arguments.return_value = [str(self.exe), 'worker.mjs']
            self.rows[43]['birth'] = 'reused'
            with self.assertRaises(ValueError):
                native.bind_server(plan, {'identity': self.rows[42]})
            self.platform.quit_application.assert_not_called()

    def test_explicit_quit_ignores_a_separate_instance_but_account_switch_still_refuses_it(self):
        self.rows[43] = {'pid': 43, 'parent': 1, 'image': 'another-app', 'birth': 'three'}
        self.pids.append(43)
        with patch.object(native.sys, 'platform', 'darwin'):
            with self.assertRaises(ValueError):
                self.prepare()
            plan = native.prepare(self.descriptor, surface='app')
            self.assertEqual(plan['writers'], {41, 42})
            native.bind_server(plan, {'identity': self.rows[42]})
            with self.assertRaises(ValueError):
                native.bind_server(plan, {'identity': self.rows[43]})
            self.platform.quit_application.side_effect = lambda *a, **kw: self.pids.__setitem__(slice(None), [43])
            native.stop(plan)
            self.platform.quit_application.assert_called_once_with(str(self.exe), pids=[41])
            self.assertEqual(self.pids, [43])

    def test_cli_ide_or_unrelated_server_does_not_join_app_tree(self):
        for image in ('agy', 'Antigravity IDE', 'language_server_other'):
            self.rows[43] = {'pid': 43, 'parent': 1, 'image': image, 'birth': 'three'}
            self.pids = [41, 42, 43]
            with self.subTest(image=image), self.assertRaisesRegex(ValueError, '独立'):
                self.prepare()
        self.platform.quit_process.assert_not_called()
        self.platform.quit_application.assert_not_called()

    def test_custom_launch_arguments_and_duplicate_gui_are_blocked(self):
        self.platform.commands.return_value = {41: str(self.exe)+' --user-data-dir=custom'}
        with self.assertRaises(ValueError):
            self.prepare()
        self.rows[43] = {**self.rows[41], 'pid': 43, 'birth': 'three'}
        self.pids.append(43)
        self.platform.commands.return_value = {41: str(self.exe), 43: str(self.exe)}
        with self.assertRaises(ValueError):
            self.prepare()

    def test_cli_in_gui_terminal_is_not_part_of_account_restart(self):
        self.rows[43] = {'pid': 43, 'parent': 41, 'image': 'agy', 'birth': 'three'}
        self.pids.append(43)
        plan = self.prepare()
        with self.assertRaisesRegex(ValueError, '独立'):
            native.bind_server(plan, {'identity': self.rows[42]})
        self.platform.quit_process.assert_not_called()

    def test_only_explicit_embedded_hub_can_supply_gui_inventory(self):
        self.rows[42]['image'] = '/official/agy'
        plan = self.prepare()
        for args in (['agy'], ['agy', '--app_data_dir=antigravity'],
                     ['agy', '--hub', '--app_data_dir=antigravity-cli']):
            with patch.object(native, '_candidates', return_value=[(42, args)]), self.assertRaises(ValueError):
                native.bind_server(plan, {'identity': self.rows[42]})
        with patch.object(native, '_candidates', return_value=[(42, ['agy', '--hub', '--app_data_dir=antigravity'])]):
            native.bind_server(plan, {'identity': self.rows[42]})

    def test_reused_pid_and_new_writer_abort_before_quit(self):
        plan = self.prepare()
        self.rows[41]['birth'] = 'new-generation'
        with self.assertRaises(ValueError):
            native.stop(plan)
        self.rows[41]['birth'] = 'one'
        self.pids.append(44)
        with self.assertRaises(ValueError):
            native.stop(plan)
        self.platform.quit_process.assert_not_called()
        self.platform.quit_application.assert_not_called()

    def test_normal_exit_waits_without_helper_kill_or_duplicate_launch(self):
        plan = self.prepare()
        with patch.object(native.sys, 'platform', 'darwin'), patch.object(native.time, 'monotonic', side_effect=[0, 13]):
            with self.assertRaisesRegex(ValueError, '尚未正常退出'):
                native.stop(plan)
        self.platform.quit_application.assert_called_once_with(str(self.exe), pids=[41])
        self.platform.terminate.assert_not_called()
        self.platform.start.assert_not_called()

    def test_exit_then_restart_only_original_default_gui(self):
        plan = self.prepare()
        self.platform.quit_application.side_effect = lambda *a, **k: self.pids.clear()
        with patch.object(native.sys, 'platform', 'darwin'):
            native.stop(plan)
            native.restart(plan)
        self.platform.start.assert_called_once_with(self.exe, Path.home(), {})
        self.pids.append(41)
        with self.assertRaises(ValueError):
            native.restart(plan)
        self.assertEqual(self.platform.start.call_count, 1)

    def test_windows_only_requests_normal_main_window_close(self):
        plan = self.prepare()
        self.platform.quit_process.side_effect = lambda pid: self.pids.clear()
        with patch.object(native.sys, 'platform', 'win32'):
            native.stop(plan)
        self.platform.quit_process.assert_called_once_with(41)
        self.platform.terminate.assert_not_called()
        self.platform.start.assert_not_called()

    def test_quit_wait_requires_fresh_inventory_after_process_disappears_during_probe(self):
        import subprocess
        from bridge.platforms import antigravity
        plan = self.prepare()
        error = subprocess.CalledProcessError(1, 'powershell.exe')
        with patch.object(native.sys, 'platform', 'win32'), \
                patch.object(subprocess, 'CREATE_NO_WINDOW', 0, create=True), \
                patch.object(subprocess, 'run', side_effect=error), \
                patch.object(native.time, 'sleep'):
            with self.assertRaises(ValueError) as unavailable:
                antigravity.login_processes()
            native.login_processes.reset_mock()
            native.login_processes.side_effect = [self.pids, unavailable.exception, [42], []]
            native.stop(plan)
            self.assertEqual(native.login_processes.call_count, 4)
        self.platform.quit_process.assert_called_once_with(41)
        self.platform.terminate.assert_not_called()
        self.platform.start.assert_not_called()

    def test_linux_missing_exe_during_exit_is_not_proof_of_exit(self):
        import signal
        from bridge.platforms import antigravity
        plan = self.prepare()
        proc = self.exe.parent/'proc'
        server = proc/'42'
        server.mkdir(parents=True)
        (server/'stat').write_text('42 (language_server) S 41 0')
        with patch.object(native.sys, 'platform', 'linux'), \
                patch.object(antigravity, 'Path', side_effect=lambda p: proc if p == '/proc' else Path(p)), \
                patch.object(os, 'getuid', return_value=server.stat().st_uid, create=True), \
                patch.object(os, 'readlink', side_effect=FileNotFoundError), \
                patch('bridge.platforms.linux.force_exit.Native'), \
                patch.object(signal, 'pidfd_send_signal', create=True) as send, patch.object(native.time, 'sleep'):
            with self.assertRaises(ValueError) as unavailable:
                antigravity.login_processes()
            native.login_processes.side_effect = [self.pids, self.pids, unavailable.exception, [42, 99]]
            with self.assertRaisesRegex(ValueError, '已变化'):
                native.stop(plan)
            send.assert_called_once()

    def test_incomplete_inventory_blocks_before_quit_and_after_exit_timeout(self):
        plan = self.prepare()
        incomplete = native.IncompleteLoginInventory('unverified')
        with patch.object(native.sys, 'platform', 'win32'):
            native.login_processes.side_effect = incomplete
            with self.assertRaisesRegex(ValueError, 'unverified'):
                native.stop(plan)
            self.platform.quit_process.assert_not_called()
            native.login_processes.side_effect = [self.pids, incomplete, incomplete]
            with patch.object(native.time, 'monotonic', side_effect=[0, 1, 13]), \
                    patch.object(native.time, 'sleep'), self.assertRaisesRegex(ValueError, 'unverified'):
                native.stop(plan)
            self.platform.quit_process.assert_called_once_with(41)
            self.platform.start.assert_not_called()

    def test_linux_binds_the_generation_and_only_signals_the_gui(self):
        import signal
        plan = self.prepare()
        binder = Mock()
        binder.open.return_value = 17
        with patch.object(native.sys, 'platform', 'linux'), \
                patch('bridge.platforms.linux.force_exit.Native', return_value=binder), \
                patch.object(signal, 'pidfd_send_signal', create=True, side_effect=lambda *a: self.pids.clear()) as send:
            native.stop(plan)
        binder.open.assert_called_once_with(plan['processes'][41])
        send.assert_called_once_with(17, signal.SIGTERM)
        binder.close.assert_called_once_with(17)
        binder.terminate.assert_not_called()

    def test_changed_installation_blocks_restart(self):
        plan = self.prepare()
        self.pids.clear()
        replacement = self.exe.with_suffix('.replacement')
        replacement.write_bytes(b'updated')
        replacement.replace(self.exe)
        self.assertNotEqual(native._file_identity(self.exe), plan['imageIdentity'])
        with self.assertRaises(ValueError):
            native.restart(plan)
        self.platform.start.assert_not_called()


class LinuxAndWindowsSwitchCompatibilityTests(unittest.TestCase):
    def setUp(self):
        self.directory = tempfile.TemporaryDirectory(dir=Path(__file__).resolve().parents[1]/'.tmp')
        self.addCleanup(self.directory.cleanup)
        self.root = Path(self.directory.name).resolve()

    @unittest.skipUnless(sys.platform == 'linux', 'Linux /proc AppImage lifecycle fixture')
    def test_linux_appimage_wayland_extract_lifecycle_and_sidecars(self):
        for payload in ('antigravity', 'antigravity-app'):
            with self.subTest(payload=payload):
                self.check_appimage_lifecycle(payload)

    def check_appimage_lifecycle(self, payload):
        import signal
        from bridge.platforms import antigravity as agy_mod
        from bridge.platforms.linux import desktop as linux_desktop

        area = self.root/('fixture-'+payload)
        area.mkdir()
        appimage = area/'Antigravity.AppImage'
        appimage.write_bytes(b'\x7fELF\x02\x01\x01\x00AI\x02fixture')
        appimage.chmod(0o755)
        app_meta = {'application': str(appimage), 'executable': str(appimage),
                    'surface': 'app', 'version': '2.37.0', 'packageType': 'appimage',
                    'installationIdentity': list(agy_mod._file_identity(appimage))}

        for deleted in (True, False):
            with self.subTest(deleted=deleted):
                proc = area/('proc-del' if deleted else 'proc-live')
                extracted = area/('appimage_extracted_del' if deleted else 'appimage_extracted_live')
                (extracted/'resources/bin').mkdir(parents=True)
                gui_bin = extracted/payload
                ls_bin = extracted/'resources/bin/language_server'
                gui_bin.write_bytes(b'\x7fELFgui')
                gui_bin.chmod(0o755)
                ls_bin.write_bytes(b'\x7fELFls')
                ls_bin.chmod(0o755)
                extract_dir = str(extracted)
                suffix = ' (deleted)' if deleted else ''
                uid = self.root.stat().st_uid
                specs = {
                    200: (1, 'Antigravity.App', str(appimage), f'{appimage} --ozone-platform=wayland',
                          b'APPIMAGE_EXTRACT_AND_RUN=1\x00WAYLAND_DISPLAY=wayland-0\x00DBUS_SESSION_BUS_ADDRESS=unix:path=/run/user/1000/bus\x00'),
                    201: (200, payload, f'{gui_bin}{suffix}', f'{gui_bin} --no-sandbox --ozone-platform=wayland', b'DISPLAY=:0\x00'),
                    202: (201, payload, PermissionError('not dumpable'), f'{gui_bin} --type=zygote --no-sandbox', b''),
                    203: (202, payload, PermissionError('not dumpable'), f'{gui_bin} --type=renderer --ozone-platform=wayland', b''),
                    204: (201, payload, f'{gui_bin}{suffix}', f'{gui_bin} --type=gpu-process --ozone-platform=wayland', b''),
                    205: (201, payload, f'{gui_bin}{suffix}', f'{gui_bin} --type=utility --utility-sub-type=network.mojom.NetworkService', b''),
                    206: (201, 'language_server', f'{extract_dir}/resources/bin/language_server{suffix}', f'{extract_dir}/resources/bin/language_server --app_data_dir antigravity', f'APPIMAGE={appimage}\x00APPDIR={extract_dir}\x00'.encode()),
                    207: (206, payload, f'{gui_bin}{suffix}', f'{gui_bin}\0--import=file:///home/user/.gemini/sidecar/register.js\0main.mjs\0', b'ELECTRON_RUN_AS_NODE=1\x00'),
                }
                alive = set(specs)
                for pid, (ppid, comm, target, cmdline, env_bytes) in specs.items():
                    pdir = proc/str(pid)
                    pdir.mkdir(parents=True)
                    (pdir/'stat').write_text(f'{pid} ({comm}) S {ppid} ' + ' '.join(['0'] * 17) + f' {pid}0 0')
                    (pdir/'comm').write_text(comm + '\n')
                    (pdir/'cmdline').write_bytes(cmdline.encode() if '\0' in cmdline else (cmdline + '\0').encode())
                    (pdir/'environ').write_bytes(env_bytes)
                    if isinstance(target, str):
                        (pdir/'exe').symlink_to(target)
                    else:
                        (pdir/'exe').symlink_to('/proc/non-dumpable')

                real_readlink = os.readlink
                def fake_readlink(link_path, _proc=proc, _specs=specs, _alive=alive):
                    link = Path(link_path)
                    if link.parent.parent == _proc:
                        pid = int(link.parent.name)
                        if pid not in _alive:
                            raise FileNotFoundError(pid)
                        target = _specs[pid][2]
                        if isinstance(target, Exception):
                            raise target
                    return real_readlink(link_path)

                from bridge.platforms.linux import force_exit as linux_force_exit
                real_binder = linux_force_exit.Native()
                map_proc = lambda value, _proc=proc: _proc if str(value) == '/proc' else Path(value)
                binder = Mock()
                binder.identity.side_effect = real_binder.identity
                binder.ancestor.side_effect = real_binder.ancestor
                binder.open.return_value = 31

                def kill_tree(*_args, _proc=proc, _alive=alive):
                    for dead in (201, 202, 203, 204, 205, 206, 207):
                        shutil_dir = _proc/str(dead)
                        if shutil_dir.exists():
                            for child in shutil_dir.iterdir():
                                child.unlink()
                            shutil_dir.rmdir()
                        _alive.discard(dead)

                desktop_mock = Mock()
                desktop_mock.commands.side_effect = linux_desktop.commands

                with patch.object(native.sys, 'platform', 'linux'), \
                        patch.object(agy_mod.sys, 'platform', 'linux'), \
                        patch.object(agy_mod, 'Path', side_effect=map_proc), \
                        patch('bridge.platforms.linux.desktop.Path', side_effect=map_proc), \
                        patch('bridge.platforms.linux.force_exit.Path', side_effect=map_proc), \
                        patch.object(agy_mod.os, 'getuid', return_value=uid, create=True), \
                        patch.object(agy_mod.os, 'readlink', side_effect=fake_readlink), \
                        patch.object(agy_mod, '_appimage_metadata', side_effect=lambda p: app_meta if Path(p) == appimage else None), \
                        patch.object(native, 'installation', return_value=app_meta), \
                        patch.object(agy_mod, 'installation', side_effect=lambda p, **k: app_meta if Path(p) == appimage else None), \
                        patch.object(native, 'desktop', return_value=desktop_mock), \
                        patch.dict(os.environ, {'XDG_RUNTIME_DIR': '/run/user/1000'}, clear=True):
                    self.assertEqual(sorted(agy_mod.login_processes()), [201, 202, 203, 204, 205, 206, 207])
                    plan = native.prepare({'installations': {'app': app_meta}})
                    self.assertEqual(plan['pid'], 201)
                    self.assertEqual(plan['arguments'], ('--ozone-platform=wayland',))
                    self.assertNotIn('--no-sandbox', plan['arguments'])
                    self.assertEqual(plan['environment'], {
                        'WAYLAND_DISPLAY': 'wayland-0',
                        'DBUS_SESSION_BUS_ADDRESS': 'unix:path=/run/user/1000/bus',
                        'DISPLAY': ':0',
                        'APPIMAGE_EXTRACT_AND_RUN': '1',
                    })
                    self.assertEqual(plan['runtimeMode'], 'extract')

                    ls_identity = native.identity(206)
                    native.bind_server(plan, {'identity': ls_identity})

                    # Rogue CLI or second window inside the GUI tree MUST still be rejected.
                    rogue_plan = {**plan, 'writers': plan['writers'] | {208},
                                  'processes': {**plan['processes'], 208: {'pid': 208, 'parent': 201, 'image': 'agy', 'birth': '2080'}}}
                    with patch.object(native, 'verify'):
                        with self.assertRaisesRegex(ValueError, '独立'):
                            native.bind_server(rogue_plan, {'identity': ls_identity})

                    p209 = proc/'209'
                    p209.mkdir()
                    (p209/'stat').write_text(f'209 ({payload}) S 201 ' + ' '.join(['0'] * 17) + ' 2090 0')
                    (p209/'comm').write_text(payload+'\n')
                    (p209/'cmdline').write_bytes(f'{gui_bin} /tmp/some-project\0'.encode())
                    (p209/'environ').write_bytes(b'')
                    rogue_window = {**plan, 'writers': plan['writers'] | {209},
                                    'processes': {**plan['processes'], 209: {'pid': 209, 'parent': 201, 'image': plan['processes'][201]['image'], 'birth': '2090'}}}
                    with patch.object(native, 'verify'):
                        with self.assertRaisesRegex(ValueError, '独立'):
                            native.bind_server(rogue_window, {'identity': ls_identity})
                    for child in p209.iterdir():
                        child.unlink()
                    p209.rmdir()

                    with patch('bridge.platforms.linux.force_exit.Native', return_value=binder), \
                            patch.object(signal, 'pidfd_send_signal', create=True, side_effect=kill_tree) as send:
                        native.stop(plan)
                    if deleted:
                        binder.open.assert_called_once_with(plan['processes'][201], allow_deleted=True)
                    else:
                        binder.open.assert_called_once_with(plan['processes'][201])
                    send.assert_called_once_with(31, signal.SIGTERM)
                    binder.terminate.assert_not_called()

                    native.restart(plan)
                    desktop_mock.start.assert_called_once_with(
                        appimage, Path.home(), {
                            'WAYLAND_DISPLAY': 'wayland-0',
                            'DBUS_SESSION_BUS_ADDRESS': 'unix:path=/run/user/1000/bus',
                            'DISPLAY': ':0',
                            'APPIMAGE_EXTRACT_AND_RUN': '1',
                        },
                        arguments=('--ozone-platform=wayland',),
                        environment_unset=native._APPIMAGE_UNSET_ENV,
                    )

    def test_linux_wayland_flag_allowlist_and_unmounted_appimage_restart(self):
        safe = native._linux_launch_arguments(
            '"/opt/Antigravity IDE/antigravity" --ozone-platform wayland --ozone-platform-hint=auto --enable-wayland-ime --wayland-text-input-version 3 --force-device-scale-factor=1.5',
            '/opt/Antigravity IDE/antigravity',
        )
        self.assertEqual(safe, (
            '--ozone-platform=wayland', '--ozone-platform-hint=auto',
            '--enable-wayland-ime', '--wayland-text-input-version=3',
            '--force-device-scale-factor=1.5',
        ))
        self.assertEqual(
            native._linux_launch_arguments(
                '/tmp/appimage_extracted/antigravity --no-sandbox --ozone-platform=wayland',
                '/tmp/appimage_extracted/antigravity',
                ignore_appimage_sandbox=True,
            ),
            ('--ozone-platform=wayland',),
        )
        for unsafe_cmd in (
            '/opt/antigravity/antigravity --no-sandbox',
            '/opt/antigravity/antigravity --no-zygote-sandbox',
            '/opt/antigravity/antigravity --user-data-dir=/tmp/other',
            '/opt/antigravity/antigravity --profile Work',
            '/opt/antigravity/antigravity /tmp/project',
            '/opt/antigravity/antigravity --new-window',
            '/opt/antigravity/antigravity --force-device-scale-factor=99',
            '/opt/antigravity/antigravity --ozone-platform=invalid',
            '/opt/antigravity-evil/antigravity --ozone-platform=wayland',
        ):
            with self.subTest(unsafe_cmd=unsafe_cmd):
                self.assertIsNone(native._linux_launch_arguments(unsafe_cmd, '/opt/antigravity/antigravity'))

        appimage = self.root/'FuseOnly.AppImage'
        appimage.write_bytes(b'\x7fELF\x02\x01\x01\x00AI\x02fuseonly')
        for mode in ('fuse', 'extract'):
            with self.subTest(mode=mode):
                plan = {
                    'installation': {'application': str(appimage), 'executable': str(appimage),
                                     'surface': 'app', 'packageType': 'appimage'},
                    'imageIdentity': native._file_identity(appimage),
                    'runtimeMode': mode,
                    'arguments': ('--ozone-platform=wayland',),
                    'environment': {'APPIMAGE_EXTRACT_AND_RUN': '1'} if mode == 'extract' else {},
                    'environmentUnset': native._APPIMAGE_UNSET_ENV,
                }
                start_mock = Mock()
                with patch.object(native.sys, 'platform', 'linux'), \
                        patch.object(native, 'login_processes', return_value=[]), \
                        patch.object(native, 'installation', return_value=None), \
                        patch.object(native, 'desktop', return_value=SimpleNamespace(start=start_mock)):
                    native.restart(plan)
                    start_mock.assert_called_once()
        appimage.write_bytes(b'\x7fELF\x02\x01\x01\x00AI\x02mutated-size')
        with patch.object(native.sys, 'platform', 'linux'), \
                patch.object(native, 'login_processes', return_value=[]), \
                patch.object(native, 'installation', return_value=None), \
                patch.object(native, 'desktop', return_value=SimpleNamespace(start=Mock())):
            with self.assertRaises(ValueError):
                native.restart(plan)

    def test_linux_non_dumpable_electron_children_trace_to_verified_gui_only(self):
        import json
        import shutil
        from bridge.platforms import antigravity as agy_mod

        app_root = self.root/'opt/Antigravity'
        (app_root/'resources/app').mkdir(parents=True)
        gui_exe = app_root/'antigravity'
        gui_exe.write_bytes(b'\x7fELF')
        gui_exe.chmod(0o755)
        (app_root/'resources/app/product.json').write_text(json.dumps({'applicationName': 'antigravity', 'ideVersion': '2.37.0'}))

        proc = self.root/'proc-sandbox'
        uid = self.root.stat().st_uid
        (self.root/'true-bin').write_bytes(b'x')
        rows = {
            100: (1, 'antigravity', str(gui_exe), f'{gui_exe} --ozone-platform=wayland\0'),
            101: (100, 'antigravity', PermissionError('not dumpable'), f'{gui_exe} --type=zygote --no-sandbox\0'),
            102: (101, 'antigravity', PermissionError('not dumpable'), f'{gui_exe} --type=renderer --enable-sandbox\0'),
            103: (100, 'chrome-sandbox', PermissionError('not dumpable'), f'{app_root}/chrome-sandbox\0'),
            104: (999, 'chrome-sandbox', PermissionError('not dumpable'), '/opt/google/chrome/chrome-sandbox\0'),
            # Readable zygote (105) -> non-dumpable renderer (106): root_pid must still resolve to GUI 100, not zygote 105!
            105: (100, 'antigravity', str(gui_exe), f'{gui_exe} --type=zygote\0'),
            106: (105, 'antigravity', PermissionError('not dumpable'), f'{gui_exe} --type=renderer\0'),
            # Unrelated chrome launched inside Antigravity's integrated terminal (100 -> 107 bash -> 108 chrome -> 109 chrome-sandbox)
            107: (100, 'bash', '/usr/bin/true', '/bin/bash\0'),
            108: (107, 'chrome', '/usr/bin/true', '/opt/google/chrome/chrome\0'),
            109: (108, 'chrome-sandbox', PermissionError('not dumpable'), '/opt/google/chrome/chrome-sandbox\0'),
            999: (1, 'chrome', '/usr/bin/true', '/opt/google/chrome/chrome\0'),
        }
        for pid, (ppid, comm, _, cmdline) in rows.items():
            pdir = proc/str(pid)
            pdir.mkdir(parents=True)
            (pdir/'stat').write_text(f'{pid} ({comm}) S {ppid} ' + ' '.join(['0'] * 17) + f' {pid}0 0')
            (pdir/'comm').write_text(comm + '\n')
            (pdir/'cmdline').write_bytes(cmdline.encode())

        real_readlink = agy_mod.os.readlink
        def fake_readlink(link_path):
            # Model /proc links without requiring Windows symlink privileges or NT path prefixes.
            link = Path(link_path)
            if link.parent.parent != proc or link.name != 'exe':
                return real_readlink(link_path)
            target = rows[int(link.parent.name)][2]
            if isinstance(target, Exception):
                raise target
            return str(self.root/'true-bin') if target == '/usr/bin/true' else target

        map_proc = lambda value: proc if str(value) == '/proc' else Path(value)
        with patch.object(agy_mod.sys, 'platform', 'linux'), \
                patch.object(agy_mod, 'Path', side_effect=map_proc), \
                patch.object(agy_mod.os, 'getuid', return_value=uid, create=True), \
                patch.object(agy_mod.os, 'readlink', side_effect=fake_readlink):
            self.assertEqual(sorted(agy_mod.login_processes()), [100, 101, 102, 103, 105, 106])
            helper = agy_mod.verified_helper_identity(102)
            self.assertTrue(helper['helper'])
            self.assertEqual(helper['root_pid'], 100)
            self.assertEqual(helper['kind'], 'renderer')
            # Renderer under readable zygote must resolve root_pid to main GUI 100 (never 105).
            helper_under_readable = agy_mod.verified_helper_identity(106)
            self.assertEqual(helper_under_readable['root_pid'], 100)
            with self.assertRaises(PermissionError):
                agy_mod.verified_helper_identity(104)
            with self.assertRaises(PermissionError):
                agy_mod.verified_helper_identity(109)

            shutil.rmtree(proc/'100')
            (proc/'102'/'stat').write_text('102 (antigravity) S 1 ' + ' '.join(['0'] * 17) + ' 1020 0')
            exiting = {
                101: {'uid': uid, 'birth': '1010', 'helper': True},
                102: {'uid': uid, 'birth': '1020', 'helper': True},
                103: {'uid': uid, 'birth': '1030', 'helper': True},
                106: {'uid': uid, 'birth': '1060', 'helper': True},
            }
            self.assertEqual(sorted(agy_mod.login_processes(exiting_helpers=exiting)), [101, 102, 103, 105, 106])
            (proc/'102'/'stat').write_text('102 (antigravity) S 1 ' + ' '.join(['0'] * 17) + ' 9999 0')
            with self.assertRaisesRegex(ValueError, '已变化'):
                agy_mod.login_processes(exiting_helpers=exiting)

    def test_linux_stop_tolerates_reparented_children_but_rejects_pid_reuse(self):
        import signal
        rows = {
            41: {'pid': 41, 'parent': 1, 'uid': 1000, 'ruid': 1000, 'image': '/opt/Antigravity/antigravity', 'birth': 'one', 'zombie': False},
            42: {'pid': 42, 'parent': 41, 'uid': 1000, 'ruid': 1000, 'image': '/opt/Antigravity/resources/bin/language_server', 'birth': 'two', 'zombie': False},
            43: {'pid': 43, 'parent': 41, 'uid': 1000, 'ruid': 1000, 'image': '', 'birth': 'three', 'zombie': False, 'helper': True, 'root_pid': 41, 'kind': 'renderer'},
        }
        exe = self.root/'antigravity'
        exe.write_bytes(b'elf')
        install = {'application': str(exe), 'executable': str(exe), 'surface': 'app'}
        plan = {
            'pid': 41, 'installation': install, 'processes': {k: dict(v) for k, v in rows.items()},
            'writers': {41, 42, 43}, 'imageIdentity': native._file_identity(exe),
            'arguments': (), 'environment': {}, 'environmentUnset': (), 'runtimeMode': 'unpacked',
        }
        binder = Mock()
        binder.open.return_value = 17
        polls = iter([[42, 43], []])
        helper_states = iter(['alive'])

        def fake_login(*, exiting_helpers=None):
            if exiting_helpers is not None:
                return next(polls)
            return [41, 42, 43]

        def fake_send(*_args):
            rows[42]['parent'] = 1

        with patch.object(native.sys, 'platform', 'linux'), \
                patch.object(native, 'installation', return_value=install), \
                patch.object(native, 'login_processes', side_effect=fake_login), \
                patch.object(native, 'identity', side_effect=lambda pid: dict(rows[pid])), \
                patch.object(native, '_exiting_helper_state', side_effect=lambda *_a: next(helper_states)), \
                patch('bridge.platforms.linux.force_exit.Native', return_value=binder), \
                patch.object(signal, 'pidfd_send_signal', create=True, side_effect=fake_send), \
                patch.object(native.time, 'sleep'):
            native.stop(plan)

    def test_windows_multiprocess_electron_lifecycle_and_rogue_rejection(self):
        from bridge.platforms import antigravity as agy_mod

        exe = self.root/'Antigravity.exe'
        exe.write_bytes(b'MZfixture')
        exe_norm = os.path.normcase(str(exe))
        install = {'application': str(exe), 'executable': str(exe), 'surface': 'app'}
        rows = {
            100: {'pid': 100, 'parent': 50, 'image': exe_norm, 'created': 1000, 'session': 1},
            101: {'pid': 101, 'parent': 100, 'image': exe_norm, 'created': 1010, 'session': 1},
            102: {'pid': 102, 'parent': 100, 'image': exe_norm, 'created': 1020, 'session': 1},
            103: {'pid': 103, 'parent': 100, 'image': exe_norm, 'created': 1030, 'session': 1},
            104: {'pid': 104, 'parent': 100, 'image': exe_norm, 'created': 1005, 'session': 1},
            105: {'pid': 105, 'parent': 100, 'image': os.path.normcase(str(self.root/'resources/bin/language_server.exe')), 'created': 1040, 'session': 1},
            106: {'pid': 106, 'parent': 105, 'image': exe_norm, 'created': 1050, 'session': 1},
        }
        cmds = {
            100: f'"{exe}" ',
            101: f'"{exe}" --type=gpu-process --gpu-preferences=abc',
            102: f'"{exe}" --type=utility --utility-sub-type=network.mojom.NetworkService',
            103: f'"{exe}" --type=renderer --enable-sandbox',
            104: f'"{exe}" --type=crashpad-handler /prefetch:4',
            106: f'"{exe}" --import=file:///C:/Users/u/.gemini/sidecar/register.js main.mjs',
        }
        pids = list(rows)
        platform_mock = Mock()
        platform_mock.commands.side_effect = lambda wanted: {p: cmds[p] for p in wanted if p in cmds}
        platform_mock.quit_process.side_effect = lambda _pid: pids.clear()

        with patch.object(native.sys, 'platform', 'win32'), \
                patch.object(agy_mod.sys, 'platform', 'win32'), \
                patch.object(native, 'installation', return_value=install), \
                patch.object(native, 'login_processes', side_effect=lambda: list(pids)), \
                patch.object(native, 'identity', side_effect=lambda pid: dict(rows[pid])), \
                patch.object(native, 'desktop', return_value=platform_mock):
            plan = native.prepare({'installations': {'app': install}})
            self.assertEqual(plan['pid'], 100)
            native.bind_server(plan, {'identity': rows[105]})

            # Reject eval flag disguised as renderer.
            cmds[103] = f'"{exe}" --type=renderer -e "evil()"'
            with self.assertRaisesRegex(ValueError, '独立'):
                native.bind_server(plan, {'identity': rows[105]})
            cmds[103] = f'"{exe}" --type=renderer --enable-sandbox'

            # Reject second GUI window child opening a project folder.
            rows[107] = {'pid': 107, 'parent': 100, 'image': exe_norm, 'created': 1060, 'session': 1}
            cmds[107] = f'"{exe}" C:\\Users\\u\\project'
            pids.append(107)
            plan_with_window = native.prepare({'installations': {'app': install}})
            with self.assertRaisesRegex(ValueError, '独立'):
                native.bind_server(plan_with_window, {'identity': rows[105]})
            pids.remove(107)
            rows.pop(107)

            # Reject PID-reuse anomaly where child created < parent created.
            rows[103]['created'] = 900
            with self.assertRaisesRegex(ValueError, '独立'):
                native.prepare({'installations': {'app': install}})
            rows[103]['created'] = 1030

            # Cooperative CloseMainWindow + single clean restart.
            native.stop(plan)
            platform_mock.quit_process.assert_called_once_with(100)
            platform_mock.terminate.assert_not_called()
            native.restart(plan)
            platform_mock.start.assert_called_once_with(exe, Path.home(), {})


if __name__ == '__main__':
    unittest.main()
