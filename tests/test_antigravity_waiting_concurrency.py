"""Approval freshness must survive concurrent APP/CLI/IDE stop requests."""
import io
import json
import threading
import unittest
from pathlib import Path
from types import SimpleNamespace
from unittest import mock

from bridge.clients.antigravity import cli_session
from bridge.clients.errors import BridgeUnavailable


class WaitingConcurrencyTests(unittest.TestCase):
    def check_concurrent_stop(self, stop_surface, change):
        cli = cli_session.AntigravityCli(home=Path(__file__).resolve().parent)
        cid = 'synthetic-child'
        rid = cli_session.make_waiting_request_id('app', cid, 'trajectory', 2)
        state = {'fresh': False}
        writes, errors, outcomes = [], [], []
        fresh_read, stopped = threading.Event(), threading.Event()

        def endpoint(surface, home):
            return {'address': 'http://127.0.0.1:12345/' + surface,
                    'token': 'synthetic-token', 'surface': surface,
                    'identity': {'pid': {'app': 101, 'cli': 202, 'ide': 303}[surface], 'birth': 1}}

        def verify(target):
            self.assertEqual(target['identity'], endpoint(target['surface'], None)['identity'])

        def open_response(request, timeout):
            method = request.full_url.rsplit('/', 1)[1]
            if method == 'GetAllCascadeTrajectories':
                summary = {'trajectoryId': 'trajectory', 'status': 'CASCADE_RUN_STATUS_IDLE',
                           'trajectoryMetadata': {'parentConversationId': 'old-parent'}}
                if not state['fresh'] or change == 'parent':
                    summary['waitingSteps'] = [{'stepIndex': 2, 'step': {
                        'status': 'CORTEX_STEP_STATUS_WAITING',
                        'requestedInteraction': {'runCommand': {}},
                        'runCommand': {'proposedCommandLine': 'synthetic command'}}}]
                if state['fresh'] and change == 'parent':
                    summary['trajectoryMetadata']['parentConversationId'] = 'new-parent'
                result = {'trajectorySummaries': {cid: summary}}
            elif method in ('CancelCascadeInvocation', 'ForceStopCascadeTree'):
                result = {}
            elif method == 'HandleCascadeUserInteraction':
                writes.append(json.loads(request.data))
                result = {}
            else:
                raise AssertionError(method)
            return io.BytesIO(json.dumps(result).encode())

        real_rpc = cli.call_ls_rpc

        def delayed_rpc(method, payload=None, **kwargs):
            result = real_rpc(method, payload, **kwargs)
            if method == 'GetAllCascadeTrajectories' and state['fresh']:
                fresh_read.set()
                if not stopped.wait(3):
                    raise RuntimeError('concurrent stop did not finish')
            return result

        def respond():
            try:
                outcomes.append(cli.respond_interaction('old-parent', rid, 'accept', surface='app'))
            except Exception as error:
                outcomes.append(error)

        def stop():
            try:
                if not fresh_read.wait(3):
                    raise RuntimeError('fresh approval read did not start')
                cli.stop('synthetic-other-task', surface=stop_surface)
            except Exception as error:
                errors.append(error)
            finally:
                stopped.set()

        cli._opener = SimpleNamespace(open=open_response)
        with mock.patch.object(cli_session, 'endpoint', side_effect=endpoint), \
                mock.patch.object(cli_session, 'verify_endpoint', side_effect=verify), \
                mock.patch.object(cli, 'call_ls_rpc', side_effect=delayed_rpc):
            cli.waiting_state_by_cid(surface='app')
            state['fresh'] = True
            response = threading.Thread(target=respond)
            stopping = threading.Thread(target=stop)
            response.start()
            stopping.start()
            response.join(4)
            stopping.join(4)
            self.assertFalse(response.is_alive() or stopping.is_alive())
            self.assertEqual(errors, [])
            self.assertEqual(len(outcomes), 1)
            self.assertIsInstance(outcomes[0], (ValueError, BridgeUnavailable))
            self.assertEqual(writes, [], 'invalidated display metadata must not authorize an approval')

            # A separate user response can succeed after a new authoritative read.
            state['fresh'] = False
            self.assertTrue(cli.respond_interaction('old-parent', rid, 'accept', surface='app'))
            self.assertEqual(len(writes), 1)

    def test_removed_approval_is_not_sent_during_concurrent_stop(self):
        for surface in ('app', 'cli', 'ide'):
            with self.subTest(stop_surface=surface):
                self.check_concurrent_stop(surface, 'removed')

    def test_old_parent_cannot_approve_after_concurrent_stop(self):
        for surface in ('app', 'cli', 'ide'):
            with self.subTest(stop_surface=surface):
                self.check_concurrent_stop(surface, 'parent')
