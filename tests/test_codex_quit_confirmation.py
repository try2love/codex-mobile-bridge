"""A missing task read needs fresh, target-bound consent, never an idle shortcut."""
import json
import os
import subprocess
import sys
import threading
import unittest
from copy import deepcopy
from unittest.mock import patch

from bridge.clients.codex import desktop_runtime
from bridge.clients.codex.quit_confirmation import QuitConfirmation, CHANGED, EXPIRED, PENDING
from bridge.clients.errors import TaskStateUnavailable, TaskAuditIncomplete
import test_client_lifecycle as lifecycle_fixture


class CodexQuitConfirmationTests(unittest.TestCase):
    def setUp(self):
        self.fixture = lifecycle_fixture.ClientLifecycleTests()
        self.fixture.setUp()
        self.addCleanup(self.fixture.doCleanups)
        self.manager, self.bridge, self.accounts = self.fixture.manager, self.fixture.bridge, self.fixture.accounts
        self.generation = 1
        self.reason = '读取 SSH 主机“Fixture SSH”的会话索引超时，请检查该主机的 SSH 连接后重试'
        self.bridge.assert_desktop_idle.side_effect = TaskStateUnavailable(self.reason)
        self.snapshot_patch = patch('bridge.clients.lifecycle._commands', side_effect=lambda app, pids:
            {pid: str(app.executable) for pid in pids})
        self.snapshot_patch.start(); self.addCleanup(self.snapshot_patch.stop)
        self.real_process_identity = desktop_runtime.process_identity
        identity = patch.object(desktop_runtime, 'process_identity', side_effect=lambda pid:
            {'pid': pid, 'parent': 1, 'birth': self.generation, 'image': str(self.fixture.root/'codex'), 'uid': 1})
        identity.start(); self.addCleanup(identity.stop)
        alive = patch.object(desktop_runtime, 'runtime_alive', side_effect=lambda identity:
            self.fixture.running and identity['birth'] == self.generation)
        alive.start(); self.addCleanup(alive.stop)
        self.base = {'provider': 'codex', 'enabled': False, 'quitDesktop': True}

    def prepare(self):
        return self.manager.toggle_client({**self.base, 'prepareQuitConfirmation': True})['quitConfirmation']

    def confirm(self, token):
        return self.manager.toggle_client({**self.base, 'quitConfirmation': token, 'acknowledgeUnavailable': True})

    def test_active_owner_uses_the_same_platform_image_identity_as_discovery(self):
        guard = QuitConfirmation(self.accounts.home, self.manager.config_path)
        binary = self.fixture.root/'ChatGPT.exe'
        binary.touch()
        descriptor = {**self.manager._descriptor('codex'), 'executable': str(binary)}
        image = str(binary.resolve()).lower()
        record = {'ready': True, 'home': str(guard.home.resolve()), 'app': {'image': image}}
        desktop_runtime.private_directory(guard.receipt_path.parent)
        active = guard.receipt_path.with_name('active.json')
        desktop_runtime._write(active, json.dumps(record))
        with patch.object(desktop_runtime, 'process_identity', return_value={'image': image}), \
                patch.object(desktop_runtime, 'verify_record') as verify, \
                patch('bridge.clients.codex.quit_confirmation.os.path.normcase', side_effect=lambda p: str(p).lower()):
            self.assertEqual(guard.snapshot(descriptor)['active.json'], record)
            verify.assert_called_once_with(record)
            record['app']['image'] = str((binary.parent/'other'/binary.name).resolve()).lower()
            desktop_runtime._write(active, json.dumps(record))
            with self.assertRaisesRegex(ValueError, CHANGED):
                guard.snapshot(descriptor)
            self.assertEqual(verify.call_count, 1)

    def test_unknown_requires_this_failed_audit_then_consumes_one_confirmation(self):
        before = deepcopy(self.manager.config)
        prompt = self.prepare()
        self.assertEqual(prompt['reason'], self.reason)
        self.assertEqual(self.manager.config, before)
        self.assertTrue(self.manager.enabled('codex'))
        self.fixture.stop.assert_not_called()
        result = self.confirm(prompt['token'])
        self.assertNotIn('quitConfirmation', result)
        self.assertFalse(self.manager.enabled('codex'))
        self.assertEqual(self.bridge.assert_desktop_idle.call_count, 2)
        self.fixture.stop.assert_called_once()
        with self.assertRaisesRegex(ValueError, '过期|已使用'):
            self.confirm(prompt['token'])
        self.fixture.stop.assert_called_once()

    def test_fresh_idle_exits_once_without_prompt(self):
        self.bridge.assert_desktop_idle.side_effect = None
        result = self.manager.toggle_client({**self.base, 'prepareQuitConfirmation': True})
        self.assertNotIn('quitConfirmation', result)
        self.assertFalse(self.manager.enabled('codex'))
        self.fixture.stop.assert_called_once()

    def test_bom_settings_keep_existing_client_settings_compatibility(self):
        self.manager.config_path.write_bytes(b'\xef\xbb\xbf' + self.manager.config_path.read_bytes())
        self.bridge.assert_desktop_idle.side_effect = None
        result = self.manager.toggle_client({**self.base, 'prepareQuitConfirmation': True})
        self.assertNotIn('quitConfirmation', result)
        self.fixture.stop.assert_called_once()

    def test_cancel_revokes_token_without_rechecking_tasks_or_changing_settings(self):
        prompt = self.prepare(); before = deepcopy(self.manager.config)
        self.accounts.assert_editable.side_effect = ValueError('new operation in progress')
        self.manager.toggle_client({**self.base, 'quitConfirmation': prompt['token'], 'cancelQuitConfirmation': True})
        self.assertEqual(self.manager.config, before)
        self.assertEqual(self.bridge.assert_desktop_idle.call_count, 1)
        self.fixture.stop.assert_not_called()
        self.accounts.assert_editable.side_effect = None
        with self.assertRaisesRegex(ValueError, '过期|已使用'):
            self.confirm(prompt['token'])

    def test_unissued_expired_and_superseded_tokens_do_not_authorize_quit(self):
        with self.assertRaisesRegex(ValueError, '过期|已使用'):
            self.confirm('not-issued')
        first = self.prepare(); second = self.prepare()
        with self.assertRaisesRegex(ValueError, '过期|已使用'):
            self.confirm(first['token'])
        self.manager.codex_quit.pending['expires'] = 0
        with self.assertRaisesRegex(ValueError, '过期|已使用'):
            self.confirm(second['token'])
        self.fixture.stop.assert_not_called()

    def test_new_path_does_not_accept_advance_or_bare_acknowledgement(self):
        self.bridge.desktop_restart_recommended = lambda: False
        for extra in ({'acknowledgeUnavailable': True},
                      {'prepareQuitConfirmation': True, 'acknowledgeUnavailable': True},
                      {'quitConfirmation': 'fake'},
                      {'prepareQuitConfirmation': False}):
            with self.subTest(extra=extra), self.assertRaises(ValueError):
                self.manager.toggle_client({**self.base, **extra})
        self.fixture.stop.assert_not_called()

    def test_known_busy_approval_and_incomplete_audit_never_offer_confirmation(self):
        for error in (ValueError('任务运行'), ValueError('等待确认'), TaskAuditIncomplete('核验不完整')):
            self.bridge.assert_desktop_idle.side_effect = error
            with self.subTest(error=type(error).__name__), self.assertRaises(type(error)):
                self.prepare()
        self.fixture.stop.assert_not_called()
        self.assertTrue(self.manager.enabled('codex'))

    def test_new_busy_and_unknown_write_still_block_after_confirmation(self):
        for where in ('native', 'queued', 'unknown-write'):
            self.bridge.assert_desktop_idle.side_effect = TaskStateUnavailable(self.reason)
            self.accounts.idle.side_effect = None
            prompt = self.prepare()
            if where == 'native':self.bridge.assert_desktop_idle.side_effect = ValueError('new active task')
            else:self.accounts.idle.side_effect = ValueError(where)
            with self.subTest(where=where), self.assertRaises(ValueError):self.confirm(prompt['token'])
            self.fixture.stop.assert_not_called()
            self.assertTrue(self.manager.enabled('codex'))

    def test_target_or_credentials_changed_between_prompt_and_confirmation(self):
        for kind in ('generation', 'auth', 'config'):
            prompt = self.prepare()
            if kind == 'generation':self.generation += 1
            else:(self.fixture.root / ('auth.json' if kind == 'auth' else 'config.toml')).write_text(kind)
            with self.subTest(kind=kind), self.assertRaisesRegex(ValueError, '目标或配置已变化'):
                self.confirm(prompt['token'])
            self.fixture.stop.assert_not_called()

    def test_failure_reason_change_requires_new_consent(self):
        prompt = self.prepare()
        self.bridge.assert_desktop_idle.side_effect = TaskStateUnavailable('本地数据库现在不可读')
        with self.assertRaisesRegex(ValueError, '核验缺口已变化'):self.confirm(prompt['token'])
        self.fixture.stop.assert_not_called()

    def test_final_identity_and_submission_checks_run_before_receipt_and_native_stop(self):
        prompt = self.prepare()
        original = self.manager.codex_quit.snapshot
        count = 0
        def changed_after_audit(descriptor):
            nonlocal count
            count += 1
            value = original(descriptor)
            if count == 2:self.accounts.idle.side_effect = ValueError('new unknown write')
            return value
        with patch.object(self.manager.codex_quit, 'snapshot', side_effect=changed_after_audit):
            with self.assertRaisesRegex(ValueError, 'new unknown write'):self.confirm(prompt['token'])
        self.assertFalse(self.manager.codex_quit.receipt_path.exists())
        self.fixture.stop.assert_not_called()

    def test_proven_no_dispatch_allows_only_a_fresh_audit_and_confirmation(self):
        from bridge.platforms import QuitNotDispatched
        prompt = self.prepare()
        self.fixture.stop.side_effect = QuitNotDispatched('menu not ready')
        with self.assertRaisesRegex(QuitNotDispatched, 'menu not ready'):
            self.confirm(prompt['token'])
        self.fixture.stop.assert_called_once()
        self.assertTrue(self.manager.enabled('codex'))
        with self.assertRaisesRegex(ValueError, EXPIRED):
            self.confirm(prompt['token'])
        self.assertNotEqual(self.prepare()['token'], prompt['token'])
        self.fixture.stop.assert_called_once()

    def test_proven_no_dispatch_does_not_withdraw_a_different_receipt(self):
        from bridge.platforms import QuitNotDispatched
        prompt = self.prepare()
        path = self.manager.codex_quit.receipt_path
        def replace(*args, **kwargs):
            desktop_runtime._write(path, json.dumps({'version': 999}))
            raise QuitNotDispatched('menu not ready')
        self.fixture.stop.side_effect = replace
        with self.assertRaises(ValueError):
            self.confirm(prompt['token'])
        self.assertEqual(desktop_runtime._read(path), {'version': 999})
        with self.assertRaisesRegex(ValueError, PENDING):
            self.prepare()
        self.fixture.stop.assert_called_once()

    def test_native_failure_never_issues_new_prompt_or_replays_same_generation(self):
        prompt = self.prepare()
        self.fixture.stop.side_effect = TaskStateUnavailable('native result unknown')
        with self.assertRaisesRegex(TaskStateUnavailable, 'native result unknown'):
            self.confirm(prompt['token'])
        self.fixture.stop.assert_called_once()
        self.assertTrue(self.manager.enabled('codex'))
        with self.assertRaisesRegex(ValueError, '过期|已使用'):self.confirm(prompt['token'])
        with self.assertRaisesRegex(ValueError, '上次 Codex 正常退出结果'):self.prepare()
        self.fixture.stop.assert_called_once()
        # Another manager/restarted gateway sees the same private receipt.
        self.manager.codex_quit = None
        with self.assertRaisesRegex(ValueError, '上次 Codex 正常退出结果'):self.prepare()
        self.fixture.stop.assert_called_once()

    def test_two_gateway_tokens_are_isolated_and_shared_receipt_rejects_second_dispatch(self):
        first = self.prepare()
        original = self.manager.codex_quit
        other = QuitConfirmation(original.home, original.settings_path)
        snapshot = original.pending['snapshot']
        with self.assertRaisesRegex(ValueError, '过期|已使用'):other.take(first['token'])
        second = other.prepare(snapshot, self.reason)
        original.submit(snapshot)
        other.take(second['token'])
        with self.assertRaisesRegex(ValueError, '上次 Codex 正常退出结果'):other.submit(snapshot)
        self.generation += 1
        fresh = other.snapshot(self.manager._descriptor('codex'))
        self.assertIn('token', other.prepare(fresh, self.reason))

    def test_shared_lock_rejects_concurrent_gateway_transaction(self):
        self.prepare(); home = self.manager.codex_quit.home
        errors = []
        def contender():
            try:
                with desktop_runtime.initialization_lock(home):pass
            except Exception as exc:errors.append(exc)
        with desktop_runtime.initialization_lock(home):
            worker = threading.Thread(target=contender); worker.start(); worker.join(2)
            self.assertFalse(worker.is_alive())
        self.assertEqual(len(errors), 1)
        self.assertIsInstance(errors[0], desktop_runtime.DesktopRuntimeBusy)

    def test_receipt_survives_a_new_gateway_process_with_native_identity_checks(self):
        self.prepare()
        guard = self.manager.codex_quit
        identity = self.real_process_identity(os.getpid())
        desktop_runtime._write(guard.receipt_path, json.dumps({'version': 1, 'phase': 'submitted',
            'target': {'processes': {str(identity['pid']): identity}}}))
        # Fresh interpreter, no manager memory or identity mocks; only observes
        # this test runner's native process, never stops or opens an App.
        code = ('import sys; from bridge.clients.codex.quit_confirmation import assert_no_pending_quit, PENDING\n'
                'try: assert_no_pending_quit(sys.argv[1])\n'
                'except ValueError as exc: assert str(exc)==PENDING; print("pending")\n'
                'else: raise SystemExit("unsafe replay allowed")\n')
        result = subprocess.run([sys.executable, '-B', '-c', code, str(guard.home)],
            capture_output=True, text=True, timeout=10)
        self.assertEqual(result.returncode, 0, result.stderr)
        self.assertEqual(result.stdout.strip(), 'pending')
        self.fixture.stop.assert_not_called()

    def test_many_renderer_identities_remain_readable_without_lifting_the_receipt_limit(self):
        self.prepare()
        guard = self.manager.codex_quit
        snapshot = deepcopy(guard.pending['snapshot'])
        for pid in range(1000, 1040):
            snapshot['processes'][str(pid)] = {'pid': pid, 'birth': 1, 'image': 'x' * 160}
        guard.submit(snapshot)
        self.assertGreater(guard.receipt_path.stat().st_size, 4096)
        with self.assertRaisesRegex(ValueError, PENDING):
            guard.check_submitted(snapshot)
        self.generation += 1
        guard.check_submitted(guard.snapshot(self.manager._descriptor('codex')))
        before = guard.receipt_path.read_bytes()
        snapshot['processes']['1000']['image'] = 'x' * 65536
        with self.assertRaisesRegex(ValueError, CHANGED):
            guard.submit(snapshot)
        self.assertEqual(guard.receipt_path.read_bytes(), before)
        desktop_runtime._write(guard.receipt_path, json.dumps({'x': 'y' * 65536}))
        with self.assertRaises(ValueError):
            guard.check_submitted(snapshot)

    def test_surviving_original_runtime_blocks_even_after_the_app_exits(self):
        self.prepare(); guard = self.manager.codex_quit
        snapshot = deepcopy(guard.pending['snapshot'])
        writer = {'pid': 12345, 'birth': 1, 'image': 'fixture-native-writer'}
        snapshot['active.json'] = {'runtime': writer}
        guard.submit(snapshot)
        self.generation += 1
        fresh = guard.snapshot(self.manager._descriptor('codex'))
        with patch.object(desktop_runtime, 'runtime_alive', side_effect=lambda process: process == writer):
            with self.assertRaisesRegex(ValueError, '上次 Codex 正常退出结果'):
                guard.prepare(fresh, self.reason)
        self.fixture.stop.assert_not_called()

    def test_diagnostic_heartbeat_and_unrelated_client_settings_do_not_expire_consent(self):
        prompt = self.prepare()
        root = desktop_runtime.directory(self.fixture.root)
        (root/'ordinary-launch-status.json').write_text('{"lastCheckedAt":123}')
        settings = json.loads(self.manager.config_path.read_text())
        settings.setdefault('setup', {})['claude'] = {'lastCheckedAt': 123}
        self.manager.config_path.write_text(json.dumps(settings))
        self.confirm(prompt['token'])
        self.fixture.stop.assert_called_once()
