"""Tests for Antigravity desktop session state sync, capabilities, and latency optimizations."""
import json
from pathlib import Path
import sqlite3
import tempfile
import threading
import time
import unittest
from unittest import mock

from bridge.clients.antigravity.adapter import Antigravity
from bridge.clients.antigravity.cli_session import AntigravityCli
from bridge.clients.antigravity.model import gateway_id
from bridge.clients.antigravity.store import AntigravityStore


CID = '11111111-2222-4333-8444-555555555555'
CHILD_CID_1 = '22222222-2222-4333-8444-555555555551'
CHILD_CID_2 = '22222222-2222-4333-8444-555555555552'


def _user_status_payload():
    return {
        'email': 'demo@example.test',
        'name': 'Demo User',
        'userTier': {'name': 'Pro'},
        'cascadeModelConfigData': {
            'groupedModels': {
                'gemini-4-neon': {'displayName': 'Gemini 4 Neon · Grouped'},
                'claude-opus-5-5': {'displayName': 'Claude Opus 5.5'},
            },
            'clientModelConfigs': [
                {
                    'label': 'Gemini 4 Neon (High)',
                    'modelId': 'gemini-4-neon-high',
                    'modelOrAlias': {'model': 'MODEL_PLACEHOLDER_M532'},
                },
                {
                    'label': 'Gemini 4 Neon (Medium)',
                    'modelId': 'gemini-4-neon-medium',
                    'modelOrAlias': {'model': 'MODEL_PLACEHOLDER_M533'},
                },
                {
                    'label': 'Claude Opus 5.5 (Medium)',
                    'modelId': 'claude-opus-5-5-medium',
                    'modelOrAlias': {'model': 'MODEL_PLACEHOLDER_M401'},
                },
                {
                    'label': 'Orchestrator (Neon)',
                    'modelId': 'gemini-pro-orchestrator-neon',
                    'modelOrAlias': {'model': 'MODEL_PLACEHOLDER_M537'},
                },
            ],
        },
    }


def _quota_payload():
    return {
        'groups': [
            {
                'displayName': 'Gemini Models',
                'description': 'Models within this group: Gemini 4 Neon · Grouped, Orchestrator (Neon)',
                'buckets': [
                    {'bucketId': 'gemini-5h', 'window': '5h', 'remainingFraction': 0.8},
                    {'bucketId': 'gemini-weekly', 'window': 'weekly', 'remainingFraction': 0.9},
                ],
            }
        ]
    }


def _create_app_db(root, *, step_count=4):
    conn = sqlite3.connect(str(root / 'conversation_summaries.db'))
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
                killed INTEGER
            )
            '''
        )
        conn.execute(
            'INSERT INTO conversation_summaries VALUES (?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?)',
            (
                CID,
                'Desktop Session',
                'hi',
                step_count,
                '2026-12-12T10:00:00Z',
                '[]',
                'CASCADE_RUN_STATUS_IDLE',
                '',
                '',
                '',
                0,
                0,
                0,
            ),
        )
        conn.commit()
    finally:
        conn.close()


def _write_transcript(root, cid, rows):
    logs = root / 'brain' / cid / '.system_generated' / 'logs'
    logs.mkdir(parents=True, exist_ok=True)
    (logs / 'transcript.jsonl').write_text(
        ''.join(json.dumps(row) + '\n' for row in rows),
        encoding='utf-8',
    )


class AntigravityStateAndUxTests(unittest.TestCase):
    def setUp(self):
        self.temp = tempfile.TemporaryDirectory()
        self.addCleanup(self.temp.cleanup)
        self.home = Path(self.temp.name) / 'home'
        self.app_root = self.home / '.gemini' / 'antigravity'
        self.app_root.mkdir(parents=True)

    def test_read_recorded_models_rewinds_caches_and_resolves_verified_only(self):
        store = AntigravityStore(self.home)
        _write_transcript(self.app_root, CID, [
            {'step_index': 0, 'type': 'USER_INPUT', 'content': 'u0', 'created_at': '2026-12-12T10:00:00Z'},
            {'step_index': 1, 'type': 'PLANNER_RESPONSE', 'model': 'claude-opus-5-5-medium', 'status': 'DONE', 'content': 'a1'},
            # Pruned branch rewind back to step_index=1 should replace claude-opus-5-5-medium
            {'step_index': 1, 'type': 'PLANNER_RESPONSE', 'model': 'gemini-4-neon-high', 'status': 'DONE', 'content': 'a2'},
            # Internal worker trailing step must be returned newest-first then skipped by catalog verification
            {'step_index': 2, 'type': 'PLANNER_RESPONSE', 'model': 'gemini-flash-worker-agy', 'status': 'DONE', 'content': 'w'},
        ])

        recorded = store.read_recorded_models(self.app_root, CID)
        self.assertEqual(recorded, ['gemini-flash-worker-agy', 'gemini-4-neon-high'])
        # Stat cache hit without reopening file when unchanged
        with mock.patch.object(store, '_load_reconciled_steps', side_effect=AssertionError('should hit stat cache')):
            self.assertEqual(store.read_recorded_models(self.app_root, CID), ['gemini-flash-worker-agy', 'gemini-4-neon-high'])

        cli = AntigravityCli(home=self.home)
        with mock.patch.object(cli, 'available', return_value=True), \
                mock.patch.object(cli, 'source_identity', return_value='pid-1'), \
                mock.patch.object(cli, 'call_ls_rpc', return_value={'userStatus': _user_status_payload()}):
            model, effort, display = cli.resolve_recorded_model('app', recorded, refresh_if_unknown=True)
            self.assertEqual((model, effort, display), ('gemini-4-neon', 'high', 'Gemini 4 Neon · Grouped'))
            # Placeholder enum recorded directly in transcript also resolves through verified native index
            self.assertEqual(
                cli.resolve_recorded_model('app', ['gemini-flash-worker-agy', 'MODEL_PLACEHOLDER_M532']),
                ('gemini-4-neon', 'high', 'Gemini 4 Neon · Grouped'),
            )
            # Worker-only transcript produces blank rather than inventing a bogus model ID
            self.assertEqual(cli.resolve_recorded_model('app', ['gemini-flash-worker-agy']), ('', '', ''))

    def test_each_reply_uses_its_recorded_model_even_after_switching_and_reading_from_cache(self):
        _create_app_db(self.app_root, step_count=4)
        _write_transcript(self.app_root, CID, [
            {'step_index': 0, 'type': 'USER_INPUT', 'content': 'hi'},
            {'step_index': 1, 'type': 'PLANNER_RESPONSE', 'model': 'gemini-4-neon-high', 'status': 'DONE', 'content': 'first'},
            {'step_index': 2, 'type': 'USER_INPUT', 'content': 'again'},
            {'step_index': 3, 'type': 'PLANNER_RESPONSE', 'plannerResponse': {'model': 'MODEL_PLACEHOLDER_M533'},
             'status': 'DONE', 'content': 'second'},
        ])
        adapter = Antigravity(Path(self.temp.name) / 'gw', home=self.home)
        self.addCleanup(adapter.close)
        sid = gateway_id('app', CID)
        adapter._settings[sid] = {'model': 'other'}
        adapter.cli._build_catalog_from_status(_user_status_payload(), surface='app')
        with mock.patch.object(adapter.cli, 'available', return_value=False), \
                mock.patch.object(adapter.cli, 'call_ls_rpc', side_effect=AssertionError('no live service')):
            for _ in range(2):
                detail = adapter.call('detail', sid)
                self.assertNotIn('_recordedModel', json.dumps(detail))
                answers = [item for item in detail['messages'] if item['role'] == 'assistant']
                self.assertEqual([item.get('effort') for item in answers], ['high', 'medium'])
                self.assertEqual([item.get('model') for item in answers], ['Gemini 4 Neon · Grouped'] * 2)
                self.assertEqual(adapter._settings[sid]['model'], 'other')

    def test_detail_and_catalog_display_detected_model_and_plan_without_overriding_send(self):
        _create_app_db(self.app_root, step_count=3)
        _write_transcript(self.app_root, CID, [
            {'step_index': 0, 'type': 'USER_INPUT', 'content': 'hi', 'created_at': '2026-12-12T10:00:00Z'},
            {'step_index': 1, 'type': 'PLANNER_RESPONSE', 'model': 'gemini-flash-worker-agy', 'status': 'DONE', 'content': 'meta'},
            {'step_index': 2, 'type': 'PLANNER_RESPONSE', 'model': 'gemini-4-neon-high', 'status': 'DONE', 'content': 'done',
             'input_tokens': 1200, 'output_tokens': 300},
        ])
        adapter = Antigravity(Path(self.temp.name) / 'gw', home=self.home)
        self.addCleanup(adapter.close)
        sid = gateway_id('app', CID)
        rpc_calls = []
        sent_payloads = []

        def fake_rpc(method, payload=None, *, surface='app', expected_identity=None, return_identity=False):
            rpc_calls.append(method)
            if method == 'GetAllCascadeTrajectories':
                return {
                    'trajectorySummaries': {
                        CID: {'status': 'CASCADE_RUN_STATUS_IDLE', 'stepCount': 3, 'annotations': {'planExecute': True}},
                        CHILD_CID_1: {
                            'status': 'CASCADE_RUN_STATUS_RUNNING',
                            'trajectoryMetadata': {'rootCascadeId': CID, 'parentCascadeId': CID},
                        },
                        CHILD_CID_2: {
                            'status': 'CASCADE_RUN_STATUS_RUNNING',
                            'trajectoryMetadata': {'rootCascadeId': CID, 'parentCascadeId': CHILD_CID_1},
                        },
                    }
                }
            if method == 'GetUserStatus':
                return {'userStatus': _user_status_payload()}
            if method == 'RetrieveUserQuotaSummary':
                return {'response': _quota_payload()}
            if method == 'GetCascadeTrajectoryGeneratorMetadata':
                return {
                    'generatorMetadata': [{
                        'chatModel': {'chatStartMetadata': {'contextWindowMetadata': {'maxContextTokens': 1000000}}},
                    }]
                }
            if method == 'GetSlashCommands':
                return {'commands': [{'name': 'plan', 'description': 'Plan'}]}
            if method == 'SendUserCascadeMessage':
                sent_payloads.append(payload)
                return {}
            return {}

        with mock.patch.object(adapter.cli, 'available', return_value=True), \
                mock.patch.object(adapter.cli, 'source_identity', return_value='pid-1'), \
                mock.patch.object(adapter.cli, 'call_ls_rpc', side_effect=fake_rpc):
            detail = adapter.call('detail', sid)
            session = detail['session']
            # Auto-displays detected desktop model, quota, active subagents, and Plan indicator
            self.assertEqual(session['model'], 'gemini-4-neon')
            self.assertEqual(session['effort'], 'high')
            self.assertEqual(session['modelDisplayName'], 'Gemini 4 Neon · Grouped')
            replies = [msg for msg in detail['messages'] if msg['role'] == 'assistant']
            self.assertNotIn('model', replies[0], 'a worker must not inherit the session model')
            self.assertEqual(replies[-1]['model'], 'Gemini 4 Neon · Grouped')
            self.assertEqual(replies[-1]['effort'], 'high')
            self.assertNotIn('_recordedModel', json.dumps(detail))
            self.assertEqual([w['remainingPercent'] for w in session['quotaWindows']], [80, 90])
            self.assertEqual(session['collaborationMode'], 'default')
            self.assertTrue(session['planExecute'])
            self.assertEqual(session['activeTaskCount'], 2)
            # Goal action capabilities accurately disabled
            self.assertFalse(detail['capabilities']['goalPause'])
            self.assertFalse(detail['capabilities']['goalResume'])
            self.assertFalse(detail['capabilities']['goalEdit'])
            self.assertFalse(detail['capabilities']['goalCancel'])
            # Must NOT mutate explicit _settings store
            self.assertEqual(adapter._settings, {})

            # Catalog endpoints also reflect recorded model when _settings is empty
            rpc_calls.clear()
            cat_all = adapter.call('catalog', sid, {'section': 'all', 'refresh': True})
            self.assertEqual(cat_all['currentModel'], 'gemini-4-neon')
            self.assertEqual(cat_all['currentEffort'], 'high')
            # Eliminates redundant third GetUserStatus during refresh
            self.assertEqual(rpc_calls.count('GetUserStatus'), 2)

            # Sending a follow-up from idle session still leaves cascadeConfig unset (no desktop override)
            adapter.cli._invalidate_trajectories_cache()
            with mock.patch.object(adapter.cli, 'call_ls_rpc', side_effect=lambda m, p=None, **kw: (
                {'trajectorySummaries': {CID: {'status': 'CASCADE_RUN_STATUS_IDLE', 'stepCount': 3}}}
                if m == 'GetAllCascadeTrajectories' else fake_rpc(m, p, **kw)
            )):
                adapter.call('send', sid, {'text': 'continue'})
            self.assertEqual(len(sent_payloads), 1)
            self.assertNotIn('cascadeConfig', sent_payloads[0])

    def test_sticky_context_window_skips_rpc_until_model_changes(self):
        cli = AntigravityCli(home=self.home)
        calls = []

        def fake_rpc(method, payload=None, *, surface='app', expected_identity=None, return_identity=False):
            calls.append(method)
            if method == 'GetCascadeTrajectoryGeneratorMetadata':
                window = 200000 if len(calls) > 1 else 1000000
                return {'generatorMetadata': [{'chatModel': {'chatStartMetadata': {'contextWindowMetadata': {'maxContextTokens': window}}}}]}
            return {}

        with mock.patch.object(cli, 'source_identity', return_value='pid-1'), \
                mock.patch.object(cli, 'call_ls_rpc', side_effect=fake_rpc):
            first = cli.context_window_metadata(CID, step_count=10, has_transcript_usage=True, model_hint='gemini-4-neon')
            self.assertEqual(first['contextWindow'], 1000000)
            # Advancing step_count reuses cached contextWindow when transcript supplies usage & model matches
            second = cli.context_window_metadata(CID, step_count=12, has_transcript_usage=True, model_hint='gemini-4-neon')
            self.assertEqual(second['contextWindow'], 1000000)
            self.assertEqual(len(calls), 1)
            # Model change immediately invalidates stickiness
            third = cli.context_window_metadata(CID, step_count=13, has_transcript_usage=True, model_hint='claude-opus-5-5')
            self.assertEqual(third['contextWindow'], 200000)
            self.assertEqual(len(calls), 2)
            # Without transcript usage, advancing step_count still queries fresh
            fourth = cli.context_window_metadata(CID, step_count=14, has_transcript_usage=False, model_hint='claude-opus-5-5')
            self.assertEqual(fourth['contextWindow'], 200000)
            self.assertEqual(len(calls), 3)

    def test_catalog_all_parallelizes_account_and_commands(self):
        _create_app_db(self.app_root, step_count=1)
        _write_transcript(self.app_root, CID, [
            {'step_index': 0, 'type': 'USER_INPUT', 'content': 'hi', 'created_at': '2026-12-12T10:00:00Z'},
        ])
        adapter = Antigravity(Path(self.temp.name) / 'gw', home=self.home)
        self.addCleanup(adapter.close)
        sid = gateway_id('app', CID)
        account_entered = threading.Event()
        slash_entered = threading.Event()
        overlap = []

        def slow_account(surface='app', refresh=False):
            account_entered.set()
            overlap.append(('acct', slash_entered.wait(timeout=1.0)))
            return {'account': {'provider': 'antigravity', 'name': 'U'}, 'models': [], 'notice': '', 'capabilities': {'effort': False}}

        def slow_slash(**kw):
            slash_entered.set()
            overlap.append(('slash', account_entered.wait(timeout=1.0)))
            return {'commands': [], 'skills': []}

        with mock.patch.object(adapter.cli, 'available', return_value=True), \
                mock.patch.object(adapter.cli, 'waiting_state_by_cid', return_value=({}, set())), \
                mock.patch.object(adapter, '_account', side_effect=slow_account), \
                mock.patch.object(adapter, '_slash_catalog', side_effect=slow_slash):
            out = adapter.call('catalog', sid, {'section': 'all'})
            self.assertIn('models', out)
            self.assertIn('commands', out)
            self.assertEqual(dict(overlap), {'acct': True, 'slash': True})


if __name__ == '__main__':
    unittest.main()
