"""Unit tests for Antigravity 2.38 two-tier orchestrators and bridge optimizations."""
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

    def test_filters_orphan_argon_and_builds_two_tier_orchestrators(self):
        cli = AntigravityCli(self.home)
        status = _sample_238_status(include_argon=True)
        quota_snap = {'groups': quota_groups(_sample_quota_raw()), 'status': 'ready', 'checkedAt': 100.0}
        with mock.patch.object(cli, 'user_status', return_value=status), \
                mock.patch.object(cli, 'quota_snapshot', return_value=quota_snap):
            cat = cli.catalog_models(surface='app')

        by_id = {row['id']: row for row in cat['models']}
        # Orphan Orchestrator (Argon) is filtered; Sonnet and Hydrogen do not spawn orchestrator rows.
        self.assertEqual(
            list(by_id.keys()),
            [
                'gemini-4-neon',
                'gemini-4-carbon',
                'gemini-4-hydrogen',
                'claude-opus-5-5',
                'claude-sonnet-5-5',
                'orchestrator:gemini-4-neon',
                'orchestrator:gemini-4-carbon',
                'orchestrator:claude-opus-5-5',
            ],
        )
        self.assertNotIn('gemini-pro-orchestrator-argon', by_id)
        self.assertNotIn('orchestrator:gemini-4-argon', by_id)
        self.assertNotIn('orchestrator:claude-sonnet-5-5', by_id)
        self.assertNotIn('orchestrator:gemini-4-hydrogen', by_id)

        neon_orch = by_id['orchestrator:gemini-4-neon']
        self.assertTrue(neon_orch['orchestrator'])
        self.assertEqual(neon_orch['name'], 'Orchestrator · Gemini 4 Neon')
        self.assertEqual(neon_orch['plannerName'], 'Gemini 4 Neon')
        self.assertEqual(neon_orch['plannerModelId'], 'gemini-4-neon')
        self.assertEqual(neon_orch['efforts'], ['low', 'medium', 'high', 'xhigh'])
        self.assertEqual(neon_orch['defaultEffort'], 'high')
        self.assertEqual(neon_orch['nativeModel'], 'MODEL_PLACEHOLDER_M537')
        self.assertEqual(neon_orch['variants']['high']['id'], 'gemini-pro-orchestrator-neon')
        self.assertEqual(neon_orch['variants']['high']['nativeModel'], 'MODEL_PLACEHOLDER_M537')
        self.assertNotIn('executionModel', neon_orch['variants']['high'])
        for eff, expected_enum in (('low', 'MODEL_PLACEHOLDER_M534'), ('medium', 'MODEL_PLACEHOLDER_M533'), ('xhigh', 'MODEL_PLACEHOLDER_M535')):
            self.assertEqual(neon_orch['variants'][eff]['nativeModel'], expected_enum)
            self.assertEqual(neon_orch['variants'][eff]['executionModel'], 'MODEL_PLACEHOLDER_M525')
        self.assertEqual([w['id'] for w in neon_orch['quotaWindows']], ['gemini-5h', 'gemini-weekly'])

        carbon_orch = by_id['orchestrator:gemini-4-carbon']
        self.assertEqual(carbon_orch['defaultEffort'], 'medium')
        self.assertEqual(carbon_orch['nativeModel'], 'MODEL_PLACEHOLDER_M667')
        self.assertEqual(carbon_orch['variants']['medium']['id'], 'gemini-pro-orchestrator')
        self.assertNotIn('executionModel', carbon_orch['variants']['medium'])
        self.assertEqual(carbon_orch['variants']['high']['executionModel'], 'MODEL_PLACEHOLDER_M525')
        self.assertEqual([w['id'] for w in carbon_orch['quotaWindows']], ['gemini-5h', 'gemini-weekly'])

        opus_orch = by_id['orchestrator:claude-opus-5-5']
        self.assertEqual(opus_orch['plannerName'], 'Claude Opus 5.5')
        self.assertEqual(opus_orch['defaultEffort'], 'medium')
        self.assertEqual(opus_orch['variants']['high']['nativeModel'], 'MODEL_PLACEHOLDER_M402')
        self.assertEqual(opus_orch['variants']['high']['executionModel'], 'MODEL_PLACEHOLDER_M525')
        self.assertEqual([w['id'] for w in opus_orch['quotaWindows']], ['3p-5h', '3p-weekly'])

        # Backward compatibility and non-colliding reverse lookups.
        self.assertEqual(
            cli.resolve_model_display('app', 'gemini-pro-orchestrator-neon'),
            ('orchestrator:gemini-4-neon', 'high', 'Orchestrator · Gemini 4 Neon'),
        )
        self.assertEqual(
            cli.resolve_model_display('app', 'MODEL_PLACEHOLDER_M537'),
            ('orchestrator:gemini-4-neon', 'high', 'Orchestrator · Gemini 4 Neon'),
        )
        self.assertEqual(
            cli.resolve_model_display('app', 'gemini-pro-orchestrator'),
            ('orchestrator:gemini-4-carbon', 'medium', 'Orchestrator · Gemini 4 Carbon'),
        )
        self.assertEqual(
            cli.resolve_model_display('app', 'MODEL_PLACEHOLDER_M667'),
            ('orchestrator:gemini-4-carbon', 'medium', 'Orchestrator · Gemini 4 Carbon'),
        )
        self.assertEqual(
            cli.resolve_model_display('app', 'MODEL_PLACEHOLDER_M534'),
            ('gemini-4-neon', 'low', 'Gemini 4 Neon'),
        )
        self.assertEqual(
            cli.resolve_model_display('app', 'MODEL_PLACEHOLDER_M401'),
            ('claude-opus-5-5', 'medium', 'Claude Opus 5.5'),
        )
        self.assertEqual(
            cli.resolve_model_display('app', 'MODEL_PLACEHOLDER_M681'),
            ('MODEL_PLACEHOLDER_M681', '', 'MODEL_PLACEHOLDER_M681'),
        )

        # current_model_quota maps orchestrator:* and legacy enums to exact pools without family guessing.
        with mock.patch.object(cli, 'quota_snapshot', return_value=quota_snap):
            q_neon = cli.current_model_quota('app', 'orchestrator:gemini-4-neon', 'Orchestrator · Gemini 4 Neon')
            q_opus = cli.current_model_quota('app', 'orchestrator:claude-opus-5-5', 'Orchestrator · Claude Opus 5.5')
            q_unknown = cli.current_model_quota('app', 'MODEL_PLACEHOLDER_M681')
        self.assertEqual([w['id'] for w in q_neon['quotaWindows']], ['gemini-5h', 'gemini-weekly'])
        self.assertEqual([w['id'] for w in q_opus['quotaWindows']], ['3p-5h', '3p-weekly'])
        self.assertEqual(q_unknown['quotaWindows'], [])

        # overlay_live_quota also preserves orchestrator quotaWindows on cached catalogs.
        with mock.patch.object(cli, 'quota_snapshot', return_value=quota_snap):
            re_overlaid = cli.overlay_live_quota('app', {'models': cat['models']})
        re_by_id = {row['id']: row for row in re_overlaid['models']}
        self.assertEqual([w['id'] for w in re_by_id['orchestrator:claude-opus-5-5']['quotaWindows']], ['3p-5h', '3p-weekly'])

    def test_send_and_start_wire_protocol_for_two_tier_and_native_orchestrators(self):
        cli = AntigravityCli(self.home)
        status = _sample_238_status()
        calls = []

        def fake_rpc(method, payload=None, *, surface='app', expected_identity=None, return_identity=False):
            calls.append((method, payload))
            if method == 'GetUserStatus':
                return {'userStatus': status}
            if method == 'RetrieveUserQuotaSummary':
                return {'response': _sample_quota_raw()}
            if method == 'StartCascade':
                return {'cascadeId': CID, 'projectEnvInfo': {'workspaceUris': [self.project.as_uri()]}}, {'pid': 1}
            return {}

        with mock.patch.object(cli, 'source_identity', return_value={'pid': 1}), \
                mock.patch.object(cli, 'call_ls_rpc', side_effect=fake_rpc):
            # Two-tier variant sends requested_model + plan_execute_config.execution_model.
            cli.send_user_message(CID, 'plan deep', model='orchestrator:gemini-4-neon', effort='low')
            send_two_tier = [p for m, p in calls if m == 'SendUserCascadeMessage'][-1]
            self.assertEqual(
                send_two_tier['cascade_config'],
                {
                    'planner_config': {
                        'requested_model': {'model': 'MODEL_PLACEHOLDER_M534'},
                        'plan_execute_config': {'execution_model': 'MODEL_PLACEHOLDER_M525'},
                    }
                },
            )

            # Native orchestrator variant sends requested_model only.
            cli.send_user_message(CID, 'plan native', model='orchestrator:gemini-4-neon', effort='high')
            send_native = [p for m, p in calls if m == 'SendUserCascadeMessage'][-1]
            self.assertEqual(
                send_native['cascade_config'],
                {'planner_config': {'requested_model': {'model': 'MODEL_PLACEHOLDER_M537'}}},
            )

            # Legacy flat orchestrator ID sends native orchestrator enum.
            cli.send_user_message(CID, 'legacy', model='gemini-pro-orchestrator')
            send_legacy = [p for m, p in calls if m == 'SendUserCascadeMessage'][-1]
            self.assertEqual(
                send_legacy['cascade_config'],
                {'planner_config': {'requested_model': {'model': 'MODEL_PLACEHOLDER_M667'}}},
            )

            # StartCascade transmits requested_model cleanly for two-tier Claude Opus orchestrator.
            cid, _ = cli.start_cascade(surface='app', model='orchestrator:claude-opus-5-5', effort='high', cwd=str(self.project))
            self.assertEqual(cid, CID)
            start_payload = [p for m, p in calls if m == 'StartCascade'][-1]
            self.assertEqual(start_payload['requested_model'], 'MODEL_PLACEHOLDER_M402')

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
                cli.resolve_model_display('app', 'orchestrator:gemini-4-neon', 'low', refresh_if_unknown=True),
                ('orchestrator:gemini-4-neon', 'low', 'Orchestrator · Gemini 4 Neon'),
            )
            self.assertEqual(
                cli.resolve_model_display('app', 'MODEL_PLACEHOLDER_M537', refresh_if_unknown=True),
                ('orchestrator:gemini-4-neon', 'high', 'Orchestrator · Gemini 4 Neon'),
            )

            # Clear local caches and test slash_commands -> _raw_model_for_commands also uses fresh _user_status_cache.
            cli._base_cache.clear()
            cli._variant_cache.clear()
            cmds = cli.slash_commands(surface='app', model='orchestrator:claude-opus-5-5', effort='medium')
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

    def test_adapter_settings_detail_and_send_for_two_tier_and_legacy_orchestrators(self):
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
            saved = adapter.call('settings', sid, {'model': 'orchestrator:gemini-4-neon', 'effort': 'low'})
            self.assertEqual(saved, {'status': 'accepted', 'model': 'orchestrator:gemini-4-neon', 'effort': 'low'})
            detail = adapter.call('detail', sid, {})
            self.assertEqual(detail['session']['model'], 'orchestrator:gemini-4-neon')
            self.assertEqual(detail['session']['effort'], 'low')
            self.assertEqual(detail['session']['modelDisplayName'], 'Orchestrator · Gemini 4 Neon')
            self.assertEqual([w['id'] for w in detail['session']['quotaWindows']], ['gemini-5h', 'gemini-weekly'])

            adapter.call('send', sid, {'text': 'go two tier'})
            send_payload = [p for m, p in calls if m == 'SendUserCascadeMessage'][-1]
            self.assertEqual(
                send_payload['cascade_config'],
                {
                    'planner_config': {
                        'requested_model': {'model': 'MODEL_PLACEHOLDER_M534'},
                        'plan_execute_config': {'execution_model': 'MODEL_PLACEHOLDER_M525'},
                    }
                },
            )

            # Legacy persisted setting migrates cleanly on detail & send.
            adapter._update_session_settings(sid, model='gemini-pro-orchestrator-neon', effort='')
            adapter.cli._variant_cache.clear()
            adapter.cli._base_cache.clear()
            legacy_detail = adapter.call('detail', sid, {})
            self.assertEqual(legacy_detail['session']['model'], 'orchestrator:gemini-4-neon')
            self.assertEqual(legacy_detail['session']['effort'], 'high')
            self.assertEqual(legacy_detail['session']['modelDisplayName'], 'Orchestrator · Gemini 4 Neon')


if __name__ == '__main__':
    unittest.main()
