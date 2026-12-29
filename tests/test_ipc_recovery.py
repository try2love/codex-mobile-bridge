"""A live but retired router must not trap the gateway after explicit recovery."""
import os
import socket
import time
import threading
from concurrent.futures import Future, ThreadPoolExecutor, TimeoutError
from pathlib import Path
import unittest
from unittest.mock import Mock, patch

from bridge.clients.codex.ipc import DesktopIPC, IPCError
from bridge.clients.codex.desktop_host import _Follower
import test_bridge
from test_bridge import DesktopFixture, THREAD


class RecoveryTests(unittest.TestCase):
    setUp = test_bridge.IntegrationTests.setUp
    tearDown = test_bridge.IntegrationTests.tearDown

    def test_idle_release_cannot_unfollow_a_new_live_session(self):
        old = self.bridge.session(THREAD)
        old.touched = time.monotonic() - 301
        follower = _Follower(Mock(), 'owner', 'token', 'generation', Mock())
        follower.authenticated = True
        follower.following[THREAD] = 'local'
        releasing, resume_release, opening = threading.Event(), threading.Event(), threading.Event()
        follow = self.bridge.ipc.follow

        def observed_follow(sid, owner, enabled=True, host='local'):
            if not enabled:
                releasing.set()
                self.assertTrue(resume_release.wait(3))
            follower.handle({'type': 'broadcast', 'sourceClientId': follower.client_id,
                'method': 'thread-stream-following-changed', 'targetClientIds': [owner] if owner else [],
                'params': {'hostId': host, 'conversationId': sid, 'following': enabled}})
            follow(sid, owner, enabled, host)

        def reopen():
            opening.set()
            return self.bridge.session(THREAD)

        with patch.object(self.bridge.ipc, 'follow', side_effect=observed_follow), ThreadPoolExecutor(2) as pool:
            evict = pool.submit(self.bridge._maintain_session, old)
            self.assertTrue(releasing.wait(2))
            fresh = pool.submit(reopen)
            self.assertTrue(opening.wait(2))
            try:
                # The old implementation lets the replacement finish before
                # releasing the old subscription; a correct one serializes it.
                fresh.result(timeout=.2)
            except TimeoutError:
                pass
            finally:
                resume_release.set()
            evict.result(timeout=2)
            current = fresh.result(timeout=2)
        self.assertIsNot(current, old)
        self.assertTrue(current.connected)
        # Exercise the native guard itself, without a real model write.
        follower.handle({'sourceClientId': follower.client_id, 'targetClientId': 'owner',
            'method': 'thread-follower-load-complete-history', 'params': {'conversationId': THREAD}})

    def test_explicit_unverified_owner_invalidates_connected_state_without_replaying(self):
        session = self.bridge.session(THREAD)
        error = IPCError('原生桌面 owner 尚未核验')
        error.not_sent = True
        with patch.object(self.bridge.ipc, 'request', side_effect=error) as request:
            with self.assertRaises(IPCError):
                self.bridge._call(session, 'thread-follower-start-turn', {})
            request.assert_called_once()
        self.assertFalse(session.connected)

    def test_idle_release_never_initializes_an_absent_or_closed_legacy_route(self):
        ipc = self.bridge.ipc
        with patch.object(ipc, '_legacy_connection', side_effect=AssertionError('retirement must not connect')):
            for legacy in (None, DesktopIPC('/fixture/not-connected')):
                session = self.bridge.session(THREAD)
                session.touched = time.monotonic() - 301
                ipc.hosted = True
                ipc.legacy_owners.add(session.owner)
                ipc.legacy = legacy
                try:
                    self.bridge._maintain_session(session)
                    self.assertNotIn(THREAD, self.bridge.live)
                finally:
                    ipc.hosted = False
                    ipc.legacy_owners.clear()
                    ipc.legacy = None

    def test_idle_release_uses_the_existing_legacy_subscription(self):
        ipc = self.bridge.ipc
        session = self.bridge.session(THREAD)
        session.touched = time.monotonic() - 301
        ipc.hosted = True
        ipc.legacy_owners.add(session.owner)
        legacy = ipc.legacy = Mock()
        try:
            with patch.object(ipc, '_legacy_connection', side_effect=AssertionError('must not reconnect')):
                self.bridge._maintain_session(session)
            legacy.follow.assert_called_once_with(THREAD, session.owner, False, self.bridge.native_host)
        finally:
            ipc.hosted = False
            ipc.legacy = None
            ipc.legacy_owners.clear()

    def test_uncertain_write_is_never_replayed_as_an_owner_recovery(self):
        session = self.bridge.session(THREAD)
        with patch.object(self.bridge.ipc, 'request', side_effect=IPCError('桌面响应超时')) as request:
            with self.assertRaises(IPCError):
                self.bridge._call(session, 'thread-follower-start-turn', {})
            request.assert_called_once()
        self.assertFalse(session.connected)

    def test_observed_socket_disconnect_recovers_before_old_success_cooldown(self):
        if os.name == 'nt':
            self.skipTest('Unix pathname replacement')
        session = self.bridge.session(THREAD)
        self.assertTrue(session.connected)
        session.viewers = 1
        session.retry_at = time.monotonic() + 15
        old = self.fixture
        old.loaded = False
        Path(old.path).unlink()
        alternate = self.root/'fast-router'
        alternate.mkdir()
        fresh = DesktopFixture(alternate)
        fresh.state['title'] = 'Replacement owner'
        Path(fresh.path).rename(old.path)
        self.addCleanup(fresh.close)
        started = time.monotonic()
        old.client.shutdown(socket.SHUT_RDWR)
        with session.condition:
            recovered = session.condition.wait_for(
                lambda: session.connected and session.state.get('title') == 'Replacement owner', timeout=4.5)
        self.assertTrue(recovered, 'A ready replacement owner must not wait for the old 15-second success cooldown')
        self.assertLess(time.monotonic()-started, 4.5)
        self.assertEqual(session.state['modelProvider'], 'custom-api')
        self.assertFalse(any(r['method'].startswith('thread-follower-') for r in fresh.requests))

    def test_first_failed_probe_during_native_router_startup_has_bounded_short_retry(self):
        if os.name == 'nt':
            self.skipTest('Unix pathname replacement')
        session = self.bridge.session(THREAD)
        session.viewers = 1
        old = self.fixture
        old.loaded = False
        Path(old.path).unlink()
        fresh = []
        def publish_router():
            time.sleep(1)
            alternate = self.root/'delayed-router'
            alternate.mkdir()
            replacement = DesktopFixture(alternate)
            replacement.state['title'] = 'Delayed replacement'
            Path(replacement.path).rename(old.path)
            fresh.append(replacement)
        worker = threading.Thread(target=publish_router, daemon=True)
        started = time.monotonic()
        old.client.shutdown(socket.SHUT_RDWR)
        with session.condition:
            self.assertTrue(session.condition.wait_for(lambda: not session.connected, timeout=1))
        worker.start()
        try:
            # Fail before the native replacement is listening, then let the
            # ordinary maintainer recover without an explicit user activation.
            self.bridge._refresh_async(session, force=True)
            with session.condition:
                recovered = session.condition.wait_for(
                    lambda: session.connected and session.state.get('title') == 'Delayed replacement', timeout=4.5)
            self.assertTrue(recovered)
            self.assertLess(time.monotonic()-started, 4.5)
            self.assertFalse(any(r['method'].startswith('thread-follower-') for f in fresh for r in f.requests))
        finally:
            worker.join(2)
            for replacement in fresh:
                replacement.close()

    def test_short_failure_retry_expires_and_success_has_no_failure_cooldown(self):
        session = self.bridge.session(THREAD)
        with patch.object(self.bridge, '_attach'):
            for window, low, high in ((6, .3, .7), (-1, 14, 16)):
                with session.condition:
                    session.connected = False
                    session.retry_at = 0
                    session.desktop_recovery_until = time.monotonic()+window
                self.bridge._refresh_async(session)
                with session.condition:
                    self.assertTrue(session.condition.wait_for(lambda: not session.connecting, timeout=1))
                    remaining = session.retry_at-time.monotonic()
                self.assertGreater(remaining, low)
                self.assertLess(remaining, high)
        self.bridge._refresh_async(session, force=True)
        with session.condition:
            self.assertTrue(session.condition.wait_for(lambda: session.connected and not session.connecting, timeout=1))
            self.assertEqual(session.retry_at, 0)

    def test_activity_and_notification_probes_keep_the_short_recovery_deadline(self):
        session = self.bridge.session(THREAD)
        self.bridge.listed.add(THREAD)
        for source in ('activity', 'notification'):
            started, release = threading.Event(), threading.Event()
            def attach(*args, **kwargs):
                started.set()
                release.wait(1)
            with session.condition:
                session.connected = False
                session.retry_at = 0
                session.desktop_recovery_until = time.monotonic()+6
            with patch.object(self.bridge, '_attach', side_effect=attach):
                try:
                    if source == 'activity':
                        self.bridge.activity([THREAD])
                    else:
                        self.bridge.notification_session(THREAD)
                    self.assertTrue(started.wait(1), source)
                    self.assertLess(session.retry_at-time.monotonic(), 1, source)
                finally:
                    release.set()

    def test_passive_deadline_assignment_serializes_with_invalidation(self):
        session = self.bridge.session(THREAD)
        self.bridge.listed.add(THREAD)
        for source in ('activity', 'maintenance'):
            checked, started, release = [], threading.Event(), threading.Event()
            class Deadline:
                def __gt__(self, now):
                    checked.append(session.condition._is_owned())
                    return True
            def attach(*args, **kwargs):
                started.set()
                release.wait(1)
            with session.condition:
                session.connected = False
                session.retry_at = 0
                session.desktop_recovery_until = Deadline()
                session.activity_only = source == 'maintenance'
                session.watched = source == 'maintenance'
            with patch.object(self.bridge, '_attach', side_effect=attach):
                try:
                    if source == 'activity':
                        self.bridge.activity([THREAD])
                    self.assertTrue(started.wait(4), source)
                    self.assertTrue(checked[0], source+' must atomically read the window and assign its deadline')
                finally:
                    release.set()
                    with session.condition:
                        session.desktop_recovery_until = 0

    def test_late_old_refresh_cannot_restore_deadline_after_disconnect(self):
        session = self.bridge.session(THREAD)
        started, release = threading.Event(), threading.Event()
        def attach(*_):
            started.set()
            release.wait(2)
        with session.condition:
            session.connected = False
            session.retry_at = 0
        with patch.object(self.bridge, '_attach', side_effect=attach):
            self.bridge._refresh_async(session)
            self.assertTrue(started.wait(1))
            self.bridge._invalidate(session, 'connection reset', runtime='desktop', reason='desktop_ipc_disconnected')
            release.set()
            with session.condition:
                self.assertTrue(session.condition.wait_for(lambda: not session.connecting, timeout=1))
                self.assertEqual(session.retry_at, 0, 'The retired probe must not replace the fresh recovery deadline')

    def test_explicit_connect_replaces_retired_socket_even_if_snapshot_was_connected(self):
        if os.name == 'nt':
            self.skipTest('Unix pathname replacement')
        session = self.bridge.session(THREAD)
        self.assertTrue(session.connected)
        old = self.fixture
        old.loaded = False
        Path(old.path).unlink()
        alternate = self.root / 'replacement'
        alternate.mkdir()
        fresh = DesktopFixture(alternate)
        fresh.state['title'] = 'Current router'
        Path(fresh.path).rename(old.path)
        self.addCleanup(fresh.close)
        original_socket = self.bridge.ipc.socket
        with patch('bridge.app.service.open_in_desktop') as navigate:
            result = self.bridge.activate(THREAD)
        self.assertIsNot(self.bridge.ipc.socket, original_socket)
        self.assertTrue(result.connected)
        self.assertEqual(result.state['title'], 'Current router')
        self.assertTrue(old.worker.is_alive())
        navigate.assert_not_called()
        self.assertFalse(any(r['method'].startswith('thread-follower-') for r in fresh.requests))

    def test_explicit_connect_rebuilds_once_after_owner_disconnect(self):
        session = self.bridge.session(THREAD)
        self.bridge._disconnected()
        with patch.object(self.bridge, '_refresh_async'), patch.object(
                self.bridge.ipc, 'reconnect', wraps=self.bridge.ipc.reconnect) as reconnect, patch(
                'bridge.app.service.open_in_desktop') as navigate:
            result = self.bridge.activate(THREAD)
        self.assertTrue(result.connected)
        reconnect.assert_called_once_with()
        navigate.assert_not_called()

    def test_replaced_path_does_not_detach_an_owner_still_answering_on_old_router(self):
        if os.name == 'nt':
            self.skipTest('Unix pathname replacement')
        session = self.bridge.session(THREAD)
        original_socket = self.bridge.ipc.socket
        Path(self.fixture.path).unlink()
        alternate = self.root / 'replacement'
        alternate.mkdir()
        fresh = DesktopFixture(alternate)
        fresh.loaded = False
        Path(fresh.path).rename(self.fixture.path)
        self.addCleanup(fresh.close)
        with patch('bridge.app.service.open_in_desktop') as navigate:
            result = self.bridge.activate(THREAD)
        self.assertTrue(result.connected)
        self.assertEqual(result.state['title'], 'Desktop test')
        self.assertIs(self.bridge.ipc.socket, original_socket)
        self.assertEqual(fresh.requests, [])
        navigate.assert_not_called()

    def test_recovery_waits_for_inflight_host_operation_before_replacing_follower(self):
        session = self.bridge.session(THREAD)
        self.bridge._disconnected()
        started, replaced = threading.Event(), threading.Event()
        original_socket = self.bridge.ipc.socket
        rebuild = self.bridge._rebuild_desktop_transport
        def replace():
            replaced.set()
            rebuild()
        def reconnect():
            started.set()
            return self.bridge.reconnect_session(THREAD)
        with patch.object(self.bridge, '_refresh_async'), patch.object(
                self.bridge, '_rebuild_desktop_transport', side_effect=replace):
            with ThreadPoolExecutor(max_workers=1) as executor:
                with self.bridge.accounts.gate.host('local'):
                    pending = executor.submit(reconnect)
                    self.assertTrue(started.wait(1))
                    self.assertFalse(replaced.wait(.05))
                    self.assertIs(self.bridge.ipc.socket, original_socket)
                self.assertTrue(pending.result(timeout=3).connected)
        self.assertTrue(replaced.is_set())

    def test_duplicate_explicit_reconnects_share_one_result_before_gate_queue(self):
        started, release = threading.Event(), threading.Event()
        joined = threading.Barrier(3)
        future = Future()
        original_result = future.result
        def wait_for_result():
            joined.wait(timeout=2)
            return original_result()
        def activate(thread_id):
            started.set()
            release.wait(2)
            raise IPCError('owner unavailable')
        with patch.object(self.bridge, 'activate', side_effect=activate) as activate, patch(
                'bridge.app.service.Future', return_value=future), patch.object(
                future, 'result', side_effect=wait_for_result):
            with ThreadPoolExecutor(max_workers=3) as executor:
                first = executor.submit(self.bridge.reconnect_session, THREAD)
                self.assertTrue(started.wait(1))
                second = executor.submit(self.bridge.reconnect_session, THREAD)
                third = executor.submit(self.bridge.reconnect_session, THREAD)
                joined.wait(timeout=2)
                release.set()
                for result in (first, second, third):
                    with self.assertRaisesRegex(IPCError, 'owner unavailable'):
                        result.result(timeout=2)
                self.assertEqual(activate.call_count, 1)
        self.assertFalse(self.bridge.reconnect_pending)

    def test_close_interrupts_blocked_write_even_while_reader_holds_event_lock(self):
        started, released, finished = threading.Event(), threading.Event(), threading.Event()
        class BlockedStream:
            def sendall(self, data):
                started.set()
                released.wait(3)
                raise OSError('closed')
            def shutdown(self, how):
                released.set()
            def close(self):
                released.set()
        ipc = DesktopIPC('unused')
        ipc.socket = BlockedStream()
        def write():
            with ipc.event_lock:
                try:
                    ipc._send({'text': 'blocked discovery reply'})
                except IPCError:
                    pass
                finally:
                    finished.set()
        writer = threading.Thread(target=write, daemon=True)
        writer.start()
        self.assertTrue(started.wait(1))
        self.assertFalse(finished.is_set())
        closer = threading.Thread(target=ipc.close, daemon=True)
        closer.start()
        try:
            closer.join(1)
            self.assertFalse(closer.is_alive(), 'Closing must interrupt the blocked send before waiting on its locks')
            writer.join(1)
            self.assertTrue(finished.is_set())
            self.assertIsNone(ipc.socket)
        finally:
            released.set()
            writer.join(1)
            closer.join(1)

    def test_rebuild_leaves_native_running_and_uses_replacement_router(self):
        self._replace_live_router(probing=False)

    def test_rebuild_rechecks_owner_after_passive_probe_on_retired_router(self):
        self._replace_live_router(probing=True)

    def _replace_live_router(self, *, probing):
        if os.name == 'nt':
            self.skipTest('Unix pathname replacement; Windows reconnect covered separately')
        session = self.bridge.session(THREAD)
        old = self.fixture
        old.loaded = False
        self.bridge._disconnected()
        Path(old.path).unlink()  # Old server and its accepted connection stay alive.
        alternate = self.root / 'replacement'
        alternate.mkdir()
        fresh = DesktopFixture(alternate)
        fresh.state['title'] = 'Current router'
        Path(fresh.path).rename(old.path)
        self.addCleanup(fresh.close)
        original_socket = self.bridge.ipc.socket
        self.bridge._attach(session, timeout=.01)
        self.assertFalse(session.connected, 'Existing connection still reaches retired router')
        old_follow = threading.Event()
        follow = self.bridge.ipc.follow
        def observe_follow(*args, **kwargs):
            follow(*args, **kwargs)
            if self.bridge.ipc.socket is original_socket:
                old_follow.set()

        with patch.object(self.bridge.ipc, 'follow', side_effect=observe_follow), \
                patch('bridge.app.service.open_in_desktop') as navigate:
            if probing:
                self.bridge._refresh_async(session, force=True)
                self.assertTrue(old_follow.wait(2))
            result = self.bridge.rebuild_connection(THREAD)
        self.assertTrue(result.connected)
        self.assertIsNot(self.bridge.ipc.socket, original_socket)
        self.assertEqual(result.state['title'], 'Current router')
        self.assertTrue(old.worker.is_alive(), 'No native shutdown')
        self.assertFalse(navigate.called, 'Available owner needs no navigation')
        self.assertFalse(any(r['method'].startswith('thread-follower-') for r in fresh.requests))

    def test_disconnection_recommends_remote_rebuild_and_snapshot_clears_it(self):
        session = self.bridge.session(THREAD)
        self.bridge._disconnected()
        self.assertTrue(session.view()['rebuildRecommended'])
        session.desktop_restart_recommended = True
        self.fixture.snapshot()
        with session.condition:
            self.assertTrue(session.condition.wait_for(lambda: session.connected, timeout=2))
        self.assertFalse(session.view()['rebuildRecommended'])
        self.assertFalse(self.bridge.desktop_restart_recommended())

    def _hosted_cold_recovery_keeps_shared_transport(self, *, rebuild):
        from bridge.app.service import LiveSession
        session = self.bridge.session(THREAD)
        self.bridge.ipc.hosted = True
        self.fixture.loaded = False
        session.connected = False
        session.rebuild_recommended = True
        session.last_activation = time.monotonic() if rebuild else None
        other = LiveSession('other-chat')
        other.runtime = other.origin = 'desktop'
        other.connected = True
        other.owner = 'original-owner'
        self.bridge.live[other.id] = other
        original_socket = self.bridge.ipc.socket
        with patch.object(self.bridge.ipc, 'endpoint_changed', return_value=False), patch(
                'bridge.app.service.open_in_desktop', side_effect=lambda *_: setattr(self.fixture, 'loaded', True)) as navigate:
            result = self.bridge.reconnect_session(THREAD, rebuild=rebuild)
        self.assertTrue(result.connected)
        self.assertIs(self.bridge.ipc.socket, original_socket)
        self.assertTrue(other.connected, 'One cold chat must not disconnect another chat')
        navigate.assert_called_once()

    def test_hosted_cold_activation_keeps_other_chats_connected(self):
        self._hosted_cold_recovery_keeps_shared_transport(rebuild=False)

    def test_hosted_explicit_rebuild_keeps_other_chats_connected(self):
        self._hosted_cold_recovery_keeps_shared_transport(rebuild=True)

    def test_reconnect_clears_old_transport_synchronously(self):
        ipc = self.bridge.ipc
        ipc.connect()
        old = ipc.socket
        ipc.reconnect()
        self.assertIsNot(ipc.socket, old)
        self.assertTrue(ipc.client_id)
        client_id = ipc.client_id
        ipc._disconnect(old)  # A delayed old reader must not invalidate the replacement.
        self.assertEqual(ipc.client_id, client_id)

    def test_uninstrumented_launch_skips_navigation_after_trying_the_current_owner(self):
        session = self.bridge.session(THREAD)
        self.bridge._disconnected()
        with patch.object(self.bridge.accounts, 'desktop_initialization_required', return_value=True), \
                patch('bridge.app.service.open_in_desktop', side_effect=AssertionError('no desktop navigation')):
            with patch.object(self.bridge, '_attach') as attach:
                with self.assertRaisesRegex(IPCError, '初始化连接'):
                    self.bridge.rebuild_connection(THREAD)
                attach.assert_called_once_with(session)
                self.assertIn('初始化连接', session.view()['connectionError'])
                self.assertFalse(session.activating)
            with patch.object(self.bridge.ipc, 'reconnect', side_effect=IPCError('offline')):
                with self.assertRaisesRegex(IPCError, '初始化连接'):
                    self.bridge.rebuild_connection(THREAD)
            self.assertTrue(self.bridge.rebuild_connection(THREAD).connected)
            self.assertIsNone(session.view()['connectionError'])

    def test_unreachable_owner_finishes_with_remote_rebuild_available(self):
        session = self.bridge.session(THREAD)
        self.bridge._disconnected()
        with patch.object(self.bridge, '_attach'), patch('bridge.app.service.open_in_desktop', side_effect=OSError('unavailable')):
            with self.assertRaisesRegex(IPCError, '应用管理'):
                self.bridge.rebuild_connection(THREAD)
        self.assertTrue(session.view()['desktopRestartRecommended'])
        self.assertTrue(self.bridge.desktop_restart_recommended())
        self.assertFalse(session.activating)
        self.assertFalse(session.connected)
        self.assertTrue(session.view()['rebuildRecommended'])

    def test_retry_after_transport_replacement_error_reattaches_without_restart(self):
        session = self.bridge.session(THREAD)
        self.bridge._disconnected()
        session.rebuild_recommended = False
        with patch.object(self.bridge, '_refresh_async'), patch.object(
                self.bridge.ipc, 'reconnect', side_effect=IPCError('interrupted')):
            with self.assertRaisesRegex(IPCError, '再次重建'):
                self.bridge.rebuild_connection(THREAD)
        self.assertTrue(session.view()['desktopRestartRecommended'])
        self.assertTrue(session.view()['rebuildRecommended'])
        with patch('bridge.app.service.open_in_desktop') as navigate:
            result = self.bridge.rebuild_connection(THREAD)
        self.assertTrue(result.connected)
        self.assertFalse(result.view()['desktopRestartRecommended'])
        self.assertFalse(result.view()['rebuildRecommended'])
        navigate.assert_not_called()

    def test_missing_owner_invalidates_control_without_replaying_write(self):
        session = self.bridge.session(THREAD)
        with patch.object(self.bridge.ipc, 'request', side_effect=IPCError('no-client-found')) as request:
            with self.assertRaises(IPCError):
                self.bridge._call(session, 'thread-follower-start-turn', {'text': 'only once'})
        self.assertEqual(request.call_count, 1)
        self.assertFalse(session.connected)
        self.assertTrue(session.view()['rebuildRecommended'])



class MaintenanceMetadataTests(unittest.TestCase):
    def test_transient_metadata_failure_does_not_kill_passive_recovery(self):
        from bridge.app.service import Bridge, LiveSession
        from bridge.clients.codex.remote import RemoteUnavailable
        bridge = Bridge.__new__(Bridge)
        bridge.host = 'local'
        bridge.accounts = None
        bridge.closed = Mock()
        bridge.closed.is_set.return_value = False
        bridge.lock = threading.RLock()
        bridge.submit_lock = threading.RLock()
        bridge.submissions = {}
        bridge.ipc = Mock(client_id='fixture-router')
        bridge.released_cli = Mock()
        bridge.released_cli.contains.return_value = False
        bridge._access = Mock(return_value={})
        first, sibling = LiveSession('first'), LiveSession('sibling')
        for session in (first, sibling):
            session.watched = True
            session.activity_only = True
        bridge.live = {'first': first, 'sibling': sibling}
        bridge.store = Mock()
        bridge.store.attached_parent.return_value = None
        calls = []
        def metadata(identifier):
            calls.append(identifier)
            if calls == ['first']:
                raise RemoteUnavailable('SSH temporarily unavailable')
            return {'origin': 'cli', 'cwd': '/original', 'model_provider': 'original-provider'}
        bridge.store.get.side_effect = metadata
        rounds = []
        def wait(delay):
            rounds.append(delay)
            if len(rounds) == 2:
                self.assertEqual(first.error, 'SSH temporarily unavailable')
                self.assertFalse(first.origin_verified)
                for session in (first, sibling):
                    session.retry_at = 0
            return len(rounds) == 3
        bridge.closed.wait.side_effect = wait
        # Exercise the real maintenance loop and origin read, including the
        # second pass after a transport failure; never activate a native CLI.
        bridge._maintain()
        self.assertEqual(calls, ['first', 'sibling', 'first'])
        self.assertTrue(first.origin_verified)
        self.assertEqual(first.saved_provider, 'original-provider')
        self.assertEqual(first.saved_cwd, '/original')
        bridge.ipc.request.assert_not_called()


if __name__ == '__main__':
    unittest.main()
