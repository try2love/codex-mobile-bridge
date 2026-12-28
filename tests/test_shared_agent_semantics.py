"""Shared activity presentation uses native fields without rewriting saved text."""
import json
from pathlib import Path
import tempfile
import unittest

from bridge.clients.antigravity.model import normalize_steps
from bridge.clients.antigravity.store import AntigravityStore
from bridge.clients.claude.model import transcript
from bridge.clients.deepseek.adapter import messages as dsh_messages
from bridge.clients.manager import DesktopSessions
from bridge.clients.zcode.adapter import project_snapshot
from bridge.clients.zcode.history import _process_part
from bridge.features.sessions import sync
from bridge.features.sessions.timeline import Timeline


class SharedActivitySemantics(unittest.TestCase):
    def test_step_status_survives_process_projection_without_inheriting_turn_state(self):
        for status in ('running', 'completed', None):
            step = {'name': 'test', **({'status': status} if status else {})}
            dsh, = dsh_messages([{'event': {'seq': 1, 'type': 'tool/call', 'data': step}}])
            ag, _, _ = normalize_steps([{'step_index': 0, 'type': 'PLANNER_RESPONSE', 'tool_calls': [step]}])
            native = dict(step, rowId=1, kind='toolCall', visibility='visible', inputText='test')
            zcode, = project_snapshot({'sessionId': 'fixture', 'revision': 1, 'seq': 1, 'logEpoch': 'epoch',
                'rows': {'totalCount': 1, 'window': [native]}, 'pendingInteractions': []}, '/synthetic')['messages']
            for message in (dsh, ag[0], zcode):
                message.update(turnId='current', turnStatus='inProgress')
                timeline = Timeline()
                timeline.update({'sequence': 1, 'turns': DesktopSessions._history_turns([message], {})}, conversation=True)
                key, = timeline.process_groups
                row, = sync.process(timeline, key=key)['rows']
                self.assertEqual(row.get('status'), status)
                self.assertEqual(row['turnStatus'], 'inProgress')

    def assert_parts(self, message, expected_input, expected_output):
        """Exercise the production process/body routes, including Unicode offsets."""
        timeline = Timeline()
        timeline.update({'sequence': 1, 'turns': DesktopSessions._history_turns([message], {})}, conversation=True)
        group, = timeline.process_groups
        row, = sync.process(timeline, key=group)['rows']
        body = sync.body(timeline, key=row['key'])
        self.assertEqual(body['text'], message['text'])
        self.assertEqual(body['activityInputLength'], row['activityInputLength'])
        self.assertEqual(body['activityOutputOffset'], row['activityOutputOffset'])
        self.assertEqual(body['text'][:body['activityInputLength']], expected_input)
        self.assertEqual(body['text'][body['activityOutputOffset']:], expected_output)

    def test_claude_keeps_call_and_result_identity_text_and_native_tool_status(self):
        params = {'command': "printf '🦊\\n\\nready'", 'description': 'Read output'}
        source = [
            {'type': 'assistant', 'uuid': 'call-event', 'message': {'role': 'assistant', 'content': [
                {'type': 'tool_use', 'id': 'tool-id', 'name': 'Bash', 'input': params}]}},
            {'type': 'user', 'uuid': 'receipt-event', 'message': {'role': 'user', 'content': [
                {'type': 'tool_result', 'tool_use_id': 'tool-id', 'content': '🦊\n\nready', 'is_error': False}]}},
        ]
        call, receipt = transcript(source)
        self.assertEqual([call['id'], receipt['id']], ['call-event:tool:0', 'receipt-event:result:0'])
        self.assertEqual(call['text'], json.dumps(params, ensure_ascii=False, indent=2))
        self.assertEqual(receipt['text'], '🦊\n\nready')
        self.assertEqual([call['toolName'], receipt['toolName']], ['Bash', 'Bash'])
        self.assertEqual([call['status'], receipt['status']], ['completed', 'completed'])
        self.assert_parts(call, call['text'], '')
        self.assert_parts(receipt, '', receipt['text'])
        self.assertNotIn('toolName', transcript(source[1:])[0])
        source[1]['message']['content'][0]['is_error'] = True
        self.assertEqual([row['status'] for row in transcript(source)], ['failed', 'failed'])
        del source[1]['message']['content'][0]['is_error']
        uncertain_call, uncertain_result = transcript(source)
        self.assertEqual(uncertain_call['status'], '')
        self.assertNotIn('status', uncertain_result)
        del source[0]['message']['content'][0]['name']
        self.assertTrue(all('toolName' not in row for row in transcript(source)))

    def test_claude_compaction_requires_the_native_event_and_has_stable_identity(self):
        event = {'type': 'system', 'subtype': 'compact_boundary', 'timestamp': '2026-12-09T10:00:00Z',
                 'compactMetadata': {'trigger': 'manual', 'preTokens': 200000}}
        row, = transcript([event])
        self.assertEqual((row['kind'], row['status'], row['text']), ('contextCompaction', 'completed', ''))
        prefix = {'type': 'user', 'uuid': 'prompt', 'message': {'role': 'user', 'content': '/compact'}}
        self.assertEqual(transcript([prefix, event])[-1]['id'], row['id'])
        self.assertFalse(any(item.get('kind') == 'contextCompaction' for item in transcript([prefix])))

    def test_dsh_separate_tool_events_keep_their_native_json_without_guessing_names(self):
        call_data = {'name': 'bash', 'input': {'command': 'echo 🦊\n\necho end'}}
        result_data = {'text': 'Read computer output\n\n🦊'}
        call, receipt = dsh_messages([
            {'event': {'type': 'tool/call', 'seq': 1, 'data': call_data}},
            {'event': {'type': 'tool/result', 'seq': 2, 'data': result_data}},
        ])
        self.assertEqual(call['text'], json.dumps(call_data, ensure_ascii=False, indent=2))
        self.assertEqual(receipt['text'], json.dumps(result_data, ensure_ascii=False, indent=2))
        self.assertNotIn('toolName', receipt)
        self.assertNotIn('status', receipt)
        self.assert_parts(call, call['text'], '')
        self.assert_parts(receipt, '', receipt['text'])

    def test_zcode_native_snapshot_and_saved_parts_keep_original_separators(self):
        params = {'command': 'echo 🦊\n\necho end'}
        output = 'first\n\n🦊\nlast'
        native = {'rowId': 4, 'kind': 'toolCall', 'visibility': 'visible', 'toolName': 'Bash',
                  'input': params, 'output': output, 'error': 'native tool warning'}
        snapshot = {'sessionId': 'fixture', 'revision': 1, 'seq': 1, 'logEpoch': 'epoch',
                    'rows': {'totalCount': 1, 'window': [native]}, 'pendingInteractions': []}
        live, = project_snapshot(snapshot, '/synthetic')['messages']
        saved = _process_part({'id': 'fixture', 'data': json.dumps(
            {'type': 'tool', 'tool': 'Bash', 'state': {'input': params, 'output': output,
                                                     'error': 'native tool warning', 'status': 'completed'}})}, {})
        input_text = json.dumps(params, ensure_ascii=False)
        self.assertEqual(live['text'], '\n'.join([input_text, output, 'native tool warning']))
        self.assertEqual(saved['text'], '\n\n'.join([input_text, output, 'native tool warning']))
        for row, separator in ((live, '\n'), (saved, '\n\n')):
            self.assertEqual(row['toolName'], 'Bash')
            self.assert_parts(row, input_text, output + separator + 'native tool warning')
        del native['input']
        del native['error']
        result_only, = project_snapshot(snapshot, '/synthetic')['messages']
        self.assert_parts(result_only, '', output)

    def test_antigravity_keeps_recorded_tool_output_marker_and_never_invents_agent_lifecycle(self):
        rows, _, _ = normalize_steps([
            {'step_index': 0, 'type': 'PLANNER_RESPONSE', 'tool_calls': [
                {'id': 'native-call', 'name': 'run_command', 'args': {'CommandLine': 'echo 🦊\n\necho end'}}]},
            {'step_index': 1, 'type': 'TOOL_RESPONSE', 'status': 'DONE', 'content': '🦊\n\nend'},
            {'step_index': 2, 'type': 'TOOL_RESPONSE', 'status': 'DONE', 'content': 'orphan output'},
            {'step_index': 3, 'type': 'PLANNER_RESPONSE', 'tool_calls': [
                {'name': 'invoke_subagent', 'args': {'Role': 'reviewer', 'Prompt': 'check'}}]},
            {'step_index': 4, 'type': 'CHECKPOINT', 'content': 'Saved snapshot'},
        ])
        command = rows[0]
        self.assertEqual(command['toolName'], 'run_command')
        self.assertEqual(command['text'], '$ echo 🦊\n\necho end\n\n--- Output ---\n🦊\n\nend')
        self.assert_parts(command, '$ echo 🦊\n\necho end', '🦊\n\nend')
        self.assert_parts(rows[1], '', 'orphan output')
        self.assertFalse(any(row.get('agentEvent') or row.get('fileSummary') or row.get('kind') == 'contextCompaction' for row in rows))

    def test_cached_latest_process_prefix_keeps_activity_boundaries(self):
        messages = [{'id': str(i), 'role': 'activity', 'text': '🦊\n\noutput', 'turnId': 'native',
                     'turnStatus': 'inProgress', 'activityInputLength': 1, 'activityOutputOffset': 3} for i in range(3)]
        timeline = Timeline()
        timeline.update({'sequence': 1, 'turns': DesktopSessions._history_turns(messages, {})}, conversation=True)
        group, = timeline.process_groups
        previous = sync.process(timeline, key=group)
        current = sync.process(timeline, key=group, limit=1,
                               known={row['key']: row['version'] for row in previous['index']})
        self.assertEqual(len(current['index']), 3)
        self.assertEqual(len(current['rows']), 0)
        for row in current['index']:
            self.assertEqual((row['activityInputLength'], row['activityOutputOffset']), (1, 3))


class NativeTurnCompletionSemantics(unittest.TestCase):
    def test_antigravity_requires_explicit_final_planner_and_continuing_tools_reopen_evidence(self):
        prompt = {'step_index': 0, 'type': 'USER_INPUT', 'content': 'task'}
        planner = {'step_index': 1, 'type': 'PLANNER_RESPONSE', 'status': 'DONE', 'content': 'answer'}
        output = {'step_index': 2, 'type': 'TOOL_RESPONSE', 'status': 'DONE', 'content': 'continued tool output'}
        for steps, known in (([prompt, planner], True), ([prompt, planner, output], False),
                             ([prompt, {**planner, 'tool_calls': [{'name': 'read_file'}]}], False),
                             ([prompt, {**planner, 'status': 'RUNNING'}], False),
                             ([prompt, {key: value for key, value in planner.items() if key != 'status'}], False)):
            with self.subTest(steps=steps):
                messages, turns, _ = normalize_steps(steps)
                self.assertEqual(turns[0]['status'], 'completed')  # Legacy notification contract is unchanged.
                self.assertEqual(turns[0]['completionKnown'], known)
                self.assertTrue(all(message['turnCompletionKnown'] == known for message in messages))
                shared, = DesktopSessions._history_turns(messages, {'status': 'idle'})
                self.assertEqual(shared['completionKnown'], known)

    def test_antigravity_truncated_saved_window_keeps_unknown_completion_and_earlier_error(self):
        with tempfile.TemporaryDirectory(dir=Path(__file__).resolve().parents[1] / '.tmp') as folder:
            root = Path(folder)
            cid = '11111111-2222-4333-8444-555555555555'
            log = root / 'brain' / cid / '.system_generated' / 'logs' / 'transcript.jsonl'
            log.parent.mkdir(parents=True)
            store = AntigravityStore(root / 'scratch', home=root / 'home')
            prefix = [{'step_index': 0, 'type': 'USER_INPUT', 'content': 'task'},
                      {'step_index': 1, 'type': 'PLANNER_RESPONSE', 'status': 'RUNNING', 'content': 'working'}]
            tail = [{'step_index': i, 'type': 'GENERIC', 'status': 'DONE', 'content': 'tool output'} for i in range(2, 310)]
            for event, expected_status, known in ((prefix[1], 'completed', False),
                    ({'step_index': 1, 'type': 'ERROR_MESSAGE', 'error': 'native failure'}, 'failed', True)):
                with self.subTest(event=event):
                    log.write_text(''.join(json.dumps(row) + '\n' for row in [prefix[0], event, *tail]))
                    page = store.read_transcript_page(root, cid)
                    self.assertTrue(page['history']['hasMore'])
                    turn, = page['turns']
                    self.assertEqual((turn['turnId'], turn['status'], turn['completionKnown']), ('turn-0', expected_status, known))
                    self.assertTrue(all(message['turnCompletionKnown'] == known for message in page['messages']))

    def test_antigravity_explicit_error_stays_known_until_a_successful_final_planner(self):
        steps = [{'step_index': 0, 'type': 'USER_INPUT', 'content': 'task'},
                 {'step_index': 1, 'type': 'ERROR_MESSAGE', 'error': 'native failure'},
                 {'step_index': 2, 'type': 'PLANNER_RESPONSE', 'status': 'UNKNOWN', 'content': 'partial'}]
        messages, turns, _ = normalize_steps(steps)
        self.assertEqual((turns[0]['status'], turns[0]['completionKnown']), ('failed', True))
        self.assertTrue(all(message['turnCompletionKnown'] for message in messages))
        _, recovered, _ = normalize_steps([*steps, {'step_index': 3, 'type': 'PLANNER_RESPONSE',
                                                    'status': 'DONE', 'content': 'recovered'}])
        self.assertEqual((recovered[0]['status'], recovered[0]['completionKnown']), ('completed', True))
        _, active, _ = normalize_steps(steps, session_active=True)
        self.assertEqual((active[0]['status'], active[0]['completionKnown']), ('inProgress', False))

    def test_final_answer_idle_disconnect_and_session_error_do_not_prove_completion(self):
        messages = [
            {'id': 'first', 'role': 'user', 'text': 'task'},
            {'id': 'reply', 'role': 'assistant', 'phase': 'final_answer', 'text': 'answer'},
            {'id': 'next', 'role': 'user', 'text': 'next task'},
            {'id': 'error', 'role': 'error', 'text': 'Disconnected'},
        ]
        turns = DesktopSessions._history_turns(messages, {'status': 'idle', 'connected': False, 'error': True})
        self.assertEqual([turn['status'] for turn in turns], ['unknown', 'unknown'])
        self.assertFalse(any(turn['completionKnown'] for turn in turns))
        active = DesktopSessions._history_turns(messages[-2:], {'status': 'active'})[0]
        self.assertEqual((active['status'], active['completionKnown']), ('inProgress', False))

    def test_only_bound_native_terminal_state_marks_a_turn_complete(self):
        for state in ('completed', 'interrupted', 'failed'):
            with self.subTest(state=state):
                message = {'id': 'reply', 'turnId': 'native', 'turnStatus': state,
                           'role': 'assistant', 'text': 'recorded reply'}
                turn, = DesktopSessions._history_turns([message], {})
                self.assertEqual((turn['status'], turn['completionKnown']), (state, True))
                uncertain, = DesktopSessions._history_turns([{**message, 'turnCompletionKnown': False}], {})
                self.assertEqual((uncertain['status'], uncertain['completionKnown']), (state, False))
        unbound, = DesktopSessions._history_turns([{'id': 'reply', 'role': 'assistant', 'text': 'answer'}],
                                                {'turnStatus': 'completed'})
        self.assertFalse(unbound['completionKnown'])


if __name__ == '__main__':
    unittest.main()
