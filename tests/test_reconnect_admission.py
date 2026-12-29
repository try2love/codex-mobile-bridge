"""Read-only reconnect waits must not stall live sibling commands."""
from concurrent.futures import ThreadPoolExecutor
import threading
import uuid
from unittest.mock import Mock, patch

from bridge.app.service import LiveSession
from bridge.clients.codex.ipc import IPCError
import test_cli_bridge_integration as cli


class ReconnectAdmissionTests(cli.CliBridgeFixture):
    use_ide_origin = cli.CliBridgeTests.use_ide_origin

    def active_sibling(self):
        sibling = LiveSession(str(uuid.uuid4()))
        sibling.runtime = sibling.origin = 'cli'
        sibling.owner = 'cli:fixture'
        sibling.origin_verified = sibling.connected = True
        sibling.state = {**self.native_state, 'id': sibling.id, 'threadRuntimeStatus': {'type': 'active'},
                         'turns': [{'turnId': 'running', 'status': 'inProgress', 'items': []}]}
        self.bridge.live[sibling.id] = sibling
        return sibling.id

    def start_probe(self):
        self.use_ide_origin()
        entered, release = threading.Event(), threading.Event()

        def owner(*args, **kwargs):
            entered.set()
            release.wait(5)
            raise IPCError('owner not verified')

        self.bridge.ipc.connect = Mock()
        self.bridge.ipc.owner = Mock(side_effect=owner)
        session = self.bridge.session(self.thread_id, background=True)
        self.assertTrue(entered.wait(2))
        return session, release

    def reconnect_during_probe(self, change):
        session, release = self.start_probe()
        waiting = threading.Event()
        wait_for = session.condition.wait_for

        def wait(*args, **kwargs):
            waiting.set()
            return wait_for(*args, **kwargs)

        with patch.object(session.condition, 'wait_for', side_effect=wait), ThreadPoolExecutor(max_workers=2) as pool:
            pending = pool.submit(self.bridge.reconnect_session, self.thread_id)
            try:
                self.assertTrue(waiting.wait(2))
                change(session, pool)
            finally:
                release.set()
            failure = pending.exception(timeout=2)
        self.assertEqual(self.bridge.ipc.owner.call_count, 1)
        self.cli.attach.assert_not_called()
        self.assertFalse(self.bridge.reconnect_pending)
        return failure

    def test_other_task_can_stop_while_the_ide_owner_is_unconfirmed(self):
        sibling = self.active_sibling()

        def stop(_session, pool):
            result = pool.submit(self.bridge.interrupt, sibling)
            self.assertEqual(result.result(timeout=1), {'ok': True})

        self.assertIn('owner not verified', str(self.reconnect_during_probe(stop)))
        self.cli.call.assert_called_once()
        self.assertEqual(self.cli.call.call_args[0][0], sibling)

    def test_late_negatives_cannot_cross_release(self):
        def release(session, _pool):
            self.bridge._record_cli_release(session, {'status': 'released'})

        self.assertIsInstance(self.reconnect_during_probe(release), IPCError)
        self.assertTrue(self.bridge.released_cli.contains(self.thread_id))

    def test_transport_disconnected_during_wait_requires_fresh_confirmation(self):
        def disconnect(session, _pool):
            with session.condition:
                session.connection_epoch += 1
                session.changed()

        self.assertIn('会话连接已变化', str(self.reconnect_during_probe(disconnect)))

    def test_disabling_observation_during_wait_does_not_admit_an_owner(self):
        def disable(_session, _pool):
            self.bridge.observation_enabled = lambda: False

        self.assertIn('会话连接已变化', str(self.reconnect_during_probe(disable)))

    def test_reconnect_rechecks_guard_after_wait(self):
        def block(_session, _pool):
            self.bridge.accounts.check_ready = Mock(side_effect=ValueError('switching'))

        self.assertIsInstance(self.reconnect_during_probe(block), ValueError)
        self.bridge.accounts.check_ready.assert_called()

    def test_wait_timeout_keeps_existing_probe_and_never_starts_an_owner(self):
        session, release = self.start_probe()
        try:
            with patch.object(session.condition, 'wait_for', return_value=False) as wait:
                with self.assertRaisesRegex(IPCError, '桌面连接检查未完成'):
                    self.bridge.reconnect_session(self.thread_id)
                self.assertEqual(wait.call_args[1]['timeout'], 20)
                self.assertTrue(session.owner_probe_inflight)
                self.assertFalse(session.activating)
                self.cli.attach.assert_not_called()
                self.bridge.ipc.owner.assert_called_once()
        finally:
            release.set()

    def reconnect_during_navigation(self, change):
        session = self.bridge.live[self.thread_id] = LiveSession(self.thread_id)
        session.origin = session.runtime = 'desktop'
        session.origin_verified = True
        waiting, release = threading.Event(), threading.Event()
        self.bridge.ipc.endpoint_changed = Mock(return_value=False)
        self.bridge.ipc.follow = Mock()  # Teardown releases the synthetic desktop follower.
        self.bridge.accounts.desktop_initialization_required = Mock(return_value=False)
        self.bridge._refresh_async = self.bridge._refresh_saved_async = Mock()

        def read(target, **_options):
            if not navigate.called:
                return
            waiting.set()
            release.wait(4)
            with target.condition:
                target.connected = True
                target.owner = 'desktop-fixture'
                target.state = self.native_state
                target.changed()

        with patch.object(self.bridge.ipc, 'socket', object()), patch.object(self.bridge, '_attach', side_effect=read), \
                patch('bridge.app.service.open_in_desktop') as navigate, ThreadPoolExecutor(2) as pool:
            pending = pool.submit(self.bridge.reconnect_session, session.id)
            try:
                self.assertTrue(waiting.wait(2))
                self.assertTrue(session.activating)
                change(session, pool)
            finally:
                release.set()
            failure = pending.exception(timeout=2)
            if not failure:
                self.assertIs(pending.result(), session)
            navigate.assert_called_once()
        self.assertFalse(session.activating)
        self.assertFalse(self.bridge.reconnect_pending)
        self.cli.attach.assert_not_called()
        return failure

    def test_cold_desktop_does_not_block_stop_or_repeat_navigation(self):
        sibling = self.active_sibling()

        def stop(session, pool):
            self.assertEqual(pool.submit(self.bridge.interrupt, sibling).result(timeout=1), {'ok': True})
            with self.assertRaises(IPCError):
                pool.submit(self.bridge.activate, session.id).result(timeout=1)

        self.assertIsNone(self.reconnect_during_navigation(stop))
        self.cli.call.assert_called_once()
        self.assertEqual(self.cli.call.call_args[0][0], sibling)

    def test_late_positive_cannot_cross_desktop_transport_change(self):
        def invalidate(session, _pool):
            with session.condition:
                session.connection_epoch += 1

        self.assertIn('会话连接已变化', str(self.reconnect_during_navigation(invalidate)))

    def test_navigation_rechecks_account_guard_before_confirming_a_snapshot(self):
        def switch(_session, _pool):
            self.bridge.accounts.check_ready = Mock(side_effect=ValueError('switching'))

        self.assertIsInstance(self.reconnect_during_navigation(switch), ValueError)

    def test_late_snapshot_cannot_confirm_a_retired_endpoint(self):
        def retire(_session, _pool):
            self.bridge.ipc.endpoint_changed.return_value = True

        self.assertIn('会话连接已变化', str(self.reconnect_during_navigation(retire)))
