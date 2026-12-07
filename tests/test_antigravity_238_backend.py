"""Tests for Antigravity 2.38 backend adaptations (placeholder models, planExecute, Swarm/subagent logs)."""
import json
from pathlib import Path
import sqlite3
import tempfile
import unittest
from unittest import mock

from bridge.clients.antigravity.adapter import Antigravity
from bridge.clients.antigravity.cli_session import AntigravityCli
from bridge.clients.antigravity.model import gateway_id
from bridge.clients.antigravity.store import AntigravityStore, read_annotation_pbtxt

ROOT = Path(__file__).resolve().parents[1]
CID = '11111111-2222-4333-8444-555555555555'


def _create_surface_db(surface_root: Path, rows: list[tuple]) -> None:
    surface_root.mkdir(parents=True, exist_ok=True)
    db_path = surface_root / 'conversation_summaries.db'
    conn = sqlite3.connect(str(db_path))
    try:
        conn.execute(
            '''
            CREATE TABLE conversation_summaries (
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
                killed INTEGER,
                agent_name TEXT
            )
            '''
        )
        conn.executemany(
            'INSERT INTO conversation_summaries VALUES (?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?)',
            rows,
        )
        conn.commit()
    finally:
        conn.close()


def _write_transcript(surface_root: Path, conversation_id: str, steps: list[dict]) -> Path:
    logs_dir = surface_root / 'brain' / conversation_id / '.system_generated' / 'logs'
    logs_dir.mkdir(parents=True, exist_ok=True)
    compact_path = logs_dir / 'transcript.jsonl'
    compact_path.write_text(
        '\n'.join(json.dumps(step, ensure_ascii=False) for step in steps) + '\n',
        encoding='utf-8',
    )
    return logs_dir


class Antigravity238BackendTests(unittest.TestCase):
    def setUp(self):
        (ROOT / '.tmp').mkdir(exist_ok=True)
        self.tmp = tempfile.TemporaryDirectory(dir=ROOT / '.tmp')
        self.addCleanup(self.tmp.cleanup)
        self.home = Path(self.tmp.name) / 'home'
        self.bridge_dir = Path(self.tmp.name) / 'bridge'
        self.root = self.home / '.gemini' / 'antigravity'
        self.project = Path(self.tmp.name) / 'workspace'
        self.project.mkdir(parents=True, exist_ok=True)

    def _row(self, cid=CID, cwd=None, time_str='2026-12-01T10:00:00Z'):
        uris = json.dumps([(cwd or self.project).resolve().as_uri()])
        return (
            cid, 'Title', '', 5, time_str, uris,
            'CASCADE_RUN_STATUS_IDLE', 'CORTEX_TRAJECTORY_SOURCE_CONVERSATION',
            '', '', 0, 0, 0, '',
        )

    def test_waiting_state_parses_plan_execute_and_resolves_placeholder_model_display_and_quota(self):
        cli = AntigravityCli(self.home)
        target = {'address': 'http://127.0.0.1:12345', 'token': 'tok', 'identity': {'pid': 1}, 'surface': 'app'}
        user_payload = {
            'userStatus': {
                'email': 'ks@example.com',
                'cascadeModelConfigData': {
                    'clientModelConfigs': [
                        {
                            'modelId': 'gemini-4-neon-high',
                            'label': 'Gemini 4 Neon (High)',
                            'modelOrAlias': {'model': 'MODEL_PLACEHOLDER_M532'},
                        },
                        {
                            'modelId': 'gemini-pro-orchestrator-neon',
                            'label': 'Orchestrator (Neon)',
                            'modelOrAlias': {'model': 'MODEL_PLACEHOLDER_M537'},
                        },
                    ]
                },
            }
        }
        quota_payload = {
            'response': {
                'groups': [
                    {
                        'displayName': 'Gemini Models',
                        'description': 'models within this group: Gemini 4 Neon, Orchestrator (Neon)',
                        'buckets': [
                            {'bucketId': '5h', 'window': '5h', 'remainingFraction': 0.9},
                            {'bucketId': 'weekly', 'window': 'weekly', 'remainingFraction': 0.75},
                        ],
                    }
                ]
            }
        }
        trajectories_payload = {
            'trajectorySummaries': {
                'cid-plan': {
                    'status': 'CASCADE_RUN_STATUS_IDLE',
                    'annotations': {'title': 'Plan Session', 'planExecute': True},
                },
                'cid-plain': {
                    'status': 'CASCADE_RUN_STATUS_IDLE',
                    'annotations': {'title': 'Plain Session'},
                },
            }
        }

        def fake_open(request, timeout=8):
            method = request.full_url.rsplit('/', 1)[-1]
            if method == 'GetUserStatus':
                body = json.dumps(user_payload).encode()
            elif method == 'RetrieveUserQuotaSummary':
                body = json.dumps(quota_payload).encode()
            elif method == 'GetAllCascadeTrajectories':
                body = json.dumps(trajectories_payload).encode()
            else:
                body = b'{}'
            resp = mock.MagicMock()
            resp.__enter__.return_value.read.return_value = body
            return resp

        with mock.patch('bridge.clients.antigravity.cli_session.endpoint', return_value=target), \
                mock.patch('bridge.clients.antigravity.cli_session.verify_endpoint'), \
                mock.patch.object(cli._opener, 'open', side_effect=fake_open):
            cli.waiting_state_by_cid(surface='app')
            self.assertTrue(cli.annotations_for('cid-plan', surface='app').get('planExecute'))
            self.assertNotIn('planExecute', cli.annotations_for('cid-plain', surface='app'))

            self.assertEqual(
                cli.resolve_model_display('app', 'MODEL_PLACEHOLDER_M537', refresh_if_unknown=True),
                ('gemini-pro-orchestrator-neon', '', 'Orchestrator (Neon)'),
            )
            self.assertEqual(
                cli.resolve_model_display('app', 'model_placeholder_m532'),
                ('gemini-4-neon', 'high', 'Gemini 4 Neon'),
            )
            self.assertEqual(
                cli.resolve_model_display('app', 'MODEL_EXPLICIT_999'),
                ('MODEL_EXPLICIT_999', '', 'MODEL_EXPLICIT_999'),
            )
            quota = cli.current_model_quota('app', 'MODEL_PLACEHOLDER_M537')
            self.assertEqual([w['kind'] for w in quota['quotaWindows']], ['5h', 'weekly'])
            unknown_quota = cli.current_model_quota('app', 'MODEL_EXPLICIT_999')
            self.assertEqual(unknown_quota['quotaWindows'], [])

    def test_first_detail_resolves_placeholder_without_changing_saved_selection(self):
        _create_surface_db(self.root, [self._row(CID)])
        _write_transcript(self.root, CID, [{'step_index': 0, 'type': 'USER_INPUT', 'content': 'hi'}])
        adapter = Antigravity(self.bridge_dir, home=self.home)
        self.addCleanup(adapter.close)
        sid = gateway_id('app', CID)
        adapter._settings[sid] = {'model': 'MODEL_PLACEHOLDER_M537'}
        configs = [{'modelId': 'gemini-pro-orchestrator-neon', 'label': 'Orchestrator (Neon)',
                    'modelOrAlias': {'model': 'MODEL_PLACEHOLDER_M537'}}]
        user = {'email': 'fixture@example.test', 'cascadeModelConfigData': {'clientModelConfigs': configs}}
        calls = []

        def rpc(method, *args, **kwargs):
            calls.append(method)
            if method == 'GetUserStatus':
                return {'userStatus': user}
            if method == 'RetrieveUserQuotaSummary':
                return {'response': {'groups': []}}
            raise AssertionError(method)

        with mock.patch.object(adapter.cli, 'available', side_effect=lambda surface='app': surface == 'app'), \
                mock.patch.object(adapter.cli, 'source_identity', return_value='fixture-pid-1'), \
                mock.patch.object(adapter.cli, 'annotations_for', return_value={}), \
                mock.patch.object(adapter.cli, 'waiting_state_by_cid', return_value=({}, set())), \
                mock.patch.object(adapter.cli, 'context_window_metadata', return_value=None), \
                mock.patch.object(adapter.cli, 'call_ls_rpc', side_effect=rpc):
            session = adapter.call('detail', sid)['session']
            self.assertEqual(session['modelDisplayName'], 'Orchestrator (Neon)')
            self.assertEqual(session['model'], 'gemini-pro-orchestrator-neon')
            self.assertEqual(adapter._settings[sid]['model'], 'MODEL_PLACEHOLDER_M537')
            self.assertIn('GetUserStatus', calls)

            # Unknown identifiers remain literal, including after an online refresh.
            adapter._settings[sid]['model'] = 'MODEL_PLACEHOLDER_M999'
            session = adapter.call('detail', sid)['session']
            self.assertEqual(session['modelDisplayName'], 'MODEL_PLACEHOLDER_M999')
            self.assertEqual(session['model'], 'MODEL_PLACEHOLDER_M999')
            calls.clear()
            with mock.patch.object(adapter.cli, 'available', return_value=False):
                session = adapter.call('detail', sid)['session']
                self.assertTrue(session['readOnly'])
                self.assertEqual(session['modelDisplayName'], 'MODEL_PLACEHOLDER_M999')
                self.assertEqual(calls, [])

    def test_plan_execute_parsed_from_pbtxt_and_live_annotations_without_mutating_work_mode(self):
        cid2 = '22222222-3333-4444-8555-666666666666'
        _create_surface_db(self.root, [self._row(CID), self._row(cid2)])
        ann_dir = self.root / 'annotations'
        ann_dir.mkdir(parents=True, exist_ok=True)
        (ann_dir / f'{CID}.pbtxt').write_text(
            'title:"Plan Chat"  last_user_view_time:{seconds:1796568685 plan_execute:false}  plan_execute:true',
            encoding='utf-8',
        )
        (ann_dir / f'{cid2}.pbtxt').write_text('title:"Normal Chat"  plan_execute:false', encoding='utf-8')
        _write_transcript(self.root, CID, [{'step_index': 0, 'type': 'USER_INPUT', 'content': 'hi'}])
        _write_transcript(self.root, cid2, [{'step_index': 0, 'type': 'USER_INPUT', 'content': 'hi'}])

        self.assertEqual(read_annotation_pbtxt(self.root, CID), {'title': 'Plan Chat', 'planExecute': True})
        self.assertEqual(read_annotation_pbtxt(self.root, cid2), {'title': 'Normal Chat', 'planExecute': False})

        adapter = Antigravity(self.bridge_dir, home=self.home)
        self.addCleanup(adapter.close)
        by_cid = {s['nativeId']: s for s in adapter.store.list_sessions()}
        self.assertTrue(by_cid[CID]['planExecute'])
        self.assertFalse(by_cid[cid2]['planExecute'])

        sid1 = gateway_id('app', CID)
        sid2 = gateway_id('app', cid2)
        with mock.patch.object(adapter.cli, 'available', return_value=False):
            d1 = adapter.call('detail', sid1)
            self.assertTrue(d1['session']['planExecute'])
            self.assertEqual(d1['session']['collaborationMode'], 'default')

        with mock.patch.object(adapter.cli, 'available', return_value=True), \
                mock.patch.object(adapter.cli, 'source_identity', return_value='pid-1'), \
                mock.patch.object(adapter.cli, 'annotations_for', side_effect=lambda c, **kw: (
                    {'planExecute': False} if c == CID else {'planExecute': True}
                )), \
                mock.patch.object(adapter.cli, 'waiting_state_by_cid', return_value=({}, set())), \
                mock.patch.object(adapter.cli, 'user_status', return_value={'email': 'a@b.c'}), \
                mock.patch.object(adapter.cli, 'context_window_metadata', return_value=None), \
                mock.patch.object(adapter.cli, 'current_model_quota', return_value={}):
            d1_live = adapter.call('detail', sid1)
            d2_live = adapter.call('detail', sid2)
            self.assertFalse(d1_live['session']['planExecute'])
            self.assertTrue(d2_live['session']['planExecute'])
            self.assertEqual(d2_live['session']['collaborationMode'], 'default')

    def test_swarm_board_ignores_stale_running_phase_when_offline_or_db_idle(self):
        monitor_cid = '33333333-4444-4555-8666-777777777777'
        killed_cid = '44444444-5555-4666-8777-888888888888'
        active_cid = '55555555-6666-4777-8888-999999999999'
        _create_surface_db(self.root, [
            (CID, 'Coord', '', 5, '2026-12-01T10:00:00Z', '[]', 'CASCADE_RUN_STATUS_IDLE', '', '', '', 0, 0, 0, ''),
            (monitor_cid, 'monitor', '', 3, '2026-12-01T10:00:00Z', '[]', 'CASCADE_RUN_STATUS_IDLE', '', '', CID, 1, 0, 0, 'monitor'),
            (killed_cid, 'worker-k', '', 2, '2026-12-01T10:00:00Z', '[]', 'CASCADE_RUN_STATUS_IDLE', '', '', CID, 1, 0, 1, 'worker'),
            (active_cid, 'worker-a', '', 2, '2026-12-01T10:00:00Z', '[]', 'CASCADE_RUN_STATUS_RUNNING', '', '', CID, 1, 1, 0, 'worker'),
        ])
        swarm_dir = self.root / 'brain' / CID / '.system_generated' / 'swarm'
        swarm_dir.mkdir(parents=True, exist_ok=True)
        (swarm_dir / 'members.json').write_text(json.dumps({
            'title': 'Stale Phase Swarm',
            'members': {
                'coordinator': {'conversation_id': CID, 'role': 'coordinator', 'phase': 'RUNNING', 'killed': False},
                'monitor': {'conversation_id': monitor_cid, 'role': 'worker', 'phase': 'RUNNING', 'killed': False},
                'worker-k': {'conversation_id': killed_cid, 'role': 'worker', 'phase': 'RUNNING', 'killed': True},
                'worker-a': {'conversation_id': active_cid, 'role': 'worker', 'phase': 'RUNNING', 'killed': False},
            },
        }), encoding='utf-8')
        store = AntigravityStore(self.bridge_dir / 'scratch', home=self.home)

        offline = store.read_task_detail(self.root, CID, 'swarm:board', live=False)
        offline_text = offline['detail']['text']
        self.assertIn('@coordinator** (coordinator · IDLE)', offline_text)
        self.assertIn('@monitor** (worker · IDLE)', offline_text)
        self.assertIn('@worker-k** (worker · KILLED)', offline_text)
        self.assertIn('@worker-a** (worker · IDLE)', offline_text)
        self.assertNotIn('RUNNING', offline_text)

        live_detail = store.read_task_detail(self.root, CID, 'swarm:board', live=True, running_cids={active_cid})
        live_text = live_detail['detail']['text']
        self.assertIn('@coordinator** (coordinator · IDLE)', live_text)
        self.assertIn('@monitor** (worker · IDLE)', live_text)
        self.assertIn('@worker-a** (worker · RUNNING)', live_text)

    def test_read_task_detail_hydrates_subagent_truncated_fields_and_preserves_single_line_tail(self):
        child_hyd = '66666666-7777-4888-8999-aaaaaaaaaaaa'
        child_long = '77777777-8888-4999-8aaa-bbbbbbbbbbbb'
        _create_surface_db(self.root, [
            self._row(CID),
            (child_hyd, 'Hydrated Child', '', 2, '2026-12-01T10:00:00Z', '[]', 'CASCADE_RUN_STATUS_IDLE', '', '', CID, 1, 0, 0, ''),
            (child_long, 'Long Line Child', '', 1, '2026-12-01T10:00:00Z', '[]', 'CASCADE_RUN_STATUS_IDLE', '', '', CID, 1, 0, 0, ''),
        ])
        store = AntigravityStore(self.bridge_dir / 'scratch', home=self.home)

        logs_hyd = self.root / 'brain' / child_hyd / '.system_generated' / 'logs'
        logs_hyd.mkdir(parents=True, exist_ok=True)
        (logs_hyd / 'transcript.jsonl').write_text(
            json.dumps({'step_index': 0, 'type': 'USER_INPUT', 'content': 'go'}) + '\n' +
            json.dumps({'step_index': 1, 'type': 'PLANNER_RESPONSE', 'content': 'short...', 'truncated_fields': ['content']}) + '\n',
            encoding='utf-8',
        )
        (logs_hyd / 'transcript_full.jsonl').write_text(
            json.dumps({'step_index': 0, 'type': 'USER_INPUT', 'content': 'go'}) + '\n' +
            json.dumps({'step_index': 1, 'type': 'PLANNER_RESPONSE', 'content': 'FULL_HYDRATED_SUBAGENT_ANSWER'}) + '\n',
            encoding='utf-8',
        )
        hyd_detail = store.read_task_detail(self.root, CID, child_hyd)
        self.assertTrue(any('FULL_HYDRATED_SUBAGENT_ANSWER' in e['text'] for e in hyd_detail['detail']['entries']))

        logs_long = self.root / 'brain' / child_long / '.system_generated' / 'logs'
        logs_long.mkdir(parents=True, exist_ok=True)
        long_record = json.dumps({'step_index': 0, 'type': 'PLANNER_RESPONSE',
                                  'content': ('X' * 70000) + 'TAIL_END'})
        for ending in ('', '\n', '\r\n'):
            with self.subTest(ending=ending):
                (logs_long / 'transcript.jsonl').write_bytes((long_record + ending).encode())
                long_detail = store.read_task_detail(self.root, CID, child_long)
                self.assertTrue(long_detail['detail']['truncated'])
                entries = long_detail['detail']['entries']
                self.assertTrue(any('TAIL_END' in e['text'] for e in entries))
                self.assertLessEqual(sum(len(e['text'].encode()) for e in entries), 65536)
        # A partial first record must not hide complete records that follow it.
        (logs_long / 'transcript.jsonl').write_text(long_record + '\n' + json.dumps({
            'step_index': 1, 'type': 'PLANNER_RESPONSE', 'content': 'COMPLETE_FOLLOWING_RECORD',
        }) + '\n', encoding='utf-8')
        entries = store.read_task_detail(self.root, CID, child_long)['detail']['entries']
        self.assertTrue(any('COMPLETE_FOLLOWING_RECORD' in e['text'] for e in entries))
        self.assertFalse(any('TAIL_END' in e['text'] for e in entries))

        tasks_dir = self.root / 'brain' / CID / '.system_generated' / 'tasks'
        tasks_dir.mkdir(parents=True, exist_ok=True)
        (tasks_dir / 'task-7.log').write_text(('B' * 70000) + 'BG_TAIL_MARKER', encoding='utf-8')
        bg_detail = store.read_task_detail(self.root, CID, 'bg:7')
        self.assertTrue(bg_detail['detail']['truncated'])
        self.assertIn('BG_TAIL_MARKER', bg_detail['detail']['text'])


if __name__ == '__main__':
    unittest.main()
