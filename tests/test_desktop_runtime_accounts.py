"""Explicit shared Desktop initialization without starting a real App."""
import json
import os
import threading
import unittest
import uuid
from contextlib import nullcontext
from pathlib import Path
from types import SimpleNamespace
from unittest.mock import Mock, patch

import test_accounts
from bridge.features.accounts import accounts as accounts_module
from bridge.clients.codex import desktop_runtime
from bridge.clients.errors import TaskStateUnavailable, TaskAuditIncomplete


class DesktopRuntimeAccountsTests(unittest.TestCase):
    tearDown = test_accounts.AccountsTests.tearDown

    def test_disabled_ssh_audit_is_not_a_current_connection_error(self):
        from bridge.clients.codex.remote import AppHosts
        hosts = self.bridge.hosts = AppHosts(self.manager.home)
        switches = {'a': False, 'b': True}
        hosts.state = lambda: {'codex-managed-remote-connections': [
            {'hostId': 'a', 'alias': 'old'}, {'hostId': 'b', 'alias': 'live'}],
            'remote-connection-auto-connect-by-host-id': switches}
        reason = '读取 SSH 主机“old”的会话索引失败，请检查该主机的 SSH 连接后重试'
        self.manager.state = {'operation': 'desktopRuntime', 'phase': 'failed',
                              'error': reason, 'taskStateUnavailable': True}
        self.manager.desktop_preparation = {'state': 'waiting', 'reason': 'new format',
                                            'taskStateUnavailable': True, 'auditHostId': 'a'}
        self.assertEqual(self.manager.desktop_operation_status(), {'phase': 'idle'})
        self.assertEqual(self.manager.desktop_runtime_status()['preparation'], {'state': 'idle'})
        self.assertEqual(self.manager.state['error'], reason)
        switches['a'] = True
        self.assertEqual(self.manager.desktop_operation_status()['error'], reason)
        self.assertTrue(self.manager.desktop_runtime_status()['preparation']['taskStateUnavailable'])
        switches['a'] = False
        self.manager.state['error'] = '部分任务状态无法核验'
        self.assertTrue(self.manager.desktop_operation_status()['taskStateUnavailable'])

    def setUp(self):
        test_accounts.AccountsTests.setUp(self)
        self.bridge.host = 'local'
        self.bridge.closed = threading.Event()
        self.bridge.assert_desktop_idle = Mock()
        self.manager.public = lambda: {'switch': dict(self.manager.state), 'desktopRuntime': self.manager.desktop_runtime_status()}
        self.manager.invalidate = Mock()
        self.running = {'running': True, 'pids': [41], 'mainPids': [41], 'runtimePids': [], 'unknown': False}
        self.stopped = {**self.running, 'running': False, 'pids': [], 'mainPids': []}
        self.identity = {'pid': 41, 'image': os.path.normcase(str(self.app.executable)), 'birth': [100, 1], 'started': [1000, 0]}
        self.real_initialization_lock = desktop_runtime.initialization_lock
        patches = {
            'platform': patch.object(accounts_module, 'sys', SimpleNamespace(platform='darwin')),
            'app_factory': patch.object(accounts_module, 'DesktopApp', return_value=self.app),
            'settings': patch.object(desktop_runtime, 'settings', return_value=None),
            'validate_runtime': patch.object(desktop_runtime, 'validate_runtime'),
            'launcher_settings': patch.object(desktop_runtime, 'launcher_settings', return_value={}),
            'configure': patch.object(desktop_runtime, 'configure'),
            'ordinary_launch': patch.object(desktop_runtime, 'enable_ordinary_launch', return_value=True),
            'connect': patch.object(desktop_runtime, 'connect', return_value=Mock()),
            'initialize_lock': patch.object(desktop_runtime, 'initialization_lock', side_effect=lambda home: nullcontext()),
            'identity': patch.object(desktop_runtime, 'process_identity', return_value=self.identity),
            'inspect': patch('bridge.clients.lifecycle.inspect_client', side_effect=[self.running, self.running, self.stopped]),
            'stop': patch('bridge.clients.lifecycle.stop_client'),
            'environment': patch('bridge.platforms.macos.codex_daemon_env.read_process_environment', return_value=({'CODEX_HOME': str(self.home)}, None)),
            'commands': patch('bridge.platforms.macos.desktop.commands', return_value={41: str(self.app.executable)}),
        }
        self.mocks = {}
        for key, value in patches.items():
            self.mocks[key] = value.start()
            self.addCleanup(value.stop)
        def ready(app, *, native_runtime=False):
            if native_runtime:
                client = desktop_runtime.connect(self.home, self.manager.runtime)
                if client is None:
                    raise ValueError('shared runtime unavailable')
                client.close()
        self.manager.wait_ready.side_effect = ready
        self.value = {'action': 'initializeDesktopRuntime', 'confirmed': True, 'tasksConfirmed': True, 'requestId': str(uuid.uuid4())}

    def run_initialization(self):
        self.manager.control(self.value)
        test_accounts.wait_for_account_worker(self)

    def test_manual_prepare_repairs_owned_cli_environment_only_after_exit(self):
        events=[]
        self.mocks['stop'].side_effect=lambda *a,**k:events.append('stop')
        self.mocks['configure'].side_effect=lambda *a,**k:events.append('configure')
        self.app.start.side_effect=lambda:events.append('start')
        with patch.object(self.manager,'repair_native_cli_environment',side_effect=lambda paths:events.append('repair'),create=True) as repair:
            self.run_initialization()
        repair.assert_called_once()
        self.assertEqual(events,['stop','configure','repair','start'])

    def test_automatic_preparation_never_repairs_persisted_cli_environment(self):
        self.mocks['connect'].side_effect=[None,Mock()]
        with patch.object(self.manager,'repair_native_cli_environment',create=True) as repair:
            self.manager.prepare_desktop_runtime(self.app)
        repair.assert_not_called()

    def test_environment_file_drift_is_not_overwritten(self):
        config=self.home/'config.toml'
        config.write_text('[mcp_servers.node_repl.env]\nCODEX_CLI_PATH="/owned/gateway"\n')
        external=b'# external editor changed this file\n'
        def changed(*args):
            config.write_bytes(external)
            return '[mcp_servers.node_repl.env]\nCODEX_CLI_PATH="/official/codex"\n'
        with patch('bridge.clients.codex.desktop_runtime.remove_owned_cli_overrides',side_effect=changed), \
             patch.object(accounts_module,'private_bytes') as write:
            with self.assertRaisesRegex(ValueError,'正在变化'):
                self.manager.repair_native_cli_environment(())
        write.assert_not_called()
        self.assertEqual(config.read_bytes(),external)

    def test_environment_read_access_time_does_not_block_owned_migration(self):
        config=self.home/'config.toml'
        original=b'[mcp_servers.node_repl.env]\nCODEX_CLI_PATH="/owned/gateway"\nOTHER="keep"\n'
        config.write_bytes(original)
        read_bytes=Path.read_bytes
        file_stat=Path.stat
        accessed=False
        def read_with_access(path):
            nonlocal accessed
            value=read_bytes(path)
            if path==config:
                accessed=True
            return value
        def stat_with_access(path,*args,**kwargs):
            current=file_stat(path,*args,**kwargs)
            if path!=config or not accessed:
                return current
            # Model NTFS's read-only access-time update even on noatime hosts.
            # os.utime after reading would also change POSIX ctime, unlike NTFS.
            values=list(current)
            values[7]+=1
            return os.stat_result(values,{'st_atime_ns':current.st_atime_ns+1_000_000_000,
                'st_mtime_ns':current.st_mtime_ns,'st_ctime_ns':current.st_ctime_ns})
        with patch.object(Path,'read_bytes',read_with_access), patch.object(Path,'stat',stat_with_access):
            self.manager.repair_native_cli_environment({os.path.normcase(os.path.normpath('/owned/gateway'))})
        self.assertEqual(config.read_bytes(),original.replace(b'CODEX_CLI_PATH="/owned/gateway"',b''))

    def test_environment_same_bytes_atomic_replacement_is_not_overwritten(self):
        config=self.home/'config.toml'
        original=b'[mcp_servers.node_repl.env]\nCODEX_CLI_PATH="/owned/gateway"\n'
        config.write_bytes(original)
        original_inode=config.stat().st_ino
        remove_owned=desktop_runtime.remove_owned_cli_overrides
        replaced=[]
        def replace_during_parse(text,owned):
            current=config.stat()
            replacement=config.with_name('replacement.toml')
            replacement.write_bytes(original)
            os.utime(replacement,ns=(current.st_atime_ns,current.st_mtime_ns))
            os.replace(replacement,config)
            replaced.append(config.stat().st_ino)
            return remove_owned(text,owned)
        with patch.object(desktop_runtime,'remove_owned_cli_overrides',side_effect=replace_during_parse), \
             patch.object(accounts_module,'private_bytes') as write:
            with self.assertRaisesRegex(ValueError,'正在变化'):
                self.manager.repair_native_cli_environment({os.path.normcase(os.path.normpath('/owned/gateway'))})
        self.assertEqual(len(replaced),1)
        self.assertNotEqual(replaced[0],original_inode)
        write.assert_not_called()
        self.assertEqual(config.read_bytes(),original)

    def test_released_takeover_never_prepares_or_restarts_at_startup(self):
        with patch.object(desktop_runtime,'takeover_disabled',return_value=True):
            self.assertFalse(self.manager.prepare_desktop_runtime(self.app))
        self.assertEqual(self.manager.desktop_preparation,{'state':'disabled'})
        self.mocks['connect'].assert_not_called();self.mocks['configure'].assert_not_called()
        self.mocks['inspect'].assert_not_called();self.app.start.assert_not_called()

    def test_release_uses_same_account_action_without_stopping_running_tasks(self):
        self.manager.launch_registration = {'state': 'ready'}
        with patch.object(desktop_runtime,'release_takeover',return_value={'environmentRestored':True}) as release:
            self.manager.control({'action':'releaseDesktopRuntime','confirmed':True})
        release.assert_called_once_with(self.home)
        self.assertEqual(self.manager.desktop_preparation['state'],'disabled')
        self.assertIsNone(self.manager.launch_registration)
        self.bridge.assert_desktop_idle.assert_not_called();self.mocks['stop'].assert_not_called()
        self.app.start.assert_not_called()

    def test_external_release_hides_and_clears_a_previous_registration_result(self):
        self.manager.launch_registration = {'state': 'ready'}
        with patch.object(desktop_runtime, 'takeover_disabled', return_value=True), \
                patch.object(desktop_runtime, 'ordinary_launch_status') as saved:
            status = self.manager.desktop_runtime_status()
        self.assertTrue(status['disabled'])
        self.assertIsNone(status['launchRegistration'])
        self.assertIsNone(self.manager.launch_registration)
        saved.assert_not_called()

    def test_manual_reenable_reuses_matching_writer_even_while_awaiting_approval(self):
        self.bridge.assert_desktop_idle.side_effect = ValueError('有待确认操作')
        with patch.object(desktop_runtime, 'restore_live_takeover', return_value=True) as restore:
            self.run_initialization()
        self.assertEqual(self.manager.state['phase'], 'complete')
        restore.assert_called_once_with(self.home, self.identity, self.manager.runtime)
        self.assertEqual(self.manager.desktop_preparation['state'], 'ready')
        self.bridge.assert_desktop_idle.assert_not_called()
        self.manager.invalidate.assert_not_called()
        self.mocks['stop'].assert_not_called()
        self.mocks['configure'].assert_not_called()
        self.app.start.assert_not_called()

    def test_failed_live_reenable_does_not_fall_through_to_restart(self):
        with patch.object(desktop_runtime, 'restore_live_takeover', side_effect=ValueError('连接归属已变化')):
            self.run_initialization()
        self.assertEqual(self.manager.state['phase'], 'failed')
        self.mocks['stop'].assert_not_called()
        self.app.start.assert_not_called()

    def test_external_management_allows_transport_preparation_without_config_writes(self):
        self.manager.index['accessManagement'] = 'external'
        before = self.manager.snapshot_files()
        self.run_initialization()
        self.assertEqual(self.manager.state['phase'], 'complete')
        self.mocks['configure'].assert_called_once()
        self.assertEqual(self.manager.snapshot_files(), before)
        with self.assertRaisesRegex(ValueError, '外部工具管理'):
            self.manager.require_managed_writes()

    def test_automatic_external_transport_preparation_keeps_task_checks(self):
        self.manager.index['accessManagement'] = 'external'
        self.mocks['connect'].side_effect = [None, Mock()]
        before = self.manager.snapshot_files()
        self.assertFalse(self.manager.prepare_desktop_runtime(self.app))
        self.assertEqual(self.manager.desktop_preparation['state'], 'ready')
        self.bridge.assert_desktop_idle.assert_called_once()
        self.mocks['configure'].assert_called_once()
        self.assertEqual(self.manager.snapshot_files(), before)

    def test_desktop_ipc_before_native_handshake_does_not_fail_or_restart(self):
        from bridge.clients.codex.app_server import AppServerUnavailable
        client = Mock()
        self.mocks['connect'].side_effect = [AppServerUnavailable('handshake pending'), client]
        clock = SimpleNamespace(monotonic=Mock(side_effect=[0, 0, 1]), sleep=Mock())
        def ready(*args, **kwargs):
            # Scope the handshake clock away from Windows atomic-write retries.
            with patch.object(accounts_module, 'time', clock):
                return accounts_module.Accounts.wait_ready(self.manager, *args, **kwargs)
        self.manager.wait_ready.side_effect = ready
        self.run_initialization()
        self.assertEqual(self.manager.state['phase'], 'complete')
        self.assertEqual(self.manager.desktop_preparation['state'], 'ready')
        self.assertEqual(self.mocks['connect'].call_count, 2)
        client.close.assert_called_once()
        self.app.start.assert_called_once()
        self.mocks['stop'].assert_called_once()
        self.assertEqual(desktop_runtime.preparation(self.home)['state'], 'complete')

    def test_native_handshake_timeout_preserves_pending_receipt_without_relaunch(self):
        from bridge.clients.codex.app_server import AppServerUnavailable
        self.mocks['connect'].side_effect = AppServerUnavailable('handshake pending')
        clock = SimpleNamespace(monotonic=Mock(side_effect=[0, 0, 36]), sleep=Mock())
        def ready(*args, **kwargs):
            # Scope the handshake clock away from Windows atomic-write retries.
            with patch.object(accounts_module, 'time', clock):
                return accounts_module.Accounts.wait_ready(self.manager, *args, **kwargs)
        self.manager.wait_ready.side_effect = ready
        self.run_initialization()
        self.assertEqual(self.manager.state['phase'], 'failed')
        self.assertIn('原生共享连接', self.manager.state['error'])
        self.assertIn('handshake pending', self.manager.state['error'])
        self.assertEqual(desktop_runtime.preparation(self.home)['state'], 'pending')
        self.app.start.assert_called_once()
        self.mocks['stop'].assert_called_once()
        self.manager.control(self.value)
        self.app.start.assert_called_once()

    def test_startup_reuses_shared_owner_without_task_audit_or_restart(self):
        original = dict(self.manager.state)
        self.assertFalse(self.manager.prepare_desktop_runtime(self.app))
        self.assertEqual(self.manager.desktop_preparation['state'], 'ready')
        self.mocks['connect'].return_value.close.assert_called_once()
        self.bridge.assert_desktop_idle.assert_not_called()
        self.mocks['inspect'].assert_not_called()
        self.mocks['stop'].assert_not_called()
        self.mocks['configure'].assert_not_called()
        self.assertEqual(self.manager.state, original)
        self.mocks['ordinary_launch'].assert_called_once_with(self.home, self.app.executable)

    def test_another_installation_only_reuses_the_existing_connection(self):
        from bridge.clients.codex.app_server import AppServerUnavailable
        self.mocks['settings'].return_value = {'gatewayExecutable': str(self.home/'another-gateway')}
        desktop_runtime.record_preparation(self.home, 'pending-elsewhere', complete=False)
        peer = Mock()
        self.mocks['connect'].side_effect = [peer, AppServerUnavailable('upgrading')]
        self.assertFalse(self.manager.prepare_desktop_runtime(self.app))
        self.assertEqual(self.manager.desktop_preparation['state'], 'ready')
        peer.close.assert_called_once()
        self.assertTrue(self.manager.prepare_desktop_runtime(self.app))
        self.assertEqual(self.manager.desktop_preparation['state'], 'waiting')
        self.assertEqual(desktop_runtime.preparation(self.home)['state'], 'pending')
        for key in ('inspect', 'stop', 'configure', 'ordinary_launch'):
            self.mocks[key].assert_not_called()
        self.app.start.assert_not_called()

    def enable_update(self):
        from bridge.clients.component_update import ComponentUpdate
        self.update = self.manager.component_update = ComponentUpdate()
        self.target = ('old', self.identity, 'next')
        self.bridge.suspend_observation = Mock()
        self.bridge.ipc = Mock(hosted=True, hosted_generation='new', component_revision=desktop_runtime.HOST_REVISION,
                               composer_predictions=True)
        desktop_runtime.record_preparation(self.home, 'completed', complete=True)
        self.mocks['settings'].return_value = {'application': str(self.app.executable)}
        self.mocks['inspect'].side_effect = None
        self.mocks['inspect'].return_value = self.running
        self.mocks['stop'].side_effect = lambda *a, **k: setattr(self.mocks['inspect'], 'return_value', self.stopped)
        for name, result in [('repair_ordinary_launch', {'state':'ready'}), ('update_target', self.target),
                             ('check_update_target', None)]:
            mocked = patch.object(desktop_runtime, name, return_value=result)
            self.mocks[name] = mocked.start()
            self.addCleanup(mocked.stop)

    def test_update_waits_two_clear_audits_and_preserves_binding(self):
        self.enable_update()
        self.bridge.assert_desktop_idle.side_effect = [None, ValueError('busy'), TaskStateUnavailable('unknown'),
                                                      TaskAuditIncomplete('incomplete'), None, None]
        for _ in range(5):
            self.manager.prepare_desktop_runtime(self.app)
            self.mocks['stop'].assert_not_called()
            self.mocks['configure'].assert_not_called()
            self.assertEqual(self.update.view()['state'], 'waiting')
            if self.update.idle_since:
                self.update.idle_since -= 20
        self.manager.prepare_desktop_runtime(self.app)
        self.mocks['stop'].assert_called_once()
        self.app.start.assert_called_once()
        self.manager.invalidate.assert_not_called()
        self.bridge.suspend_observation.assert_called_once()
        self.assertIsNone(self.update.view())
        self.assertEqual(desktop_runtime.preparation(self.home)['state'], 'complete')

    def test_pending_write_or_approval_and_busy_gate_break_the_idle_window(self):
        self.enable_update()
        self.manager.prepare_desktop_runtime(self.app)
        self.update.idle_since -= 20
        self.bridge.message_actions = {'operation': {'status': 'pending'}}
        self.manager.prepare_desktop_runtime(self.app)
        self.assertIsNone(self.update.idle_since)
        self.bridge.message_actions = {}
        from bridge.app.service import LiveSession
        session = self.bridge.live['t'] = LiveSession('t')
        session.connected, session.state = True, {'requests':[{'method':'approval'}]}
        self.manager.prepare_desktop_runtime(self.app)
        self.assertIsNone(self.update.idle_since)
        self.bridge.live.clear()
        self.bridge.submissions['t:id'] = {'status':'queued'}
        self.manager.prepare_desktop_runtime(self.app)
        self.assertIsNone(self.update.idle_since)
        with patch.object(self.manager.gate, 'acquire', return_value=False):
            self.manager.prepare_desktop_runtime(self.app)
        self.mocks['stop'].assert_not_called()

    def test_goal_intent_background_jobs_and_lost_registration_reset_idle(self):
        self.enable_update()
        self.manager.prepare_desktop_runtime(self.app)
        self.update.idle_since -= 20
        self.bridge.goal_commands = {'goal': {'state':'sent', 'status':'active'}}
        self.manager.prepare_desktop_runtime(self.app)
        self.assertIsNone(self.update.idle_since)
        self.bridge.goal_commands['goal']['state'] = 'confirmed'
        self.manager.prepare_desktop_runtime(self.app)
        self.assertIsNotNone(self.update.idle_since)
        self.mocks['repair_ordinary_launch'].return_value = {'state':'waiting'}
        self.manager.prepare_desktop_runtime(self.app)
        self.assertIsNone(self.update.idle_since)
        check = self.bridge.assert_desktop_idle.call_args.kwargs['validate_state']
        for state in ({'threadGoal':{'status':'active'}}, {'goal':{'status':'active'}}, {'backgroundTerminals':[{}]}):
            with self.assertRaises(ValueError):
                check(state, 'owner')
        check({'threadGoal':{'status':'complete'}}, 'owner')
        self.mocks['stop'].assert_not_called()

    def test_force_update_preserves_unresolved_intents_but_never_interrupts_a_writer(self):
        self.enable_update()
        self.bridge.message_actions = {
            'first': {'action': 'side-chat', 'status': 'unknown'},
            'second': {'action': 'edit', 'status': 'unknown'},
        }
        self.manager.prepare_desktop_runtime(self.app)
        token = self.update.view()['target']
        self.assertIsNone(self.update.idle_since)
        self.bridge.assert_desktop_idle.assert_not_called()
        self.bridge.submissions['t:id'] = {'status': 'queued'}
        self.bridge.goal_commands = {'intent': {'state': 'sent'}}
        def receipts():
            return json.dumps([self.bridge.message_actions, self.bridge.submissions, self.bridge.goal_commands])
        original = receipts()
        entered, release = threading.Event(), threading.Event()
        def write():
            with self.manager.gate.host('local'):
                entered.set()
                release.wait(10)
        with patch('bridge.clients.lifecycle.force_stop_client', side_effect=self.mocks['stop'].side_effect) as force:
            writer = threading.Thread(target=write)
            writer.start()
            try:
                self.assertTrue(entered.wait(3))
                with self.assertRaisesRegex(ValueError, '其他操作'):
                    self.manager.prepare_desktop_runtime(self.app, force_update=token)
                force.assert_not_called()
            finally:
                release.set()
                writer.join(3)
            self.manager.prepare_desktop_runtime(self.app, force_update=token)
            force.assert_called_once()
            self.app.start.assert_called_once()
            self.bridge.assert_desktop_idle.assert_not_called()
            self.assertIsNone(self.update.view())
            self.assertEqual(receipts(), original)

    def test_force_is_single_use_and_rechecks_owner_even_when_a_sleep_blocks_idle(self):
        self.enable_update()
        self.bridge.assert_desktop_idle.side_effect = ValueError('busy')
        self.manager.prepare_desktop_runtime(self.app)
        token = self.update.view()['target']
        with patch('bridge.clients.lifecycle.force_stop_client', side_effect=self.mocks['stop'].side_effect) as force:
            with self.assertRaises(ValueError):
                self.manager.prepare_desktop_runtime(self.app, force_update='wrong')
            self.mocks['check_update_target'].side_effect = ValueError('changed')
            with self.assertRaises(ValueError):
                self.manager.prepare_desktop_runtime(self.app, force_update=token)
            force.assert_not_called()
            self.mocks['check_update_target'].side_effect = None
            self.manager.prepare_desktop_runtime(self.app, force_update=token)
            force.assert_called_once()
            self.mocks['stop'].assert_not_called()
            self.app.start.assert_called_once()
            self.assertIsNone(self.update.view())

    def test_startup_racing_a_public_socket_refreshes_only_the_follower(self):
        self.enable_update()
        self.bridge.ipc.hosted = False
        self.bridge.ipc.endpoint_changed.return_value = True
        self.bridge.ipc.connect.side_effect = lambda: setattr(self.bridge.ipc, 'hosted', True)
        self.manager.prepare_desktop_runtime(self.app)
        self.update.idle_since -= 20
        self.manager.prepare_desktop_runtime(self.app)
        self.assertIsNone(self.update.view())
        self.mocks['stop'].assert_called_once()
        self.app.start.assert_called_once()
        self.bridge.ipc.connect.assert_called_once()

    def test_handshake_without_prediction_is_not_success_and_never_loops(self):
        self.enable_update()
        self.bridge.ipc.composer_predictions = False
        self.manager.prepare_desktop_runtime(self.app)
        self.update.idle_since -= 20
        self.manager.prepare_desktop_runtime(self.app)
        self.assertEqual(self.update.view()['state'], 'failed')
        self.assertEqual(desktop_runtime.preparation(self.home)['upgradeFrom'], 'old')
        self.mocks['connect'].return_value.client = self.bridge.ipc
        for _ in range(2):
            self.manager.prepare_desktop_runtime(self.app)
        self.app.start.assert_called_once()
        self.mocks['stop'].assert_called_once()
        self.assertEqual(desktop_runtime.preparation(self.home)['state'], 'pending')

    def test_unavailable_active_writer_never_triggers_automatic_restart(self):
        from bridge.clients.codex.app_server import AppServerUnavailable
        self.mocks['settings'].return_value = {'application': str(self.app.executable)}
        self.mocks['connect'].side_effect = AppServerUnavailable('old adapter')
        desktop_runtime.record_preparation(self.home, 'previous', complete=True)
        with desktop_runtime.exclusive_lock(self.home, 'runtime'):
            self.assertTrue(self.manager.prepare_desktop_runtime(self.app))
        self.assertEqual(self.manager.desktop_preparation['state'], 'waiting')
        self.assertEqual(desktop_runtime.preparation(self.home)['state'], 'complete')
        self.bridge.assert_desktop_idle.assert_not_called()
        for key in ('stop', 'configure', 'inspect'):
            self.mocks[key].assert_not_called()
        self.app.start.assert_not_called()

    def test_ordinary_launch_conflict_keeps_current_connection_and_does_not_restart(self):
        self.mocks['ordinary_launch'].side_effect = ValueError('其他启动配置')
        self.assertFalse(self.manager.prepare_desktop_runtime(self.app))
        self.assertEqual(self.manager.desktop_preparation['state'], 'ready')
        self.assertIn('其他启动配置', self.manager.desktop_preparation['ordinaryLaunchError'])
        self.mocks['stop'].assert_not_called()
        self.app.start.assert_not_called()

    def test_startup_cold_launch_refreshes_configuration_before_start(self):
        from bridge.clients.codex.app_server import AppServerUnavailable
        self.mocks['connect'].side_effect = [AppServerUnavailable('old launcher is unavailable'), Mock()]
        self.mocks['inspect'].side_effect = [self.stopped] * 3
        order = []
        self.mocks['configure'].side_effect = lambda *args: order.append('configure')
        self.app.start.side_effect = lambda: order.append('start')
        self.assertFalse(self.manager.prepare_desktop_runtime(self.app))
        self.assertEqual(order, ['configure', 'start'])
        self.mocks['stop'].assert_not_called()
        self.assertEqual(self.manager.desktop_preparation['state'], 'ready')
        self.bridge.assert_desktop_idle.assert_called_once_with(allow_stopped_app=True, desktop_only=True,
            desktop_executable=self.app.executable, timeout=3)

    def test_recovery_monitor_does_not_reopen_an_app_the_user_quit(self):
        self.mocks['connect'].return_value = None
        self.mocks['inspect'].side_effect = [self.stopped]
        self.assertTrue(self.manager.prepare_desktop_runtime(self.app, allow_cold_start=False))
        self.assertEqual(self.manager.desktop_preparation['state'], 'waiting')
        self.bridge.assert_desktop_idle.assert_not_called()
        self.mocks['configure'].assert_not_called()
        self.app.start.assert_not_called()

    def test_recovery_monitor_prepares_a_running_replacement_after_task_audit(self):
        self.mocks['connect'].side_effect = [None, Mock()]
        self.assertFalse(self.manager.prepare_desktop_runtime(self.app, allow_cold_start=False))
        self.bridge.assert_desktop_idle.assert_called_once()
        self.mocks['stop'].assert_called_once()
        self.app.start.assert_called_once()

    def test_external_relaunch_without_launcher_offers_initialization_only_for_same_process(self):
        self.mocks['connect'].return_value = None
        self.mocks['settings'].return_value = {'application': self.identity['image']}
        self.bridge.assert_desktop_idle.side_effect = TaskStateUnavailable('unknown')
        desktop_runtime.record_preparation(self.home, 'previous', complete=True)
        for platform, module, birth in (('win32', 'windows', {'created': 42}), ('darwin', 'macos', {}),
                                        ('linux', 'linux', {'bootId': 'boot'})):
            with self.subTest(platform=platform), patch.object(accounts_module, 'sys', SimpleNamespace(platform=platform)), \
                    patch('bridge.platforms.'+module+'.codex_daemon_env.read_process_environment') as environment, \
                    patch('bridge.platforms.'+module+'.desktop.commands', return_value={41: str(self.app.executable)}):
                self.mocks['identity'].return_value = {**self.identity, **birth}
                self.mocks['inspect'].side_effect = [self.running, self.running]
                environment.return_value = ({'CODEX_HOME': str(self.home)}, None)
                self.assertTrue(self.manager.prepare_desktop_runtime(self.app, allow_cold_start=False))
                self.assertIn('CODEX_CLI_PATH', environment.call_args.args[3])
                self.assertTrue(self.manager.desktop_initialization_required())
                public = self.manager.desktop_runtime_status()['preparation']
                self.assertTrue(public['launcherMissing'])
                self.assertTrue(public['taskStateUnavailable'])
                self.assertNotIn('pid', json.dumps(public))
                with patch.object(desktop_runtime, 'takeover_disabled', return_value=True):
                    self.assertFalse(self.manager.desktop_initialization_required())
                self.mocks['identity'].return_value = {**self.identity, 'birth': [999, 0]}
                self.assertFalse(self.manager.desktop_initialization_required())
                self.assertNotIn('launcherMissing', self.manager.desktop_runtime_status()['preparation'])
                self.mocks['identity'].return_value = {**self.identity, **birth}
                environment.return_value = ({'CODEX_HOME': str(self.home), 'CODEX_CLI_PATH': '/other/cli'}, None)
                self.assertTrue(self.manager.prepare_desktop_runtime(self.app, allow_cold_start=False))
                self.assertFalse(self.manager.desktop_initialization_required())
        self.mocks['stop'].assert_not_called()
        self.mocks['configure'].assert_not_called()
        self.app.start.assert_not_called()

    def test_external_relaunch_does_not_mistake_a_live_or_pending_writer_for_a_stale_record(self):
        self.manager.unattached_desktop = self.identity
        self.manager.desktop_preparation = {'state': 'waiting', 'launcherMissing': True}
        self.mocks['settings'].return_value = {'application': self.identity['image']}
        active = desktop_runtime.private_directory(desktop_runtime.directory(self.home)) / 'active.json'
        previous = {'home': str(self.home.resolve()), 'app': {'pid': 17}, 'version': desktop_runtime.VERSION,
                    'ready': True, 'runtime': {'pid': 33}}
        desktop_runtime._write(active, json.dumps(previous))
        with patch.object(desktop_runtime, 'runtime_alive', return_value=True) as alive:
            self.assertFalse(self.manager.desktop_initialization_required())
            alive.return_value = False
            self.assertTrue(self.manager.desktop_initialization_required())
            self.assertEqual(json.loads(active.read_text()), previous)
            desktop_runtime._write(active, json.dumps({**previous, 'app': self.identity}))
            self.assertFalse(self.manager.desktop_initialization_required())
            desktop_runtime._write(active, json.dumps({**previous, 'ready': False, 'runtime': None}))
            self.assertFalse(self.manager.desktop_initialization_required())

    def test_startup_busy_and_unknown_tasks_defer_without_blocking_account_state(self):
        self.mocks['connect'].return_value = None
        original = dict(self.manager.state)
        for error in (ValueError('busy'), TaskStateUnavailable('unknown'), TaskAuditIncomplete('not checked')):
            with self.subTest(error=error):
                self.mocks['inspect'].side_effect = [self.running]
                self.bridge.assert_desktop_idle.side_effect = error
                self.assertTrue(self.manager.prepare_desktop_runtime(self.app))
                self.assertEqual(self.manager.state, original)
                self.assertEqual(self.manager.desktop_preparation['state'], 'waiting')
                self.assertEqual(self.manager.desktop_preparation.get('taskStateUnavailable', False), isinstance(error, (TaskStateUnavailable, TaskAuditIncomplete)))
        self.mocks['stop'].assert_not_called()
        self.mocks['configure'].assert_not_called()
        self.app.start.assert_not_called()

    @unittest.skipIf(os.name == 'nt', 'macOS launch registration uses POSIX ownership')
    @patch.object(desktop_runtime.sys, 'platform', 'darwin')
    def test_completed_registration_is_repaired_before_unknown_task_audit(self):
        self.mocks['settings'].return_value = {'version': 1, 'home': str(self.home.resolve()),
            'application': str(self.app.executable), 'cli': str(Path(self.manager.runtime).resolve())}
        desktop_runtime.record_preparation(self.home, str(uuid.uuid4()), complete=True)
        desktop_runtime._write(desktop_runtime.directory(self.home)/'settings.json', json.dumps(self.mocks['settings'].return_value))
        self.mocks['connect'].return_value = None
        self.mocks['inspect'].side_effect = [self.running]
        self.bridge.assert_desktop_idle.side_effect = TaskStateUnavailable('unknown')
        self.assertTrue(self.manager.prepare_desktop_runtime(self.app))
        self.mocks['ordinary_launch'].assert_called_once()
        self.assertEqual(self.mocks['ordinary_launch'].call_args.args, (self.home, self.app.executable))
        status = self.manager.desktop_runtime_status()
        self.assertEqual(status['launchRegistration']['state'], 'ready')
        self.assertEqual(status['preparation']['state'], 'waiting')
        self.mocks['stop'].assert_not_called()
        self.mocks['configure'].assert_not_called()
        self.app.start.assert_not_called()

    @unittest.skipIf(os.name == 'nt', 'macOS launch registration uses POSIX ownership')
    @patch.object(desktop_runtime.sys, 'platform', 'darwin')
    def test_registration_repair_does_not_wait_for_account_operation_gate(self):
        self.mocks['settings'].return_value = {'version': 1, 'home': str(self.home.resolve()),
            'application': str(self.app.executable), 'cli': str(Path(self.manager.runtime).resolve())}
        desktop_runtime.record_preparation(self.home, str(uuid.uuid4()), complete=True)
        desktop_runtime._write(desktop_runtime.directory(self.home)/'settings.json', json.dumps(self.mocks['settings'].return_value))
        with patch.object(self.manager, 'gate', Mock(acquire=Mock(return_value=False))):
            self.assertTrue(self.manager.prepare_desktop_runtime(self.app))
        self.mocks['ordinary_launch'].assert_called_once()
        self.mocks['stop'].assert_not_called()
        self.app.start.assert_not_called()

    def test_registration_failure_survives_preparation_state_and_manager_restart(self):
        self.mocks['ordinary_launch'].side_effect = ValueError('启动配置冲突')
        self.manager.prepare_desktop_runtime(self.app)
        self.assertEqual(self.manager.desktop_runtime_status()['launchRegistration']['state'], 'failed')
        restored = accounts_module.Accounts(self.bridge).desktop_runtime_status()['launchRegistration']
        self.assertEqual(restored['state'], 'unchecked')
        self.assertIn('启动配置冲突', restored['lastError'])
        self.mocks['stop'].assert_not_called()

    def test_invalid_registration_history_does_not_discard_a_healthy_connection(self):
        desktop_runtime.private_directory(desktop_runtime.directory(self.home))
        desktop_runtime._write(desktop_runtime.directory(self.home)/'ordinary-launch-status.json', '[]')
        self.assertFalse(self.manager.prepare_desktop_runtime(self.app))
        status = self.manager.desktop_runtime_status()
        self.assertEqual(status['preparation']['state'], 'ready')
        self.assertEqual(status['launchRegistration']['state'], 'failed')
        self.assertIn('记录无法核验', status['launchRegistration']['error'])
        self.mocks['stop'].assert_not_called()
        self.mocks['configure'].assert_not_called()
        self.app.start.assert_not_called()

    def test_cold_start_audits_the_discovered_app_when_cli_is_installed_separately(self):
        from bridge.app.service import Bridge
        from bridge.clients.codex.ipc import IPCError
        self.manager.index['desktopExecutable'] = ''
        self.mocks['connect'].side_effect = [None, Mock()]
        self.mocks['inspect'].side_effect = [self.stopped] * 3
        self.bridge.hosts = SimpleNamespace(lifecycle_hosts=lambda: {})
        self.bridge.store = SimpleNamespace(lifecycle_threads=lambda: [])
        self.bridge.accounts = self.manager
        self.bridge.assert_desktop_idle.side_effect = lambda **kwargs: Bridge.assert_desktop_idle(self.bridge, **kwargs)
        self.app.processes.return_value = []
        missing = IPCError('Desktop is not running')
        missing.__cause__ = FileNotFoundError('desktop IPC is absent')
        with patch('bridge.app.service.DesktopIPC') as ipc, \
                patch('bridge.app.service.DesktopApp', return_value=self.app) as desktop:
            desktop.discover.return_value = ''
            ipc.return_value.connect.side_effect = missing
            self.assertFalse(self.manager.prepare_desktop_runtime(self.app))
            desktop.assert_called_once_with(self.app.executable, self.home)
            desktop.discover.assert_not_called()
        self.assertEqual(self.manager.desktop_preparation['state'], 'ready')
        self.app.processes.assert_called_once()
        self.app.start.assert_called_once()
        self.mocks['stop'].assert_not_called()

    def test_startup_never_repeats_an_uncertain_launch(self):
        self.mocks['connect'].return_value = None
        self.app.start.side_effect = ValueError('launch result unknown')
        self.assertFalse(self.manager.prepare_desktop_runtime(self.app))
        self.assertEqual(self.manager.state['phase'], 'failed')
        self.assertTrue(self.manager.state['automatic'])
        self.assertFalse(self.manager.prepare_desktop_runtime(self.app))
        self.app.start.assert_called_once()
        self.mocks['stop'].assert_called_once()

    def test_startup_defers_another_gateway_lock_and_honors_cancellation(self):
        self.mocks['initialize_lock'].side_effect = desktop_runtime.DesktopRuntimeBusy('another gateway')
        self.assertTrue(self.manager.prepare_desktop_runtime(self.app))
        self.assertEqual(self.manager.desktop_preparation['state'], 'waiting')
        self.assertFalse(self.manager.prepare_desktop_runtime(self.app, cancelled=lambda: True))
        self.mocks['stop'].assert_not_called()
        self.app.start.assert_not_called()

    def test_another_gateway_cannot_replay_an_uncertain_launch(self):
        self.mocks['connect'].return_value = None
        self.app.start.side_effect = ValueError('launch result unknown')
        self.manager.prepare_desktop_runtime(self.app)
        other_bridge = SimpleNamespace(**vars(self.bridge))
        other_bridge.data_dir = self.root / 'other-gateway'
        other = accounts_module.Accounts(other_bridge)
        other.prepare_desktop_runtime(self.app)
        self.assertEqual(other.desktop_preparation['state'], 'failed')
        self.assertEqual(desktop_runtime.preparation(self.home)['state'], 'pending')
        self.app.start.assert_called_once()

    def test_a_verified_shared_owner_resolves_a_pending_launch(self):
        request_id = str(uuid.uuid4())
        desktop_runtime.record_preparation(self.home, request_id)
        self.manager.prepare_desktop_runtime(self.app)
        self.assertEqual(desktop_runtime.preparation(self.home), {
            'version': desktop_runtime.VERSION, 'home': str(self.home.resolve()),
            'requestId': request_id, 'state': 'complete'})
        self.assertEqual(self.manager.desktop_preparation['state'], 'ready')
        self.app.start.assert_not_called()

    def test_shutdown_during_configuration_does_not_launch_or_replay(self):
        self.mocks['connect'].return_value = None
        self.mocks['configure'].side_effect = lambda *args: self.bridge.closed.set()
        self.manager.prepare_desktop_runtime(self.app)
        self.assertEqual(self.manager.state['phase'], 'failed')
        self.assertEqual(desktop_runtime.preparation(self.home)['state'], 'pending')
        self.bridge.closed.clear()
        self.manager.prepare_desktop_runtime(self.app)
        self.app.start.assert_not_called()
        self.mocks['configure'].assert_called_once()

    def test_disable_during_normal_stop_does_not_configure_or_launch(self):
        cancelled = threading.Event()
        self.mocks['connect'].return_value = None
        self.manager.wait_stopped.side_effect = cancelled.set
        self.manager.prepare_desktop_runtime(self.app, cancelled=cancelled.is_set)
        self.assertEqual(desktop_runtime.preparation(self.home)['state'], 'pending')
        self.mocks['configure'].assert_not_called()
        self.app.start.assert_not_called()

    def test_unsupported_shared_transport_keeps_ordinary_cold_launch(self):
        self.mocks['connect'].return_value = None
        self.mocks['launcher_settings'].side_effect = ValueError('compiled gateway required')
        self.mocks['inspect'].side_effect = [self.stopped] * 3
        self.manager.prepare_desktop_runtime(self.app)
        self.app.start.assert_called_once()
        self.mocks['configure'].assert_not_called()
        self.mocks['stop'].assert_not_called()
        self.assertEqual(self.manager.desktop_preparation['state'], 'failed')
        self.assertEqual(self.manager.state['phase'], 'complete')

    def test_unsupported_transport_never_restarts_an_app_or_ignores_shared_settings(self):
        self.mocks['connect'].return_value = None
        self.mocks['validate_runtime'].side_effect = ValueError('unsupported runtime')
        self.manager.prepare_desktop_runtime(self.app)
        self.assertEqual(self.manager.desktop_preparation['state'], 'failed')
        self.mocks['settings'].return_value = {'configured': True}
        self.mocks['inspect'].side_effect = [self.stopped] * 3
        self.manager.prepare_desktop_runtime(self.app)
        self.mocks['stop'].assert_not_called()
        self.mocks['configure'].assert_not_called()
        self.app.start.assert_not_called()

    def test_explicit_unknown_retry_accepts_automatic_audit_evidence(self):
        self.manager.desktop_preparation = {'state': 'waiting', 'taskStateUnavailable': True}
        self.bridge.assert_desktop_idle.side_effect = TaskStateUnavailable('unknown')
        self.value['acknowledgeUnavailable'] = True
        self.run_initialization()
        self.assertEqual(self.manager.state['phase'], 'complete')

    def test_requires_confirmation_and_rejects_independent_or_other_platform(self):
        for key in ('confirmed', 'tasksConfirmed'):
            with self.assertRaisesRegex(ValueError, '确认'):
                self.manager.control({**self.value, key: False})
        with self.assertRaisesRegex(ValueError, '标识'):
            self.manager.control({**self.value, 'requestId': 'invalid'})
        self.bridge.host = 'codex:independent'
        with self.assertRaisesRegex(ValueError, '独立配置'):
            self.manager.control(self.value)
        self.assertFalse(self.manager.desktop_runtime_status()['supported'])
        self.bridge.host = 'local'
        with patch.object(accounts_module, 'sys', SimpleNamespace(platform='other')):
            with self.assertRaisesRegex(ValueError, '不支持'):
                self.manager.control(self.value)
        self.mocks['stop'].assert_not_called()
        self.mocks['configure'].assert_not_called()

    def test_explicit_initialization_scans_installed_app_when_runtime_is_separate(self):
        self.manager.index['desktopExecutable'] = ''
        self.mocks['app_factory'].discover.return_value = ''
        self.mocks['app_factory'].scan.return_value = str(self.app.executable)
        self.run_initialization()
        self.mocks['app_factory'].scan.assert_called_once_with(self.manager.runtime, self.home)
        self.app.validate.assert_called_once_with(self.manager.runtime)
        self.assertEqual(self.manager.state['phase'], 'complete')

    def test_native_idle_identity_normal_restart_and_shared_handshake_are_required(self):
        order = []
        self.mocks['validate_runtime'].side_effect = lambda cli: order.append('capabilities')
        self.bridge.assert_desktop_idle.side_effect = lambda **kw: order.append('idle')
        self.mocks['stop'].side_effect = lambda *args, **kw: order.append('stop')
        self.mocks['configure'].side_effect = lambda *args: order.append('configure')
        self.app.start.side_effect = lambda: order.append('start')
        self.run_initialization()
        self.assertEqual(order, ['capabilities', 'idle', 'stop', 'configure', 'start'])
        self.mocks['validate_runtime'].assert_called_once_with(self.manager.runtime)
        self.assertEqual(self.manager.state['phase'], 'complete')
        self.assertEqual(self.manager.state['operation'], 'desktopRuntime')
        self.bridge.assert_desktop_idle.assert_called_once_with(allow_stopped_app=False, desktop_only=True,
            desktop_executable=self.app.executable)
        self.assertEqual(self.mocks['identity'].call_count, 4)
        self.mocks['configure'].assert_called_once_with(self.home, self.app.executable, self.manager.runtime)
        self.mocks['connect'].assert_called_once_with(self.home, self.manager.runtime)
        self.mocks['connect'].return_value.close.assert_called_once()
        self.assertEqual(self.manager.snapshot_files(), self.original)
        self.manager.control(self.value)
        self.assertEqual(self.mocks['stop'].call_count, 1)

    def test_unknown_or_busy_native_tasks_do_not_stop_or_configure(self):
        self.bridge.assert_desktop_idle.side_effect = ValueError('native tasks unknown')
        self.run_initialization()
        self.assertEqual(self.manager.state['phase'], 'failed')
        self.assertIn('native tasks unknown', self.manager.state['error'])
        self.mocks['stop'].assert_not_called()
        self.mocks['configure'].assert_not_called()
        self.app.start.assert_not_called()

    def test_unavailable_task_audit_offers_explicit_normal_restart(self):
        self.bridge.assert_desktop_idle.side_effect = TaskStateUnavailable('tasks unavailable')
        self.run_initialization()
        self.assertIs(self.manager.state.get('taskStateUnavailable'), True)
        self.mocks['stop'].assert_not_called()
        self.mocks['inspect'].side_effect = [self.running, self.running, self.stopped]
        self.value = {**self.value, 'requestId': str(uuid.uuid4()), 'acknowledgeUnavailable': True}
        self.run_initialization()
        self.assertEqual(self.manager.state['phase'], 'complete')
        self.assertNotIn('taskStateUnavailable', self.manager.state)
        self.assertEqual(self.bridge.assert_desktop_idle.call_count, 2)
        self.mocks['stop'].assert_called_once()
        self.assertEqual(self.manager.snapshot_files(), self.original)

    def test_incomplete_task_audit_is_exposed_for_explicit_retry(self):
        self.bridge.assert_desktop_idle.side_effect = TaskAuditIncomplete('audit timeout')
        self.run_initialization()
        self.assertIs(self.manager.state.get('taskStateUnavailable'), True)
        self.assertIn('audit timeout', self.manager.state['error'])
        self.mocks['stop'].assert_not_called()

    def test_initialization_does_not_replay_a_submitted_normal_quit(self):
        self.bridge.assert_desktop_idle.side_effect = TaskStateUnavailable('tasks unavailable')
        self.run_initialization()
        root = desktop_runtime.directory(self.home)
        desktop_runtime.private_directory(root)
        receipt = root / 'normal-quit.json'
        desktop_runtime._write(receipt, json.dumps({'version': 1, 'phase': 'submitted',
            'target': {'processes': {'41': self.identity}}}))
        before = receipt.read_bytes()
        self.mocks['inspect'].side_effect = [self.running, self.running, self.stopped]
        self.value = {**self.value, 'requestId': str(uuid.uuid4()), 'acknowledgeUnavailable': True}
        with patch.object(desktop_runtime, 'runtime_alive', return_value=True):
            self.run_initialization()
        self.assertEqual(self.manager.state['phase'], 'failed')
        self.assertIn('上次 Codex 正常退出结果', self.manager.state['error'])
        self.mocks['stop'].assert_not_called()
        self.mocks['configure'].assert_not_called()
        self.app.start.assert_not_called()
        self.assertIsNone(desktop_runtime.preparation(self.home))
        self.assertEqual(receipt.read_bytes(), before)

    def test_unavailable_confirmation_requires_failed_audit_and_never_skips_busy_tasks(self):
        with self.assertRaisesRegex(ValueError, '核验'):
            self.manager.control({**self.value, 'acknowledgeUnavailable': True})
        self.bridge.assert_desktop_idle.side_effect = TaskStateUnavailable('tasks unavailable')
        self.run_initialization()
        self.bridge.assert_desktop_idle.side_effect = ValueError('known busy task')
        self.value = {**self.value, 'requestId': str(uuid.uuid4()), 'acknowledgeUnavailable': True}
        self.run_initialization()
        self.assertEqual(self.manager.state['phase'], 'failed')
        self.assertIn('known busy task', self.manager.state['error'])
        self.assertNotIn('taskStateUnavailable', self.manager.state)
        self.mocks['stop'].assert_not_called()

    def test_unavailable_confirmation_rechecks_pending_operations_after_audit(self):
        self.bridge.assert_desktop_idle.side_effect = TaskStateUnavailable('tasks unavailable')
        self.run_initialization()
        def unavailable_with_pending(**kwargs):
            self.bridge.submissions['chat:pending'] = {'status': 'unknown', 'title': 'Pending chat'}
            raise TaskStateUnavailable('tasks unavailable')
        self.bridge.assert_desktop_idle.side_effect = unavailable_with_pending
        self.value = {**self.value, 'requestId': str(uuid.uuid4()), 'acknowledgeUnavailable': True}
        self.run_initialization()
        self.assertEqual(self.manager.state['phase'], 'failed')
        self.assertIn('Pending chat', self.manager.state['error'])
        self.mocks['stop'].assert_not_called()

    def test_unsupported_runtime_keeps_app_running_before_preparing_or_worker(self):
        self.mocks['validate_runtime'].side_effect = ValueError('shared connection is unsupported')
        with self.assertRaisesRegex(ValueError, 'unsupported'):
            self.manager.control(self.value)
        self.assertEqual(self.manager.state['phase'], 'idle')
        self.assertIsNone(self.manager.thread)
        self.assertFalse((self.manager.root/'switch.json').exists())
        self.mocks['stop'].assert_not_called()
        self.mocks['configure'].assert_not_called()
        self.app.start.assert_not_called()

    def test_unverified_windows_launcher_keeps_app_running_before_worker(self):
        self.mocks['launcher_settings'].side_effect = ValueError('package identity unavailable')
        with self.assertRaisesRegex(ValueError, 'package identity'):
            self.manager.control(self.value)
        self.assertIsNone(self.manager.thread)
        self.mocks['stop'].assert_not_called()
        self.app.start.assert_not_called()

    def test_windows_initialization_uses_native_birth_and_original_home_checks(self):
        self.mocks['identity'].return_value = {'pid': 41, 'image': os.path.normcase(str(self.app.executable)), 'created': 12345, 'session': 1, 'parent': 10}
        with patch.object(accounts_module, 'sys', SimpleNamespace(platform='win32')), \
             patch('bridge.platforms.windows.codex_daemon_env.read_process_environment', return_value=({'CODEX_HOME': str(self.home)}, None)) as environment, \
             patch('bridge.platforms.windows.desktop.commands', return_value={41: str(self.app.executable)}):
            self.run_initialization()
            self.assertEqual(self.manager.state['phase'], 'complete')
            self.assertTrue(self.manager.desktop_runtime_status()['supported'])
            self.assertEqual(environment.call_args.args[1], {'processStartTime': '12345'})
            self.assertIn('USERPROFILE', environment.call_args.args[3])
        self.mocks['stop'].assert_called_once()
        self.mocks['launcher_settings'].assert_called_once_with(self.app.executable)

    def test_windows_normal_initialize_waits_for_exit_before_configuring_and_restarting(self):
        self.mocks['identity'].return_value = {'pid': 41, 'image': os.path.normcase(str(self.app.executable)), 'created': 12345, 'session': 1, 'parent': 10}
        order = []
        self.mocks['stop'].side_effect = lambda *a, **kw: order.append('normal-quit')
        self.manager.wait_stopped.side_effect = lambda: order.append('exited')
        self.mocks['configure'].side_effect = lambda *a: order.append('configure')
        self.app.start.side_effect = lambda: order.append('start')
        self.manager.wait_ready.side_effect = lambda *a, **kw: order.append('ready')
        with patch.object(accounts_module, 'sys', SimpleNamespace(platform='win32')), \
             patch('bridge.platforms.windows.codex_daemon_env.read_process_environment', return_value=({'CODEX_HOME': str(self.home)}, None)), \
             patch('bridge.platforms.windows.desktop.commands', return_value={41: str(self.app.executable)}):
            self.run_initialization()
        self.assertEqual(self.manager.state['phase'], 'complete')
        self.assertEqual(order, ['normal-quit', 'exited', 'configure', 'start', 'ready'])

    def test_windows_unconfirmed_quit_never_configures_or_launches_a_second_app(self):
        self.mocks['identity'].return_value = {'pid': 41, 'image': os.path.normcase(str(self.app.executable)), 'created': 12345, 'session': 1, 'parent': 10}
        self.mocks['stop'].side_effect = ValueError('native confirmation pending')
        with patch.object(accounts_module, 'sys', SimpleNamespace(platform='win32')), \
             patch('bridge.platforms.windows.codex_daemon_env.read_process_environment', return_value=({'CODEX_HOME': str(self.home)}, None)), \
             patch('bridge.platforms.windows.desktop.commands', return_value={41: str(self.app.executable)}):
            self.run_initialization()
        self.assertEqual(self.manager.state['phase'], 'failed')
        self.mocks['configure'].assert_not_called()
        self.app.start.assert_not_called()

    def test_pending_gateway_submission_blocks_initialization_before_worker(self):
        self.bridge.submissions['chat:submission'] = {'status': 'unknown', 'title': 'Pending chat'}
        with self.assertRaisesRegex(ValueError, 'Pending chat'):
            self.manager.control(self.value)
        self.assertIsNone(self.manager.thread)
        self.mocks['stop'].assert_not_called()
        self.mocks['configure'].assert_not_called()

    def native_cli(self, bridge=None):
        bridge = bridge or self.bridge
        identifier = 'native-cli-fixture'
        process = Mock(poll=Mock(return_value=None))
        cli = bridge.cli_sessions
        cli.home = self.home
        cli.alias = None
        cli.client.process = process
        cli.client.server_info = {'codexHome': str(self.home)}
        cli.joined[identifier] = process
        cli.metadata = {identifier: {'connectionToken': 'native-generation'}}
        session = SimpleNamespace(runtime='cli', owner='cli:' + identifier, connected=True,
                                  desktop_owner_probe='absent',
                                  view=lambda: {'connected': True, 'status': 'active', 'title': 'Native CLI'})
        bridge.live[identifier] = session
        return session

    def test_initialization_preserves_independent_native_cli_but_account_switch_stays_blocked(self):
        self.native_cli()
        self.bridge.cli_sessions.daemon_may_be_running.return_value = True
        self.run_initialization()
        self.assertEqual(self.manager.state['phase'], 'complete')
        self.assertEqual(len(self.manager.blockers()), 1)
        with self.assertRaisesRegex(ValueError, 'Native CLI'):
            self.manager.idle()
        self.bridge.cli_sessions.joined.clear()
        self.assertIsNone(self.manager._native_cli_connection(self.bridge, 'native-cli-fixture', self.bridge.live['native-cli-fixture']))

    def test_initialization_never_exempts_cli_labels_with_unknown_or_desktop_ownership(self):
        session = self.native_cli()
        cli = self.bridge.cli_sessions
        original_process = cli.client.process
        for changes in ({'owner': None}, {'owner': 'desktop-owner'}, {'runtime': 'desktop'},
                        {'process': Mock(poll=Mock(return_value=None))},
                        {'home': str(self.root/'other-home')}):
            with self.subTest(changes=list(changes)):
                session.runtime, session.owner, session.desktop_owner_probe = 'cli', 'cli:native-cli-fixture', 'absent'
                cli.client.process = original_process
                cli.client.server_info = {'codexHome': str(self.home)}
                if 'process' in changes:
                    cli.client.process = changes['process']
                elif 'home' in changes:
                    cli.client.server_info = {'codexHome': changes['home']}
                else:
                    for key, value in changes.items():
                        setattr(session, key, value)
                self.assertIsNone(self.manager._native_cli_connection(self.bridge, 'native-cli-fixture', session))
        for probe in (None, 'unknown', 'absent', 'found'):
            session.desktop_owner_probe = probe
            with self.assertRaises(ValueError):
                self.manager.idle()
        self.mocks['stop'].assert_not_called()

    def test_unknown_submission_is_retained_even_with_independent_native_cli(self):
        self.native_cli()
        self.bridge.submissions['native-cli-fixture:uncertain'] = {'status': 'unknown'}
        self.assertEqual([row['reason'] for row in self.manager.blockers()], ['running', 'unknown'])

    def test_remote_native_cli_is_independent_but_remote_desktop_owner_is_not(self):
        cli = SimpleNamespace(lock=threading.RLock(), client=SimpleNamespace(), joined={})
        remote = SimpleNamespace(host='remote:fixture', codex_home=self.home, lock=threading.RLock(),
                                 live={}, submissions={}, cli_sessions=cli)
        session = self.native_cli(remote)
        cli.alias, cli.remote_home = 'fixture', Path('/remote/profile')
        cli.client.server_info = {'codexHome': '/remote/profile'}
        self.bridge.remote_bridges['remote:fixture'] = remote
        self.assertIsNotNone(self.manager._native_cli_connection(remote, 'native-cli-fixture', session))
        self.assertEqual(len(self.manager.blockers()), 1)
        session.runtime, session.owner = 'desktop', 'remote-app-owner'
        self.assertIsNone(self.manager._native_cli_connection(remote, 'native-cli-fixture', session))

    def test_interrupted_initialization_allows_explicit_retry_without_account_rollback(self):
        self.manager.phase('starting', operation='desktopRuntime', requestId=self.value['requestId'])
        restarted = accounts_module.Accounts(self.bridge)
        self.assertEqual(restarted.state['phase'], 'failed')
        self.assertIn('重新初始化', restarted.state['error'])
        restarted.assert_editable()
        self.mocks['stop'].assert_not_called()
        self.app.start.assert_not_called()

    def test_multiple_app_instances_are_rejected_without_quit(self):
        self.mocks['inspect'].side_effect = None
        self.mocks['inspect'].return_value = {**self.running, 'mainPids': [41, 42]}
        self.run_initialization()
        self.assertIn('唯一', self.manager.state['error'])
        self.mocks['stop'].assert_not_called()
        self.mocks['configure'].assert_not_called()

    def test_identity_change_after_task_check_cannot_quit_reused_pid(self):
        changed = {**self.identity, 'birth': [101, 1]}
        self.mocks['identity'].side_effect = [self.identity, self.identity, changed, changed]
        self.run_initialization()
        self.assertIn('进程已变化', self.manager.state['error'])
        self.mocks['stop'].assert_not_called()
        self.mocks['configure'].assert_not_called()

    def test_stopped_app_is_started_only_after_fresh_idle_check(self):
        self.mocks['inspect'].side_effect = None
        self.mocks['inspect'].return_value = self.stopped
        self.run_initialization()
        self.assertEqual(self.manager.state['phase'], 'complete')
        self.bridge.assert_desktop_idle.assert_called_once_with(allow_stopped_app=True, desktop_only=True,
            desktop_executable=self.app.executable)
        self.mocks['stop'].assert_not_called()
        self.app.start.assert_called_once()

    def test_different_home_sqlite_root_or_electron_profile_cannot_quit_native_app(self):
        for environment in ({'CODEX_HOME': str(self.root/'other')},
                {'CODEX_HOME': str(self.home), 'CODEX_SQLITE_HOME': str(self.root/'other')},
                {'CODEX_HOME': str(self.home), 'CODEX_ELECTRON_USER_DATA_PATH': str(self.home)}):
            with self.subTest(environment=environment):
                self.value['requestId'] = str(uuid.uuid4())
                self.mocks['inspect'].side_effect = None
                self.mocks['inspect'].return_value = self.running
                self.mocks['environment'].return_value = environment, None
                self.run_initialization()
                self.assertIn('其他配置目录', self.manager.state['error'])
        self.mocks['stop'].assert_not_called()
        self.mocks['configure'].assert_not_called()

    def test_user_data_dir_argument_or_unreadable_environment_cannot_quit_native_app(self):
        self.mocks['commands'].return_value = {41: str(self.app.executable)+' "--user-data-dir=/fixture/isolated"'}
        self.run_initialization()
        self.assertIn('其他配置目录', self.manager.state['error'])
        self.mocks['stop'].assert_not_called()
        self.value['requestId'] = str(uuid.uuid4())
        self.mocks['commands'].return_value = {41: str(self.app.executable)}
        self.mocks['environment'].side_effect = OSError('permission unavailable')
        self.run_initialization()
        self.assertEqual(self.manager.state['phase'], 'failed')
        self.mocks['stop'].assert_not_called()

    def test_cross_gateway_lock_rejection_does_not_stop_app(self):
        self.mocks['initialize_lock'].side_effect = ValueError('another gateway is initializing')
        self.run_initialization()
        self.assertEqual(self.manager.state['phase'], 'failed')
        self.mocks['inspect'].assert_not_called()
        self.mocks['stop'].assert_not_called()

    def test_failed_shared_handshake_keeps_settings_without_automatic_restart(self):
        self.mocks['configure'].side_effect = lambda *args: setattr(self.mocks['settings'], 'return_value', {'version': 1})
        self.mocks['connect'].side_effect = ValueError('native connection unavailable')
        self.run_initialization()
        self.assertEqual(self.manager.state['phase'], 'failed')
        self.assertTrue(self.manager.desktop_runtime_status()['configured'])
        self.app.start.assert_called_once()
        self.mocks['stop'].assert_called_once()
        self.assertEqual(self.manager.snapshot_files(), self.original)
        self.manager.control(self.value)
        self.app.start.assert_called_once()

    def test_unreadable_settings_are_reported_without_opening_a_connection(self):
        self.mocks['settings'].side_effect = ValueError('invalid settings')
        status = self.manager.desktop_runtime_status()
        self.assertTrue(status['supported'])
        self.assertFalse(status['configured'])
        self.assertIn('无法读取', status['error'])
        self.mocks['connect'].assert_not_called()

    def test_switch_lock_conflict_does_not_change_accounts_or_exit(self):
        self.mocks['initialize_lock'].side_effect = ValueError('another gateway is initializing')
        with self.assertRaisesRegex(ValueError, 'another gateway'):
            self.manager.switch({**self.value, 'id': '1'*32})
        self.assertIsNone(self.manager.thread)
        self.assertEqual(self.manager.snapshot_files(), self.original)
        self.app.stop.assert_not_called()
        self.app.start.assert_not_called()

    def test_switch_worker_lock_conflict_does_not_prepare_or_exit(self):
        self.mocks['initialize_lock'].side_effect = ValueError('another gateway is initializing')
        with patch.object(self.manager, '_apply_switch') as apply:
            self.manager._switch({}, self.app)
        apply.assert_not_called()
        self.assertEqual(self.manager.state['phase'], 'failed')
        self.assertEqual(self.manager.snapshot_files(), self.original)
        self.app.stop.assert_not_called()

    def test_recovery_lock_conflict_preserves_backup_and_native_app(self):
        self.mocks['initialize_lock'].side_effect = ValueError('another gateway is initializing')
        backup = {'desktopExecutable': str(self.app.executable), 'files': self.original, 'activeId': None}
        accounts_module.private_json(self.manager.root/'rollback.json', backup)
        self.manager.phase('interrupted')
        self.manager.recover({'confirmed': True})
        test_accounts.wait_for_account_worker(self)
        self.assertEqual(self.manager.state['phase'], 'interrupted')
        self.assertTrue((self.manager.root/'rollback.json').exists())
        self.assertEqual(self.manager.snapshot_files(), self.original)
        self.app.stop.assert_not_called()
        self.app.start.assert_not_called()

    @unittest.skipIf(os.name == 'nt', 'macOS shared runtime uses POSIX file locks')
    def test_unconfigured_mac_switch_hands_lock_to_worker_without_self_conflict(self):
        self.mocks['initialize_lock'].side_effect = self.real_initialization_lock
        row = {'id': '1'*32, 'kind': 'api', 'name': 'Fixture', 'baseUrl': 'https://fixture.invalid/v1', 'model': 'fixture'}
        accounts_module.private_json(self.manager.directory(row['id'])/'api.json', {'key': 'fixture'})
        self.manager.index['accounts'] = [row]
        self.manager.info.current = Mock(return_value={'id': None})
        def apply(selected, app):
            with self.assertRaisesRegex(ValueError, '共享接入仍在使用或退出中'):
                with self.real_initialization_lock(self.home):
                    pass
            self.manager.phase('complete')
        with patch.object(self.manager, '_apply_switch', side_effect=apply) as operation:
            self.manager.switch({**self.value, 'id': row['id']})
            test_accounts.wait_for_account_worker(self)
        operation.assert_called_once_with(row, self.app)
        self.assertEqual(self.manager.state['phase'], 'complete')
        self.assertEqual(self.mocks['initialize_lock'].call_count, 2)

    def test_independent_home_and_other_platform_keep_existing_lifecycle_path(self):
        self.bridge.host = 'codex:independent'
        with self.manager.desktop_runtime_lifecycle():
            pass
        self.bridge.host = 'local'
        with patch.object(accounts_module, 'sys', SimpleNamespace(platform='other')):
            with self.manager.desktop_runtime_lifecycle():
                pass
        self.mocks['initialize_lock'].assert_not_called()

    def test_native_runtime_exit_is_awaited_only_after_ipc_disconnect(self):
        order = []
        socket = Mock()
        socket.close.side_effect = lambda: order.append('ipc-open')
        def connect(*args, **kwargs):
            if not order:
                return socket
            order.append('ipc-closed')
            raise OSError('closed')
        with patch.object(accounts_module, 'connect_stream', side_effect=connect), \
                patch.object(accounts_module.time, 'sleep'), \
                patch.object(desktop_runtime, 'wait_stopped', side_effect=lambda home: order.append('runtime-exited')) as wait:
            accounts_module.Accounts.wait_stopped(self.manager)
        self.assertEqual(order, ['ipc-open', 'ipc-closed', 'runtime-exited'])
        wait.assert_called_once_with(self.home)

    def test_runtime_exit_timeout_does_not_apply_accounts_or_start_rollback(self):
        folder = self.manager.root/'prepared'
        folder.mkdir(parents=True)
        (folder/'config.toml').write_text('model="new"\n')
        (folder/'auth.json').write_text('{"OPENAI_API_KEY":"fixture"}')
        self.manager.prepare = Mock(return_value=folder)
        self.manager.wait_stopped = lambda: accounts_module.Accounts.wait_stopped(self.manager)
        with patch.object(accounts_module, 'connect_stream', side_effect=OSError('closed')), \
                patch.object(desktop_runtime, 'wait_stopped', side_effect=ValueError('runtime still exiting')), \
                patch.object(self.manager, 'restore_files') as restore:
            self.manager._switch({'id': '1'*32, 'kind': 'api'}, self.app)
        self.assertEqual(self.manager.state['phase'], 'failed')
        self.assertEqual(self.manager.snapshot_files(), self.original)
        self.app.stop.assert_called_once()
        self.app.start.assert_not_called()
        restore.assert_not_called()

    def test_runtime_exit_timeout_blocks_explicit_recovery_before_file_restore(self):
        backup = {'desktopExecutable': str(self.app.executable), 'files': self.original, 'activeId': None}
        accounts_module.private_json(self.manager.root/'rollback.json', backup)
        self.manager.phase('interrupted')
        self.manager.wait_stopped = lambda: accounts_module.Accounts.wait_stopped(self.manager)
        with patch.object(accounts_module, 'connect_stream', side_effect=OSError('closed')), \
                patch.object(desktop_runtime, 'wait_stopped', side_effect=ValueError('runtime still exiting')), \
                patch.object(self.manager, 'restore_files') as restore:
            self.manager.recover({'confirmed': True})
            test_accounts.wait_for_account_worker(self)
        self.assertEqual(self.manager.state['phase'], 'interrupted')
        self.assertTrue((self.manager.root/'rollback.json').exists())
        self.app.stop.assert_called_once()
        self.app.start.assert_not_called()
        restore.assert_not_called()


if __name__ == '__main__':
    unittest.main()
