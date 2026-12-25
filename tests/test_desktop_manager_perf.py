"""Performance and safety invariant tests for catalog, DesktopSessions and Notifications."""
import copy as copy_mod
import json
import sqlite3
import tempfile
import threading
import time
import unittest
from concurrent.futures import Future, ThreadPoolExecutor
import io
from pathlib import Path
from types import SimpleNamespace
from unittest import mock

import bridge.clients.manager as manager_module
from bridge.clients.antigravity.model import gateway_id
from bridge.clients.codex.catalog import MODEL_REFRESH_SECONDS, ModelStore, _copy_json_value
from bridge.clients.errors import BridgeUnavailable
from bridge.clients.manager import ANTIGRAVITY_MODEL_REFRESH_SECONDS, DesktopSessions
from bridge.features.notifications.channels import Notifications, _desktop_detail_reader, save_settings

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


class CatalogCopyTests(unittest.TestCase):
    def test_copy_json_value_and_directory_avoid_deepcopy_while_isolating_containers(self):
        nested = {
            'models': [{'id': 'm1', 'efforts': ['low', 'high'], 'meta': {'label': 'M1'}}],
            'groups': [{'id': 'g1', 'name': 'G1', 'models': [{'id': 'm1'}], 'notice': 'drop-me'}],
            'modelSource': 'antigravity',
            'source': 'native',
            'modelSourcesVersion': 2,
            'fastMode': {'allowed': True},
            'usageSummary': {'windows': [{'name': '5h'}]},
            'currentModel': 'secret-live-selection',
            'capabilities': {'models': True},
        }
        shared_text = 'immutable-scalar-value'
        nested['models'][0]['description'] = shared_text

        copied = _copy_json_value(nested)
        self.assertEqual(copied, nested)
        self.assertIsNot(copied, nested)
        self.assertIsNot(copied['models'], nested['models'])
        self.assertIsNot(copied['models'][0], nested['models'][0])
        self.assertIs(copied['models'][0]['description'], shared_text)

        with mock.patch('bridge.clients.codex.catalog.copy.deepcopy', side_effect=AssertionError('deepcopy used')):
            directory = ModelStore.directory(nested)

        self.assertNotIn('currentModel', directory)
        self.assertNotIn('capabilities', directory)
        self.assertNotIn('notice', directory['groups'][0])
        directory['models'][0]['efforts'].append('xhigh')
        directory['groups'][0]['models'][0]['id'] = 'mutated'
        self.assertEqual(nested['models'][0]['efforts'], ['low', 'high'])
        self.assertEqual(nested['groups'][0]['models'][0]['id'], 'm1')


class ManagerReadAndIdentityPerfTests(unittest.TestCase):
    def setUp(self):
        (ROOT / '.tmp').mkdir(exist_ok=True)
        self.temp = tempfile.TemporaryDirectory(dir=ROOT / '.tmp')
        self.addCleanup(self.temp.cleanup)
        self.root = Path(self.temp.name)
        self.home = self.root / 'home'
        self.surface_root = self.home / '.gemini/antigravity'
        row = (CID, 'Perf Chat', '[]', 1, '2026-12-01T00:00:00Z', '[]',
               'CASCADE_RUN_STATUS_IDLE', '', '', '', 0, 0, 0, '')
        _create_surface_db(self.surface_root, [row])
        settings = self.root / 'desktop-sessions/settings.json'
        settings.parent.mkdir(parents=True)
        settings.write_text(json.dumps({'antigravityHome': str(self.home), 'enabled': {'antigravity': True}}))
        self.manager = DesktopSessions(self.root)
        self.addCleanup(self.manager.close)

    def test_single_read_does_not_lend_adapter_owned_containers(self):
        adapter = mock.Mock()
        self.manager.adapters['deepseek'] = adapter
        snapshot = {'items': [{'text': 'adapter-owned'}]}
        adapter.call.return_value = snapshot
        first = self.manager._read('deepseek', 'detail', 'one')
        first['items'][0]['text'] = 'caller-annotation'
        second = self.manager._read('deepseek', 'detail', 'one')
        self.assertEqual(snapshot['items'][0]['text'], 'adapter-owned')
        self.assertEqual(second['items'][0]['text'], 'adapter-owned')

    def test_single_and_concurrent_reads_isolate_results(self):
        adapter = mock.Mock()
        self.manager.adapters['deepseek'] = adapter
        adapter.call.return_value = {'session': {'id': 'one'}, 'items': [{'text': 'original'}]}

        orig_copy = manager_module._copy_read
        top_level_calls = []
        depth = [0]

        def copy_spy(value):
            if depth[0] == 0:
                top_level_calls.append(value)
            depth[0] += 1
            try:
                return orig_copy(value)
            finally:
                depth[0] -= 1

        with mock.patch.object(self.manager, '_model_identity', return_value='deepseek-id'), \
             mock.patch.object(manager_module, '_copy_read', side_effect=copy_spy):
            single = self.manager.call('deepseek', 'detail', 'one')
            self.assertEqual(single['items'][0]['text'], 'original')
            self.assertEqual(len(top_level_calls), 1)
            self.assertEqual(self.manager.reads, {})

        entered, release = threading.Event(), threading.Event()
        def blocking_detail(*args):
            entered.set()
            if not release.wait(3):
                raise TimeoutError('fixture not released')
            return {'items': [{'text': 'shared-original'}]}

        joined = threading.Event()
        class ObservedFuture(Future):
            def result(self, timeout=None):
                if not self.done():
                    joined.set()
                return super().result(timeout)

        adapter.call.side_effect = blocking_detail
        top_level_calls.clear()
        with mock.patch.object(manager_module, '_copy_read', side_effect=copy_spy), \
             mock.patch.object(manager_module, 'Future', ObservedFuture), \
             ThreadPoolExecutor(2) as pool:
            first = pool.submit(self.manager.call, 'deepseek', 'detail', 'one')
            self.assertTrue(entered.wait(2))
            second = pool.submit(self.manager.call, 'deepseek', 'detail', 'one')
            self.assertTrue(joined.wait(2), 'second reader must join the in-flight request')
            release.set()
            r1, r2 = first.result(3), second.result(3)
            self.assertEqual(len(top_level_calls), 2)
        r1['items'][0]['text'] = 'mutated'
        self.assertEqual(r2['items'][0]['text'], 'shared-original')
        self.assertEqual(self.manager.reads, {})

    def test_single_read_still_rejects_binding_change(self):
        adapter = mock.Mock()
        self.manager.adapters['deepseek'] = adapter
        entered, release = threading.Event(), threading.Event()

        def old_detail(*args):
            entered.set()
            release.wait(3)
            return {'session': {'id': 'one'}}

        adapter.call.side_effect = old_detail
        with ThreadPoolExecutor(1) as pool:
            pending = pool.submit(self.manager.call, 'deepseek', 'detail', 'one')
            self.assertTrue(entered.wait(2))
            with self.manager._changing('deepseek'):
                self.manager.adapters['deepseek'] = mock.Mock()
            release.set()
            with self.assertRaises(BridgeUnavailable):
                pending.result(3)

    def test_antigravity_catalog_and_detail_deduplicate_account_model_identity_calls(self):
        adapter = self.manager.adapters['antigravity']
        sid = gateway_id('app', CID)
        adapter._settings[sid] = {'model': 'gemini-4-neon'}
        orig_identity = self.manager._account_model_identity
        calls = []

        def tracked_identity(provider, surface=None):
            calls.append((provider, surface))
            return orig_identity(provider, surface)

        user_status_payload = {
            'userStatus': {
                'email': 'perf@example.com',
                'cascadeModelConfigData': {
                    'clientModelConfigs': [
                        {
                            'modelId': 'gemini-4-neon',
                            'label': 'Gemini 4 Neon',
                            'modelOrAlias': {'model': 'MODEL_G4_NEON'},
                            'supportedMimeTypes': {},
                        }
                    ],
                },
            }
        }
        with mock.patch.object(self.manager, '_account_model_identity', side_effect=tracked_identity), \
             mock.patch.object(adapter.cli, 'available', return_value=True), \
             mock.patch.object(adapter.cli, 'call_ls_rpc', return_value=user_status_payload), \
             mock.patch.object(adapter.cli, 'quota_snapshot', return_value={'status': 'ready', 'groups': []}):
            # Cold catalog verifies cache read, native RPC, cache write and display projection.
            calls.clear()
            cold = self.manager.call('antigravity', 'catalog', sid, {'section': 'models'})
            self.assertEqual(len(cold['models']), 1)
            self.assertLessEqual(len(calls), 5)

            # Warm cached catalog: entry, post-quota and post-display checks.
            calls.clear()
            warm = self.manager.call('antigravity', 'catalog', sid, {'section': 'models'})
            self.assertEqual(warm['cache']['state'], 'fresh')
            self.assertLessEqual(len(calls), 3)

            # Detail: post-detail identity only or <= 3 even if model display triggers catalog lookup.
            calls.clear()
            detail = self.manager.call('antigravity', 'detail', sid)
            self.assertTrue(detail['modelCatalogIdentity'])
            self.assertLessEqual(len(calls), 3)

            # Cold detail with unknown model falls back to _desktop_model_directory but stays <= 3.
            with adapter.cli._cache_lock:
                adapter.cli._base_cache.clear()
                adapter.cli._variant_cache.clear()
                adapter.cli._user_status_cache.clear()
            adapter._settings[sid] = {'model': 'missing-unknown-model'}
            calls.clear()
            cold_detail = self.manager.call('antigravity', 'detail', sid)
            self.assertTrue(cold_detail['modelCatalogIdentity'])
            self.assertLessEqual(len(calls), 3)

        # Mocked _desktop_model_directory returning a mismatched identity still raises BridgeUnavailable.
        with mock.patch.object(self.manager, '_model_identity', return_value='expected-id'), \
             mock.patch.object(self.manager, '_desktop_model_directory', return_value={
                 'models': [], 'cache': {'identity': 'stale-id', 'state': 'fresh', 'updatedAt': 1.0},
             }):
            with self.assertRaises(BridgeUnavailable):
                self.manager._catalog_models('antigravity', sid, {'section': 'models'})

    def test_project_environments_calls_account_model_identity_once_for_multiple_surfaces(self):
        _create_surface_db(self.home / '.gemini/antigravity-ide', [])
        _create_surface_db(self.home / '.gemini/antigravity-cli', [])
        with mock.patch.object(self.manager, '_account_model_identity', return_value='same-scope') as identity_spy:
            envs = self.manager._project_environments('antigravity')
        self.assertGreaterEqual(len(envs), 3)
        identity_spy.assert_called_once_with('antigravity')

    def test_antigravity_live_catalog_uses_short_ttl_and_falls_back_to_stale_on_error(self):
        self.assertEqual(self.manager._model_refresh_seconds('antigravity'), ANTIGRAVITY_MODEL_REFRESH_SECONDS)
        self.assertEqual(self.manager._model_refresh_seconds('deepseek'), MODEL_REFRESH_SECONDS)

        adapter = self.manager.adapters['antigravity']
        with mock.patch.object(adapter, 'account_scope', return_value='acc-ttl'), \
             mock.patch.object(adapter.cli, 'available', return_value=True), \
             mock.patch.object(adapter.cli, 'quota_snapshot', return_value={'status': 'ready', 'groups': []}), \
             mock.patch.object(adapter.cli, 'catalog_models') as read_catalog:
            identity = self.manager._account_model_identity('antigravity', 'app')
            old_payload = {'models': [{'id': 'old-model', 'nativeModel': 'MODEL_OLD'}]}
            self.manager.model_store.write(identity, old_payload)
            stale_at = time.time() - (ANTIGRAVITY_MODEL_REFRESH_SECONDS + 5)
            db = sqlite3.connect(self.manager.model_store.path)
            db.execute('UPDATE catalogs SET updated_at=? WHERE identity=?', (stale_at, identity))
            db.commit()
            db.close()

            # Offline does not refresh and preserves stale indicator.
            with mock.patch.object(adapter.cli, 'available', return_value=False):
                offline = self.manager._desktop_model_directory('antigravity', 'app')
            read_catalog.assert_not_called()
            self.assertEqual(offline['models'], old_payload['models'])
            self.assertEqual(offline['cache']['state'], 'stale')

            # Online + expired (>= 60s) refreshes directly and updates cache.
            read_catalog.return_value = {'models': [{'id': 'new-model', 'nativeModel': 'MODEL_NEW'}], 'userStatus': {}, 'notice': ''}
            refreshed = self.manager._desktop_model_directory('antigravity', 'app')
            read_catalog.assert_called_once_with(surface='app', refresh=True)
            self.assertEqual(refreshed['models'][0]['id'], 'new-model')
            self.assertEqual(refreshed['cache']['state'], 'fresh')

            # Online + fresh (< 60s) reuses cache without calling catalog_models.
            read_catalog.reset_mock()
            fresh = self.manager._desktop_model_directory('antigravity', 'app')
            read_catalog.assert_not_called()
            self.assertEqual(fresh['cache']['state'], 'fresh')

            # Online + expired + refresh failure degrades safely to old cache marked stale.
            db = sqlite3.connect(self.manager.model_store.path)
            db.execute('UPDATE catalogs SET updated_at=? WHERE identity=?', (stale_at, identity))
            db.commit()
            db.close()
            read_catalog.side_effect = BridgeUnavailable('upstream temporary error')
            degraded = self.manager._desktop_model_directory('antigravity', 'app')
            self.assertEqual(degraded['models'][0]['id'], 'new-model')
            self.assertEqual(degraded['cache']['state'], 'stale')
            self.assertTrue(degraded.get('modelError'))

    def test_detail_deduplicates_antigravity_get_user_status_and_strips_internal_scope(self):
        adapter = self.manager.adapters['antigravity']
        sid = gateway_id('app', CID)
        logs_dir = self.surface_root / 'brain' / CID / '.system_generated' / 'logs'
        logs_dir.mkdir(parents=True)
        (logs_dir / 'transcript.jsonl').write_text(
            json.dumps({'step_index': 0, 'type': 'USER_INPUT', 'content': 'hello'}) + '\n'
            + json.dumps({'step_index': 1, 'type': 'PLANNER_RESPONSE', 'content': 'world'}) + '\n',
            encoding='utf-8',
        )
        target = {'address': 'http://127.0.0.1:1', 'token': 'tok', 'identity': {'pid': 9, 'birth': 1}, 'surface': 'app'}
        methods = []

        def fake_open(request, timeout=8):
            method = request.full_url.rsplit('/', 1)[-1]
            methods.append(method)
            if method == 'GetUserStatus':
                body = json.dumps({'userStatus': {'email': 'ks@example.com'}}).encode()
            elif method == 'GetAllCascadeTrajectories':
                body = json.dumps({'trajectorySummaries': {CID: {'status': 'CASCADE_RUN_STATUS_IDLE'}}}).encode()
            elif method == 'GetCascadeTrajectoryGeneratorMetadata':
                body = json.dumps({'generatorMetadata': []}).encode()
            elif method == 'RetrieveUserQuotaSummary':
                body = json.dumps({'response': {'groups': []}}).encode()
            else:
                body = b'{}'
            resp = mock.MagicMock()
            resp.__enter__.return_value.read.return_value = body
            return resp

        with mock.patch('bridge.clients.antigravity.cli_session.endpoint', return_value=target), \
                mock.patch('bridge.clients.antigravity.cli_session.verify_endpoint'), \
                mock.patch.object(adapter.cli, 'available', side_effect=lambda s='app': s == 'app'), \
                mock.patch.object(adapter.cli._opener, 'open', side_effect=fake_open):
            # Cold detail: 1 GetUserStatus from account_scope() + 1 from cold quota verification (never 3).
            detail = self.manager.call('antigravity', 'detail', sid, {})
            self.assertNotIn('_surfaceAccountScope', detail)
            self.assertTrue(detail['draftAccountIdentity'])
            self.assertTrue(detail['modelCatalogIdentity'])
            self.assertEqual(methods.count('GetUserStatus'), 2)

            # Warm detail: GetUserStatus called only once (manager._model_identity reuses _surfaceAccountScope).
            methods.clear()
            warm_detail = self.manager.call('antigravity', 'detail', sid, {})
            self.assertNotIn('_surfaceAccountScope', warm_detail)
            self.assertEqual(warm_detail['modelCatalogIdentity'], detail['modelCatalogIdentity'])
            self.assertEqual(methods.count('GetUserStatus'), 1)
            self.assertEqual(methods.count('RetrieveUserQuotaSummary'), 0)

            # Direct adapter.account_scope() still satisfies 0f8a54ad uncached refresh invariant.
            methods.clear()
            adapter.account_scope()
            adapter.account_scope()
            self.assertEqual(methods.count('GetUserStatus'), 2)

    def test_history_before_skips_model_identity_and_history_sync_skips_discarded_workspace_references(self):
        adapter = self.manager.adapters['antigravity']
        sid = gateway_id('app', CID)
        logs_dir = self.surface_root / 'brain' / CID / '.system_generated' / 'logs'
        logs_dir.mkdir(parents=True)
        steps = []
        idx = 0
        for turn in range(10):
            steps.append({'step_index': idx, 'type': 'USER_INPUT', 'content': f'user turn {turn}'})
            idx += 1
            for sub in range(28):
                steps.append({'step_index': idx, 'type': 'PLANNER_RESPONSE', 'content': f'reply {turn}-{sub}'})
                idx += 1
        (logs_dir / 'transcript.jsonl').write_text(
            '\n'.join(json.dumps(s) for s in steps) + '\n',
            encoding='utf-8',
        )

        import bridge.features.workspace.files as workspace_files

        with mock.patch.object(adapter.cli, 'available', return_value=True), \
                mock.patch.object(adapter.cli, 'waiting_state_by_cid', return_value=({}, set())), \
                mock.patch.object(adapter.cli, 'context_window_metadata', return_value=None), \
                mock.patch.object(adapter.cli, 'current_model_quota', return_value={}), \
                mock.patch.object(adapter, 'account_scope', return_value='acct-1'), \
                mock.patch.object(self.manager, '_model_identity', wraps=self.manager._model_identity) as ident_spy, \
                mock.patch.object(workspace_files, 'workspace_references', wraps=workspace_files.workspace_references) as refs_spy:
            first = self.manager.call('antigravity', 'detail', sid, {'historyLimit': 40})
            cursor = first['history']['before']
            self.assertTrue(cursor)
            self.assertEqual(ident_spy.call_count, 1)
            self.assertEqual(refs_spy.call_count, 1)

            older = self.manager.call('antigravity', 'detail', sid, {'historyLimit': 40, 'historyBefore': cursor})
            self.assertEqual(older['modelCatalogIdentity'], '')
            self.assertEqual(older['draftAccountIdentity'], '')
            self.assertIn('files', older)
            self.assertEqual(ident_spy.call_count, 1)
            self.assertEqual(refs_spy.call_count, 2)

            # history_sync computes final files once instead of once per fetched native page.
            with self.manager.read_lock:
                self.manager.reads.clear()
                self.manager.history_views.clear()
            refs_spy.reset_mock()
            synced = self.manager.history_sync('antigravity', sid, 'recent', {})
            while synced.get('scan'):
                synced = self.manager.history_sync('antigravity', sid, 'recent', {'scan': synced['scan']})
            self.assertIn('files', synced)
            self.assertEqual(refs_spy.call_count, 1)

    def test_history_sync_scan_reset_and_error_restore_read_scope_without_unbound_timeline(self):
        sid = gateway_id('app', CID)
        tail_state = {'version': 1, 'fail_mid_scan': False}

        def fake_call(provider, action, req_sid=None, body=None):
            before = (body or {}).get('historyBefore')
            if before is None:
                return {
                    'session': {'id': req_sid, 'status': 'idle'},
                    'messages': [{'id': 'newest', 'turnId': 't-last', 'role': 'user', 'text': f'tail-{tail_state["version"]}'}],
                    'history': {'hasMore': True, 'before': 'cursor-1', 'complete': False},
                }
            if tail_state['fail_mid_scan']:
                raise BridgeUnavailable('mid-scan failure')
            step_num = int(before.split('-')[1])
            return {
                'session': {'id': req_sid, 'status': 'idle'},
                'messages': [{'id': f'msg-{step_num}', 'turnId': f't-{step_num}', 'role': 'user', 'text': f'older-{step_num}'}],
                'history': {'hasMore': True, 'before': f'cursor-{step_num + 1}', 'complete': False},
            }

        with mock.patch.object(self.manager, 'call', side_effect=fake_call):
            initial = self.manager.history_sync('antigravity', sid, 'body', {'key': 'missing-key'})
            self.assertTrue(initial.get('pending'))
            self.assertTrue(initial.get('scan'))
            self.assertFalse(getattr(manager_module._HISTORY_SYNC_LOCAL, 'in_history_scan', False))

            # Tail drift on resumed scan returns before `timeline = None` inside try; must not hit UnboundLocalError.
            tail_state['version'] = 2
            drifted = self.manager.history_sync('antigravity', sid, 'body', {'key': 'missing-key', 'scan': initial['scan']})
            self.assertEqual(drifted, {'pending': True, 'scanReset': True})
            self.assertFalse(getattr(manager_module._HISTORY_SYNC_LOCAL, 'in_history_scan', False))

            # Mid-loop error after `timeline = None` must propagate rather than being overridden in finally.
            tail_state['fail_mid_scan'] = True
            with self.assertRaises(BridgeUnavailable):
                self.manager.history_sync('antigravity', sid, 'body', {'key': 'missing-key'})
            self.assertFalse(getattr(manager_module._HISTORY_SYNC_LOCAL, 'in_history_scan', False))


class ActivityAndNotificationLightweightTests(unittest.TestCase):
    def setUp(self):
        (ROOT / '.tmp').mkdir(exist_ok=True)
        self.temp = tempfile.TemporaryDirectory(dir=ROOT / '.tmp')
        self.addCleanup(self.temp.cleanup)
        self.root = Path(self.temp.name)
        self.manager = DesktopSessions(self.root)
        self.addCleanup(self.manager.close)

    def test_list_activity_skips_idle_rows_with_user_input_and_uses_background_when_supported(self):
        adapter = SimpleNamespace(supports_lightweight_detail=True)
        self.manager.adapters['deepseek'] = adapter
        binding = self.manager.binding_epochs['deepseek']
        rows = [
            {'id': 'idle-known', 'status': 'idle', 'updatedAt': 10, 'lastUserInputAt': 1700000000},
            {'id': 'active-chat', 'status': 'active', 'updatedAt': 20, 'lastUserInputAt': 1700000010},
            {'id': 'idle-missing', 'status': 'idle', 'updatedAt': 30},
        ]
        real_thread = threading.Thread
        done = threading.Event()
        calls = []

        def fake_read(provider, action, sid=None, body=None):
            calls.append((provider, action, sid, body))
            return {'connected': True, 'session': {'turnId': 't1', 'turnStatus': 'completed'}, 'messages': []}

        def sync_thread(*args, **kwargs):
            target = kwargs['target']
            def run():
                try:
                    target()
                finally:
                    done.set()
            return real_thread(target=run, daemon=True)

        with mock.patch('bridge.clients.manager.threading.Thread', side_effect=sync_thread), \
             mock.patch.object(self.manager, '_read', side_effect=fake_read):
            self.manager._list_activity('deepseek', adapter, binding, rows)
            self.assertTrue(done.wait(2))

        called_sids = {sid for _, _, sid, _ in calls}
        self.assertNotIn('idle-known', called_sids)
        self.assertEqual(called_sids, {'active-chat', 'idle-missing'})
        self.assertTrue(all(body == {'background': True} for _, _, _, body in calls))
        self.assertIn(('deepseek', binding, 'idle-known'), self.manager.activity)

        # Provider without supports_lightweight_detail=True (e.g. generic Mock) omits background payload.
        plain_adapter = mock.Mock()
        self.manager.adapters['claude'] = plain_adapter
        binding_claude = self.manager.binding_epochs['claude']
        done.clear()
        calls.clear()
        with mock.patch('bridge.clients.manager.threading.Thread', side_effect=sync_thread), \
             mock.patch.object(self.manager, '_read', side_effect=fake_read):
            self.manager._list_activity('claude', plain_adapter, binding_claude, [{'id': 'c1', 'status': 'idle', 'updatedAt': 1}])
            self.assertTrue(done.wait(2))
        self.assertEqual(calls, [('claude', 'detail', 'c1', None)])

    def test_optional_notification_reader_requires_explicit_implementation(self):
        class LegacyDesktop:
            def __getattr__(self, name):
                return lambda *args: {'unexpected': name}
        self.assertIsNone(_desktop_detail_reader(LegacyDesktop()))
        reader = lambda *args: {'turns': []}
        self.assertIs(_desktop_detail_reader(SimpleNamespace(notification_detail=reader)), reader)
        class Desktop:
            def notification_detail(self, provider, sid):
                return {'turns': []}
        self.assertEqual(_desktop_detail_reader(Desktop())('deepseek', 'chat'), {'turns': []})

    def test_notification_detail_and_scan_desktops_respect_lightweight_and_mock_compatibility(self):
        light_adapter = SimpleNamespace(supports_lightweight_detail=True, directory=self.root / 'dsh')
        light_adapter.call = mock.Mock(return_value={
            'connected': True,
            'session': {'id': 'chat-1', 'cwd': str(self.root)},
            'turns': [{'turnId': 't1', 'status': 'completed'}],
            'messages': [],
        })
        self.manager.adapters['deepseek'] = light_adapter
        self.manager._model_identity = mock.Mock(side_effect=AssertionError('background detail must skip _model_identity'))
        detail = self.manager.notification_detail('deepseek', 'chat-1')
        light_adapter.call.assert_called_once_with('detail', 'chat-1', {'background': True})
        self.assertEqual(detail['modelCatalogIdentity'], '')
        self.assertEqual(detail['draftAccountIdentity'], '')

        plain_adapter = mock.Mock()
        plain_adapter.call.return_value = {'connected': True, 'session': {'id': 'chat-2'}, 'turns': []}
        self.manager.adapters['claude'] = plain_adapter
        self.manager._model_identity = mock.Mock(return_value='claude-id')
        plain_detail = self.manager.notification_detail('claude', 'chat-2')
        plain_adapter.call.assert_called_once_with('detail', 'chat-2', {})
        self.assertEqual(plain_detail['modelCatalogIdentity'], 'claude-id')

        # Notifications._scan_desktops uses notification_detail when defined on DesktopSessions-like objects.
        desktop = SimpleNamespace(
            notification_rows=lambda: [{'provider': 'antigravity', 'host': 'desktop:antigravity', 'id': 'ag-1', 'status': 'idle', 'updatedAt': 1, 'requests': []}],
            enabled=lambda provider: True,
            notification_detail=mock.Mock(return_value={'connected': True, 'turns': [{'turnId': 't1', 'status': 'completed'}]}),
            call=mock.Mock(side_effect=AssertionError('call should not be used when notification_detail exists')),
        )
        bridge = mock.Mock()
        bridge.notification_candidates.return_value = []
        bridge.notification_updates.return_value = []
        notif_dir = self.root / 'notif'
        notif_dir.mkdir()
        notifications = Notifications(bridge, notif_dir, desktop_sessions=desktop)
        self.addCleanup(notifications.close)
        save_settings(notif_dir, {'mobileEnabled': True})
        notifications.desktop_poll_at = 0
        notifications.scan()
        desktop.notification_detail.assert_called_once_with('antigravity', 'ag-1')
        desktop.call.assert_not_called()

        # Generic Mock() without notification_detail falls back to selected.call().
        mock_desktop = mock.Mock()
        mock_desktop.notification_rows.return_value = [
            {'provider': 'deepseek', 'host': 'desktop:deepseek', 'id': 'd-1', 'status': 'idle', 'updatedAt': 1, 'requests': []}
        ]
        mock_desktop.enabled.return_value = True
        mock_desktop.call.return_value = {'connected': True, 'turns': [{'turnId': 't1', 'status': 'completed'}]}
        mock_notif_dir = self.root / 'notif-mock'
        mock_notif_dir.mkdir()
        mock_notifications = Notifications(bridge, mock_notif_dir, desktop_sessions=mock_desktop)
        self.addCleanup(mock_notifications.close)
        save_settings(mock_notif_dir, {'mobileEnabled': True})
        mock_notifications.desktop_poll_at = 0
        mock_notifications.scan()
        mock_desktop.call.assert_called_once_with('deepseek', 'detail', 'd-1')
