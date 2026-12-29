"""Native result events are completion evidence; idle snapshots are not."""
import tempfile
import unittest
from pathlib import Path
from bridge.clients.errors import BridgeUnavailable
from unittest.mock import AsyncMock, Mock

from bridge.clients.claude.adapter import Claude
from bridge.clients.manager import DesktopSessions
import bridge.clients.claude.model as claude_model

ROOT = Path(__file__).resolve().parents[1]


def result(identifier='native-result', **extra):
    return {'type': 'result', 'uuid': identifier, 'subtype': 'success',
            'is_error': False, 'num_turns': 1, 'parent_tool_use_id': None, **extra}


class ClaudeTurns(unittest.TestCase):
    def test_turn_duration_is_bound_to_its_primary_answer(self):
        prompt = {'type': 'user', 'uuid': 'question', 'message': {'content': 'ask'}}
        answer = {'type': 'assistant', 'uuid': 'answer', 'sessionId': 'session',
                  'message': {'content': 'answer', 'role': 'assistant'}}
        clock = {'type': 'system', 'subtype': 'turn_duration', 'parentUuid': 'answer',
                 'sessionId': 'session', 'durationMs': 125000, 'timestamp': '2026-01-01T00:02:05Z'}
        rows = claude_model.transcript([prompt, answer, clock])
        turns = DesktopSessions._history_turns(rows, {'status': 'idle'})
        self.assertEqual(len(rows), 2)
        self.assertEqual(turns[0]['status'], 'completed')
        self.assertEqual(turns[0]['completedAt'] - turns[0]['startedAt'], 125000)
        for invalid in (dict(clock, parentUuid='other'), dict(clock, sessionId='other'),
                        dict(clock, durationMs=True), dict(clock, durationMs=-1),
                        dict(clock, timestamp='invalid'), dict(clock, isSidechain=True)):
            self.assertNotIn('turnStartedAt', claude_model.transcript([prompt, answer, invalid])[-1])
        for events in ([prompt, answer, prompt, clock], [prompt, dict(answer, isSidechain=True), clock]):
            self.assertFalse(any('turnCompletedAt' in msg for msg in claude_model.transcript(events)))

    def test_only_native_root_results_establish_terminal_turns(self):
        transcript = [
            {'type': 'user', 'uuid': 'prompt', 'message': {'role': 'user', 'content': 'task'}},
            {'type': 'assistant', 'uuid': 'answer', 'message': {'role': 'assistant', 'content': 'answer', 'stop_reason': 'end_turn'}},
            result('done'), result('failure', subtype='error_during_execution', is_error=True),
            result('limit', subtype='error_max_turns', is_error=False),
        ]
        self.assertEqual(claude_model.turns(transcript), [
            {'turnId': 'done', 'status': 'completed'},
            {'turnId': 'failure', 'status': 'failed'},
            {'turnId': 'limit', 'status': 'failed'},
        ])

    def test_subagents_synthetic_and_model_less_results_do_not_complete_tasks(self):
        transcript = [result('nested', parent_tool_use_id='tool-id'),
                      result('sidechain', isSidechain=True),
                      result('synthetic-result', isSyntheticResult=True),
                      result('synthetic', isSynthetic=True), result('meta', isMeta=True),
                      result('compaction', isCompactSummary=True), result('no-model', num_turns=0)]
        self.assertEqual(claude_model.turns(transcript), [])

    def test_unknown_status_missing_identity_and_assistant_end_turn_are_not_success(self):
        transcript = [result(None), result(''), result('unknown', subtype='unknown'),
                      result('uncertain', is_error=None), {'type': 'result', 'uuid': 'incomplete'},
                      {'type': 'assistant', 'uuid': 'api-error', 'isApiErrorMessage': True,
                       'message': {'role': 'assistant', 'model': '<synthetic>', 'stop_reason': 'end_turn', 'content': 'error'}}]
        self.assertEqual(claude_model.turns(transcript), [])

    def test_repeated_native_event_has_one_stable_identity(self):
        transcript = [result('first'), result('first'), result('second')]
        expected = [{'turnId': 'first', 'status': 'completed'}, {'turnId': 'second', 'status': 'completed'}]
        self.assertEqual(claude_model.turns(transcript), expected)
        self.assertEqual(claude_model.turns({'messages': transcript}), expected)

    def test_failed_result_does_not_become_success_when_no_model_turn_ran(self):
        self.assertEqual(claude_model.turns([result('failure', is_error=True, num_turns=0)]),
                         [{'turnId': 'failure', 'status': 'failed'}])


class ClaudeErrorTurns(unittest.TestCase):
    def test_api_error_event_becomes_error_row_and_failed_turn(self):
        transcript = [
            {'type': 'user', 'uuid': 'prompt', 'message': {'role': 'user', 'content': 'task'}},
            {'type': 'assistant', 'uuid': 'api-error', 'isApiErrorMessage': True, 'error': 'not_found_error',
             'message': {'role': 'assistant', 'content': [
                 {'type': 'text', 'text': "There's an issue with the selected model (claude-x)"}]}},
        ]
        messages = claude_model.transcript(transcript)
        self.assertEqual(messages[-1]['role'], 'error')
        self.assertIn('claude-x', messages[-1]['text'])
        turns = DesktopSessions._history_turns(messages, {'status': 'idle', 'error': True})
        self.assertEqual(turns[-1]['status'], 'failed')
        self.assertTrue(turns[-1]['completionKnown'])

    def test_diagnostic_does_not_override_live_pending_or_recovered_work(self):
        prompt = {'type': 'user', 'uuid': 'u', 'message': {'content': 'task'}}
        error = {'type': 'assistant', 'uuid': 'e', 'error': {'detail': 'PRIVATE'}, 'timestamp': 123,
                 'message': {'content': 'failure', 'isApiErrorMessage': True, 'stop_reason': 'end_turn'}}
        rows = claude_model.transcript([prompt, error])
        self.assertEqual(rows[-1]['role'], 'error')
        self.assertEqual(rows[-1]['timestamp'], 123)
        self.assertNotIn('PRIVATE', str(rows))
        self.assertNotIn('phase', rows[-1])
        self.assertEqual(claude_model.turns([prompt, error]), [])
        for session in ({'status': 'active'}, {'status': 'idle', 'requests': [{'id': 'ask'}]},
                        {'status': 'idle', 'turnStatus': 'inProgress'}):
            with self.subTest(session=session):
                turn = DesktopSessions._history_turns(rows, session)[0]
                self.assertNotEqual(turn['status'], 'failed')
                self.assertFalse(turn['completionKnown'])
        idle = {'status': 'idle'}
        recovered = rows + [{'id': 'later', 'role': 'assistant', 'text': 'recovered'}]
        self.assertNotEqual(DesktopSessions._history_turns(recovered, idle)[0]['status'], 'failed')
        for fields in ({'parent_tool_use_id': 'subtask'}, {'isSidechain': True}, {'isVirtual': True}):
            nested = claude_model.transcript([prompt, {**error, **fields}])
            self.assertNotEqual(DesktopSessions._history_turns(nested, idle)[0]['status'], 'failed')
        self.assertFalse(DesktopSessions._history_turns(rows[:1], {**idle, 'error': True})[0]['completionKnown'])
        ordinary = rows[:1] + [{'role': 'error', 'kind': 'error', 'text': 'diagnostic'}]
        self.assertFalse(DesktopSessions._history_turns(ordinary, idle)[0]['completionKnown'])

    def test_error_text_never_uses_private_error_metadata_or_user_flag(self):
        prompt = {'type': 'user', 'uuid': 'u', 'isApiErrorMessage': True, 'message': {'content': 'task'}}
        error = {'type': 'assistant', 'uuid': 'e', 'isApiErrorMessage': True, 'error': 'PRIVATE',
                 'message': {'content': [{'type': 'thinking', 'text': 'SECRET'}]}}
        user, failure = claude_model.transcript([prompt, error])
        self.assertEqual(user['role'], 'user')
        self.assertEqual(failure['text'], '模型调用失败')
        self.assertNotIn('PRIVATE', str(failure))


class ClaudeDetailTurns(unittest.IsolatedAsyncioTestCase):
    async def test_code_and_cowork_details_include_native_terminal_results(self):
        with tempfile.TemporaryDirectory(dir=ROOT/'.tmp') as directory:
            adapter = Claude(Path(directory), auto_connect=False)
            for surface in ('code', 'cowork'):
                for batched in (False, True):
                    with self.subTest(surface=surface, batched=batched):
                        raw = {'sessionId': surface+'-id', 'isRunning': False}
                        session = claude_model.session(surface, raw)
                        adapter.index = {session['id']: session}
                        transcript = [{'type': 'assistant', 'message': {'role': 'assistant', 'content': 'answer'}}, result()]
                        history = 'mobileHistory' if surface == 'code' else 'mobileTranscriptWindow'
                        adapter.desktop = Mock(connected=True, capabilities={surface: ['mobileDetail', history] if batched else ['getSession','getTranscript']})
                        adapter.desktop.call = AsyncMock(return_value={'session': raw, 'transcript': transcript,
                                                                        'contextUsageStatus': 'unsupported'})
                        if not batched:
                            with self.assertRaisesRegex(BridgeUnavailable, '详情协议'):
                                await adapter.dispatch('detail', session['id'], {})
                            adapter.desktop.call.assert_not_called()
                            continue
                        value = await adapter.dispatch('detail', session['id'], {})
                        self.assertEqual(value['turns'], [{'turnId': 'native-result', 'status': 'completed'}])
                        self.assertEqual([message['text'] for message in value['messages']], ['answer'])


if __name__ == '__main__':
    unittest.main()
