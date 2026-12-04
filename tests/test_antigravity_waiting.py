import tempfile
import threading
import unittest
from pathlib import Path
from unittest import mock

from bridge.clients.antigravity.adapter import Antigravity
from bridge.clients.antigravity.cli_session import make_waiting_request_id
from bridge.clients.antigravity import cli_session
from bridge.clients.antigravity.model import gateway_id
from bridge.clients.errors import BridgeUnavailable
from test_antigravity_adapter import CID, ROOT, _create_surface_db


class WaitingTests(unittest.TestCase):
    def setUp(self):
        folder = tempfile.TemporaryDirectory(dir=ROOT / '.tmp')
        self.addCleanup(folder.cleanup)
        self.home = Path(folder.name) / 'home'
        _create_surface_db(self.home / '.gemini/antigravity', [
            (CID, 'Waiting test', '', 0, '2026-11-08T02:00:00Z', '[]',
             'CASCADE_RUN_STATUS_IDLE', 'CORTEX_TRAJECTORY_SOURCE_CONVERSATION', '', '', 0, 0, 0, '')])
        self.adapter = Antigravity(Path(folder.name) / 'gateway', home=self.home)
        self.addCleanup(self.adapter.close)
        self.summary = {'trajectoryId': 'trajectory', 'status': 'CASCADE_RUN_STATUS_IDLE'}
        self.summaries = {CID: self.summary}
        self.writes = []
        self.fail_read = False
        self.available = mock.patch.object(self.adapter.cli, 'available', return_value=True)
        self.identity = mock.patch.object(self.adapter.cli, 'source_identity', return_value='source-app')
        self.rpc = mock.patch.object(self.adapter.cli, 'call_ls_rpc', side_effect=self.call_rpc)
        self.available.start(); self.identity.start(); self.rpc.start()
        self.addCleanup(self.available.stop); self.addCleanup(self.identity.stop); self.addCleanup(self.rpc.stop)

    def call_rpc(self, method, body=None, *, surface='app', expected_identity=None):
        if method == 'GetAllCascadeTrajectories':
            if self.fail_read:
                raise BridgeUnavailable('temporary read failure')
            return {'trajectorySummaries': self.summaries}
        if method == 'HandleCascadeUserInteraction':
            self.writes.append(body)
            return {}
        if method == 'GetUserStatus':
            return {'userStatus': {'email': 'fixture@example.test'}}
        raise AssertionError(method)

    def wait(self):
        self.summary['waitingSteps'] = [{'stepIndex': 2, 'step': {
            'status': 'CORTEX_STEP_STATUS_WAITING',
            'requestedInteraction': {'runCommand': {}},
            'runCommand': {'proposedCommandLine': 'fixture command'}}}]
        return make_waiting_request_id('app', CID, 'trajectory', 2)

    def test_send_rechecks_new_waiting_after_cached_idle(self):
        self.adapter.cli.waiting_state_by_cid()
        self.wait()
        with mock.patch.object(self.adapter.cli, 'send_user_message') as send:
            with self.assertRaises(BridgeUnavailable):
                self.adapter.call('send', gateway_id('app', CID), {'text': 'must not send'})
            send.assert_not_called()

    def test_read_failure_does_not_authorize_send_from_idle_database(self):
        self.fail_read = True
        with mock.patch.object(self.adapter.cli, 'send_user_message') as send:
            with self.assertRaises(BridgeUnavailable):
                self.adapter.call('send', gateway_id('app', CID), {'text': 'must not send'})
            send.assert_not_called()

    def test_response_rechecks_removed_request_instead_of_cached_metadata(self):
        rid = self.wait()
        self.adapter.cli.waiting_state_by_cid()
        self.summary.pop('waitingSteps')
        with self.assertRaises(ValueError):
            self.adapter.cli.respond_interaction(CID, rid, 'accept')
        self.assertEqual(self.writes, [])

    def test_response_read_failure_never_uses_stale_metadata(self):
        rid = self.wait()
        self.adapter.cli.waiting_state_by_cid()
        self.fail_read = True
        with self.assertRaises(BridgeUnavailable):
            self.adapter.cli.respond_interaction(CID, rid, 'accept')
        self.assertEqual(self.writes, [])

    def test_response_rechecks_parent_relationship(self):
        rid = self.wait()
        self.summary['trajectoryMetadata'] = {'parentConversationId': 'old-parent'}
        self.adapter.cli.waiting_state_by_cid()
        self.summary['trajectoryMetadata'] = {'parentConversationId': 'new-parent'}
        with self.assertRaises(ValueError):
            self.adapter.cli.respond_interaction('old-parent', rid, 'accept')
        self.assertEqual(self.writes, [])

    def test_live_child_activity_marks_parent_busy(self):
        for field, value in [('notFullyIdle', True), ('hasActiveChildren', True),
                             ('hasRunningSubagents', True), ('backgroundTaskCount', 1)]:
            with self.subTest(field=field):
                self.summaries = {'child': {'trajectoryId': 'child-trajectory', field: value,
                                           'trajectoryMetadata': {'rootConversationId': CID}}}
                _, active = self.adapter.cli.waiting_state_by_cid(max_age=0)
                self.assertIn(CID, active)

    def test_current_request_still_responds_once(self):
        rid = self.wait()
        self.adapter.cli.respond_interaction(CID, rid, 'accept')
        self.assertEqual(len(self.writes), 1)
        self.assertEqual(self.writes[0]['cascadeId'], CID)

    def test_nested_waiting_card_is_answerable_from_each_current_parent(self):
        rid = self.wait()
        entry = self.summary['waitingSteps'][0]
        self.summary['trajectoryMetadata'] = {'rootConversationId': 'root', 'parentConversationId': 'child'}
        child = {'trajectoryId': 'child-trajectory', 'trajectoryMetadata': {'parentConversationId': 'root'},
                 'subagentWaitingSteps': [{'subagentCascadeId': CID, 'subagentTrajectoryId': 'trajectory', **entry}]}
        for rows in ({CID: self.summary, 'child': child}, {'child': child, CID: self.summary}):
            with self.subTest(order=list(rows)):
                self.summaries = rows
                waiting, _ = self.adapter.cli.waiting_state_by_cid(max_age=0)
                self.assertEqual([r['id'] for r in waiting['child']], [rid])
                self.adapter.cli.respond_interaction('child', rid, 'accept')
        self.assertEqual(len(self.writes), 2)
        self.assertTrue(all(w['cascadeId'] == CID for w in self.writes))

    def test_refresh_removes_expired_requests_only_for_its_surface(self):
        rid = self.wait()
        self.adapter.cli.waiting_state_by_cid(surface='ide')
        ide_rid = rid.replace(':app:', ':ide:')
        self.adapter.cli.waiting_state_by_cid()
        self.summary.pop('waitingSteps')
        self.adapter.cli.waiting_state_by_cid(max_age=0)
        self.assertNotIn(rid, self.adapter.cli._waiting_cache)
        self.assertIn(ide_rid, self.adapter.cli._waiting_cache)

    def test_current_partial_waiting_step_can_read_full_step(self):
        rid = self.wait()
        full_step = self.summary['waitingSteps'][0].pop('step')
        with mock.patch.object(self.adapter.cli, '_collect_step_fallback', return_value=full_step):
            self.adapter.cli.respond_interaction(CID, rid, 'accept')
        self.assertEqual(len(self.writes), 1)

    def test_late_display_read_cannot_replace_the_response_fresh_check(self):
        rid = self.wait()
        display_started, release_display = threading.Event(), threading.Event()
        response_started, fresh_read = threading.Event(), threading.Event()
        errors = []
        normalize = cli_session._normalize_waiting_step

        def delayed_normalize(*args, **kwargs):
            if threading.current_thread().name == 'waiting-display':
                display_started.set()
                if not release_display.wait(3):
                    raise RuntimeError('display timeout')
            return normalize(*args, **kwargs)

        def rpc(method, body=None, **kwargs):
            if method == 'GetAllCascadeTrajectories' and threading.current_thread().name == 'waiting-response':
                fresh_read.set()
                return {}
            return self.call_rpc(method, body, **kwargs)

        def respond():
            response_started.set()
            try:
                self.adapter.cli.respond_interaction(CID, rid, 'accept')
            except Exception as error:
                errors.append(error)

        with mock.patch.object(cli_session, '_normalize_waiting_step', side_effect=delayed_normalize), \
                mock.patch.object(self.adapter.cli, 'call_ls_rpc', side_effect=rpc):
            display = threading.Thread(target=self.adapter.cli.waiting_state_by_cid, name='waiting-display')
            response = threading.Thread(target=respond, name='waiting-response')
            display.start()
            try:
                self.assertTrue(display_started.wait(2))
                response.start()
                self.assertTrue(response_started.wait(2))
                overlapped = fresh_read.wait(.1)
            finally:
                release_display.set()
                display.join(3)
                if response.ident is not None:
                    response.join(3)
            self.assertFalse(display.is_alive() or response.is_alive())
        self.assertFalse(overlapped, 'fresh check must follow the complete display snapshot')
        self.assertEqual(len(errors), 1)
        self.assertIsInstance(errors[0], ValueError)
        self.assertEqual(self.writes, [])

    def test_respond_interaction_and_step_fallback_bind_expected_identity(self):
        rid = self.wait()
        full_step = self.summary['waitingSteps'][0].pop('step')
        seen = []

        def tracked_rpc(method, body=None, *, surface='app', expected_identity=None):
            seen.append((method, expected_identity))
            if method == 'GetCascadeTrajectory':
                return {'trajectory': {'steps': [{}, {}, full_step]}}
            return self.call_rpc(method, body, surface=surface, expected_identity=expected_identity)

        with mock.patch.object(self.adapter.cli, 'call_ls_rpc', side_effect=tracked_rpc):
            self.adapter.cli.respond_interaction(CID, rid, 'accept')
        self.assertEqual(seen, [
            ('GetAllCascadeTrajectories', 'source-app'),
            ('GetCascadeTrajectory', 'source-app'),
            ('HandleCascadeUserInteraction', 'source-app'),
        ])
