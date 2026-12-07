"""Notification identities must survive bounded transcript pages and late reads."""
import json
from pathlib import Path
import tempfile
import threading
import unittest
from unittest import mock

from bridge.clients.antigravity.cli_session import AntigravityCli
from bridge.clients.antigravity.model import normalize_steps
from bridge.clients.antigravity.store import AntigravityStore
from bridge.features.notifications.channels import Notifications

CID = '11111111-2222-4333-8444-555555555555'


class NotificationBoundaries(unittest.TestCase):
    def setUp(self):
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
