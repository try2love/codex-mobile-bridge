"""Accepted async replies survive the hosted history presentation window."""
import copy
import json
import tempfile
import unittest
from pathlib import Path
from unittest.mock import patch

from bridge.features.sessions.model import normalize_state
import test_hosted_desktop as support


class HostedAsyncQuestionTests(unittest.TestCase):
    def setUp(self):
        area = Path(__file__).resolve().parents[1] / '.tmp/reliability-integration-20261129/session'
        area.mkdir(parents=True, exist_ok=True)
        factory = tempfile.TemporaryDirectory
        with patch.object(support.tempfile, 'TemporaryDirectory', side_effect=lambda: factory(dir=area)):
            support.HostedSessionTests.setUp(self)
        self.sessions._queue_refresh = lambda thread_id: None

    def question_history(self, count=1):
        self.items = [{'turnId': 'turn', 'item': {
            'type': 'agentMessage', 'id': 'old-' + str(index), 'text': 'output'}} for index in range(132)]
        self.items[120]['item'] = {'type': 'agentMessage', 'id': 'card', 'text': '',
            'questions': [{'title': 'Question ' + str(index), 'options': ['Yes', 'No']} for index in range(count)]}
        state = self.sessions.attach('t')
        return normalize_state(state)['requests'][0]['params']['questions']

    @staticmethod
    def reply(question):
        return '<send_user_message_question_reply>\n' + json.dumps([
            {'questionItemId': question['id'], 'question': question['question'], 'answer': 'Yes'}
        ]) + '\n</send_user_message_question_reply>'

    def start_answer_turn(self):
        turn = {'id': 'reply-turn', 'status': 'inProgress', 'items': []}
        self.turns.append(turn)
        self.sessions.native_event({'method': 'turn/started', 'params': {'threadId': 't', 'turn': turn}})

    def item(self, item):
        self.items.append({'turnId': 'reply-turn', 'item': copy.deepcopy(item)})
        self.sessions.native_event({'method': 'item/completed', 'params': {
            'threadId': 't', 'turnId': 'reply-turn', 'item': item}})

    def overflow(self):
        for index in range(164):
            self.item({'type': 'agentMessage', 'id': 'new-' + str(index), 'text': 'new output'})

    def requests(self, state=None):
        return normalize_state(state or self.sessions.states['t'])['requests']

    def test_compaction_and_answer_receipts_have_independent_lifetimes(self):
        question = self.question_history()[0]
        self.start_answer_turn()
        compact = {'id': 'compact', 'type': 'contextCompaction'}
        self.sessions.native_event({'method': 'item/started', 'params': {
            'threadId': 't', 'turnId': 'reply-turn', 'item': compact}})
        def view():
            return normalize_state(self.sessions.states['t'], process_bodies=False)
        self.assertTrue(view().get('contextCompacting'))
        self.assertEqual(view()['requests'][0]['params']['questions'], [question])
        self.item({'type': 'steeringUserMessage', 'id': 'answer', 'status': 'accepted', 'input': self.reply(question)})
        self.assertFalse(view()['requests'])
        self.assertTrue(view().get('contextCompacting'))
        self.item(compact)
        self.assertFalse(view().get('contextCompacting'))
        self.assertFalse(view()['requests'])

    def test_answer_at_first_item_of_165_does_not_revive_old_question(self):
        question = self.question_history()[0]
        self.start_answer_turn()
        self.item({'type': 'userMessage', 'id': 'reply', 'content': [{'type': 'text', 'text': self.reply(question)}]})
        self.assertEqual(self.requests(), [])
        self.overflow()
        state = self.sessions.states['t']
        self.assertEqual(len(state['turns'][-1]['items']), 100)
        self.assertFalse(any(item['id'] == 'reply' for item in state['turns'][-1]['items']))
        self.assertEqual(self.requests(), [])
        self.assertEqual(self.requests(self.sessions.refresh('t')), [])
        queries = [message['params'] for message in self.writes if message.get('method') == 'thread/items/list']
        self.assertTrue(all(query['limit'] == 100 and query['cursor'] is None for query in queries))

    def test_partial_reply_accepted_steering_and_tool_ack_remain_distinct(self):
        first, second = self.question_history(2)
        self.start_answer_turn()
        self.item({'type': 'steeringUserMessage', 'id': 'accepted', 'status': 'accepted', 'input': self.reply(first)})
        self.item({'type': 'steeringUserMessage', 'id': 'rejected', 'status': 'rejected', 'input': self.reply(second)})
        self.item({'type': 'mcpToolCall', 'id': 'tool-ack', 'status': 'completed', 'result': {'accepted': True}})
        self.overflow()
        self.assertEqual(self.requests()[0]['params']['questions'], [second])
        self.assertEqual(self.requests(self.sessions.refresh('t'))[0]['params']['questions'], [second])

    def test_rollback_removes_answer_evidence_only_when_native_turn_is_removed(self):
        question = self.question_history()[0]
        self.start_answer_turn()
        self.item({'type': 'userMessage', 'id': 'reply', 'content': self.reply(question)})
        self.overflow()
        self.assertEqual(self.requests(self.sessions.refresh('t')), [])
        self.turns = self.turns[:1]
        self.items = [row for row in self.items if row['turnId'] == 'turn']
        self.assertEqual(self.requests(self.sessions.refresh('t'))[0]['params']['questions'], [question])

    def test_complete_read_and_new_observation_do_not_reuse_removed_answers(self):
        question = self.question_history()[0]
        question_turn = {'id': 'turn', 'status': 'completed',
                         'items': [copy.deepcopy(self.items[120]['item'])]}
        self.start_answer_turn()
        self.item({'type': 'userMessage', 'id': 'reply', 'content': self.reply(question)})
        self.overflow()
        self.thread.update(historyMode='full', turns=[question_turn,
            {'id': 'reply-turn', 'status': 'completed', 'items': []}])
        self.assertEqual(self.requests(self.sessions.refresh('t'))[0]['params']['questions'], [question])
        self.sessions._invalidate('t')
        self.assertEqual(self.requests(self.sessions.attach('t'))[0]['params']['questions'], [question])

    def test_answer_and_overflow_during_native_read_keep_the_newer_evidence(self):
        question = self.question_history()[0]
        original = self.sessions.client.request
        def request(method, params=None, *args, **kwargs):
            result = original(method, params, *args, **kwargs)
            if method == 'thread/read' and (params or {}).get('includeTurns'):
                self.start_answer_turn()
                self.item({'type': 'userMessage', 'id': 'reply', 'content': self.reply(question)})
                self.overflow()
            return result
        with patch.object(self.sessions.client, 'request', side_effect=request):
            state = self.sessions.refresh('t')
        self.assertEqual([turn['turnId'] for turn in state['turns']], ['turn', 'reply-turn'])
        self.assertEqual(self.requests(state), [])


if __name__ == '__main__':
    unittest.main()
