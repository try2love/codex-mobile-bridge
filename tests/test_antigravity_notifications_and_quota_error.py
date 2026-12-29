"""Regression tests for Antigravity completion, quota-exhausted tail errors, and notification scanning."""
from contextlib import closing
import io
import json
from pathlib import Path
import sqlite3
import tempfile
import time
import unittest
from unittest import mock
import urllib.error
import uuid

from bridge.clients.antigravity.adapter import Antigravity
from bridge.clients.antigravity import cli_session
from bridge.clients.antigravity.cli_session import AntigravityCli
from bridge.clients.antigravity.model import gateway_id, normalize_steps
from bridge.clients.antigravity.store import AntigravityStore
from bridge.clients.errors import BridgeUnavailable
from bridge.clients.manager import DesktopSessions
from bridge.features.notifications.channels import Notifications, save_settings

ROOT = Path(__file__).resolve().parents[1]
CID = '11111111-2222-4333-8444-555555555555'


def _create_antigravity_db(app_root, *, cid=CID, step_count=2, status='CASCADE_RUN_STATUS_IDLE'):
    conn = sqlite3.connect(str(app_root / 'conversation_summaries.db'))
    try:
        conn.execute('''
            CREATE TABLE IF NOT EXISTS conversation_summaries (
                conversation_id TEXT PRIMARY KEY,
                title TEXT,
                preview TEXT,
                step_count INTEGER,
                last_modified_time TEXT,
                workspace_uris TEXT,
                status TEXT,
                source TEXT,
                project_id TEXT,
                parent_conversation_id TEXT,
                nesting_depth INTEGER,
                not_fully_idle INTEGER,
                killed INTEGER
            )
        ''')
        conn.execute(
            'INSERT OR REPLACE INTO conversation_summaries VALUES (?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?)',
            (cid, 'Quota & Notify Test', '', step_count, '2026-12-07T09:00:00Z', '[]',
             status, '', '', '', 0, 0, 0),
        )
        conn.commit()
    finally:
        conn.close()


class AntigravityNotificationsAndQuotaErrorTests(unittest.TestCase):
    def setUp(self):
        self.native = {'identity': {'pid': 42, 'created': 1}, 'address': 'http://127.0.0.1:1', 'token': 'fixture'}
        for patcher in (mock.patch.object(cli_session, 'endpoint', side_effect=lambda *a: dict(self.native)),
                        mock.patch.object(cli_session, 'verify_endpoint')):
            patcher.start()
            self.addCleanup(patcher.stop)
        self.temp = tempfile.TemporaryDirectory(dir=ROOT / '.tmp')
        self.addCleanup(self.temp.cleanup)
        self.home = Path(self.temp.name) / 'home'
        self.home.mkdir(parents=True)

    def test_normalize_steps_recovers_after_tool_error_marks_error_message_failed_and_emits_sequence(self):
        # Mid-turn tool error followed by successful PLANNER_RESPONSE recovers to completed.
        _, recovered_turns, _ = normalize_steps([
            {'step_index': 10, 'type': 'USER_INPUT', 'content': 'run check'},
            {'step_index': 11, 'type': 'PLANNER_RESPONSE', 'tool_calls': [{'name': 'run_command'}]},
            {'step_index': 12, 'type': 'GENERIC', 'status': 'ERROR', 'content': 'exit code 7'},
            {'step_index': 13, 'type': 'PLANNER_RESPONSE', 'status': 'DONE', 'content': 'Recovered and done.'},
        ])
        self.assertEqual(len(recovered_turns), 1)
        self.assertEqual(recovered_turns[0]['status'], 'completed')
        self.assertEqual(recovered_turns[0]['sequence'], 10)

        # Unlogged quota ERROR_MESSAGE (which carries status='DONE') marks turn failed + renders error bubble.
        msgs, failed_turns, _ = normalize_steps([
            {'step_index': 20, 'type': 'USER_INPUT', 'content': 'continue work'},
            {'step_index': 21, 'type': 'PLANNER_RESPONSE', 'status': 'DONE', 'content': 'Checking...'},
            {'step_index': 22, 'type': 'ERROR_MESSAGE', 'status': 'DONE',
             'error': 'Individual quota reached. Please upgrade your subscription.'},
        ])
        self.assertEqual(len(failed_turns), 1)
        self.assertEqual(failed_turns[0]['status'], 'failed')
        self.assertEqual(failed_turns[0]['sequence'], 20)
        self.assertEqual(msgs[-1]['role'], 'error')
        self.assertIn('Individual quota reached', msgs[-1]['text'])

    def test_cli_tail_error_steps_extracts_quota_error_skips_cleared_and_caches(self):
        cli = AntigravityCli(self.home)
        rpc_calls = []

        def fake_rpc(method, payload=None, *, surface='app', expected_identity=None, return_identity=False):
            rpc_calls.append((method, payload))
            if method == 'GetCascadeTrajectorySteps':
                return {
                    'steps': [
                        {
                            'type': 'CORTEX_STEP_TYPE_ERROR_MESSAGE',
                            'status': 'CORTEX_STEP_STATUS_CLEARED',
                            'metadata': {'createdAt': '2026-12-07T08:00:00Z',
                                         'sourceTrajectoryStepInfo': {'stepIndex': 2205}},
                            'errorMessage': {'error': {'userErrorMessage': 'old transient error'}},
                        },
                        {
                            'type': 'CORTEX_STEP_TYPE_ERROR_MESSAGE',
                            'status': 'CORTEX_STEP_STATUS_DONE',
                            'metadata': {'createdAt': '2026-12-07T08:48:33Z',
                                         'sourceTrajectoryStepInfo': {'stepIndex': 2207}},
                            'errorMessage': {'error': {
                                'userErrorMessage': 'Individual quota reached. Resets in 1h41m57s.',
                                'shortError': 'RESOURCE_EXHAUSTED (code 429)',
                            }},
                        },
                    ]
                }
            return {}

        with mock.patch.object(cli, 'call_ls_rpc', side_effect=fake_rpc):
            first = cli.tail_error_steps(CID, 2205, surface='app', expected_step_count=2208)
            second = cli.tail_error_steps(CID, 2205, surface='app', expected_step_count=2208)
            too_wide = cli.tail_error_steps(CID, 2000, surface='app', expected_step_count=2208)

        self.assertEqual(too_wide, [])
        self.assertEqual(len(rpc_calls), 1)
        self.assertEqual(rpc_calls[0], ('GetCascadeTrajectorySteps', {'cascadeId': CID, 'stepOffset': 2205}))
        self.assertEqual(len(first), 1)
        self.assertEqual(first[0]['step_index'], 2207)
        self.assertEqual(first[0]['type'], 'ERROR_MESSAGE')
        self.assertEqual(first[0]['error'], 'Individual quota reached. Resets in 1h41m57s.')
        self.assertEqual(second, first)

    def test_adapter_detail_fetches_tail_errors_only_on_step_gap_and_surfaces_quota_failure(self):
        app_root = self.home / '.gemini' / 'antigravity'
        logs = app_root / 'brain' / CID / '.system_generated' / 'logs'
        logs.mkdir(parents=True)
        transcript = logs / 'transcript.jsonl'
        transcript.write_text(
            json.dumps({'step_index': 0, 'type': 'USER_INPUT', 'content': 'go', 'created_at': '2026-12-07T08:48:00Z'}) + '\n'
            + json.dumps({'step_index': 1, 'type': 'PLANNER_RESPONSE', 'content': 'step 1 ok', 'created_at': '2026-12-07T08:48:10Z'}) + '\n',
            encoding='utf-8',
        )
        # step_count is initially 2 (matches transcript 0..1) -> zero GetCascadeTrajectorySteps RPC calls.
        _create_antigravity_db(app_root, step_count=2)
        adapter = Antigravity(Path(self.temp.name) / 'gw', home=self.home)
        self.addCleanup(adapter.close)
        sid = gateway_id('app', CID)

        rpc_methods = []

        def fake_rpc(method, payload=None, *, surface='app', expected_identity=None, return_identity=False):
            rpc_methods.append(method)
            if method == 'GetAllCascadeTrajectories':
                return {'trajectorySummaries': {CID: {'status': 'CASCADE_RUN_STATUS_IDLE', 'stepCount': 2}}}
            if method == 'GetCascadeTrajectorySteps':
                return {
                    'steps': [{
                        'type': 'CORTEX_STEP_TYPE_ERROR_MESSAGE',
                        'status': 'CORTEX_STEP_STATUS_DONE',
                        'metadata': {'createdAt': '2026-12-07T08:48:33Z',
                                     'sourceTrajectoryStepInfo': {'stepIndex': 2}},
                        'errorMessage': {'error': {'userErrorMessage': 'Individual quota reached. Resets in 2h.'}},
                    }]
                }
            return {}

        with mock.patch.object(adapter.cli, 'available', return_value=True), \
                mock.patch.object(adapter.cli, 'call_ls_rpc', side_effect=fake_rpc), \
                mock.patch.object(adapter, 'account_scope', return_value='acct-1'), \
                mock.patch.object(adapter.cli, 'context_window_metadata', return_value=None), \
                mock.patch.object(adapter.cli, 'current_model_quota', return_value={'quotaWindows': []}):
            no_gap = adapter.call('detail', sid, {'background': True})
            self.assertNotIn('GetCascadeTrajectorySteps', rpc_methods)
            self.assertEqual(no_gap['turns'][0]['status'], 'completed')
            self.assertEqual(no_gap['turns'][0]['sequence'], 0)

        # Now LS appends unlogged quota step[2] -> step_count becomes 3 while transcript ends at 1.
        rpc_methods.clear()
        adapter.cli._invalidate_trajectories_cache()
        _create_antigravity_db(app_root, step_count=3)

        with mock.patch.object(adapter.cli, 'available', return_value=True), \
                mock.patch.object(adapter.cli, 'call_ls_rpc', side_effect=fake_rpc), \
                mock.patch.object(adapter, 'account_scope', return_value='acct-1'), \
                mock.patch.object(adapter.cli, 'context_window_metadata', return_value=None), \
                mock.patch.object(adapter.cli, 'current_model_quota', return_value={'quotaWindows': []}):
            bg = adapter.call('detail', sid, {'background': True})
            full = adapter.call('detail', sid, {})

        self.assertIn('GetCascadeTrajectorySteps', rpc_methods)
        for res in (bg, full):
            self.assertEqual(res['turns'][-1]['turnId'], 'turn-0')
            self.assertEqual(res['turns'][-1]['status'], 'failed')
            self.assertEqual(res['turns'][-1]['sequence'], 0)
            self.assertEqual(res['messages'][-1]['role'], 'error')
            self.assertIn('Individual quota reached', res['messages'][-1]['text'])

    def test_old_native_service_without_tail_rpc_preserves_existing_history(self):
        app_root = self.home / '.gemini' / 'antigravity'
        logs = app_root / 'brain' / CID / '.system_generated' / 'logs'
        logs.mkdir(parents=True)
        (logs / 'transcript.jsonl').write_text(
            json.dumps({'step_index': 0, 'type': 'USER_INPUT', 'content': 'saved message'}) + '\n')
        _create_antigravity_db(app_root, step_count=2)
        adapter = Antigravity(Path(self.temp.name) / 'gw', home=self.home)
        self.addCleanup(adapter.close)
        for code in (404, 501):
            with self.subTest(status=code), \
                    mock.patch.object(adapter.cli, 'available', return_value=True), \
                    mock.patch.object(adapter.cli, 'waiting_state_by_cid', return_value=({}, set())), \
                    mock.patch.object(adapter.cli._opener, 'open', side_effect=urllib.error.HTTPError(
                        'http://127.0.0.1/', code, 'unsupported', {}, io.BytesIO(b'private native error'))) as opener:
                detail = adapter.call('detail', gateway_id('app', CID), {'background': True})
                self.assertEqual([m['text'] for m in detail['messages']], ['saved message'])
                self.assertTrue(detail['connected'])
                self.assertNotIn('private native error', str(detail))
                self.assertEqual(opener.call_count, 1)
                self.assertTrue(opener.call_args.args[0].full_url.endswith('/GetCascadeTrajectorySteps'))

    def test_notifications_unstick_legacy_attention_alert_quota_failure_and_emit_recovered_completion(self):
        app_root = self.home / '.gemini' / 'antigravity'
        logs = app_root / 'brain' / CID / '.system_generated' / 'logs'
        logs.mkdir(parents=True)
        transcript = logs / 'transcript.jsonl'
        transcript.write_text(
            json.dumps({'step_index': 200, 'type': 'USER_INPUT', 'content': 'step 200', 'created_at': '2026-12-07T08:00:00Z'}) + '\n'
            + json.dumps({'step_index': 201, 'type': 'PLANNER_RESPONSE', 'content': 'done 200', 'created_at': '2026-12-07T08:00:05Z'}) + '\n',
            encoding='utf-8',
        )
        _create_antigravity_db(app_root, step_count=202)
        gw_dir = Path(self.temp.name) / 'gw'
        data_dir = Path(self.temp.name) / 'data'
        data_dir.mkdir(parents=True)
        save_settings(data_dir, {'mobileEnabled': True})

        sid = gateway_id('app', CID)
        host = 'desktop:antigravity'
        # Seed stuck pre-fix unsequenced records (old anchor scrolled off page, 120 stale running entries).
        settings_path = gw_dir / 'desktop-sessions/settings.json'
        settings_path.parent.mkdir(parents=True)
        settings_path.write_text(json.dumps({'antigravityHome': str(self.home), 'enabled': {'antigravity': True}}))
        manager = DesktopSessions(gw_dir, gateway_running=True)
        self.addCleanup(manager.close)
        notif = Notifications(mock.Mock(spec=[]), data_dir, desktop_sessions=manager)
        self.addCleanup(notif.close)
        mobile_target = 'mobile:' + notif.mobile.read()['streamId']
        key = json.dumps([host, sid, mobile_target])
        notif.attention[key] = {'anchor': 'turn-10', 'turns': {'turn-10': {'status': 'completed', 'episode': 0}}, 'pending': ''}
        notif.completions[key] = {'anchor': 'turn-10', 'running': [f'turn-{i}' for i in range(190, 70, -1)], 'pending': []}

        adapter = manager.adapters['antigravity']
        adapter._update_session_settings(sid, model='legacy-orchestrator', effort='')

        def display(surface, model, effort='', **kwargs):
            self.assertFalse(kwargs.get('refresh_if_unknown'), 'background detail fetched display metadata')
            return model, effort, ''

        def fake_rpc(method, payload=None, *, surface='app', expected_identity=None, return_identity=False):
            if method == 'GetAllCascadeTrajectories':
                with closing(sqlite3.connect(str(app_root / 'conversation_summaries.db'))) as conn:
                    sc = conn.execute('SELECT step_count FROM conversation_summaries WHERE conversation_id = ?', (CID,)).fetchone()[0]
                return {'trajectorySummaries': {CID: {'status': 'CASCADE_RUN_STATUS_IDLE', 'stepCount': sc}}}
            if method == 'GetCascadeTrajectorySteps':
                return {
                    'steps': [{
                        'type': 'CORTEX_STEP_TYPE_ERROR_MESSAGE',
                        'status': 'CORTEX_STEP_STATUS_DONE',
                        'metadata': {'createdAt': '2026-12-07T08:48:33Z',
                                     'sourceTrajectoryStepInfo': {'stepIndex': 206}},
                        'errorMessage': {'error': {'userErrorMessage': 'Individual quota reached. Resets in 1h.'}},
                    }]
                }
            return {}

        with mock.patch.object(adapter.cli, 'available', return_value=True), \
                mock.patch.object(adapter.cli, 'call_ls_rpc', side_effect=fake_rpc) as rpc, \
                mock.patch.object(manager, 'notification_detail', wraps=manager.notification_detail) as reader, \
                mock.patch.object(adapter, 'account_scope', side_effect=AssertionError('background account read')), \
                mock.patch.object(adapter.cli, 'resolve_model_display', side_effect=display), \
                mock.patch.object(adapter.cli, 'context_window_metadata', side_effect=AssertionError('background context read')), \
                mock.patch.object(adapter.cli, 'current_model_quota', side_effect=AssertionError('background quota read')):
            # Scan 1: migrates stuck anchor turn-10 -> turn-200 with sequence=200 and caps running list <= 64.
            notif.desktop_poll_at = 0
            notif.scan()
            self.assertEqual(notif.attention[key]['anchor'], 'turn-200')
            self.assertEqual(notif.attention[key]['sequence'], 200)
            self.assertEqual(notif.completions[key]['anchor'], 'turn-200')
            self.assertEqual(notif.completions[key]['sequence'], 200)
            self.assertLessEqual(len(notif.completions[key]['running']), 64)
            self.assertEqual(notif.mobile.read()['events'], [])

            # Scan 2: New turn hits a mid-turn tool error then recovers via PLANNER_RESPONSE -> completion alert!
            transcript.write_text(
                transcript.read_text(encoding='utf-8')
                + json.dumps({'step_index': 202, 'type': 'USER_INPUT', 'content': 'work 202', 'created_at': '2026-12-07T08:40:00Z'}) + '\n'
                + json.dumps({'step_index': 203, 'type': 'GENERIC', 'status': 'ERROR', 'content': 'missing file', 'created_at': '2026-12-07T08:40:02Z'}) + '\n'
                + json.dumps({'step_index': 204, 'type': 'PLANNER_RESPONSE', 'status': 'DONE', 'content': 'Fixed!', 'created_at': '2026-12-07T08:40:05Z'}) + '\n',
                encoding='utf-8',
            )
            conn = sqlite3.connect(str(app_root / 'conversation_summaries.db'))
            conn.execute('UPDATE conversation_summaries SET step_count = 205, last_modified_time = ? WHERE conversation_id = ?',
                         ('2026-12-07T08:40:05Z', CID))
            conn.commit()
            conn.close()
            adapter.cli._invalidate_trajectories_cache()
            notif.desktop_poll_at = 0
            notif.scan()
            events = notif.mobile.read()['events']
            self.assertEqual([e['kind'] for e in events], ['completion'])

            # Scan 3: Turn hits unlogged 429 quota exhaustion at step[206] -> attention alert!
            transcript.write_text(
                transcript.read_text(encoding='utf-8')
                + json.dumps({'step_index': 205, 'type': 'USER_INPUT', 'content': 'run 205', 'created_at': '2026-12-07T08:48:00Z'}) + '\n',
                encoding='utf-8',
            )
            conn = sqlite3.connect(str(app_root / 'conversation_summaries.db'))
            conn.execute('UPDATE conversation_summaries SET step_count = 207, last_modified_time = ? WHERE conversation_id = ?',
                         ('2026-12-07T08:48:33Z', CID))
            conn.commit()
            conn.close()
            adapter.cli._invalidate_trajectories_cache()
            notif.desktop_poll_at = 0
            notif.scan()
            events = notif.mobile.read()['events']
            self.assertEqual([e['kind'] for e in events], ['completion', 'attention'])
            self.assertEqual(events[-1]['title'], 'Antigravity 需要你处理')
            # Ensure privacy: raw error details stay in chat detail, never leaked in notification body.
            self.assertNotIn('Individual quota reached', str(events[-1]))
            self.assertGreaterEqual(reader.call_count, 3)
            self.assertEqual({call.args[0] for call in rpc.call_args_list},
                             {'GetAllCascadeTrajectories', 'GetCascadeTrajectorySteps'})
            # A repeated scan and a reloaded durable ledger must not replay history.
            notif.desktop_poll_at = 0
            notif.scan()
            self.assertEqual(notif.mobile.read()['events'], events)
            restarted = Notifications(mock.Mock(spec=[]), data_dir, desktop_sessions=manager)
            self.addCleanup(restarted.close)
            restarted.scan()
            self.assertEqual(restarted.mobile.read()['events'], events)

    def test_detail_skips_tail_errors_for_evicted_idle_chats_and_404_preserves_endpoint_cache(self):
        from datetime import datetime, timezone
        app_root = self.home / '.gemini' / 'antigravity'
        app_root.mkdir(parents=True)
        evicted_cid = CID
        active_cid = str(uuid.uuid4())
        recent_cid = str(uuid.uuid4())
        recent_iso = datetime.now(timezone.utc).strftime('%Y-%m-%dT%H:%M:%SZ')

        conn = sqlite3.connect(str(app_root / 'conversation_summaries.db'))
        try:
            conn.execute('''
                CREATE TABLE IF NOT EXISTS conversation_summaries (
                    conversation_id TEXT PRIMARY KEY,
                    title TEXT,
                    preview TEXT,
                    step_count INTEGER,
                    last_modified_time TEXT,
                    workspace_uris TEXT,
                    status TEXT,
                    source TEXT,
                    project_id TEXT,
                    parent_conversation_id TEXT,
                    nesting_depth INTEGER,
                    not_fully_idle INTEGER,
                    killed INTEGER
                )
            ''')
            conn.executemany(
                'INSERT INTO conversation_summaries VALUES (?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?)',
                [
                    (evicted_cid, 'Old Evicted Chat', '', 8, '2026-12-01T00:00:00Z', '[]',
                     'CASCADE_RUN_STATUS_IDLE', '', '', '', 0, 0, 0),
                    (active_cid, 'Active LS Chat', '', 3, '2026-12-01T00:00:00Z', '[]',
                     'CASCADE_RUN_STATUS_RUNNING', '', '', '', 0, 1, 0),
                    (recent_cid, 'Brand New Chat', '', 2, recent_iso, '[]',
                     'CASCADE_RUN_STATUS_IDLE', '', '', '', 0, 0, 0),
                ],
            )
            conn.commit()
        finally:
            conn.close()

        adapter = Antigravity(Path(self.temp.name) / 'gw', home=self.home)
        self.addCleanup(adapter.close)
        rpc_calls = []

        def fake_rpc(method, payload=None, *, surface='app', expected_identity=None, return_identity=False):
            rpc_calls.append((method, payload))
            if method == 'GetAllCascadeTrajectories':
                return {'trajectorySummaries': {
                    active_cid: {'status': 'CASCADE_RUN_STATUS_RUNNING', 'stepCount': 3},
                }}
            if method == 'GetCascadeTrajectorySteps':
                return {'steps': []}
            return {}

        with mock.patch.object(adapter.cli, 'available', return_value=True), \
                mock.patch.object(adapter.cli, 'call_ls_rpc', side_effect=fake_rpc):
            evicted_detail = adapter.call('detail', gateway_id('app', evicted_cid), {'background': True})
            self.assertEqual(evicted_detail['messages'], [])
            self.assertFalse(adapter.cli.trajectory_known(evicted_cid, surface='app'))
            self.assertTrue(adapter.cli.trajectory_known(active_cid, surface='app'))
            self.assertEqual([m for m, _ in rpc_calls], ['GetAllCascadeTrajectories'])

            # Active chat and newly created chat (<15s) still query tail errors when steps are unlogged.
            rpc_calls.clear()
            adapter.call('detail', gateway_id('app', active_cid), {'background': True})
            self.assertIn(('GetCascadeTrajectorySteps', {'cascadeId': active_cid, 'stepOffset': 0}), rpc_calls)

            rpc_calls.clear()
            adapter.call('detail', gateway_id('app', recent_cid), {'background': True})
            self.assertIn(('GetCascadeTrajectorySteps', {'cascadeId': recent_cid, 'stepOffset': 0}), rpc_calls)

        # HTTP 404/501 on GetCascadeTrajectorySteps must not wipe the endpoint cache.
        for code in (404, 501):
            with self.subTest(http_code=code), \
                    mock.patch('bridge.clients.antigravity.cli_session.invalidate_endpoint_cache') as inv, \
                    mock.patch.object(adapter.cli._opener, 'open', side_effect=urllib.error.HTTPError(
                        'http://127.0.0.1/', code, 'missing', {}, io.BytesIO(b'not found'))):
                with self.assertRaises(BridgeUnavailable):
                    adapter.cli.tail_error_steps(evicted_cid, 0, surface='app', expected_step_count=4)
                inv.assert_not_called()


if __name__ == '__main__':
    unittest.main()
