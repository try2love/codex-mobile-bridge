"""Only native waits and literal, leading sleep instructions own a clock."""
import json
import unittest

from bridge.clients.antigravity.model import normalize_steps
from bridge.clients.claude.model import transcript
from bridge.clients.codex.ipc_json import StoredString
from bridge.clients.deepseek.adapter import messages
from bridge.features.sessions import sync
from bridge.features.sessions.model import normalize_item, normalize_state
from bridge.features.sessions.timeline import Timeline

START = 1798000000000


def view(*items, status='inProgress', **turn):
    return normalize_state({'turns': [{'turnId': 'turn', 'status': status, 'turnStartedAtMs': START - 60000,
                                      'items': [{'type': 'userMessage', 'id': 'q', 'content': 'Hi'}, *items],
                                      **turn}]}, process_bodies=False)


class SleepActivity(unittest.TestCase):
    def test_plan_and_clock_are_independent_of_process_body_loading(self):
        for native, duration in [
            ({'type': 'sleep', 'durationMs': 5400000}, 5400000),
            ({'type': 'dynamicToolCall', 'tool': 'sleep', 'arguments': {'duration_ms': 72000}}, 72000),
            ({'type': 'dynamicToolCall', 'tool': 'clock.sleep', 'arguments': {'durationMs': 500}}, 500),
            *[({'type': 'commandExecution', 'command': command, 'durationMs': 10}, duration)
              for command, duration in [('sleep 120', 120000), ('/bin/sleep 1h 30m', 5400000),
                                        ("/bin/zsh -lc 'sleep 0.5s'", 500), ('sleep 2d', 172800000),
                                        ('pwsh -NoProfile -Command "Start-Sleep -Seconds 60"', 60000),
                                        (r"C:\Windows\System32\WindowsPowerShell\v1.0\powershell.exe -Command 'Start-Sleep 2'", 2000),
                                        ('Start-Sleep -Seconds 1.5', 1500), ('start-sleep -Milliseconds 999', 999)]]
        ]:
            with self.subTest(native=native):
                item = dict(native, id='i', startedAtMs=START, status='inProgress')
                for body in (True, False):
                    row = normalize_item(item, include_body=body)
                    self.assertEqual(row['sleep'], {'durationMs': duration, 'startedAt': START, 'running': True})
                self.assertEqual(normalize_item(native)['sleep'], {'durationMs': duration})
        combined = normalize_item({'type': 'commandExecution', 'command': 'sleep 60 && date', 'status': 'inProgress',
                                   'startedAtMs': START})
        self.assertEqual(combined['sleep'], {'durationMs': 60000, 'prefix': True, 'startedAt': START, 'running': True})
        self.assertEqual(combined['text'], 'sleep 60 && date')

    def test_do_not_execute_or_infer_delays_from_text_unknown_tools_or_timeouts(self):
        for command in ['sleep $x', 'date && sleep 2', 'sleep 5 | tee f', 'echo sleep 60', 'sleep 60 &',
                        'sleep 5 $(date)', 'sleep -1', 'sleep 5ms', 'sleep 0', 'sleep 2\nrm', 'sleep 12; ',
                        'sleep ' + '9' * 8000, 'Start-Sleep -Milliseconds 0.1', 'Start-Sleep -Seconds $delay',
                        'pwsh -Command "echo Start-Sleep 15"', 'notpowershell.exe -Command "Start-Sleep 10"',
                        'sleep 9 &&& date', 'sleep 9999999999999999999999999999', 'sleep 0.0001']:
            self.assertNotIn('sleep', normalize_item({'type': 'commandExecution', 'command': command}), command)
        for item in [{'type': 'mcpToolCall', 'server': 'other', 'tool': 'sleep', 'arguments': {'duration_ms': 1}},
                     {'type': 'dynamicToolCall', 'namespace': 'other', 'tool': 'sleep', 'arguments': {'duration_ms': 1}},
                     {'type': 'collabAgentToolCall', 'tool': 'wait', 'arguments': {'timeout_ms': 12345}},
                     {'type': 'agentMessage', 'text': 'sleep 120'},
                     {'type': 'commandExecution', 'command': 'date', 'aggregatedOutput': 'sleep 2'},
                     *[{'type': 'sleep', 'durationMs': bad} for bad in [True, 0, -1, '60', 1e100, None, {}]]]:
            self.assertNotIn('sleep', normalize_item(item, include_body=False))

    def test_deferred_body_previews_are_not_complete_instructions(self):
        for item in [
            {'type': 'commandExecution', 'command': StoredString('sleep 60', None, 0, 8000, 8000, '', None)},
            {'type': 'dynamicToolCall', 'tool': 'sleep',
             'arguments': StoredString('{"duration_ms":45}', None, 0, 8000, 8000, '', None)},
        ]:
            with self.subTest(kind=item['type']):
                self.assertNotIn('sleep', normalize_item(item, include_body=False))

    def test_native_maps_support_old_and_grouped_shapes_and_reject_stale_or_unproven_waits(self):
        pause = {'type': 'sleep', 'id': 'i', 'durationMs': 90000}
        timing = {'startedAtMs': START, 'completedAtMs': None}
        for timings in [{'i': timing}, {'format': 'grouped', 'groups': {'8': {'i': timing}}}]:
            row = view(pause, itemTimingsById=timings)['turns'][0]['messages'][-1]
            self.assertEqual(row['sleep'], {'durationMs': 90000, 'startedAt': START, 'running': True})
        for data in [view(pause), view(dict(pause, startedAtMs=START), {'id': 'a', 'type': 'agentMessage', 'text': 'next'}),
                     view(dict(pause, startedAtMs=START), {'id': 'r', 'type': 'reasoning', 'summary': []}),
                     view(dict(pause, startedAtMs=START), status='interrupted'),
                     view(dict(pause, startedAtMs=START), turnCompletedAtMs=START + 5000),
                     view(dict(pause, startedAtMs=START), completedItemIds={'i': True}),
                     view(dict(pause, startedAtMs=START), itemTimingsById={'i': {'completedAtMs': START + 1000}}),
                     view(dict(pause, startedAtMs=START, status='failed')),
                     view(dict(pause, startedAtMs=START), itemTimingsById={'i': {'isInProgress': False}}),
                     view(dict(pause, startedAtMs=START, completedAtMs=START - 1))]:
            self.assertFalse(data['turns'][0]['messages'][1]['sleep'].get('running'))
        command = {'type': 'commandExecution', 'id': 'i', 'command': 'sleep 15', 'status': 'inProgress'}
        timed = view(command, commandExecutionStartedAtMsById={'i': START})['turns'][0]['messages'][1]
        self.assertEqual(timed['sleep']['startedAt'], START)
        grouped = {'format': 'grouped', 'groups': {'7': {'::timer': timing}}}
        row = view(dict(pause, id=':timer'), itemTimingsById=grouped)['turns'][0]['messages'][-1]
        self.assertEqual(row['sleep']['startedAt'], START)

    def test_ended_compound_commands_keep_the_plan_without_attributing_later_work_to_sleep(self):
        item = {'type': 'commandExecution', 'command': 'sleep 10 && date', 'startedAtMs': START,
                'completedAtMs': START + 30000, 'durationMs': 30000, 'exitCode': 0}
        self.assertEqual(normalize_item(item)['sleep'], {'durationMs': 10000, 'prefix': True})
        self.assertEqual(normalize_item(dict(item, command='sleep 10'))['sleep'],
                         {'durationMs': 10000, 'elapsedMs': 30000})

    def test_native_timer_uses_the_running_task_then_its_own_wakeup(self):
        sender = '11111111-2222-4333-8444-555555555555/task-8'
        steps = [
            {'step_index': 6, 'type': 'USER_INPUT', 'content': 'wait', 'status': 'DONE'},
            {'step_index': 7, 'type': 'PLANNER_RESPONSE', 'status': 'DONE',
             'tool_calls': [{'name': 'schedule', 'args': {'DurationSeconds': '120', 'Prompt': 'private'}}]},
            {'step_index': 8, 'type': 'GENERIC', 'source': 'MODEL', 'status': 'RUNNING',
             'created_at': '2026-01-01T00:00:00Z',
             'content': 'Started At: ...\nTool is running as a background task with task id: ' + sender},
            {'step_index': 9, 'type': 'PLANNER_RESPONSE', 'status': 'DONE', 'content': 'waiting'},
            {'step_index': 10, 'type': 'SYSTEM_MESSAGE', 'source': 'SYSTEM', 'status': 'DONE',
             'created_at': '2026-01-01T00:02:00Z',
             'content': '<SYSTEM_MESSAGE>\n[Message] timestamp=2026-01-01T00:02:00Z sender=' + sender +
                        ' priority=MESSAGE_PRIORITY_HIGH content=awake\n</SYSTEM_MESSAGE>'},
            {'step_index': 11, 'type': 'PLANNER_RESPONSE', 'status': 'DONE', 'content': 'answer'},
        ]
        def timer(page, live=True):
            return normalize_steps(page, session_active=live)[0][1]['sleep']
        plan = {'durationMs': 120000}
        self.assertEqual(timer(steps[:2]), plan)
        running = {**plan, 'startedAt': 1767225600000, 'running': True}
        self.assertEqual(timer(steps[:4]), running)
        self.assertEqual(timer(steps[:4], False), plan)
        for event in (dict(steps[4], source='MODEL'),
                      dict(steps[4], content=steps[4]['content'].replace('task-8', 'task-9'))):
            self.assertEqual(timer([*steps[:4], event]), running)
        self.assertEqual(timer(steps[:5]), {**plan, 'elapsedMs': 120000})
        self.assertEqual(timer(steps, False), {**plan, 'elapsedMs': 120000})
        for args in ({'DurationSeconds': '12s'}, {'DurationSeconds': '1' * 10000}, {'DurationSeconds': True},
                     {'DurationSeconds': '0'}, {'DurationSeconds': '5', 'CronExpression': '0 0 * * *'}):
            rows = normalize_steps([steps[0], dict(steps[1], tool_calls=[{'name': 'schedule', 'args': args}])])[0]
            self.assertNotIn('sleep', rows[1])

    def test_an_empty_native_result_ends_only_the_identified_concurrent_wait(self):
        calls = [{'id': key, 'name': 'run_command', 'args': {'CommandLine': 'sleep 2'},
                  'startedAtMs': START, 'status': 'RUNNING'} for key in ('first', 'second')]
        rows, _, _ = normalize_steps([{'step_index': 1, 'type': 'PLANNER_RESPONSE', 'tool_calls': calls},
                                      {'step_index': 2, 'type': 'TOOL_RESPONSE', 'status': 'DONE',
                                       'tool_call_id': 'second'}], session_active=True)
        self.assertTrue(rows[0]['sleep']['running'])
        self.assertEqual(rows[1]['sleep'], {'durationMs': 2000})
        dsh = messages([{'event': {'type': 'tool/call', 'seq': 1, 'data': {'name': 'bash',
                    'input': {'command': 'sleep 2'}, 'toolCallId': 'a', 'startedAtMs': START, 'status': 'running'}}},
                        {'event': {'type': 'tool/result', 'seq': 2, 'data': {'toolCallId': 'a'}}}])
        self.assertEqual(dsh[0]['sleep'], {'durationMs': 2000})

    def test_matching_native_tool_clocks_work_across_desktop_adapters(self):
        call = {'type': 'tool_use', 'id': 'timer', 'name': 'Bash', 'input': {'command': 'sleep 2'},
                'status': 'running', 'startedAtMs': START}
        done = {'type': 'tool_result', 'tool_use_id': 'timer', 'completedAtMs': START + 2005}
        event = {'type': 'assistant', 'message': {'content': [call]}}
        for rows in [transcript([event, {'type': 'user', 'message': {'content': [done]}}]),
                     messages([{'event': {'type': 'tool/call', 'seq': 1, 'data': dict(call, toolCallId='timer')}},
                               {'event': {'type': 'tool/result', 'seq': 2, 'data': dict(done, toolCallId='timer')}}])]:
            self.assertEqual(rows[0]['sleep'], {'durationMs': 2000, 'elapsedMs': 2005})
        self.assertEqual(transcript([event])[0]['sleep'],
                         {'durationMs': 2000, 'startedAt': START, 'running': True})
        from bridge.clients.zcode.adapter import project_snapshot
        row = {**call, 'kind': 'toolCall', 'rowId': 1, 'toolName': 'Bash', 'visibility': 'visible'}
        snapshot = {'sessionId': 'sess_test', 'revision': 1, 'seq': 1, 'logEpoch': 'epoch',
                    'control': {'activeWorks': []}, 'pendingInteractions': [], 'queue': {'items': []},
                    'rows': {'totalCount': 1, 'window': [row]}}
        self.assertTrue(project_snapshot(snapshot, '')['messages'][0]['sleep']['running'])
        row.update(status='success', completedAtMs=START + 2005)
        self.assertEqual(project_snapshot(snapshot, '')['messages'][0]['sleep'],
                         {'durationMs': 2000, 'elapsedMs': 2005})

    def test_collapsed_metadata_changes_versions_without_changing_identity_or_leaking_input(self):
        timeline = Timeline()
        pause = {'type': 'sleep', 'id': 'i', 'durationMs': 45000, 'private': 'never-send-in-metadata'}
        def project(seq, timing):
            timeline.update(dict(view(pause, itemTimingsById={'i': timing}), sequence=seq), conversation=True)
            return sync.page(timeline, 'recent', indexOnly=True)
        page = project(1, {'startedAtMs': START})
        group = page['turns'][0]['processes'][0]
        row, = sync.process(timeline, key=group['key'])['rows']
        self.assertEqual(row['sleep'], group['sleep'])
        self.assertEqual(page['index'][-1]['sleep'], group['sleep'])
        self.assertNotIn('never-send', json.dumps(page))
        self.assertIn('never-send', sync.body(timeline, key=row['key'])['text'])
        self.assertEqual(sync.body(timeline, key=row['key'])['sleep'], row['sleep'])
        done = project(2, {'startedAtMs': START, 'completedAtMs': START + 17000})
        self.assertNotEqual(page['version'], done['version'])
        self.assertNotIn('sleep', done['turns'][0]['processes'][0])
        updated, = sync.process(timeline, key=group['key'], known={row['key']: row['version']})['rows']
        self.assertEqual(updated['key'], row['key'])
        self.assertEqual(updated['sleep'], {'durationMs': 45000, 'elapsedMs': 17000})

    def test_stored_tool_inputs_are_static_and_keep_the_original_result(self):
        for name, args in [('sleep', {'duration_ms': 15000}), ('exec_command', {'cmd': 'sleep 15'})]:
            call = {'type': 'function_call', 'name': name, 'call_id': 'id', 'arguments': json.dumps(args)}
            result = {'type': 'function_call_output', 'call_id': 'id', 'output': 'done'}
            for lazy in (True, False):
                data = normalize_state({'turns': [{'status': 'inProgress', 'items': [call, result]}]},
                                       process_bodies=not lazy)
                row, = data['turns'][0]['messages']
                self.assertEqual(row['sleep'], {'durationMs': 15000})
                if not lazy:
                    self.assertEqual(row['output'], 'done')

    def test_desktop_inputs_share_the_literal_decoder_results_do_not_start_clocks(self):
        claude = transcript([{'type': 'assistant', 'uuid': 'a', 'message': {'role': 'assistant', 'content': [
            {'type': 'tool_use', 'id': 'i', 'name': 'Bash', 'input': {'command': 'sleep 2'}}]}},
            {'type': 'user', 'message': {'role': 'user', 'content': [
                {'type': 'tool_result', 'tool_use_id': 'i', 'content': 'sleep 99'}]}}])
        agy, _, _ = normalize_steps([{'step_index': 1, 'type': 'PLANNER_RESPONSE',
                                  'tool_calls': [{'name': 'run_command', 'args': {'CommandLine': 'sleep 2'}}]}])
        dsh = messages([{'event': {'type': 'tool/call', 'seq': 1, 'data': {
            'name': 'pwsh', 'input': {'command': 'Start-Sleep -Milliseconds 2000'}}}}])
        for row in (claude[0], agy[0], dsh[0]):
            self.assertEqual(row['sleep'], {'durationMs': 2000})
        self.assertNotIn('sleep', claude[1])
