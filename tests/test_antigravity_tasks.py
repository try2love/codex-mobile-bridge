import json
import sqlite3
import tempfile
import unittest
import uuid
from pathlib import Path
from unittest import mock

from bridge.clients.antigravity.adapter import Antigravity
from bridge.clients.antigravity.model import gateway_id
from bridge.clients.errors import BridgeUnavailable, ResumePreflightBlocked
from bridge.clients.manager import DesktopSessions

ROOT = Path(__file__).resolve().parents[1]
CID = '11111111-2222-4333-8444-555555555555'
CHILD_RUN = '22222222-3333-4444-8555-666666666666'
CHILD_DONE = '33333333-4444-4555-8666-777777777777'
OTHER_CID = '44444444-5555-4666-8777-888888888888'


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


class AntigravityTasksTests(unittest.TestCase):
    def setUp(self):
        (ROOT / '.tmp').mkdir(exist_ok=True)
        self.temp = tempfile.TemporaryDirectory(dir=ROOT / '.tmp')
        self.addCleanup(self.temp.cleanup)
        self.home = Path(self.temp.name) / 'home'
        self.directory = Path(self.temp.name) / 'bridge'
        self.root = self.home / '.gemini' / 'antigravity'
        _create_db(self.root, [
            (CID, 'Parent Chat', '', 3, '2026-11-19T10:00:00Z', '[]', 'CASCADE_RUN_STATUS_RUNNING', '', '', '', 0, 1, 0, ''),
            (CHILD_RUN, 'Running Worker', '', 2, '2026-11-19T10:00:02Z', '[]', 'CASCADE_RUN_STATUS_RUNNING', '', '', CID, 1, 1, 0, 'research'),
            (CHILD_DONE, 'Finished Worker', '', 2, '2026-11-19T10:00:01Z', '[]', 'CASCADE_RUN_STATUS_IDLE', '', '', CID, 1, 0, 0, 'research'),
            (OTHER_CID, 'Other Session', '', 1, '2026-11-19T10:00:03Z', '[]', 'CASCADE_RUN_STATUS_RUNNING', '', '', '', 0, 1, 0, ''),
        ])

    def test_capabilities_expose_tasks_and_merge_live_background_tasks_for_owner_only(self):
        adapter = Antigravity(self.directory, home=self.home)
        self.addCleanup(adapter.close)
        sid = gateway_id('app', CID)
        bg_reply = {
            'tasks': [
                {
                    'conversationId': CID,
                    'task': {
                        'taskId': f'{CID}/task-12',
                        'toolName': 'run_command',
                        'toolSummary': 'Run dev server',
                        'stepIndex': 12,
                        'isDaemon': True,
                    },
                },
                {
                    'conversationId': OTHER_CID,
                    'task': {
                        'taskId': f'{OTHER_CID}/task-99',
                        'toolName': 'run_command',
                        'toolSummary': 'Other session task',
                        'stepIndex': 99,
                    },
                },
            ]
        }

        with mock.patch.object(adapter.cli, 'available', return_value=True), \
                mock.patch.object(adapter.cli, 'source_identity', return_value='source'), \
                mock.patch.object(adapter.cli, 'call_ls_rpc', side_effect=lambda m, p=None, *, surface='app', **kw: (
                    bg_reply if m == 'ListBackgroundTasks' else {'trajectorySummaries': {
                        CHILD_RUN: {'status': 'CASCADE_RUN_STATUS_RUNNING',
                                    'trajectoryMetadata': {'parentCascadeId': CID}},
                    }}
                )):
            detail = adapter.call('detail', sid)
            self.assertTrue(detail['capabilities']['tasks'])
            tasks = adapter.call('tasks', sid)['tasks']
            self.assertEqual([t['id'] for t in tasks], ['bg:12', CHILD_RUN, CHILD_DONE])
            self.assertEqual(tasks[0]['title'], '[常驻] Run dev server')
            self.assertEqual([t['cancellable'] for t in tasks], [True, True, False])

        # Offline keeps tasks readable but never cancellable
        with mock.patch.object(adapter.cli, 'available', return_value=False):
            tasks = adapter.call('tasks', sid)['tasks']
            self.assertEqual([(t['id'], t['cancellable']) for t in tasks], [(CHILD_RUN, False), (CHILD_DONE, False)])

    def test_stop_task_stops_background_step_or_child_only_never_parent_or_unrelated(self):
        settings = self.directory / 'desktop-sessions' / 'settings.json'
        settings.parent.mkdir(parents=True)
        settings.write_text(json.dumps({'antigravityHome': str(self.home), 'enabled': {'antigravity': True}}))
        manager = DesktopSessions(self.directory)
        self.addCleanup(manager.close)
        adapter = manager.adapters['antigravity']
        sid = gateway_id('app', CID)
        calls = []

        def fake_rpc(method, payload=None, *, surface='app', expected_identity=None):
            calls.append((method, payload, surface))
            self.assertEqual(expected_identity, 'source')
            if method == 'GetAllCascadeTrajectories':
                return {'trajectorySummaries': {CHILD_RUN: {
                    'status': 'CASCADE_RUN_STATUS_RUNNING', 'trajectoryMetadata': {'parentCascadeId': CID},
                }}}
            if method == 'ListBackgroundTasks':
                return {
                    'tasks': [{
                        'conversationId': CID,
                        'task': {'taskId': f'{CID}/task-12', 'toolSummary': 'Build', 'stepIndex': 12},
                    }]
                }
            return {}

        with mock.patch.object(adapter.cli, 'available', return_value=True), \
                mock.patch.object(adapter.cli, 'source_identity', return_value='source'), \
                mock.patch.object(adapter.cli, 'call_ls_rpc', side_effect=fake_rpc):
            # 1. Stop live background step via CancelCascadeSteps
            res = manager.call('antigravity', 'stop-task', sid, {'id': str(uuid.uuid4()), 'taskId': 'bg:12'})
            self.assertEqual(res['status'], 'accepted')
            self.assertIn(('CancelCascadeSteps', {'cascade_id': CID, 'step_indices': [12]}, 'app'), calls)

            # 2. Non-existent background step is blocked cleanly before CancelCascadeSteps
            calls.clear()
            blocked = manager.call('antigravity', 'stop-task', sid, {'id': str(uuid.uuid4()), 'taskId': 'bg:999'})
            self.assertEqual(blocked['status'], 'blocked')
            self.assertFalse(any(m == 'CancelCascadeSteps' for m, _, _ in calls))

            # 3. Stop verified running child subagent without affecting parent
            calls.clear()
            res_child = manager.call('antigravity', 'stop-task', sid, {'id': str(uuid.uuid4()), 'taskId': CHILD_RUN})
            self.assertEqual(res_child['status'], 'accepted')
            self.assertEqual(
                [call for call in calls if call[0] != 'GetAllCascadeTrajectories'],
                [
                    ('CancelCascadeInvocation', {'cascade_id': CHILD_RUN, 'kill_background_tasks': True, 'notify_parent': True}, 'app'),
                    ('ForceStopCascadeTree', {'conversationId': CHILD_RUN}, 'app'),
                ],
            )

            # 4. Parent self-ID, unrelated conversation, and completed child are all blocked
            for forbidden in (CID, OTHER_CID, CHILD_DONE, 'invalid-id'):
                calls.clear()
                res_bad = manager.call('antigravity', 'stop-task', sid, {'id': str(uuid.uuid4()), 'taskId': forbidden})
                self.assertEqual(res_bad['status'], 'blocked')
                self.assertFalse(any(m in ('CancelCascadeSteps', 'CancelCascadeInvocation', 'ForceStopCascadeTree') for m, _, _ in calls))

        # Offline stop-task fails preflight
        with mock.patch.object(adapter.cli, 'available', return_value=False):
            with self.assertRaises(ResumePreflightBlocked):
                adapter.call('stop-task', sid, {'taskId': CHILD_RUN})

    def test_child_stop_invalidates_prepared_sends_only_for_that_child(self):
        adapter = Antigravity(self.directory, home=self.home)
        self.addCleanup(adapter.close)
        old = adapter.cli.turn_generation()
        with mock.patch.object(adapter.cli, 'call_ls_rpc', return_value={}) as rpc:
            adapter.cli.stop_child_cascade(CHILD_RUN, expected_identity='source')
            self.assertGreater(adapter.cli.turn_generation(CHILD_RUN), old)
            self.assertEqual(adapter.cli.turn_generation(CID), 0)
            self.assertEqual(adapter.cli.turn_generation(CHILD_RUN, surface='ide'), 0)
            rpc.reset_mock()
            with self.assertRaises(BridgeUnavailable):
                adapter.cli.send_user_message(CHILD_RUN, 'old', turn_generation=old)
            rpc.assert_not_called()

    def test_stale_saved_child_relation_never_authorizes_stop(self):
        adapter = Antigravity(self.directory, home=self.home)
        self.addCleanup(adapter.close)
        for native_child in ({}, {'status': 'CASCADE_RUN_STATUS_RUNNING',
                                  'trajectoryMetadata': {'parentCascadeId': OTHER_CID}}):
            with self.subTest(native_child=native_child), \
                    mock.patch.object(adapter.cli, 'available', return_value=True), \
                    mock.patch.object(adapter.cli, 'source_identity', return_value='source'), \
                    mock.patch.object(adapter.cli, 'call_ls_rpc', return_value={
                        'trajectorySummaries': {CHILD_RUN: native_child},
                    }) as rpc:
                with self.assertRaises(ResumePreflightBlocked):
                    adapter.call('stop-task', gateway_id('app', CID), {'taskId': CHILD_RUN})
                self.assertFalse(any(c.args[0].startswith(('Cancel', 'ForceStop')) for c in rpc.call_args_list))

    def test_changed_endpoint_during_task_check_never_cancels(self):
        adapter = Antigravity(self.directory, home=self.home)
        self.addCleanup(adapter.close)
        target = {'address': 'http://127.0.0.1:9999', 'token': 'tok', 'identity': 'changed'}
        with mock.patch.object(adapter.cli, 'available', return_value=True), \
                mock.patch.object(adapter.cli, 'source_identity', return_value='source'), \
                mock.patch('bridge.clients.antigravity.cli_session.endpoint', return_value=target), \
                mock.patch.object(adapter.cli._opener, 'open') as opened:
            with self.assertRaises(ResumePreflightBlocked):
                adapter.call('stop-task', gateway_id('app', CID), {'taskId': 'bg:12'})
            opened.assert_not_called()

    def test_tasks_live_reconciliation_swarm_board_and_bounded_detail_inspection(self):
        live_only_cid = '55555555-6666-4777-8888-999999999999'
        sys_dir = self.root / 'brain' / CID / '.system_generated'
        swarm_dir = sys_dir / 'swarm'
        swarm_dir.mkdir(parents=True, exist_ok=True)
        (swarm_dir / 'swarm.json').write_text(json.dumps({'version': 1, 'title': 'Audit Swarm'}), encoding='utf-8')
        (swarm_dir / 'plan.json').write_text(json.dumps({
            'goal': {'title': 'Quant Audit Swarm', 'line': 'Verify signals'},
            'tasks': {'alpha-cross': 'Check IC decay'},
        }), encoding='utf-8')
        (swarm_dir / 'members.json').write_text(json.dumps({
            'title': 'Quant Audit Swarm',
            'members': {
                'alpha-cross': {'conversation_id': CHILD_RUN, 'role': 'worker', 'phase': 'RUNNING', 'model': 'gemini-4'},
            },
        }), encoding='utf-8')
        (swarm_dir / 'board.jsonl').write_text(
            json.dumps({'seq': 1, 'agent': 'coordinator', 'kind': 'brief', 'time': '2026-11-21 01:00:00', 'text': '@alpha-cross Go'}) + '\n' +
            json.dumps({'seq': 2, 'agent': 'alpha-cross', 'time': '2026-11-21 01:02:00', 'text': 'Done check.'}) + '\n',
            encoding='utf-8',
        )
        tasks_dir = sys_dir / 'tasks'
        tasks_dir.mkdir(parents=True, exist_ok=True)
        # >64 KiB log to verify 64 KiB tail cap + truncated flag
        big_log = ('A' * 70000) + '\nTAIL_MARKER\n'
        (tasks_dir / 'task-12.log').write_text(big_log, encoding='utf-8')

        child_logs = self.root / 'brain' / CHILD_DONE / '.system_generated' / 'logs'
        child_logs.mkdir(parents=True, exist_ok=True)
        (child_logs / 'transcript.jsonl').write_text(
            json.dumps({'step_index': 0, 'type': 'USER_INPUT', 'content': 'Run audit'}) + '\n' +
            json.dumps({'step_index': 1, 'type': 'PLANNER_RESPONSE', 'content': 'Audit finished.'}) + '\n',
            encoding='utf-8',
        )

        adapter = Antigravity(self.directory, home=self.home)
        self.addCleanup(adapter.close)
        sid = gateway_id('app', CID)
        bg_reply = {
            'tasks': [{
                'conversationId': CID,
                'task': {'taskId': f'{CID}/task-12', 'toolSummary': 'Dev server', 'stepIndex': 12, 'isDaemon': True},
            }]
        }
        # Live LS reports ONLY live_only_cid as running (CHILD_RUN is stale in SQLite!)
        traj_reply = {'trajectorySummaries': {
            live_only_cid: {'status': 'CASCADE_RUN_STATUS_RUNNING', 'trajectoryMetadata': {'parentCascadeId': CID}},
        }}
        with mock.patch.object(adapter.cli, 'available', return_value=True), \
                mock.patch.object(adapter.cli, 'source_identity', return_value='source'), \
                mock.patch.object(adapter.cli, 'call_ls_rpc', side_effect=lambda m, p=None, **kw: (
                    bg_reply if m == 'ListBackgroundTasks' else traj_reply
                )):
            tasks = adapter.call('tasks', sid)['tasks']
            by_id = {t['id']: t for t in tasks}
            self.assertIn('swarm:board', by_id)
            self.assertEqual(by_id['swarm:board']['kind'], 'swarm')
            self.assertFalse(by_id['swarm:board']['cancellable'])
            self.assertTrue(by_id['swarm:board']['expandable'])
            self.assertEqual(by_id['swarm:board']['status'], 'running')
            # Stale SQLite running child downgraded when live LS verified
            self.assertEqual(by_id[CHILD_RUN]['status'], 'completed')
            self.assertFalse(by_id[CHILD_RUN]['cancellable'])
            # Live-only child not yet flushed to SQLite is included and cancellable
            self.assertEqual(by_id[live_only_cid]['status'], 'running')
            self.assertTrue(by_id[live_only_cid]['cancellable'])
            # Inspectable bg & child tasks marked expandable
            self.assertTrue(by_id['bg:12']['expandable'])
            self.assertTrue(by_id[CHILD_DONE]['expandable'])

            # Detail mode: swarm:board
            board_res = adapter.call('tasks', sid, {'taskId': 'swarm:board'})
            self.assertEqual(board_res['task']['id'], 'swarm:board')
            self.assertEqual(board_res['detail']['kind'], 'swarm')
            self.assertFalse(board_res['detail']['truncated'])
            self.assertEqual(len(board_res['detail']['entries']), 2)
            self.assertEqual(board_res['detail']['entries'][1]['text'], 'Done check.')

            # Detail mode: bg:12 capped at 64 KiB
            bg_res = adapter.call('tasks', sid, {'taskId': 'bg:12'})
            self.assertEqual(bg_res['detail']['kind'], 'background')
            self.assertTrue(bg_res['detail']['truncated'])
            self.assertLessEqual(len(bg_res['detail']['text'].encode('utf-8')), 65536)
            self.assertIn('TAIL_MARKER', bg_res['detail']['text'])

            # Detail mode: subagent transcript
            sub_res = adapter.call('tasks', sid, {'taskId': CHILD_DONE})
            self.assertEqual(sub_res['detail']['kind'], 'subagent')
            self.assertFalse(sub_res['detail']['truncated'])
            self.assertTrue(any('Audit finished.' in e['text'] for e in sub_res['detail']['entries']))

            # Invalid/escaped taskIds rejected
            for bad in ('../etc/passwd', 'bg:../1', CID, OTHER_CID, 'bg:999', 'unknown'):
                with self.subTest(bad=bad), self.assertRaises(ValueError):
                    adapter.call('tasks', sid, {'taskId': bad})

            # Symlinked board.jsonl or task log rejected
            outside = Path(self.temp.name) / 'secret.log'
            outside.write_text('TOP_SECRET', encoding='utf-8')
            (tasks_dir / 'task-99.log').symlink_to(outside)
            with self.assertRaises(ValueError):
                adapter.call('tasks', sid, {'taskId': 'bg:99'})


if __name__ == '__main__':
    unittest.main()
