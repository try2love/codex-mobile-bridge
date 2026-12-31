import json
import sqlite3
import tempfile
import threading
import unittest
from pathlib import Path
from unittest import mock

from bridge.clients.antigravity.adapter import Antigravity
from bridge.clients.antigravity.cli_session import AntigravityCli
from bridge.clients.antigravity.model import gateway_id, normalize_steps
from bridge.clients.errors import BridgeUnavailable
from bridge.clients.manager import DesktopSessions

ROOT = Path(__file__).resolve().parents[1]
CID = '11111111-2222-4333-8444-555555555555'


def _write_transcript(surface_root, cid, steps):
    logs = surface_root / 'brain' / cid / '.system_generated' / 'logs'
    logs.mkdir(parents=True, exist_ok=True)
    with (logs / 'transcript.jsonl').open('w', encoding='utf-8') as stream:
        for row in steps:
            stream.write(json.dumps(row, ensure_ascii=False) + '\n')


def _create_db(surface_root, rows):
    surface_root.mkdir(parents=True, exist_ok=True)
    db = surface_root / 'conversation_summaries.db'
    conn = sqlite3.connect(db)
    try:
        conn.execute(
            'CREATE TABLE conversation_summaries ('
            'conversation_id TEXT PRIMARY KEY, title TEXT, preview TEXT, step_count INTEGER, '
            'last_modified_time TEXT, workspace_uris TEXT, status TEXT, source TEXT, '
            'project_id TEXT, parent_conversation_id TEXT, nesting_depth INTEGER, '
            'not_fully_idle INTEGER, killed INTEGER, agent_name TEXT)'
        )
        conn.executemany(
            'INSERT INTO conversation_summaries VALUES (?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?)',
            rows,
        )
        conn.commit()
    finally:
        conn.close()


class AntigravityContextWindowAndTurnTests(unittest.TestCase):
    def setUp(self):
        (ROOT / '.tmp').mkdir(exist_ok=True)
        self.temp = tempfile.TemporaryDirectory(dir=ROOT / '.tmp')
        self.addCleanup(self.temp.cleanup)
        self.home = Path(self.temp.name) / 'home'
        self.directory = Path(self.temp.name) / 'bridge'
        self.root = self.home / '.gemini' / 'antigravity'
        _create_db(self.root, [(
            CID, 'Context Chat', 'hi', 3, '2026-11-19T10:00:00Z', '[]',
            'CASCADE_RUN_STATUS_IDLE', '', '', '', 0, 0, 0, '',
        )])

    def test_process_cache_miss_uses_native_surface_without_reading_the_account(self):
        for surface in ('cli', 'ide'):
            root = self.home / '.gemini' / ('antigravity-' + surface)
            _create_db(root, [(CID, surface, 'hi', 3, '2026-12-10T00:00:00Z', '[]',
                               'CASCADE_RUN_STATUS_IDLE', '', '', '', 0, 0, 0, '')])
            _write_transcript(root, CID, [
                {'step_index': 0, 'type': 'USER_INPUT', 'content': 'hi'},
                {'step_index': 1, 'type': 'PLANNER_RESPONSE', 'tool_calls': [
                    {'name': 'run_command', 'args': {'CommandLine': '"ls"'}}]},
                {'step_index': 2, 'type': 'PLANNER_RESPONSE', 'content': surface},
            ])
        settings = self.directory / 'desktop-sessions/settings.json'
        settings.parent.mkdir(parents=True)
        settings.write_text(json.dumps({'antigravityHome': str(self.home), 'enabled': {'antigravity': True}}))
        manager = DesktopSessions(self.directory)
        self.addCleanup(manager.close)
        adapter = manager.adapters['antigravity']
        with mock.patch.multiple(adapter.cli, available=mock.Mock(return_value=True),
                                 waiting_state_by_cid=mock.Mock(return_value=({}, set())),
                                 annotations_for=mock.Mock(return_value={}),
                                 trajectory_known=mock.Mock(return_value=True),
                                 resolve_model_display=mock.Mock(return_value=('', '', '')),
                                 context_window_metadata=mock.Mock(return_value=None),
                                 current_model_quota=mock.Mock(return_value={}),
                                 call_ls_rpc=mock.Mock(side_effect=AssertionError('unexpected RPC'))), \
                mock.patch.object(adapter.cli, 'step_count_for', return_value=3) as count, \
                mock.patch.object(adapter, 'account_scope', return_value='fixture') as account:
            for surface in ('cli', 'ide'):
                with self.subTest(surface=surface):
                    sid = gateway_id(surface, CID)
                    page = manager.history_sync('antigravity', sid, 'recent', {})
                    self.assertTrue(account.called)
                    key = page['turns'][0]['processes'][0]['key']
                    account.reset_mock()
                    count.reset_mock()
                    manager.history_views.clear()
                    process = manager.history_sync('antigravity', sid, 'process', {'key': key})
                    self.assertTrue(process['rows'])
                    count.assert_called_with(CID, surface=surface)
                    account.assert_not_called()

    def test_context_window_negative_cache_is_bounded_and_retries_after_ttl(self):
        cli = AntigravityCli(self.directory)
        clock = [100.0]
        with mock.patch('bridge.clients.antigravity.cli_session.time.monotonic', side_effect=lambda: clock[0]), \
             mock.patch.object(cli, 'call_ls_rpc', side_effect=BridgeUnavailable('fixture down')) as rpc:
            for index in range(200):
                with self.assertRaises(BridgeUnavailable):
                    cli.context_window_metadata(str(index), step_count=1)
                self.assertLessEqual(len(cli._context_window_cache), 128)
            clock[0] = 114.9
            self.assertIsNone(cli.context_window_metadata('199', step_count=1))
            self.assertEqual(rpc.call_count, 200)
            clock[0] = 115.0
            with self.assertRaises(BridgeUnavailable):
                cli.context_window_metadata('199', step_count=1)
            self.assertEqual(rpc.call_count, 201)
            with self.assertRaises(BridgeUnavailable):
                cli.context_window_metadata('199', step_count=2)
            self.assertEqual(rpc.call_count, 202)
            cli._invalidate_trajectories_cache('app')
            self.assertFalse(cli._context_window_cache)
            with self.assertRaises(BridgeUnavailable):
                cli.context_window_metadata('199', step_count=2)
            self.assertEqual(rpc.call_count, 203)

    def test_detail_enriches_context_window_when_live_and_falls_back_gracefully(self):
        _write_transcript(self.root, CID, [
            {'step_index': 0, 'type': 'USER_INPUT', 'content': 'hello', 'created_at': '2026-11-19T10:00:00Z'},
            {
                'step_index': 1, 'type': 'PLANNER_RESPONSE', 'content': 'world',
                'input_tokens': 2500, 'cache_read_tokens': 97500, 'output_tokens': 300,
                'created_at': '2026-11-19T10:00:05Z',
            },
        ])
        adapter = Antigravity(self.directory, home=self.home)
        self.addCleanup(adapter.close)
        sid = gateway_id('app', CID)
        gen_meta = {
            'generatorMetadata': [
                {'chatModel': {'chatStartMetadata': {'contextWindowMetadata': {'maxContextTokens': 128000, 'estimatedTokensUsed': 10000}}}},
                {'chatModel': {'chatStartMetadata': {'contextWindowMetadata': {'maxContextTokens': 256000, 'estimatedTokensUsed': 100000}}}},
            ]
        }

        with mock.patch.object(adapter.cli, 'available', return_value=True), \
                mock.patch.object(adapter.cli, 'call_ls_rpc', side_effect=lambda m, p=None, *, surface='app': (
                    gen_meta if m == 'GetCascadeTrajectoryGeneratorMetadata' else {}
                )):
            detail = adapter.call('detail', sid)
            ctx = detail['session']['contextUsage']
            self.assertEqual(ctx['usedTokens'], 100000)
            self.assertEqual(ctx['contextWindow'], 256000)
            self.assertEqual(ctx['outputTokens'], 300)

        # Repeated detail poll with unchanged stepCount reuses cache
        rpc_calls = []
        def counted_rpc(m, p=None, *, surface='app'):
            rpc_calls.append(m)
            return gen_meta if m == 'GetCascadeTrajectoryGeneratorMetadata' else {}

        with mock.patch.object(adapter.cli, 'available', return_value=True), \
                mock.patch.object(adapter.cli, 'call_ls_rpc', side_effect=counted_rpc):
            detail = adapter.call('detail', sid)
            self.assertEqual(detail['session']['contextUsage']['contextWindow'], 256000)
            self.assertNotIn('GetCascadeTrajectoryGeneratorMetadata', rpc_calls)

        # RPC failure after cache invalidation must not break detail view
        adapter.cli._invalidate_trajectories_cache('app')
        failed_calls = []
        def failing_rpc(m, p=None, *, surface='app'):
            failed_calls.append(m)
            if m == 'GetCascadeTrajectoryGeneratorMetadata':
                raise BridgeUnavailable('down')
            return {}
        with mock.patch.object(adapter.cli, 'available', return_value=True), \
                mock.patch.object(adapter.cli, 'call_ls_rpc', side_effect=failing_rpc):
            detail = adapter.call('detail', sid)
            self.assertIsNone(detail['session']['contextUsage']['contextWindow'])
            self.assertEqual(failed_calls.count('GetCascadeTrajectoryGeneratorMetadata'), 1)
            # Subsequent poll with unchanged stepCount reuses negative cache instead of hammering RPC
            detail = adapter.call('detail', sid)
            self.assertIsNone(detail['session']['contextUsage']['contextWindow'])
            self.assertEqual(failed_calls.count('GetCascadeTrajectoryGeneratorMetadata'), 1)

        # Transcript without token counters still synthesizes contextUsage from estimatedTokensUsed
        adapter.cli._invalidate_trajectories_cache('app')
        _write_transcript(self.root, CID, [
            {'step_index': 0, 'type': 'USER_INPUT', 'content': 'hello', 'created_at': '2026-11-19T10:00:00Z'},
        ])
        with mock.patch.object(adapter.cli, 'available', return_value=True), \
                mock.patch.object(adapter.cli, 'call_ls_rpc', side_effect=lambda m, p=None, *, surface='app': (
                    gen_meta if m == 'GetCascadeTrajectoryGeneratorMetadata' else {}
                )):
            detail = adapter.call('detail', sid)
            self.assertEqual(detail['session']['contextUsage'], {
                'usedTokens': 100000,
                'contextWindow': 256000,
                'measurement': 'session',
                'estimated': True,
            })

    def test_completion_matches_native_boundary_and_caches_only_the_clock(self):
        adapter = Antigravity(self.directory, home=self.home)
        row = {'nativeId': CID, 'surfaceDirKey': 'app', 'lastUserInputAt': 1767225600500,
               'lastUserInputStepIndex': 4, 'stepCount': 7}
        steps = [
            {'step_index': 4, 'type': 'USER_INPUT', 'content': 'Ask', 'created_at': '2026-01-01T00:00:00Z'},
            {'step_index': 5, 'type': 'GENERIC', 'status': 'RUNNING'},
            {'step_index': 6, 'type': 'PLANNER_RESPONSE', 'status': 'DONE', 'content': 'Ok',
             'created_at': '2026-01-01T00:02:10Z'},
        ]
        def page():
            messages, turns, _ = normalize_steps(steps)
            # The store may return separate message copies from cache.
            return {'messages': [dict(item) for item in messages], 'turns': turns, '_lastStepIndex': 6}
        raw = {'type': 'CORTEX_STEP_TYPE_PLANNER_RESPONSE', 'status': 'CORTEX_STEP_STATUS_DONE',
               'metadata': {'sourceTrajectoryStepInfo': {'stepIndex': 6}, 'createdAt': '2026-01-01T00:02:10.5Z',
                            'completedAt': '2026-01-01T00:02:15.500123456Z'}}
        with mock.patch.object(adapter.cli, 'source_identity', return_value='owner') as owner, \
                mock.patch.object(adapter.cli, 'review_steps', return_value=[raw]) as get:
            for _ in range(2):
                result = page()
                adapter._turn_clock(row, result, live=True)
                timeline = DesktopSessions._project_history([result['messages']], result, False, True)
                self.assertEqual(timeline.rows[-1]['turnCompletedAt'] - timeline.rows[0]['turnStartedAt'], 135000)
            get.assert_called_once_with(CID, 6, 7, surface='app', expected_identity='owner')
            for stale in (dict(row, lastUserInputStepIndex=3), dict(row, stepCount=8)):
                result = page()
                adapter._turn_clock(stale, result, live=True)
                self.assertNotIn('completedAt', result['turns'][0])
            owner.return_value = 'different'
            get.return_value = [dict(raw, status='CORTEX_STEP_STATUS_RUNNING')]
            result = page()
            adapter._turn_clock(row, result, live=True)
            self.assertNotIn('completedAt', result['turns'][0])
            self.assertEqual(get.call_count, 2)

    def test_parallel_completion_read_survives_activity_event_and_reuses_native_step(self):
        cli = AntigravityCli(home=self.home)
        entered, release = threading.Event(), threading.Event()
        def read_step(*args, **kwargs):
            entered.set()
            release.wait(3)
            return [{'type': 'CORTEX_STEP_TYPE_PLANNER_RESPONSE', 'status': 'CORTEX_STEP_STATUS_DONE',
                     'metadata': {'createdAt': '2026-01-01T00:02:08Z', 'completedAt': '2026-01-01T00:02:15Z'}}]
        ends = []
        def read():
            ends.append(cli.last_completion(CID, 6, 1767225728, 1767225600542, surface='app'))
        with mock.patch.object(cli, 'source_identity', return_value='owner'), \
                mock.patch.object(cli, 'review_steps', side_effect=read_step) as get:
            first, second = threading.Thread(target=read), threading.Thread(target=read)
            first.start()
            self.assertTrue(entered.wait(2))
            cli.activity_changed('app')
            pending = next(iter(cli._completion_pending.values()))
            waiting = threading.Event()
            original_wait = pending.wait
            def join(timeout):
                waiting.set()
                return original_wait(timeout)
            with mock.patch.object(pending, 'wait', side_effect=join):
                second.start()
                try:
                    self.assertTrue(waiting.wait(2))
                finally:
                    release.set()
                    first.join(3)
                    second.join(3)
            self.assertEqual(ends, [1767225735000, 1767225735000])
            get.assert_called_once()
            self.assertFalse(cli._completion_pending)

    def test_legacy_summary_matches_visible_last_input_only_at_the_native_tail(self):
        adapter = Antigravity(self.directory, home=self.home)
        row = {'nativeId': CID, 'surfaceDirKey': 'app', 'lastUserInputAt': 1767225600542, 'stepCount': 6}
        steps = [
            {'step_index': 0, 'type': 'USER_INPUT', 'content': 'Wait', 'created_at': '2026-01-01T00:00:00Z'},
            {'step_index': 3, 'type': 'PLANNER_RESPONSE', 'status': 'DONE', 'content': 'Waiting'},
            {'step_index': 4, 'type': 'SYSTEM_MESSAGE', 'content': 'Wake up'},
            {'step_index': 5, 'type': 'PLANNER_RESPONSE', 'status': 'DONE', 'content': 'Ok',
             'created_at': '2026-01-01T00:02:08Z'},
        ]
        def page():
            messages, turns, _ = normalize_steps(steps)
            return {'messages': messages, 'turns': turns, '_lastStepIndex': 5}
        with mock.patch.object(adapter.cli, 'last_completion', return_value=1767225735027) as get:
            for invalid in (dict(row, lastUserInputAt=row['lastUserInputAt'] + 1000), dict(row, lastUserInputStepIndex=1)):
                adapter._turn_clock(invalid, page(), live=True)
            partial = page()
            partial['turns'][0]['messages'].pop(0)
            adapter._turn_clock(row, partial, live=True)
            get.assert_not_called()
            result = page()
            adapter._turn_clock(row, result, live=True)
            get.assert_called_once_with(CID, 6, 1767225728, 1767225600542, surface='app')
            self.assertEqual(result['messages'][-1]['turnCompletedAt'], 1767225735027)

    def test_normalize_steps_emits_system_messages_without_inferred_turn_clocks(self):
        steps = [
            {'step_index': 0, 'type': 'USER_INPUT', 'content': 'Ask', 'created_at': '2026-11-19T10:00:00Z'},
            {'step_index': 1, 'type': 'SYSTEM_MESSAGE', 'content': 'Workspace reminder', 'created_at': '2026-11-19T10:00:01Z'},
            {'step_index': 2, 'type': 'PLANNER_RESPONSE', 'content': 'Working...', 'created_at': '2026-11-19T10:00:02Z'},
            {'step_index': 3, 'type': 'PLANNER_RESPONSE', 'content': 'Final answer', 'created_at': '2026-11-19T10:00:10Z'},
        ]
        messages, turns, _ = normalize_steps(steps, session_active=False)
        self.assertEqual(len(turns), 1)
        sys_msg = next(m for m in messages if m['id'] == 'step-1-system')
        self.assertEqual(sys_msg['role'], 'activity')
        self.assertEqual(sys_msg['kind'], 'context')
        self.assertEqual(sys_msg['title'], '系统消息')
        self.assertEqual(sys_msg['text'], 'Workspace reminder')

        assistants = [m for m in messages if m['role'] == 'assistant']
        self.assertEqual([a['phase'] for a in assistants], ['commentary', 'final_answer'])
        for msg in messages:
            self.assertEqual(msg['turnId'], 'turn-0')
            self.assertEqual(msg['turnStatus'], 'completed')
            self.assertNotIn('turnStartedAt', msg)
            self.assertNotIn('turnCompletedAt', msg)

        active_msgs, _, _ = normalize_steps(steps, session_active=True)
        for msg in active_msgs:
            self.assertEqual(msg['turnStatus'], 'inProgress')
            self.assertNotIn('turnCompletedAt', msg)
        self.assertEqual([m['phase'] for m in active_msgs if m['role'] == 'assistant'], ['commentary', 'commentary'])

        # Idle native state supersedes an old RUNNING compact snapshot, without inventing clocks.
        with_running_step = [
            {'step_index': 0, 'type': 'USER_INPUT', 'content': 'Ask', 'created_at': '2026-11-19T10:00:00Z'},
            {'step_index': 1, 'type': 'GENERIC', 'status': 'RUNNING', 'content': 'bg', 'created_at': '2026-11-19T10:00:01Z'},
            {'step_index': 2, 'type': 'PLANNER_RESPONSE', 'content': 'Done', 'created_at': '2026-11-19T10:00:06Z'},
        ]
        idle_msgs, idle_turns, _ = normalize_steps(with_running_step, session_active=False)
        final = next(m for m in idle_msgs if m['role'] == 'assistant')
        self.assertEqual(final['turnStatus'], 'completed')
        self.assertEqual(final['phase'], 'final_answer')
        self.assertEqual(idle_turns[0]['status'], final['turnStatus'])
        self.assertNotIn('turnStartedAt', final)
        self.assertNotIn('turnCompletedAt', final)

    def test_partial_missing_or_reversed_step_clocks_never_become_turn_duration(self):
        variants = [
            [{'step_index': 20, 'type': 'PLANNER_RESPONSE', 'content': 'Partial answer',
              'created_at': '2026-11-19T10:00:10Z'}],
            [{'step_index': 0, 'type': 'USER_INPUT', 'content': 'Missing clock'},
             {'step_index': 1, 'type': 'PLANNER_RESPONSE', 'content': 'Answer'}],
            [{'step_index': 0, 'type': 'USER_INPUT', 'content': 'Ask', 'created_at': '2026-11-19T10:00:10Z'},
             {'step_index': 1, 'type': 'PLANNER_RESPONSE', 'content': 'Answer', 'created_at': '2026-11-19T10:00:00Z'}],
        ]
        for steps in variants:
            with self.subTest(steps=steps):
                messages, turns, _ = normalize_steps(steps)
                for item in messages + turns:
                    self.assertNotIn('turnStartedAt', item)
                    self.assertNotIn('turnCompletedAt', item)

    def test_failed_turn_status_matches_messages_without_success_phase(self):
        messages, turns, _ = normalize_steps([
            {'step_index': 0, 'type': 'USER_INPUT', 'content': 'Ask'},
            {'step_index': 1, 'type': 'PLANNER_RESPONSE', 'status': 'FAILED', 'content': 'Failed response'},
        ])
        self.assertEqual(turns[0]['status'], 'failed')
        for message in messages:
            self.assertEqual(message['turnStatus'], 'failed')
            self.assertNotEqual(message.get('phase'), 'final_answer')

    def test_generator_metadata_streams_large_records_and_caches_404_for_the_step(self):
        import io
        import urllib.error
        cli = AntigravityCli(self.home)
        target = {'address': 'http://127.0.0.1:12345', 'token': 'tok', 'identity': 'id-1'}
        # History reads stream past the control response budget.
        padding = 'x' * (9 * 1024 * 1024)
        large_payload = json.dumps({
            'generatorMetadata': [
                {'pad': padding},
                {'chatModel': {'chatStartMetadata': {'contextWindowMetadata': {'maxContextTokens': 1000000, 'estimatedTokensUsed': 42000}}}},
            ]
        }).encode('utf-8')
        self.assertGreater(len(large_payload), 8 * 1024 * 1024)

        def fake_open(req, timeout=8):
            return io.BytesIO(large_payload)

        with mock.patch('bridge.clients.antigravity.cli_session.endpoint', return_value=target), \
                mock.patch('bridge.clients.antigravity.cli_session.verify_endpoint'), \
                mock.patch.object(cli._opener, 'open', side_effect=fake_open):
            meta = cli.context_window_metadata(CID, step_count=10)
            self.assertEqual(meta, {'contextWindow': 1000000, 'estimatedTokensUsed': 42000})
            with self.assertRaises(BridgeUnavailable):
                cli.call_ls_rpc('GetUserStatus')

        # Expected cold-trajectory HTTP 404 logs at DEBUG (not WARNING) and sticky-negative-caches until step_count changes
        cli._invalidate_trajectories_cache('app')
        clock = [100.0]

        def raise_404(req, timeout=8):
            raise urllib.error.HTTPError(req.full_url, 404, 'Not Found', {}, io.BytesIO(b'not_found'))

        with mock.patch('bridge.clients.antigravity.cli_session.endpoint', return_value=target), \
                mock.patch('bridge.clients.antigravity.cli_session.verify_endpoint'), \
                mock.patch('bridge.clients.antigravity.cli_session.time.monotonic', side_effect=lambda: clock[0]), \
                mock.patch.object(cli._opener, 'open', side_effect=raise_404) as opened:
            with self.assertLogs('bridge.clients.antigravity.cli_session', level='DEBUG') as logs:
                with self.assertRaises(BridgeUnavailable):
                    cli.context_window_metadata(CID, step_count=10)
            self.assertTrue(any('DEBUG' in line and 'HTTP 404' in line for line in logs.output))
            self.assertFalse(any('WARNING' in line for line in logs.output))
            self.assertEqual(opened.call_count, 1)
            # Even well past 15s, unchanged step_count does not spam RPC
            clock[0] = 500.0
            self.assertIsNone(cli.context_window_metadata(CID, step_count=10))
            self.assertEqual(opened.call_count, 1)
            # Advancing step_count retries
            with self.assertRaises(BridgeUnavailable):
                cli.context_window_metadata(CID, step_count=11)
            self.assertEqual(opened.call_count, 2)

    def test_stop_hook_followup_promotes_to_user_turn_without_revert_and_respects_native_fork_points(self):
        boilerplate = (
            'The following is a <SYSTEM_MESSAGE> not actually sent by the user. '
            'It is provided by the system as important information to pay attention to.\n\n'
            '<SYSTEM_MESSAGE>\n'
        )
        steps = [
            {'step_index': 0, 'type': 'USER_INPUT', 'content': 'Initial prompt', 'created_at': '2026-11-26T13:00:00Z'},
            {
                'step_index': 1,
                'type': 'SYSTEM_MESSAGE',
                'content': f'{boilerplate}Stop hook blocked termination: [board] new messages arrived\n</SYSTEM_MESSAGE>',
                'created_at': '2026-11-26T13:01:00Z',
            },
            {'step_index': 3, 'type': 'PLANNER_RESPONSE', 'content': 'First final answer', 'created_at': '2026-11-26T13:02:00Z'},
            {
                'step_index': 4,
                'type': 'SYSTEM_MESSAGE',
                'content': (
                    f'{boilerplate}Stop hook blocked termination: '
                    '手机端发来新追问，请直接继续处理并回复用户：\n\n'
                    '如果我接入富途會好一些嗎？\n保留 </SYSTEM_MESSAGE> 範例段落\n</SYSTEM_MESSAGE>'
                ),
                'created_at': '2026-11-26T13:12:12Z',
            },
            {'step_index': 5, 'type': 'PLANNER_RESPONSE', 'content': 'Checking Futu...', 'created_at': '2026-11-26T13:13:00Z'},
            {'step_index': 6, 'type': 'USER_INPUT', 'content': 'Native second turn', 'created_at': '2026-11-26T13:20:00Z'},
            {'step_index': 7, 'type': 'PLANNER_RESPONSE', 'content': 'Native second answer', 'created_at': '2026-11-26T13:21:00Z'},
        ]
        messages, turns, _ = normalize_steps(steps, session_active=False)
        self.assertEqual([t['turnId'] for t in turns], ['turn-0', 'turn-4', 'turn-6'])

        users = [m for m in messages if m['role'] == 'user']
        self.assertEqual([u['id'] for u in users], ['step-0-user', 'step-4-user', 'step-6-user'])
        self.assertEqual(users[1]['text'], '如果我接入富途會好一些嗎？\n保留 </SYSTEM_MESSAGE> 範例段落')
        # Native USER_INPUT keeps revert metadata; promoted SYSTEM_MESSAGE MUST omit revert metadata
        self.assertEqual(users[0].get('revertStepIndex'), 0)
        self.assertTrue(users[0].get('revertMessageId'))
        self.assertNotIn('revertStepIndex', users[1])
        self.assertNotIn('revertMessageId', users[1])
        self.assertEqual(users[2].get('revertStepIndex'), 6)

        # Non-followup SYSTEM_MESSAGE stays an activity context item
        board_msg = next(m for m in messages if m['id'] == 'step-1-system')
        self.assertEqual((board_msg['role'], board_msg['kind'], board_msg['turnId']), ('activity', 'context', 'turn-0'))

        # Fork points align strictly to native USER_INPUT turn boundaries (step 5 before USER_INPUT 6, and idle end step 7)
        assistants = [m for m in messages if m['role'] == 'assistant']
        self.assertEqual([a['phase'] for a in assistants], ['final_answer', 'final_answer', 'final_answer'])
        self.assertEqual([a.get('forkMessageId') for a in assistants], [None, '5', '7'])

        # valid_fork_steps matches emitted forkMessageId values
        _write_transcript(self.root, CID, steps)
        adapter = Antigravity(self.directory, home=self.home)
        self.addCleanup(adapter.close)
        self.assertEqual(adapter.store.valid_fork_steps(self.root, CID), {5, 7})

        # Reverse pagination snaps to promoted Stop-hook followup turns and hydrates full text
        compact_steps = []
        full_steps = []
        followup_body = '追蹤問題第一段\n\n完整第二段內容（未截斷）'
        prefix = f'{boilerplate}Stop hook blocked termination: 手机端发来新追问，请直接继续处理并回复用户：\n\n'
        for idx in range(150):
            if idx == 0:
                row = {'step_index': idx, 'type': 'USER_INPUT', 'content': 'Turn 0'}
                compact_steps.append(row); full_steps.append(row)
            elif idx == 20:
                compact_steps.append({'step_index': idx, 'type': 'SYSTEM_MESSAGE', 'content': f'{prefix}追蹤問題第一段…', 'truncated_fields': ['content']})
                full_steps.append({'step_index': idx, 'type': 'SYSTEM_MESSAGE', 'content': f'{prefix}{followup_body}\n</SYSTEM_MESSAGE>'})
            elif idx in (130, 134, 138, 142, 146):
                row = {'step_index': idx, 'type': 'USER_INPUT', 'content': f'Turn {idx}'}
                compact_steps.append(row); full_steps.append(row)
            else:
                row = {'step_index': idx, 'type': 'PLANNER_RESPONSE', 'content': f'Reply {idx}'}
                compact_steps.append(row); full_steps.append(row)
        logs_dir = self.root / 'brain' / CID / '.system_generated' / 'logs'
        with (logs_dir / 'transcript.jsonl').open('w', encoding='utf-8') as stream:
            for row in compact_steps:
                stream.write(json.dumps(row, ensure_ascii=False) + '\n')
        with (logs_dir / 'transcript_full.jsonl').open('w', encoding='utf-8') as stream:
            for row in full_steps:
                stream.write(json.dumps(row, ensure_ascii=False) + '\n')
        page = adapter.store.read_transcript_page(self.root, CID, session_active=False)
        self.assertTrue(page['history']['hasMore'])
        self.assertEqual(page['history']['before'], '20')
        first_msg = page['messages'][0]
        self.assertEqual((first_msg['id'], first_msg['role'], first_msg['text']), ('step-20-user', 'user', followup_body))
        self.assertNotIn('revertStepIndex', first_msg)


if __name__ == '__main__':
    unittest.main()
