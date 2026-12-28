"""A foreground update subscription leases its original session without polling HTTP."""
import threading
import unittest
from unittest.mock import Mock, patch

from bridge.app.service import Bridge, LiveSession
from bridge.clients.codex.remote import RemoteStore
from bridge.features.network.updates import UpdateBroker


SESSION = '12345678-1234-4234-9234-123456789012'


class SessionSubscriptionLifetimeTests(unittest.TestCase):
    def setUp(self):
        self.now = 1
        self.clock = patch('bridge.app.service.time.monotonic', side_effect=lambda: self.now)
        self.clock.start()
        self.addCleanup(self.clock.stop)
        self.session = LiveSession(SESSION)
        self.session.connected = True
        self.session.runtime = 'desktop'
        self.session.owner = 'original-owner'
        self.bridge = object.__new__(Bridge)
        self.bridge.session = Mock(return_value=self.session)
        self.bridge.store = Mock(history_revision=Mock(return_value=('unchanged',)))
        self.bridge.host = 'local'
        self.bridge.submit_lock = threading.RLock()
        self.bridge.submissions = {}
        self.bridge.lock = threading.RLock()
        self.bridge.live = {SESSION: self.session}
        self.bridge.ipc = Mock()

    def test_active_subscription_keeps_owner_then_releases_the_idle_lease(self):
        notified, remaining = threading.Event(), threading.Event()
        broker = UpdateBroker()
        specs = [{'kind': 'session', 'id': SESSION}]
        factory = lambda _spec: self.bridge.sync_watch_source(SESSION)
        first = broker.acquire(specs, factory, notified, owner='fixture')
        second = broker.acquire(specs, factory, remaining, owner='fixture')
        source = first[0][1]
        try:
            with self.session.condition:
                self.session.changed()
            self.assertTrue(notified.wait(1))
            broker.release(first, notified)
            self.assertFalse(source.stop.is_set(), 'another foreground viewer still owns the shared source')
            remaining.clear()
            self.now = 302
            with self.session.condition:
                self.session.changed()
            self.assertTrue(remaining.wait(1))
            self.bridge._maintain_session(self.session)
            self.assertIs(self.bridge.live.get(SESSION), self.session)
            self.bridge.ipc.follow.assert_not_called()
            self.assertEqual(self.session.owner, 'original-owner')
        finally:
            broker.release(second, remaining)
            broker.close()
            with self.session.condition:
                self.session.changed()
            source.thread.join(1)
            self.assertFalse(source.thread.is_alive())
        probes = self.bridge.store.history_revision.call_count
        self.now = 603
        self.bridge._maintain_session(self.session)
        self.assertNotIn(SESSION, self.bridge.live)
        self.bridge.ipc.follow.assert_called_once_with(SESSION, 'original-owner', False, host='local')
        self.assertEqual(self.bridge.store.history_revision.call_count, probes)

    def test_unsubscribed_idle_session_still_expires(self):
        self.now = 302
        self.bridge._maintain_session(self.session)
        self.assertNotIn(SESSION, self.bridge.live)
        self.bridge.ipc.follow.assert_called_once_with(SESSION, 'original-owner', False, host='local')

    def test_work_keeps_the_session_then_idle_gets_a_full_grace_period(self):
        for busy in ({'threadRuntimeStatus': {'type': 'active'}},
                     {'threadRuntimeStatus': {'type': 'idle', 'activeFlags': ['waitingOnUserInput']}},
                     {'requests': [{'id': 'approval'}]}, {'turns': [{'status': 'inProgress'}]},
                     {'goal': {'status': 'active'}}, {'backgroundTerminals': [{'id': 'bg'}]}):
            with self.subTest(busy=busy):
                self.now = 1
                session = self.bridge.live[SESSION] = LiveSession(SESSION)
                session.connected = True
                idle = {'id': SESSION, 'threadRuntimeStatus': {'type': 'idle'}}
                session.state = {**idle, **busy}
                self.now = 800
                self.bridge._maintain_session(session)
                self.assertIn(SESSION, self.bridge.live)
                self.now = 900
                session.state = idle
                self.bridge._maintain_session(session)
                self.now = 1199
                self.bridge._maintain_session(session)
                self.assertIn(SESSION, self.bridge.live)
                self.now = 1201
                self.bridge._maintain_session(session)
                self.assertNotIn(SESSION, self.bridge.live)

    def test_unknown_write_stays_protected_and_list_refresh_does_not_renew(self):
        self.bridge.listed = {SESSION}
        self.bridge.store.recencies.return_value = {}
        self.bridge.submissions[SESSION + ':pending'] = {'status': 'unknown'}
        self.now = 310
        self.bridge._maintain_session(self.session)
        self.assertIn(SESSION, self.bridge.live)
        self.bridge.submissions.clear()
        self.bridge._maintain_session(self.session)
        self.now = 620
        self.bridge.activity([SESSION])
        self.bridge._maintain_session(self.session)
        self.assertNotIn(SESSION, self.bridge.live)

    def test_expired_read_only_ssh_history_does_not_issue_native_unsubscribe(self):
        self.bridge.host = 'remote-ssh-discovered:fixture'
        self.session.runtime = 'cli-retired'
        self.session.origin = 'cli'
        self.session.connected = False
        self.bridge.cli_sessions = Mock()
        self.now = 302
        self.bridge._maintain_session(self.session)
        self.assertNotIn(SESSION, self.bridge.live)
        self.assertEqual(self.bridge.cli_sessions.mock_calls, [])
        self.bridge.ipc.follow.assert_not_called()

    def test_maintenance_rechecks_a_lease_renewed_before_the_removal_lock(self):
        session, now = self.session, 302

        class RenewalLock:
            def __enter__(self):
                session.touched = now

            def __exit__(self, *_args):
                pass

        self.now = now
        self.bridge.lock = RenewalLock()
        self.bridge._maintain_session(session)
        self.assertIs(self.bridge.live.get(SESSION), session)
        self.bridge.ipc.follow.assert_not_called()

    def test_live_ssh_updates_never_wait_for_slow_history_or_repeat_the_read(self):
        self.bridge.store = RemoteStore('fixture')
        self.session.state = {'id': SESSION, 'turns': [{'turnId': 'id', 'status': 'inProgress'}]}
        entered, finish, returned = threading.Event(), threading.Event(), threading.Event()
        def slow(_):
            entered.set()
            finish.wait(2)
            returned.set()
            return 'revision'
        self.bridge._recent_revision = Mock(side_effect=slow)
        try:
            self.assertIsNone(self.bridge._sync_source(self.session, 'recent', {}))
            self.assertTrue(entered.wait(1))
            self.assertFalse(returned.is_set())
            self.bridge._sync_source(self.session, 'recent', {})
            self.bridge._recent_revision.assert_called_once()
        finally:
            finish.set()
        self.assertTrue(returned.wait(1))
        with self.session.condition:
            self.assertTrue(self.session.condition.wait_for(lambda: not self.session.remote_revision_pending, timeout=1))
        self.assertEqual(self.bridge._sync_source(self.session, 'recent', {}), 'revision')

    def test_disconnected_ssh_history_never_rejoins_a_writer_in_maintenance(self):
        self.session.connected = False
        self.session.origin = 'cli'
        self.session.runtime = 'cli-retired'
        self.session.state = {'threadRuntimeStatus': {'type': 'active'}}
        self.bridge.reconnect_session = Mock()
        self.bridge._maintain_session(self.session)
        self.bridge.reconnect_session.assert_not_called()


if __name__ == '__main__':
    unittest.main()
