import copy
import json
import sqlite3
import tempfile
import threading
import unittest
from collections import OrderedDict
from pathlib import Path
from types import SimpleNamespace
from unittest.mock import Mock, patch

from bridge.clients.antigravity.model import gateway_id
from bridge.clients.manager import DesktopSessions
from bridge.features.sessions import sync


class DesktopProjectionReuseTests(unittest.TestCase):
    def setUp(self):
        self.entries = [
            {'id': 'question', 'turnId': 'long', 'role': 'user', 'text': 'original'},
            *({'id': str(i), 'turnId': 'long', 'role': 'activity',
               'kind': 'commandExecution', 'text': 'command ' + str(i)}
              for i in range(1000)),
            {'id': 'answer', 'turnId': 'long', 'role': 'assistant', 'text': 'answer'},
        ]
        self.revision = 'r1'
        self.revision_on_tail_only = False

    def manager(self, provider='claude', adapter=None):
        def native(_provider, action, sid, options):
            self.assertEqual((_provider, action, sid), (provider, 'detail', 'test'))
            end = int(options.get('historyBefore', len(self.entries)))
            start = max(0, end - options['historyLimit'])
            history = {'before': str(start) if start else None, 'hasMore': bool(start)}
            if self.revision and (not self.revision_on_tail_only or 'historyBefore' not in options):
                history['revision'] = self.revision
            return {'session': {'status': 'idle'}, 'messages': copy.deepcopy(self.entries[start:end]),
                    'history': history}

        return SimpleNamespace(read_lock=threading.Lock(), history_scans=OrderedDict(), history_views=OrderedDict(),
                               binding_epochs={provider: 1}, require_enabled=Mock(), adapters={provider: adapter},
                               call=Mock(side_effect=native))

    def read(self, manager, mode, provider='claude', **options):
        value = DesktopSessions.history_sync(manager, provider, 'test', mode, options)
        while value.get('scan'):
            value = DesktopSessions.history_sync(manager, provider, 'test', mode,
                                                 {**options, 'scan': value['scan']})
        self.assertFalse(value.get('pending'))
        return value

    def test_versioned_scan_projects_at_sparse_checkpoints_and_hot_pages_reuse(self):
        manager = self.manager()
        with patch.object(DesktopSessions, '_project_history', wraps=DesktopSessions._project_history) as project:
            page = self.read(manager, 'recent')
            group = page['turns'][0]['processes'][0]['key']
            self.assertLess(project.call_count, 8)
            self.assertEqual([r['text'] for r in page['rows'] if sync.primary(r)], ['original', 'answer'])
            project.reset_mock()
            manager.call.reset_mock()
            first = self.read(manager, 'process', key=group, limit=100)
            next_page = self.read(manager, 'process', key=group, after=first['next'], limit=100)
            self.assertEqual(manager.call.call_count, 2)
            project.assert_not_called()
            self.assertEqual(next_page['rows'][0]['order'], 100)
            unchanged = self.read(manager, 'process', key=group, limit=100, ifVersion=first['version'])
            self.assertTrue(unchanged['notModified'])
            self.assertEqual(unchanged['rows'], [])

    def test_unversioned_reuse_checks_every_contributing_page_and_detects_older_edit(self):
        self.revision = None
        manager = self.manager('deepseek')
        main = self.read(manager, 'recent', provider='deepseek')
        key = main['turns'][0]['processes'][0]['key']
        with patch.object(DesktopSessions, '_project_history', wraps=DesktopSessions._project_history) as project:
            manager.call.reset_mock()
            first = self.read(manager, 'process', provider='deepseek', key=key)
            self.assertGreater(manager.call.call_count, 10)
            project.assert_not_called()
            version = first['version']
            self.entries[1]['text'] = 'older process amended'
            changed = self.read(manager, 'process', provider='deepseek', key=key, ifVersion=version)
            self.assertFalse(changed['notModified'])
            self.assertEqual(changed['rows'][0]['text'], 'older process amended')
            self.assertGreater(project.call_count, 0)

    def test_revision_on_tail_only_does_not_authorize_older_cached_bodies(self):
        self.revision_on_tail_only = True
        manager = self.manager()
        main = self.read(manager, 'recent')
        key = main['turns'][0]['processes'][0]['key']
        first = self.read(manager, 'process', key=key)
        self.entries[1]['text'] = 'source page without a version was edited'
        changed = self.read(manager, 'process', key=key, ifVersion=first['version'])
        self.assertFalse(changed['notModified'])
        self.assertEqual(changed['rows'][0]['text'], 'source page without a version was edited')

    def test_new_revision_or_binding_never_uses_previous_projection(self):
        manager = self.manager()
        main = self.read(manager, 'recent')
        key = main['turns'][0]['processes'][0]['key']
        initial = self.read(manager, 'process', key=key)
        self.entries[1]['text'] = 'first revision edit'
        self.revision = 'r2'
        second = self.read(manager, 'process', key=key, ifVersion=initial['version'])
        self.assertFalse(second['notModified'])
        self.assertEqual(second['rows'][0]['text'], 'first revision edit')
        self.entries[1]['text'] = 'change of binding'
        manager.binding_epochs['claude'] += 1
        rebound = self.read(manager, 'process', key=key, ifVersion=second['version'])
        self.assertFalse(rebound['notModified'])
        self.assertEqual(rebound['rows'][0]['text'], 'change of binding')

    def test_renderer_only_session_without_saved_record_keeps_watch_fallback(self):
        adapter = SimpleNamespace(record_path=Mock(side_effect=KeyError('no saved record')))
        manager = self.manager('zcode', adapter)
        source = DesktopSessions.sync_watch_source(manager, 'zcode', 'test')
        self.assertIsNone(source)
        value = self.read(manager, 'watch', provider='zcode')
        self.assertRegex(value['version'], r'^[0-9a-f]{24}$')
        adapter.record_path.assert_called_once_with('test')
        manager.adapters.clear()
        self.assertIsNone(DesktopSessions.sync_watch_source(manager, 'zcode', 'test'))
        self.assertEqual(self.read(manager, 'watch', provider='zcode')['version'], value['version'])

    def test_first_native_read_can_construct_a_deferred_adapter(self):
        manager = self.manager()
        source = manager.call.side_effect
        adapter = object()

        def first_read(*args):
            manager.adapters['claude'] = adapter
            return source(*args)

        manager.call.side_effect = first_read
        value = self.read(manager, 'recent')
        self.assertTrue(value['index'])
        self.assertEqual(next(iter(manager.history_views))[-1], id(adapter))

    def test_antigravity_reuses_only_the_same_verified_pair_of_log_files(self):
        self.revision = None
        with tempfile.TemporaryDirectory(dir='.tmp') as area:
            compact = Path(area).resolve() / 'transcript.jsonl'
            compact.write_text('{}\n', encoding='utf8')
            full = compact.with_name('transcript_full.jsonl')
            full.write_text('{}\n', encoding='utf8')
            manager = self.manager('antigravity', SimpleNamespace(record_path=lambda sid: str(compact)))
            main = self.read(manager, 'recent', provider='antigravity')
            key = main['turns'][0]['processes'][0]['key']
            manager.call.reset_mock()
            first = self.read(manager, 'process', provider='antigravity', key=key)
            manager.call.assert_not_called()
            full.write_text('{"amended":true}\n', encoding='utf8')
            self.entries[1]['text'] = 'amended full transcript'
            newer = self.read(manager, 'process', provider='antigravity', key=key,
                              ifVersion=first['version'])
            self.assertFalse(newer['notModified'])
            self.assertEqual(newer['rows'][0]['text'], 'amended full transcript')

    def test_antigravity_active_session_bypasses_idle_fast_path(self):
        self.revision = None
        with tempfile.TemporaryDirectory(dir='.tmp') as area:
            compact = Path(area).resolve() / 'transcript.jsonl'
            compact.write_text('{}\n', encoding='utf8')
            full = compact.with_name('transcript_full.jsonl')
            full.write_text('{}\n', encoding='utf8')
            manager = self.manager('antigravity', SimpleNamespace(record_path=lambda sid: str(compact)))
            source = manager.call.side_effect
            manager.call.side_effect = lambda *args: {**source(*args), 'session': {'status': 'active'}}
            main = self.read(manager, 'recent', provider='antigravity')
            key = main['turns'][0]['processes'][0]['key']
            manager.call.reset_mock()
            self.read(manager, 'process', provider='antigravity', key=key)
            manager.call.assert_called_once()

    def test_antigravity_active_session_with_live_step_count_reuses_and_invalidates_on_step_change(self):
        self.revision = None
        with tempfile.TemporaryDirectory(dir='.tmp') as area:
            compact = Path(area).resolve() / 'transcript.jsonl'
            compact.write_text('{}\n', encoding='utf8')
            full = compact.with_name('transcript_full.jsonl')
            full.write_text('{}\n', encoding='utf8')
            step_holder = {'count': 10}
            adapter = SimpleNamespace(record_path=lambda sid: str(compact),
                                      live_step_count=lambda sid: step_holder['count'])
            manager = self.manager('antigravity', adapter)
            source = manager.call.side_effect
            manager.call.side_effect = lambda *args: {**source(*args), 'session': {'status': 'active'}}
            main = self.read(manager, 'recent', provider='antigravity')
            key = main['turns'][0]['processes'][0]['key']
            manager.call.reset_mock()
            first = self.read(manager, 'process', provider='antigravity', key=key)
            manager.call.assert_not_called()
            step_holder['count'] = 11
            self.read(manager, 'process', provider='antigravity', key=key, ifVersion=first['version'])
            manager.call.assert_called_once()

    def test_antigravity_body_mode_hits_idle_fast_path_preserving_cwd(self):
        self.revision = None
        self.entries[-1]['text'] = 'x' * 50000
        with tempfile.TemporaryDirectory(dir='.tmp') as area:
            compact = Path(area).resolve() / 'transcript.jsonl'
            compact.write_text('{}\n', encoding='utf8')
            full = compact.with_name('transcript_full.jsonl')
            full.write_text('{}\n', encoding='utf8')
            manager = self.manager('antigravity', SimpleNamespace(record_path=lambda sid: str(compact)))
            source = manager.call.side_effect
            manager.call.side_effect = lambda *args: {**source(*args), 'session': {'status': 'idle', 'cwd': '/proj'}}
            main = self.read(manager, 'recent', provider='antigravity')
            answer_row = next(row for row in main['rows'] if row.get('role') == 'assistant')
            manager.call.reset_mock()
            body = self.read(manager, 'body', provider='antigravity',
                             key=answer_row['key'], version=answer_row['version'], offset=0)
            manager.call.assert_not_called()
            self.assertEqual(body['text'], 'x' * len(body['text']))
            self.assertEqual(body['next'], len(body['text']))
            rest = self.read(manager, 'body', provider='antigravity',
                             key=answer_row['key'], version=answer_row['version'], offset=body['next'])
            manager.call.assert_not_called()
            self.assertTrue(rest['text'])

    def test_antigravity_post_detail_live_steps_refresh_stored_in_history_views(self):
        self.revision = None
        Path('.tmp').mkdir(exist_ok=True)
        with tempfile.TemporaryDirectory(dir='.tmp') as area:
            compact = Path(area).resolve() / 'transcript.jsonl'
            compact.write_text('{}\n', encoding='utf8')
            full = compact.with_name('transcript_full.jsonl')
            full.write_text('{}\n', encoding='utf8')
            step_holder = {'count': None}
            adapter = SimpleNamespace(record_path=lambda sid: str(compact),
                                      live_step_count=lambda sid: step_holder['count'])
            manager = self.manager('antigravity', adapter)
            source = manager.call.side_effect

            def detail_populating_steps(*args):
                # Simulates cold-start detail populating _step_counts_cache via waiting_state_by_cid.
                if step_holder['count'] is None:
                    step_holder['count'] = 10
                return {**source(*args), 'session': {'status': 'active'}}

            manager.call.side_effect = detail_populating_steps
            main = self.read(manager, 'recent', provider='antigravity')
            key = main['turns'][0]['processes'][0]['key']
            stored = next(iter(manager.history_views.values()))
            self.assertEqual(stored['live_steps'], 10)
            manager.call.reset_mock()
            # Very first process slice hits fast_cached without an avoidable cold miss.
            first = self.read(manager, 'process', provider='antigravity', key=key)
            manager.call.assert_not_called()
            # After step count bumps without file change, miss re-verifies and updates cached live_steps.
            step_holder['count'] = 11
            self.read(manager, 'process', provider='antigravity', key=key, ifVersion=first['version'])
            manager.call.assert_called_once()
            self.assertEqual(next(iter(manager.history_views.values()))['live_steps'], 11)
            manager.call.reset_mock()
            self.read(manager, 'process', provider='antigravity', key=key, ifVersion=first['version'])
            manager.call.assert_not_called()

    def test_antigravity_live_step_count_resolves_cli_and_ide_surfaces_and_process_miss_skips_account_scope(self):
        Path('.tmp').mkdir(exist_ok=True)
        tmp_dir = tempfile.TemporaryDirectory(dir='.tmp')
        self.addCleanup(tmp_dir.cleanup)
        root = Path(tmp_dir.name).resolve()
        home = root / 'home'
        cid_cli = '11111111-2222-4333-8444-555555555555'
        cid_ide = '22222222-3333-4444-8555-666666666666'

        def seed_surface(dir_name, cid, title):
            surf = home / '.gemini' / dir_name
            surf.mkdir(parents=True, exist_ok=True)
            conn = sqlite3.connect(str(surf / 'conversation_summaries.db'))
            try:
                conn.execute(
                    '''
                    CREATE TABLE conversation_summaries (
                        conversation_id TEXT PRIMARY KEY,
                        title TEXT, preview TEXT, step_count INTEGER,
                        last_modified_time TEXT, workspace_uris TEXT,
                        status TEXT, source TEXT, project_id TEXT,
                        parent_conversation_id TEXT, nesting_depth INTEGER,
                        not_fully_idle INTEGER, killed INTEGER, agent_name TEXT
                    )
                    '''
                )
                conn.execute(
                    'INSERT INTO conversation_summaries VALUES (?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?)',
                    (cid, title, '[]', 2, '2026-12-10T00:00:00Z', '[]',
                     'CASCADE_RUN_STATUS_IDLE', '', '', '', 0, 0, 0, ''),
                )
                conn.commit()
            finally:
                conn.close()
            logs_dir = surf / 'brain' / cid / '.system_generated' / 'logs'
            logs_dir.mkdir(parents=True, exist_ok=True)
            steps = [
                {'step_index': 0, 'type': 'USER_INPUT', 'content': 'hi'},
                {'step_index': 1, 'type': 'PLANNER_RESPONSE', 'tool_calls': [{'name': 'run_command', 'args': {'CommandLine': '"ls"'}}]},
                {'step_index': 2, 'type': 'PLANNER_RESPONSE', 'content': 'done'},
            ]
            (logs_dir / 'transcript.jsonl').write_text(
                '\n'.join(json.dumps(s) for s in steps) + '\n', encoding='utf-8',
            )

        seed_surface('antigravity-cli', cid_cli, 'CLI Chat')
        seed_surface('antigravity-ide', cid_ide, 'IDE Chat')
        settings = root / 'desktop-sessions/settings.json'
        settings.parent.mkdir(parents=True)
        settings.write_text(json.dumps({'antigravityHome': str(home), 'enabled': {'antigravity': True}}))

        manager = DesktopSessions(root)
        self.addCleanup(manager.close)
        agy = manager.adapters['antigravity']
        sid_cli = gateway_id('cli', cid_cli)
        sid_ide = gateway_id('ide', cid_ide)
        agy.cli._step_counts_cache['cli'] = {cid_cli: 42}
        agy.cli._step_counts_cache['ide'] = {cid_ide: 17}
        self.assertEqual(agy.live_step_count(sid_cli), 42)
        self.assertEqual(agy.live_step_count(sid_ide), 17)

        with patch.object(agy.cli, 'available', return_value=True), \
                patch.object(agy.cli, 'waiting_state_by_cid', return_value=({}, set())), \
                patch.object(agy.cli, 'annotations_for', return_value={}), \
                patch.object(agy.cli, 'resolve_model_display', return_value=('', '', '')), \
                patch.object(agy.cli, 'context_window_metadata', return_value=None), \
                patch.object(agy.cli, 'current_model_quota', return_value={}), \
                patch.object(agy, 'account_scope', return_value='acct-hash') as mock_acct:
            recent = manager.history_sync('antigravity', sid_cli, 'recent', {})
            self.assertGreaterEqual(mock_acct.call_count, 1)
            key = recent['turns'][0]['processes'][0]['key']
            mock_acct.reset_mock()
            manager.history_views.clear()
            proc = manager.history_sync('antigravity', sid_cli, 'process', {'key': key})
            self.assertTrue(proc['rows'])
            mock_acct.assert_not_called()


if __name__ == '__main__':
    unittest.main()
