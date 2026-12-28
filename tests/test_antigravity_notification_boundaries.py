"""Notification identities must survive bounded transcript pages and late reads."""
import io
import json
from pathlib import Path
import tempfile
import threading
import unittest
from unittest import mock

from bridge.clients.antigravity import cli_session
from bridge.clients.antigravity.cli_session import AntigravityCli
from bridge.clients.antigravity.model import normalize_steps
from bridge.clients.errors import BridgeUnavailable
from bridge.clients.antigravity.store import AntigravityStore
from bridge.features.notifications.channels import Notifications

CID = '11111111-2222-4333-8444-555555555555'


class NotificationBoundaries(unittest.TestCase):
    def setUp(self):
        self.native = {'identity': {'pid': 42, 'created': 1}, 'address': 'http://127.0.0.1:1', 'token': 'fixture'}
        for patcher in (mock.patch.object(cli_session, 'endpoint', side_effect=lambda *a: dict(self.native)),
                        mock.patch.object(cli_session, 'verify_endpoint')):
            patcher.start()
            self.addCleanup(patcher.stop)
        self.temp = tempfile.TemporaryDirectory()
        self.addCleanup(self.temp.cleanup)
        self.root = Path(self.temp.name)
        self.logs = self.root / 'native' / 'brain' / CID / '.system_generated' / 'logs'
        self.logs.mkdir(parents=True)
        self.store = AntigravityStore(self.root / 'scratch', home=self.root / 'home')
        self.notice = Notifications.__new__(Notifications)
        self.notice.lock = threading.RLock()
        self.notice.data_dir = self.root
        self.notice.attention, self.notice.completions, self.notice.ledger = {}, {}, {}
        self.notice._effective = lambda row: {'notifyOnCompletion': True, 'notifyOnRequest': True}
        self.row = {'host': 'desktop:antigravity', 'id': CID}

    def page(self, steps, **kwargs):
        (self.logs / 'transcript.jsonl').write_text(''.join(json.dumps(s) + '\n' for s in steps))
        return self.store.read_transcript_page(self.root / 'native', CID, **kwargs)

    def test_long_turn_keeps_native_identity_and_deduplicates_attention(self):
        steps = [{'step_index': 0, 'type': 'USER_INPUT', 'content': 'work'}]
        steps += [{'step_index': i, 'type': 'GENERIC', 'status': 'DONE'} for i in range(1, 301)]
        first = self.page(steps, session_active=True)
        self.notice._attention_pending(self.row, first['turns'], 'mobile:test')
        steps.append({'step_index': 301, 'type': 'ERROR_MESSAGE', 'status': 'DONE', 'error': 'quota'})
        failed = self.page(steps)
        deliveries = self.notice._attention_pending(self.row, failed['turns'], 'mobile:test')
        self.assertEqual(len(deliveries), 1)
        self.notice.ledger[deliveries[0]] = {'delivered': True}
        steps.append({'step_index': 302, 'type': 'GENERIC', 'status': 'DONE'})
        shifted = self.page(steps)
        self.assertEqual(self.notice._attention_pending(self.row, shifted['turns'], 'mobile:test'), [])
        for page in [first, failed, shifted]:
            self.assertEqual([(t['turnId'], t['sequence']) for t in page['turns']], [('turn-0', 0)])
            self.assertTrue(page['history']['hasMore'])
            self.assertLessEqual(len(page['messages']), 260)
        older = self.page(steps, before=shifted['history']['before'])
        self.assertEqual(older['turns'][0]['turnId'], 'turn-0')

    def test_long_completed_turn_does_not_notify_on_metadata_append(self):
        steps = [{'step_index': 10, 'type': 'USER_INPUT', 'content': 'work'}]
        steps += [{'step_index': i, 'type': 'PLANNER_RESPONSE', 'status': 'DONE'} for i in range(11, 312)]
        self.notice._completion_pending(self.row, self.page(steps)['turns'], 'mobile:test')
        steps.append({'step_index': 312, 'type': 'GENERIC', 'status': 'DONE'})
        self.assertEqual(self.notice._completion_pending(self.row, self.page(steps)['turns'], 'mobile:test'), [])

    def test_only_successful_planner_recovers_failure(self):
        for status, expected in [('DONE', 'completed'), ('CLEARED', 'failed'), ('UNKNOWN', 'failed')]:
            with self.subTest(status=status):
                _, turns, _ = normalize_steps([
                    {'step_index': 0, 'type': 'USER_INPUT'},
                    {'step_index': 1, 'type': 'GENERIC', 'status': 'ERROR'},
                    {'step_index': 2, 'type': 'PLANNER_RESPONSE', 'status': status},
                ])
                self.assertEqual(turns[-1]['status'], expected)

    def test_page_retains_failure_before_window_until_explicit_recovery(self):
        steps = [{'step_index': 0, 'type': 'USER_INPUT'},
                 {'step_index': 1, 'type': 'GENERIC', 'status': 'ERROR'}]
        steps += [{'step_index': i, 'type': 'GENERIC', 'status': 'DONE'} for i in range(2, 310)]
        self.assertEqual(self.page(steps)['turns'][-1]['status'], 'failed')
        steps.append({'step_index': 310, 'type': 'PLANNER_RESPONSE', 'status': 'CLEARED'})
        self.assertEqual(self.page(steps)['turns'][-1]['status'], 'failed')
        steps.append({'step_index': 311, 'type': 'PLANNER_RESPONSE', 'status': 'DONE', 'content': 'Recovered'})
        self.assertEqual(self.page(steps)['turns'][-1]['status'], 'completed')

    def test_invalidated_tail_reply_is_discarded_before_publication(self):
        cli = AntigravityCli(self.root / 'home')
        def late(*args, **kwargs):
            cli._invalidate_trajectories_cache('app')
            return {'steps': [{'type': 'CORTEX_STEP_TYPE_ERROR_MESSAGE', 'status': 'CORTEX_STEP_STATUS_DONE',
                               'errorMessage': {'error': {'userErrorMessage': 'old quota'}}}]}
        with mock.patch.object(cli, 'call_ls_rpc', side_effect=late):
            with self.assertRaises(ValueError):
                cli.tail_error_steps(CID, 2, expected_step_count=3)
        self.assertEqual(cli._tail_errors_cache, {})

    def test_same_count_tail_refreshes_and_process_change_does_not_reuse_cache(self):
        cli = AntigravityCli(self.root / 'home')
        error = {'steps': [{'type': 'CORTEX_STEP_TYPE_ERROR_MESSAGE', 'status': 'CORTEX_STEP_STATUS_DONE',
                             'errorMessage': {'error': {'userErrorMessage': 'quota'}}}]}
        with mock.patch.object(cli, 'call_ls_rpc', side_effect=[error, {'steps': []}, {'steps': []}]) as rpc, \
                mock.patch.object(cli_session.time, 'monotonic', return_value=1) as clock:
            self.assertEqual(len(cli.tail_error_steps(CID, 2, expected_step_count=3)), 1)
            self.assertEqual(len(cli.tail_error_steps(CID, 2, expected_step_count=3)), 1)
            self.assertEqual(rpc.call_count, 1)
            clock.return_value = 4
            self.assertEqual(cli.tail_error_steps(CID, 2, expected_step_count=3), [])
            self.native['identity'] = {'pid': 43, 'created': 2}
            self.assertEqual(cli.tail_error_steps(CID, 2, expected_step_count=3), [])
            self.assertEqual(rpc.call_count, 3)

    def test_tail_read_does_not_wait_for_send_lock(self):
        cli = AntigravityCli(self.root / 'home')
        entered, errors = threading.Event(), []
        def open_response(request, **kwargs):
            entered.set()
            return io.BytesIO(b'{"steps": []}')
        def read():
            try:
                cli.tail_error_steps(CID, 2, expected_step_count=3)
            except Exception as error:
                errors.append(error)
        with mock.patch.object(cli._opener, 'open', side_effect=open_response):
            with cli._lock:
                thread = threading.Thread(target=read)
                thread.start()
                entered_during_send = entered.wait(1)
            thread.join(2)
        self.assertFalse(thread.is_alive())
        self.assertEqual(errors, [])
        self.assertTrue(entered_during_send, 'notification read was blocked by a sending operation')

    def test_tail_keeps_recovery_and_new_turn_boundaries(self):
        cli = AntigravityCli(self.root / 'home')
        raw = {'steps': [
            {'type': 'CORTEX_STEP_TYPE_ERROR_MESSAGE', 'status': 'CORTEX_STEP_STATUS_DONE',
             'errorMessage': {'error': {'userErrorMessage': 'temporary'}}},
            {'type': 'CORTEX_STEP_TYPE_PLANNER_RESPONSE', 'status': 'CORTEX_STEP_STATUS_DONE'},
            {'type': 'CORTEX_STEP_TYPE_USER_INPUT', 'status': 'CORTEX_STEP_STATUS_DONE'},
            {'type': 'CORTEX_STEP_TYPE_ERROR_MESSAGE', 'status': 'CORTEX_STEP_STATUS_DONE',
             'errorMessage': {'error': {'userErrorMessage': 'quota'}}},
        ]}
        with mock.patch.object(cli, 'call_ls_rpc', return_value=raw):
            tail = cli.tail_error_steps(CID, 1, expected_step_count=5)
        page = self.page([{'step_index': 0, 'type': 'USER_INPUT'}], extra_tail_steps=tail)
        self.assertEqual([(t['turnId'], t['status']) for t in page['turns']],
                         [('turn-0', 'completed'), ('turn-3', 'failed')])
        (self.logs / 'transcript.jsonl').unlink()
        page = self.store.read_transcript_page(self.root / 'native', CID, extra_tail_steps=tail[2:])
        self.assertEqual([(t['turnId'], t['status']) for t in page['turns']], [('turn-3', 'failed')])

    def test_tail_requires_bounded_count_and_response(self):
        cli = AntigravityCli(self.root / 'home')
        with mock.patch.object(cli, 'call_ls_rpc', return_value={'steps': [{}] * 33}) as rpc:
            self.assertEqual(cli.tail_error_steps(CID, 0), [])
            self.assertEqual(cli.tail_error_steps(CID, 0, expected_step_count=500), [])
            rpc.assert_not_called()
            with self.assertRaises(ValueError):
                cli.tail_error_steps(CID, 0, expected_step_count=1)

    def test_large_tail_step_and_next_record_are_read_in_chunks(self):
        from bridge.features.sessions.stream_json import StoredString
        cli = AntigravityCli(self.root / 'home')
        text = '原生输出🙂' * 180000
        raw = json.dumps({'steps': [
            {'output': text, 'requestedInteraction': {'content': text}},
            {'status': 'complete'},
        ]}, ensure_ascii=False).encode()

        class Chunks(io.BytesIO):
            def read(self, size=-1):
                if not 0 < size <= 128 * 1024:
                    raise AssertionError('History must be consumed in bounded chunks')
                return super().read(size)

        with mock.patch.object(cli._opener, 'open', return_value=Chunks(raw)):
            steps = cli.review_steps(CID, 0, 2, surface='app', expected_identity=self.native['identity'])
        self.assertEqual(steps[1]['status'], 'complete')
        self.assertEqual(steps[0]['requestedInteraction']['content'], text)
        self.assertIsInstance(steps[0]['output'], StoredString)
        self.assertEqual(steps[0]['output'].slice(0, len(text)), text)

    def test_optional_tail_rpc_bounds_time_and_read_size(self):
        cli = AntigravityCli(self.root / 'home')
        response = mock.MagicMock()
        response.__enter__.return_value = response
        response.read.side_effect = lambda size: b'x' * size
        with mock.patch.object(cli._opener, 'open', return_value=response) as opener:
            with self.assertRaises(BridgeUnavailable):
                cli.tail_error_steps(CID, 2, expected_step_count=3)
        self.assertLessEqual(opener.call_args.kwargs['timeout'], 2)
        self.assertLessEqual(response.read.call_args.args[0], 1024 * 1024 + 1)
        self.assertEqual(cli._tail_errors_cache, {})
