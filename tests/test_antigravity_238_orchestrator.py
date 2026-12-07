"""Unit tests for Antigravity native orchestrator compatibility and bridge optimizations."""
import json
from pathlib import Path
import sqlite3
import tempfile
import time
import unittest
from unittest import mock

from bridge.clients.antigravity.adapter import Antigravity
from bridge.clients.antigravity.cli_session import AntigravityCli
from bridge.clients.antigravity.model import gateway_id
from bridge.clients.antigravity.quota import quota_groups
from bridge.clients.antigravity.store import AntigravityStore


ROOT = Path(__file__).resolve().parents[1]
CID = '11111111-2222-4333-8444-555555555555'


def _sample_238_status(*, include_argon=True):
    configs = [
        {'label': 'Gemini 4 Neon (High)', 'modelId': 'gemini-4-neon-high', 'modelOrAlias': {'model': 'MODEL_PLACEHOLDER_M532'},
         'quotaInfo': {'remainingFraction': 0.5, 'resetTime': '2026-12-07T09:00:00Z'},
         'tagDescription': 'For most deep reasoning and complex problems'},
        {'label': 'Gemini 4 Neon (XHigh)', 'modelId': 'gemini-4-neon-xhigh', 'modelOrAlias': {'model': 'MODEL_PLACEHOLDER_M535'},
         'quotaInfo': {'remainingFraction': 0.5, 'resetTime': '2026-12-07T09:00:00Z'}},
        {'label': 'Gemini 4 Neon (Medium)', 'modelId': 'gemini-4-neon-medium', 'modelOrAlias': {'model': 'MODEL_PLACEHOLDER_M533'},
         'quotaInfo': {'remainingFraction': 0.5, 'resetTime': '2026-12-07T09:00:00Z'}},
        {'label': 'Gemini 4 Neon (Low)', 'modelId': 'gemini-4-neon-low', 'modelOrAlias': {'model': 'MODEL_PLACEHOLDER_M534'},
         'quotaInfo': {'remainingFraction': 0.5, 'resetTime': '2026-12-07T09:00:00Z'}},
        {'label': 'Gemini 4 Carbon (Medium)', 'modelId': 'gemini-4-carbon-medium', 'modelOrAlias': {'model': 'MODEL_PLACEHOLDER_M437'},
         'quotaInfo': {'remainingFraction': 0.5, 'resetTime': '2026-12-07T09:00:00Z'}},
        {'label': 'Gemini 4 Carbon (High)', 'modelId': 'gemini-4-carbon-high', 'modelOrAlias': {'model': 'MODEL_PLACEHOLDER_M427'},
         'quotaInfo': {'remainingFraction': 0.5, 'resetTime': '2026-12-07T09:00:00Z'}},
        {'label': 'Gemini 4 Carbon (Low)', 'modelId': 'gemini-4-carbon-low', 'modelOrAlias': {'model': 'MODEL_PLACEHOLDER_M438'},
         'quotaInfo': {'remainingFraction': 0.5, 'resetTime': '2026-12-07T09:00:00Z'}},
        {'label': 'Gemini 4 Hydrogen (High)', 'modelId': 'gemini-4-hydrogen-high', 'modelOrAlias': {'model': 'MODEL_PLACEHOLDER_M525'},
         'quotaInfo': {'remainingFraction': 0.5, 'resetTime': '2026-12-07T09:00:00Z'},
         'tagDescription': 'For speed and efficiency in execution tasks'},
        {'label': 'Gemini 4 Hydrogen (XHigh)', 'modelId': 'gemini-4-hydrogen-xhigh', 'modelOrAlias': {'model': 'MODEL_PLACEHOLDER_M528'},
         'quotaInfo': {'remainingFraction': 0.5, 'resetTime': '2026-12-07T09:00:00Z'}},
        {'label': 'Gemini 4 Hydrogen (Medium)', 'modelId': 'gemini-4-hydrogen-medium', 'modelOrAlias': {'model': 'MODEL_PLACEHOLDER_M526'},
         'quotaInfo': {'remainingFraction': 0.5, 'resetTime': '2026-12-07T09:00:00Z'}},
        {'label': 'Gemini 4 Hydrogen (Low)', 'modelId': 'gemini-4-hydrogen-low', 'modelOrAlias': {'model': 'MODEL_PLACEHOLDER_M527'},
         'quotaInfo': {'remainingFraction': 0.5, 'resetTime': '2026-12-07T09:00:00Z'}},
        {'label': 'Orchestrator (Neon)', 'modelId': 'gemini-pro-orchestrator-neon', 'modelOrAlias': {'model': 'MODEL_PLACEHOLDER_M537'},
         'quotaInfo': {'remainingFraction': 0.5, 'resetTime': '2026-12-07T09:00:00Z'},
         'tagDescription': 'Neon that may offload routine steps to Hydrogen. Same Neon-level quality, fewer tokens used.'},
        {'label': 'Orchestrator (Carbon)', 'modelId': 'gemini-pro-orchestrator', 'modelOrAlias': {'model': 'MODEL_PLACEHOLDER_M667'},
         'quotaInfo': {'remainingFraction': 0.5, 'resetTime': '2026-12-07T09:00:00Z'},
         'tagDescription': 'Carbon that may offload routine steps to Hydrogen. Same Carbon-level quality, fewer tokens used.'},
    ]
    if include_argon:
        configs.append({
            'label': 'Orchestrator (Argon)', 'modelId': 'gemini-pro-orchestrator-argon',
            'modelOrAlias': {'model': 'MODEL_PLACEHOLDER_M681'},
            'quotaInfo': {'remainingFraction': 0.5, 'resetTime': '2026-12-07T09:00:00Z'},
            'tagDescription': 'Argon that may offload routine steps to Hydrogen. Same Argon-level quality, fewer tokens used.',
        })
    configs.extend([
        {'label': 'Claude Opus 5.5 (Low)', 'modelId': 'claude-opus-5-5-low', 'modelOrAlias': {'model': 'MODEL_PLACEHOLDER_M400'},
         'quotaInfo': {'remainingFraction': 1.0}},
        {'label': 'Claude Opus 5.5 (Medium)', 'modelId': 'claude-opus-5-5-medium', 'modelOrAlias': {'model': 'MODEL_PLACEHOLDER_M401'},
         'quotaInfo': {'remainingFraction': 1.0}},
        {'label': 'Claude Opus 5.5 (High)', 'modelId': 'claude-opus-5-5-high', 'modelOrAlias': {'model': 'MODEL_PLACEHOLDER_M402'},
         'quotaInfo': {'remainingFraction': 1.0}},
        {'label': 'Claude Sonnet 5.5 (Low)', 'modelId': 'claude-sonnet-5-5-low', 'modelOrAlias': {'model': 'MODEL_PLACEHOLDER_M403'},
         'quotaInfo': {'remainingFraction': 1.0}},
        {'label': 'Claude Sonnet 5.5 (Medium)', 'modelId': 'claude-sonnet-5-5-medium', 'modelOrAlias': {'model': 'MODEL_PLACEHOLDER_M404'},
         'quotaInfo': {'remainingFraction': 1.0}},
        {'label': 'Claude Sonnet 5.5 (High)', 'modelId': 'claude-sonnet-5-5-high', 'modelOrAlias': {'model': 'MODEL_PLACEHOLDER_M405'},
         'quotaInfo': {'remainingFraction': 1.0}},
    ])
    return {
        'email': 'user@example.test',
        'userTier': {'name': 'Google AI Pro'},
        'cascadeModelConfigData': {
            'clientModelConfigs': configs,
            'deprecatedModelReplacements': {
                'gemini-pro-orchestrator-argon': {'newModelId': 'gemini-pro-orchestrator-neon',
                    'oldModelEnum': 'MODEL_PLACEHOLDER_M681', 'newModelEnum': 'MODEL_PLACEHOLDER_M537'},
            } if include_argon else {},
            'defaultOverrideModelConfig': {'modelOrAlias': {'model': 'MODEL_PLACEHOLDER_M532'}},
            'groupedModels': {
                'claude-opus-5-5': {'displayName': 'Claude Opus 5.5'},
                'claude-sonnet-5-5': {'displayName': 'Claude Sonnet 5.5'},
                'gemini-4-carbon': {'displayName': 'Gemini 4 Carbon'},
                'gemini-4-hydrogen': {'displayName': 'Gemini 4 Hydrogen'},
                'gemini-4-neon': {'displayName': 'Gemini 4 Neon'},
            },
        },
    }


def _sample_quota_raw():
    return {
        'groups': [
            {
                'displayName': 'Gemini Models',
                'description': 'Models within this group: Gemini 4 Neon, Gemini 4 Carbon, Gemini 4 Hydrogen, Orchestrator (Neon), Orchestrator (Carbon), Orchestrator (Argon)',
                'buckets': [
                    {'bucketId': 'gemini-5h', 'window': '5h', 'remainingFraction': 0.42},
                    {'bucketId': 'gemini-weekly', 'window': 'weekly', 'remainingFraction': 0.61},
                ],
            },
            {
                'displayName': 'Claude and GPT models',
                'description': 'Models within this group: Claude Opus 5.5, Claude Sonnet 5.5',
                'buckets': [
                    {'bucketId': '3p-5h', 'window': '5h', 'remainingFraction': 0.8},
                    {'bucketId': '3p-weekly', 'window': 'weekly', 'remainingFraction': 0.5},
                ],
            },
        ],
    }


class Antigravity238OrchestratorTests(unittest.TestCase):
    def setUp(self):
        self.temp = tempfile.TemporaryDirectory(dir=ROOT / '.tmp')
        self.addCleanup(self.temp.cleanup)
        self.home = Path(self.temp.name) / 'home'
        self.home.mkdir(parents=True)
        self.project = Path(self.temp.name) / 'proj'
        self.project.mkdir(parents=True)

    def test_native_catalog_uses_explicit_retirement_without_synthetic_executors(self):
        cli = AntigravityCli(self.home)
        status = _sample_238_status(include_argon=True)
        quota = {'groups': quota_groups(_sample_quota_raw()), 'status': 'ready', 'checkedAt': 100.0}
        with mock.patch.object(cli, 'user_status', return_value=status), \
                mock.patch.object(cli, 'quota_snapshot', return_value=quota):
            catalog = cli.catalog_models(surface='app')
        by_id = {r['id']: r for r in catalog['models']}
        self.assertNotIn('gemini-pro-orchestrator-argon', by_id)
        self.assertFalse(any(key.startswith('orchestrator:') for key in by_id))
        native = by_id['gemini-pro-orchestrator-neon']
        self.assertTrue(native['orchestrator'])
        self.assertEqual(native['nativeModel'], 'MODEL_PLACEHOLDER_M537')
        self.assertEqual(native['efforts'], [])
        self.assertEqual([w['id'] for w in native['quotaWindows']], ['gemini-5h', 'gemini-weekly'])
        self.assertEqual(by_id['gemini-4-neon']['efforts'], ['low', 'medium', 'high', 'xhigh'])
        self.assertEqual(cli.resolve_model_display('app', 'MODEL_PLACEHOLDER_M537'),
                         ('gemini-pro-orchestrator-neon', '', 'Orchestrator (Neon)'))

    def test_send_and_start_preserve_native_mapping_and_reject_unverified_combinations(self):
        cli = AntigravityCli(self.home)
        status, calls = _sample_238_status(), []
        def rpc(method, payload=None, **kwargs):
            calls.append((method, payload))
            if method == 'GetUserStatus':
                return {'userStatus': status}
            if method == 'RetrieveUserQuotaSummary':
                return {'response': _sample_quota_raw()}
            if method == 'StartCascade':
                return {'cascadeId': CID, 'projectEnvInfo': {'workspaceUris': [self.project.as_uri()]}}, {'pid': 1}
            return {}
        with mock.patch.object(cli, 'source_identity', return_value={'pid': 1}), \
                mock.patch.object(cli, 'call_ls_rpc', side_effect=rpc):
            for model, effort, native in [('gemini-pro-orchestrator-neon', None, 'MODEL_PLACEHOLDER_M537'),
                                           ('gemini-4-neon', 'low', 'MODEL_PLACEHOLDER_M534')]:
                cli.send_user_message(CID, 'go', model=model, effort=effort)
                sent = [payload for method, payload in calls if method == 'SendUserCascadeMessage'][-1]
                self.assertEqual(sent['cascade_config'], {'planner_config': {'requested_model': {'model': native}}})
            count = len([c for c in calls if c[0] == 'SendUserCascadeMessage'])
            with self.assertRaises(ValueError):
                cli.send_user_message(CID, 'invalid', model='orchestrator:claude-opus-5-5', effort='high')
            self.assertEqual(len([c for c in calls if c[0] == 'SendUserCascadeMessage']), count)
            cid, _ = cli.start_cascade(model='gemini-pro-orchestrator-neon', cwd=str(self.project))
            self.assertEqual(cid, CID)
            self.assertEqual([p for m, p in calls if m == 'StartCascade'][-1]['requested_model'], 'MODEL_PLACEHOLDER_M537')

    def test_local_user_status_cache_avoids_model_catalog_on_display_and_commands(self):
        catalog_probe = mock.Mock(side_effect=AssertionError('must not invoke full model_catalog'))
        cli = AntigravityCli(self.home, model_catalog=catalog_probe)
        status = _sample_238_status()
        rpc_calls = []

        def fake_rpc(method, payload=None, *, surface='app', expected_identity=None, return_identity=False):
            rpc_calls.append((method, payload))
            if method == 'GetUserStatus':
                return {'userStatus': status}
            if method == 'GetSlashCommands':
                return {'commands': [{'info': {'name': 'plan', 'type': 'SLASH_COMMAND_TYPE_SYSTEM'}, 'title': 'plan'}]}
            return {}

        with mock.patch.object(cli, 'source_identity', return_value={'pid': 7}), \
                mock.patch.object(cli, 'call_ls_rpc', side_effect=fake_rpc):
            cli.user_status('app', refresh=True)
            self.assertEqual(cli._base_cache, {})
            self.assertEqual(cli._variant_cache, {})

            # resolve_model_display builds local index from fresh _user_status_cache without calling model_catalog.
            self.assertEqual(
                cli.resolve_model_display('app', 'gemini-4-neon', 'low', refresh_if_unknown=True),
                ('gemini-4-neon', 'low', 'Gemini 4 Neon'),
            )
            self.assertEqual(
                cli.resolve_model_display('app', 'MODEL_PLACEHOLDER_M537', refresh_if_unknown=True),
                ('gemini-pro-orchestrator-neon', '', 'Orchestrator (Neon)'),
            )

            # Clear local caches and test slash_commands -> _raw_model_for_commands also uses fresh _user_status_cache.
            cli._base_cache.clear()
            cli._variant_cache.clear()
            cmds = cli.slash_commands(surface='app', model='claude-opus-5-5', effort='medium')
            self.assertEqual([c['id'] for c in cmds], ['plan'])
            slash_payload = [p for m, p in rpc_calls if m == 'GetSlashCommands'][-1]
            self.assertEqual(slash_payload['cascadeConfig']['plannerConfig']['requestedModel']['model'], 'MODEL_PLACEHOLDER_M401')
            catalog_probe.assert_not_called()

    def test_store_reads_last_user_input_time_and_tolerates_legacy_schema(self):
        app_root = self.home / '.gemini' / 'antigravity'
        app_root.mkdir(parents=True)
        db_new = app_root / 'conversation_summaries.db'
        conn = sqlite3.connect(str(db_new))
        try:
            conn.execute('''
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
                    last_user_input_time TEXT
                )
            ''')
            cid_valid = 'aaaaaaaa-aaaa-4aaa-8aaa-aaaaaaaaaaaa'
            cid_zero = 'bbbbbbbb-bbbb-4bbb-8bbb-bbbbbbbbbbbb'
            conn.executemany(
                'INSERT INTO conversation_summaries VALUES (?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?)',
                [
                    (cid_valid, 'Valid Input Time', '', 2, '2026-11-04T16:09:35.269878483Z', '[]',
                     'CASCADE_RUN_STATUS_IDLE', '', '', '', 0, 0, 0, '2026-11-04 16:07:13.054567264+00:00'),
                    (cid_zero, 'Zero Proto Time', '', 0, '2026-11-04T16:09:35Z', '[]',
                     'CASCADE_RUN_STATUS_IDLE', '', '', '', 0, 0, 0, '0001-01-01 00:00:00+00:00'),
                ],
            )
            conn.commit()
        finally:
            conn.close()

        store = AntigravityStore(Path(self.temp.name) / 'scratch', home=self.home)
        by_cid = {row['nativeId']: row for row in store.list_sessions()}
        self.assertAlmostEqual(by_cid[cid_valid]['lastUserInputAt'], 1793808433054.5671, places=2)
        self.assertNotIn('lastUserInputAt', by_cid[cid_zero])

        # Legacy DB without last_user_input_time column continues working seamlessly.
        db_new.unlink()
        conn = sqlite3.connect(str(db_new))
        try:
            conn.execute('''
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
            ''')
            conn.execute(
                'INSERT INTO conversation_summaries VALUES (?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?)',
                (cid_valid, 'Legacy Schema', '', 2, '2026-11-04T16:09:35Z', '[]',
                 'CASCADE_RUN_STATUS_IDLE', '', '', '', 0, 0, 0),
            )
            conn.commit()
        finally:
            conn.close()

        legacy_rows = store.list_sessions()
        self.assertEqual(len(legacy_rows), 1)
        self.assertNotIn('lastUserInputAt', legacy_rows[0])

    def test_adapter_lightweight_background_detail_skips_heavy_calls_while_normal_detail_keeps_account_scope(self):
        app_root = self.home / '.gemini' / 'antigravity'
        logs = app_root / 'brain' / CID / '.system_generated' / 'logs'
        logs.mkdir(parents=True)
        (logs / 'transcript.jsonl').write_text(
            json.dumps({'step_index': 0, 'type': 'USER_INPUT', 'content': 'hi', 'created_at': '2026-12-06T00:00:00Z'}) + '\n'
            + json.dumps({'step_index': 1, 'type': 'PLANNER_RESPONSE', 'content': 'ok', 'created_at': '2026-12-06T00:00:01Z'}) + '\n',
            encoding='utf-8',
        )
        conn = sqlite3.connect(str(app_root / 'conversation_summaries.db'))
        try:
            conn.execute('''
                CREATE TABLE conversation_summaries (
                    conversation_id TEXT PRIMARY KEY, title TEXT, preview TEXT, step_count INTEGER,
                    last_modified_time TEXT, workspace_uris TEXT, status TEXT, source TEXT,
                    project_id TEXT, parent_conversation_id TEXT, nesting_depth INTEGER,
                    not_fully_idle INTEGER, killed INTEGER
                )
            ''')
            conn.execute(
                'INSERT INTO conversation_summaries VALUES (?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?)',
                (CID, 'BG Detail Test', '', 2, '2026-12-06T00:00:01Z', '[]',
                 'CASCADE_RUN_STATUS_IDLE', '', '', '', 0, 0, 0),
            )
            conn.commit()
        finally:
            conn.close()

        adapter = Antigravity(Path(self.temp.name) / 'gw', home=self.home)
        self.addCleanup(adapter.close)
        self.assertTrue(adapter.supports_lightweight_detail)
        sid = gateway_id('app', CID)
        adapter._update_session_settings(sid, model='gemini-4-neon', effort='high')

        with mock.patch.object(adapter.cli, 'available', return_value=True), \
                mock.patch.object(adapter.cli, 'waiting_state_by_cid', return_value=({}, set())), \
                mock.patch.object(adapter, 'account_scope', return_value='verified-scope') as acct, \
                mock.patch.object(adapter.cli, 'context_window_metadata', return_value={'contextWindow': 100000}) as ctx, \
                mock.patch.object(adapter.cli, 'current_model_quota', return_value={'quotaWindows': [], 'quotaStatus': 'ready'}) as quota, \
                mock.patch.object(adapter.cli, 'resolve_model_display', return_value=('gemini-4-neon', 'high', '')) as disp:
            bg = adapter.call('detail', sid, {'background': True})
            self.assertTrue(bg['connected'])
            self.assertEqual(len(bg['turns']), 1)
            self.assertEqual(len(bg['messages']), 2)
            self.assertEqual(bg['draftAccountIdentity'], '')
            acct.assert_not_called()
            ctx.assert_not_called()
            quota.assert_not_called()
            # Only the lightweight cache-only call inside _session() ran; refresh_if_unknown=True was skipped.
            self.assertEqual(disp.call_count, 1)
            self.assertFalse(disp.call_args.kwargs.get('refresh_if_unknown', False))

            disp.reset_mock()
            full = adapter.call('detail', sid, {})
            self.assertEqual(full['draftAccountIdentity'], 'verified-scope')
            acct.assert_called_once()
            ctx.assert_called_once()
            quota.assert_called_once()
            self.assertEqual(disp.call_count, 2)
            self.assertTrue(disp.call_args.kwargs.get('refresh_if_unknown'))

    def test_adapter_settings_detail_and_send_preserve_native_orchestrator(self):
        app_root = self.home / '.gemini' / 'antigravity'
        logs = app_root / 'brain' / CID / '.system_generated' / 'logs'
        logs.mkdir(parents=True)
        (logs / 'transcript.jsonl').write_text(
            json.dumps({'step_index': 0, 'type': 'USER_INPUT', 'content': 'hi', 'created_at': '2026-12-06T00:00:00Z'}) + '\n',
            encoding='utf-8',
        )
        conn = sqlite3.connect(str(app_root / 'conversation_summaries.db'))
        try:
            conn.execute('''
                CREATE TABLE conversation_summaries (
                    conversation_id TEXT PRIMARY KEY, title TEXT, preview TEXT, step_count INTEGER,
                    last_modified_time TEXT, workspace_uris TEXT, status TEXT, source TEXT,
                    project_id TEXT, parent_conversation_id TEXT, nesting_depth INTEGER,
                    not_fully_idle INTEGER, killed INTEGER
                )
            ''')
            conn.execute(
                'INSERT INTO conversation_summaries VALUES (?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?)',
                (CID, 'Adapter 238 Orch', '', 1, '2026-12-06T00:00:00Z', '[]',
                 'CASCADE_RUN_STATUS_IDLE', '', '', '', 0, 0, 0),
            )
            conn.commit()
        finally:
            conn.close()

        adapter = Antigravity(Path(self.temp.name) / 'gw', home=self.home)
        self.addCleanup(adapter.close)
        sid = gateway_id('app', CID)
        status = _sample_238_status()
        quota_raw = _sample_quota_raw()
        calls = []

        def fake_rpc(method, payload=None, *, surface='app', expected_identity=None, return_identity=False):
            calls.append((method, payload))
            if method == 'GetUserStatus':
                return {'userStatus': status}
            if method == 'RetrieveUserQuotaSummary':
                return {'response': quota_raw}
            if method == 'GetAllCascadeTrajectories':
                return {'trajectorySummaries': {}}
            return {}

        with mock.patch.object(adapter.cli, 'available', return_value=True), \
                mock.patch.object(adapter.cli, 'source_identity', return_value={'pid': 9}), \
                mock.patch.object(adapter.cli, 'call_ls_rpc', side_effect=fake_rpc):
            saved = adapter.call('settings', sid, {'model': 'gemini-pro-orchestrator-neon', 'effort': ''})
            self.assertEqual(saved, {'status': 'accepted', 'model': 'gemini-pro-orchestrator-neon'})
            detail = adapter.call('detail', sid, {})
            self.assertEqual(detail['session']['model'], 'gemini-pro-orchestrator-neon')
            self.assertEqual(detail['session']['effort'], '')
            self.assertEqual(detail['session']['modelDisplayName'], 'Orchestrator (Neon)')
            self.assertEqual([w['id'] for w in detail['session']['quotaWindows']], ['gemini-5h', 'gemini-weekly'])

            adapter.call('send', sid, {'text': 'go native'})
            send_payload = [p for m, p in calls if m == 'SendUserCascadeMessage'][-1]
            self.assertEqual(
                send_payload['cascade_config'],
                {
                    'planner_config': {
                        'requested_model': {'model': 'MODEL_PLACEHOLDER_M537'},
                    }
                },
            )

            # Legacy persisted selection remains the same native choice.
            adapter._update_session_settings(sid, model='gemini-pro-orchestrator-neon', effort='')
            adapter.cli._variant_cache.clear()
            adapter.cli._base_cache.clear()
            legacy_detail = adapter.call('detail', sid, {})
            self.assertEqual(legacy_detail['session']['model'], 'gemini-pro-orchestrator-neon')
            self.assertEqual(legacy_detail['session']['effort'], '')
            self.assertEqual(legacy_detail['session']['modelDisplayName'], 'Orchestrator (Neon)')


if __name__ == '__main__':
    unittest.main()
