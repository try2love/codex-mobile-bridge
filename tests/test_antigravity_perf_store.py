"""Performance, caching, security-invariant, and pagination contract tests for Antigravity store & adapter."""
import json
import os
from pathlib import Path
import sqlite3
import tempfile
import unittest
from unittest import mock
import uuid

from bridge.clients.antigravity import store as agy_store
from bridge.clients.antigravity.adapter import Antigravity
from bridge.clients.antigravity.model import gateway_id
from bridge.clients.antigravity.store import (
    AntigravityStore,
    _MAX_ANNOTATION_CACHE,
    read_annotation_pbtxt,
)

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


class AntigravityPerfStoreTests(unittest.TestCase):
    def setUp(self):
        (ROOT / '.tmp').mkdir(exist_ok=True)
        self.tmp = tempfile.TemporaryDirectory(dir=ROOT / '.tmp')
        self.addCleanup(self.tmp.cleanup)
        self.home = Path(self.tmp.name) / 'home'
        self.bridge_dir = Path(self.tmp.name) / 'bridge'
        self.root = self.home / '.gemini' / 'antigravity'
        self.project = Path(self.tmp.name) / 'workspace'
        self.project.mkdir(parents=True, exist_ok=True)
        with agy_store._ANNOTATION_CACHE_LOCK:
            agy_store._ANNOTATION_CACHE.clear()

    def _row(self, cid=CID, cwd=None, time_str='2026-12-01T10:00:00Z'):
        uris = json.dumps([(cwd or self.project).resolve().as_uri()])
        return (
            cid, 'Title', '', 5, time_str, uris,
            'CASCADE_RUN_STATUS_IDLE', 'CORTEX_TRAJECTORY_SOURCE_CONVERSATION',
            '', '', 0, 0, 0, '',
        )

    def test_annotation_pbtxt_cache_hits_copy_invalidation_and_bound(self):
        ann_dir = self.root / 'annotations'
        ann_dir.mkdir(parents=True, exist_ok=True)
        pbtxt = ann_dir / f'{CID}.pbtxt'
        pbtxt.write_text('title: "Initial"\narchived: false\n', encoding='utf-8')

        orig_read_text = Path.read_text
        read_calls = 0

        def counted_read_text(path_self, *args, **kwargs):
            nonlocal read_calls
            if path_self == pbtxt:
                read_calls += 1
            return orig_read_text(path_self, *args, **kwargs)

        with mock.patch.object(Path, 'read_text', autospec=True, side_effect=counted_read_text):
            first = read_annotation_pbtxt(self.root, CID)
            self.assertEqual(first, {'title': 'Initial', 'archived': False})
            # Mutating returned dict must not pollute the cached entry
            first['title'] = 'MUTATED'
            first['extra'] = 123
            second = read_annotation_pbtxt(self.root, CID)
            self.assertEqual(second, {'title': 'Initial', 'archived': False})
            self.assertEqual(read_calls, 1)

            # Updating mtime_ns/size invalidates immediately
            st_before = pbtxt.stat()
            pbtxt.write_text('title: "Updated"\narchived: true\n', encoding='utf-8')
            os.utime(pbtxt, ns=(st_before.st_atime_ns, st_before.st_mtime_ns + 1_000_000))
            third = read_annotation_pbtxt(self.root, CID)
            self.assertEqual(third, {'title': 'Updated', 'archived': True})
            self.assertEqual(read_calls, 2)

        # Deletion and symlink replacement bypass cache safely
        pbtxt.unlink()
        self.assertEqual(read_annotation_pbtxt(self.root, CID), {})
        outside = Path(self.tmp.name) / 'outside.pbtxt'
        outside.write_text('title: "SymlinkLeak"\n', encoding='utf-8')
        pbtxt.symlink_to(outside)
        self.assertEqual(read_annotation_pbtxt(self.root, CID), {})

        # Bounded cache size <= 512
        for idx in range(_MAX_ANNOTATION_CACHE + 25):
            uid = str(uuid.UUID(int=idx + 1))
            (ann_dir / f'{uid}.pbtxt').write_text(f'title: "Chat {idx}"\n', encoding='utf-8')
            self.assertEqual(read_annotation_pbtxt(self.root, uid)['title'], f'Chat {idx}')
        with agy_store._ANNOTATION_CACHE_LOCK:
            self.assertLessEqual(len(agy_store._ANNOTATION_CACHE), _MAX_ANNOTATION_CACHE)

    def test_discover_projects_short_ttl_and_db_stat_invalidation(self):
        _create_surface_db(self.root, [self._row()])
        store = AntigravityStore(self.bridge_dir / 'scratch', home=self.home)

        with mock.patch('bridge.clients.antigravity.store.time.monotonic', return_value=100.0) as clock, \
                mock.patch.object(store, 'list_sessions', wraps=store.list_sessions) as list_spy:
            p1 = store.discover_projects()
            self.assertEqual(len(p1), 1)
            self.assertEqual(p1[0]['cwd'], str(self.project.resolve()))
            # Mutating returned dict must not pollute cache
            p1[0]['name'] = 'MUTATED'

            # Within 5s TTL and unchanged DB: hits cache without calling list_sessions or FUSE stat
            clock.return_value = 104.9
            p2 = store.discover_projects()
            self.assertEqual(p2[0]['name'], self.project.name)
            self.assertEqual(list_spy.call_count, 1)

            # After 5s TTL expires: refreshes
            clock.return_value = 105.0
            p3 = store.discover_projects()
            self.assertEqual(len(p3), 1)
            self.assertEqual(list_spy.call_count, 2)

            # DB modification invalidates immediately even within TTL (0.1s later)
            clock.return_value = 105.1
            second_proj = Path(self.tmp.name) / 'workspace-two'
            second_proj.mkdir()
            db_path = self.root / 'conversation_summaries.db'
            st_before = db_path.stat()
            conn = sqlite3.connect(str(db_path))
            try:
                conn.execute(
                    'INSERT INTO conversation_summaries VALUES (?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?)',
                    self._row(cid=str(uuid.uuid4()), cwd=second_proj, time_str='2026-12-02T10:00:00Z'),
                )
                conn.commit()
            finally:
                conn.close()
            os.utime(db_path, ns=(st_before.st_atime_ns, st_before.st_mtime_ns + 1_000_000))
            p4 = store.discover_projects()
            self.assertEqual(len(p4), 2)
            self.assertEqual(list_spy.call_count, 3)

            # Changing store.home invalidates cache
            other_home = Path(self.tmp.name) / 'other-home'
            other_home.mkdir()
            store.home = other_home
            p5 = store.discover_projects()
            self.assertEqual(p5, [])
            self.assertEqual(list_spy.call_count, 4)

    def test_adapter_request_deduplicates_available_and_user_status_while_preserving_write_guards(self):
        _create_surface_db(self.root, [self._row()])
        _write_transcript(self.root, CID, [
            {'step_index': 0, 'type': 'USER_INPUT', 'content': 'hello'},
            {'step_index': 1, 'type': 'PLANNER_RESPONSE', 'content': 'world'},
        ])
        adapter = Antigravity(self.bridge_dir, home=self.home)
        self.addCleanup(adapter.close)
        sid = gateway_id('app', CID)
        adapter._update_session_settings(sid, model='gemini-example')

        avail_calls = []
        rpc_calls = []

        def fake_available(surface='app'):
            avail_calls.append(surface)
            return surface == 'app'

        def fake_rpc(method, payload=None, *, surface='app', expected_identity=None, return_identity=False):
            rpc_calls.append((method, payload, surface))
            if method == 'GetAllCascadeTrajectories':
                return {'trajectorySummaries': {CID: {'status': 'CASCADE_RUN_STATUS_IDLE'}}}
            if method == 'GetUserStatus':
                return {
                    'userStatus': {
                        'email': 'ks@example.test',
                        'cascadeModelConfigData': {
                            'clientModelConfigs': [
                                {'modelId': 'gemini-example', 'label': 'Gemini Example', 'modelOrAlias': {'model': 'MODEL_TEST'}}
                            ]
                        },
                    }
                }
            if method == 'RetrieveUserQuotaSummary':
                return {'response': {'groups': []}}
            if method == 'GetCascadeTrajectoryGeneratorMetadata':
                return {'generatorMetadata': []}
            if method == 'ListBackgroundTasks':
                return {'tasks': []}
            if method == 'SendUserCascadeMessage':
                return {}
            return {}

        with mock.patch.object(adapter.cli, 'available', side_effect=fake_available), \
                mock.patch.object(adapter.cli, 'source_identity', return_value='pid-1'), \
                mock.patch.object(adapter.cli, 'call_ls_rpc', side_effect=fake_rpc):
            # 1. Cold detail: each surface probed at most once (3, not 4); GetUserStatus at most 2 (not 3)
            detail = adapter.call('detail', sid)
            self.assertTrue(detail['draftAccountIdentity'])
            self.assertEqual(detail['session']['modelDisplayName'], 'Gemini Example')
            self.assertEqual(len(avail_calls), 3)
            self.assertEqual(avail_calls.count('app'), 1)
            self.assertLessEqual(sum(1 for m, _, _ in rpc_calls if m == 'GetUserStatus'), 2)

            # 2. Warm detail: GetUserStatus called only once (from account_scope refresh=True), 0 quota RPCs
            avail_calls.clear()
            rpc_calls.clear()
            adapter.call('detail', sid)
            self.assertEqual(avail_calls.count('app'), 1)
            self.assertEqual([m for m, _, _ in rpc_calls], ['GetUserStatus'])

            # 3. Tasks, resume, and image avoid redundant _session() / available() probes
            avail_calls.clear()
            adapter.call('tasks', sid)
            self.assertEqual(avail_calls, ['app'])

            avail_calls.clear()
            adapter.call('resume', sid)
            self.assertEqual(avail_calls, ['app'])

            avail_calls.clear()
            with self.assertRaises(ValueError):
                adapter.call('image', sid, {})
            self.assertEqual(avail_calls, [])

            # 4. 0f8a54ad invariant: account_scope() always refreshes GetUserStatus,
            # and writes (send / fork / revert / archive) never reuse display waiting caches.
            rpc_calls.clear()
            adapter.account_scope()
            adapter.account_scope()
            self.assertEqual([m for m, _, _ in rpc_calls], ['GetUserStatus', 'GetUserStatus'])

            rpc_calls.clear()
            adapter.call('send', sid, {'text': 'follow up'})
            self.assertIn('GetAllCascadeTrajectories', [m for m, _, _ in rpc_calls])
            self.assertIn('SendUserCascadeMessage', [m for m, _, _ in rpc_calls])

            avail_calls.clear()
            rpc_calls.clear()
            adapter.call('work-mode', sid, {'mode': 'default'})
            self.assertEqual(avail_calls, ['app'])
            self.assertIn('GetAllCascadeTrajectories', [m for m, _, _ in rpc_calls])

    def test_read_transcript_page_and_detail_pagination_contract(self):
        _create_surface_db(self.root, [self._row()])
        # Build 380 steps across 10 turns (38 steps per turn)
        steps = []
        idx = 0
        for turn in range(10):
            steps.append({'step_index': idx, 'type': 'USER_INPUT', 'content': f'user turn {turn}'})
            idx += 1
            for sub in range(37):
                steps.append({
                    'step_index': idx,
                    'type': 'PLANNER_RESPONSE',
                    'thinking': f'thought {turn}-{sub}',
                    'content': f'reply {turn}-{sub}',
                })
                idx += 1
        _write_transcript(self.root, CID, steps)

        adapter = Antigravity(self.bridge_dir, home=self.home)
        self.addCleanup(adapter.close)
        sid = gateway_id('app', CID)

        with mock.patch.object(adapter.cli, 'available', return_value=False):
            # adapter.call('detail') uses historyLimit/historyBefore and returns pagination inside detail['history']
            first = adapter.call('detail', sid, {'historyLimit': 40})
            self.assertIsNone(first.get('hasMore'))
            self.assertIsNone(first.get('nextCursor'))
            self.assertTrue(first['history']['hasMore'])
            self.assertIsNotNone(first['history']['before'])
            # 6 turns * 38 steps = 228 steps (< 260 cap); each PLANNER_RESPONSE emits thinking + assistant
            self.assertGreater(len(first['messages']), 40)
            self.assertEqual(len(first['turns']), 6)

            # Paginating backward with historyBefore covers the remaining 4 turns without overlap
            seen_ids = {m['id'] for m in first['messages']}
            cursor = first['history']['before']
            while cursor:
                older = adapter.call('detail', sid, {'historyLimit': 40, 'historyBefore': cursor})
                page_ids = {m['id'] for m in older['messages']}
                self.assertFalse(seen_ids & page_ids)
                seen_ids.update(page_ids)
                cursor = older['history']['before'] if older['history']['hasMore'] else None
            self.assertIn('step-0-user', seen_ids)
            self.assertEqual(len(seen_ids), sum(2 if s['type'] == 'PLANNER_RESPONSE' else 1 for s in steps))

    def test_reused_compact_and_full_offset_caches_across_history_before_and_safety_invariants(self):
        _create_surface_db(self.root, [self._row()])
        # 280 steps across 10 turns (> 1 page) + full_path with an abandoned branch rewound at step 1.
        compact = []
        full = [
            {'step_index': 0, 'type': 'USER_INPUT', 'content': 'turn 0'},
            {'step_index': 1, 'type': 'PLANNER_RESPONSE', 'content': 'ABANDONED FULL STEP 1'},
            {'step_index': 2, 'type': 'PLANNER_RESPONSE', 'content': 'ABANDONED FULL STEP 2'},
        ]
        idx = 0
        for turn in range(10):
            u = {'step_index': idx, 'type': 'USER_INPUT', 'content': f'user turn {turn}'}
            compact.append(u)
            full.append(u)
            idx += 1
            for sub in range(27):
                full_text = f'FULL HYDRATED REPLY {turn}-{sub}'
                c_step = {
                    'step_index': idx,
                    'type': 'PLANNER_RESPONSE',
                    'content': f'short {turn}-{sub}',
                    'truncated_fields': ['content'],
                }
                f_step = {
                    'step_index': idx,
                    'type': 'PLANNER_RESPONSE',
                    'content': full_text,
                }
                compact.append(c_step)
                full.append(f_step)
                idx += 1
        logs_dir = _write_transcript(self.root, CID, compact)
        full_path = logs_dir / 'transcript_full.jsonl'
        full_path.write_text('\n'.join(json.dumps(s) for s in full) + '\n', encoding='utf-8')

        adapter = Antigravity(self.bridge_dir, home=self.home)
        self.addCleanup(adapter.close)
        sid = gateway_id('app', CID)
        seen_texts = []

        with mock.patch.object(adapter.cli, 'available', return_value=True), \
                mock.patch.object(adapter.cli, 'waiting_state_by_cid', return_value=({}, set())), \
                mock.patch.object(adapter.cli, 'context_window_metadata', return_value=None), \
                mock.patch.object(adapter.cli, 'current_model_quota', return_value={}), \
                mock.patch.object(adapter, 'account_scope', return_value='acct-1') as scope_spy, \
                mock.patch.object(adapter.store, '_load_reconciled_steps', wraps=adapter.store._load_reconciled_steps) as compact_read, \
                mock.patch.object(adapter.store, '_hydrate_truncated_steps', wraps=adapter.store._hydrate_truncated_steps) as hydrate_spy:
            first = adapter.call('detail', sid, {'historyLimit': 40})
            self.assertEqual(first['draftAccountIdentity'], 'acct-1')
            self.assertEqual(scope_spy.call_count, 1)
            self.assertEqual(compact_read.call_count, 1)
            seen_texts.extend(m['text'] for m in first['messages'] if m['role'] == 'assistant')

            cursor = first['history']['before']
            page_count = 1
            while cursor:
                older = adapter.call('detail', sid, {'historyLimit': 40, 'historyBefore': cursor})
                page_count += 1
                self.assertEqual(older['draftAccountIdentity'], '')
                seen_texts.extend(m['text'] for m in older['messages'] if m['role'] == 'assistant')
                cursor = older['history']['before'] if older['history']['hasMore'] else None

            self.assertGreater(page_count, 1)
            self.assertEqual(scope_spy.call_count, 1)
            self.assertEqual(compact_read.call_count, 1)
            self.assertEqual(hydrate_spy.call_count, page_count)

            all_text = '\n'.join(seen_texts)
            self.assertIn('FULL HYDRATED REPLY 0-0', all_text)
            self.assertIn('FULL HYDRATED REPLY 9-26', all_text)
            self.assertNotIn('ABANDONED FULL STEP', all_text)

            # Seek-only reuse on warm _full_index_cache even when outer _transcript_cache is cleared.
            with adapter.store._cache_lock:
                adapter.store._transcript_cache.clear()
            reused = adapter.call('detail', sid, {'historyLimit': 40})
            self.assertIn('FULL HYDRATED REPLY 9-26', '\n'.join(m['text'] for m in reused['messages']))
            self.assertEqual(compact_read.call_count, 1)

            # revert_anchor() bypasses _compact_cache and always reads disk directly.
            self.assertTrue(adapter.store.revert_anchor(self.root, CID, 0))
            self.assertEqual(compact_read.call_count, 2)

        # Updating transcript_full.jsonl invalidates _full_index_cache immediately; symlink swap refuses safely.
        st_full = full_path.stat()
        full[-1] = {'step_index': full[-1]['step_index'], 'type': 'PLANNER_RESPONSE', 'content': 'EDITED FULL LAST'}
        full_path.write_text('\n'.join(json.dumps(s) for s in full) + '\n', encoding='utf-8')
        os.utime(full_path, ns=(st_full.st_atime_ns, st_full.st_mtime_ns + 1_000_000))
        with mock.patch.object(adapter.cli, 'available', return_value=False):
            edited = adapter.call('detail', sid, {'historyLimit': 40})
        self.assertIn('EDITED FULL LAST', edited['messages'][-1]['text'])

        outside = Path(self.tmp.name) / 'outside_full.jsonl'
        outside.write_text(json.dumps({'step_index': full[-1]['step_index'], 'type': 'PLANNER_RESPONSE', 'content': 'SYMLINK LEAK'}) + '\n')
        full_path.unlink()
        full_path.symlink_to(outside)
        with mock.patch.object(adapter.cli, 'available', return_value=False):
            symlnk = adapter.call('detail', sid, {'historyLimit': 40})
        self.assertNotIn('SYMLINK LEAK', json.dumps(symlnk))

    def test_oversized_compact_history_reuses_a_bounded_index_and_preserves_native_pages(self):
        steps = [{'step_index': 0, 'type': 'USER_INPUT', 'content': 'first'},
                 {'step_index': 1, 'type': 'PLANNER_RESPONSE', 'content': 'abandoned', 'model': 'abandoned'},
                 {'step_index': 2, 'type': 'USER_INPUT', 'content': 'rewound'},
                 {'step_index': 1, 'type': 'PLANNER_RESPONSE', 'content': 'restored', 'model': 'original'}]
        steps.extend({'step_index': i, 'type': 'PLANNER_RESPONSE', 'content': f'step {i}',
                      'plannerResponse': {'model': 'latest'}, 'status': 'DONE', 'diagnostic': 'private' * 400}
                     for i in range(2, 410))
        steps[135] = {'step_index': 133, 'type': 'SYSTEM_MESSAGE',
                      'content': 'Stop hook blocked termination: 手机端发来新追问，请直接继续处理并回复用户：\n\n继续'}
        steps[152]['tool_calls'] = [{'name': 'tool'}]
        steps[378] = {'step_index': 376, 'type': 'USER_INPUT', 'content': 'latest input',
                      'created_at': '2026-12-20T05:00:00Z'}
        path = _write_transcript(self.root, CID, steps) / 'transcript.jsonl'
        store = AntigravityStore(self.bridge_dir/'indexed', home=self.home)
        baseline = AntigravityStore(self.bridge_dir/'original', home=self.home)
        with mock.patch.object(agy_store, '_MAX_COMPACT_CACHE_BYTES', 512 * 1024), \
                mock.patch.object(agy_store.time, 'monotonic', return_value=10), \
                mock.patch.object(store, '_load_reconciled_steps', wraps=store._load_reconciled_steps) as load:
            self.assertGreater(path.stat().st_size, agy_store._MAX_COMPACT_CACHE_BYTES)
            for active in (False, True):
                cursor = None
                while True:
                    options = dict(session_active=active, before=cursor)
                    page = store.read_transcript_page(self.root, CID, **options, reuse_compact=True)
                    self.assertEqual(page, baseline.read_transcript_page(self.root, CID, **options))
                    self.assertNotIn('abandoned', json.dumps(page))
                    cursor = page['history']['before']
                    if not cursor:
                        break
            self.assertEqual(load.call_count, 1)
            self.assertNotIn('private', repr(store._compact_cache))
            self.assertNotIn('latest input', repr(store._compact_cache))
            boundary = (376, int(agy_store.parse_timestamp('2026-12-20T05:00:00Z')))
            limited = store.read_transcript_page(self.root, CID, reuse_compact=True, boundary=boundary)
            self.assertEqual(limited, baseline.read_transcript_page(self.root, CID, boundary=boundary))
            self.assertEqual(limited['messages'][-1]['text'], 'latest input')
            with path.open('a') as stream:
                stream.write(json.dumps({'step_index': 406, 'type': 'USER_INPUT', 'content': 'replacement'}) + '\n')
            latest = store.read_transcript_page(self.root, CID, reuse_compact=True)
            self.assertEqual(latest['messages'][-1]['text'], 'replacement')
            self.assertEqual(load.call_count, 2)

    def test_windows_index_uses_handle_identity_when_path_stat_disagrees(self):
        path = _write_transcript(self.root, CID, [{'type': 'USER_INPUT', 'content': 'hello'}]) / 'transcript.jsonl'
        source = mock.Mock(wraps=path)
        with path.open('rb') as stream:
            info = os.fstat(stream.fileno())
        source.stat.return_value = mock.Mock(st_mode=info.st_mode, st_dev=info.st_dev, st_ino=info.st_ino + 1,
                                             st_size=info.st_size, st_mtime_ns=info.st_mtime_ns, st_ctime_ns=info.st_ctime_ns)
        with mock.patch.object(agy_store, 'sys', platform='win32'):
            stamp = agy_store._stat_sig(source)
            self.assertIsNotNone(stamp)
            steps = AntigravityStore._load_reconciled_steps(source, index_stamp=stamp)
            self.assertEqual(AntigravityStore._read_indexed_page(source, steps)[0]['content'], 'hello')

    def test_replaced_compact_file_cannot_supply_an_old_indexed_page(self):
        steps = [{'type': 'USER_INPUT', 'content': 'old input', 'data': 'x' * 10240},
                 {'type': 'PLANNER_RESPONSE', 'content': 'old answer'}]
        path = _write_transcript(self.root, CID, steps) / 'transcript.jsonl'
        store = AntigravityStore(self.bridge_dir/'indexed', home=self.home)
        original = store._read_indexed_page

        def replace(source, page):
            newer = path.with_suffix('.new')
            newer.write_bytes(path.read_bytes().replace(b'old', b'new'))
            newer.replace(source)
            return original(source, page)

        with mock.patch.object(agy_store, '_MAX_COMPACT_CACHE_BYTES', 8192):
            with mock.patch.object(store, '_read_indexed_page', side_effect=replace):
                with self.assertRaisesRegex(ValueError, '历史读取期间发生变化'):
                    store.read_transcript_page(self.root, CID, reuse_compact=True)
            self.assertFalse(store._transcript_cache)
            fresh = store.read_transcript_page(self.root, CID, reuse_compact=True)
            self.assertEqual([r['text'] for r in fresh['messages']], ['new input', 'new answer'])

    def test_store_cache_sweeps_idle_entries_bounds_compact_bytes_and_degrades_on_os_error(self):
        logs_dir = _write_transcript(self.root, CID, [
            {'step_index': 0, 'type': 'USER_INPUT', 'content': 'hello'},
            {'step_index': 1, 'type': 'PLANNER_RESPONSE', 'content': 'short', 'truncated_fields': ['content']},
        ])
        full_path = logs_dir / 'transcript_full.jsonl'
        full_path.write_text(json.dumps({'step_index': 1, 'type': 'PLANNER_RESPONSE', 'content': 'full text'}) + '\n')
        store = AntigravityStore(self.bridge_dir / 'scratch', home=self.home)

        with mock.patch('bridge.clients.antigravity.store.time.monotonic', return_value=10.0) as clock:
            p1 = store.read_transcript_page(self.root, CID, reuse_compact=True)
            self.assertEqual(p1['messages'][-1]['text'], 'full text')
            self.assertEqual(len(store._compact_cache), 1)
            self.assertEqual(len(store._full_index_cache), 1)
            self.assertEqual(len(store._transcript_cache), 1)

            # Advancing past _TRANSCRIPT_CACHE_TTL sweeps stale entries on next read even for another chat.
            other_cid = str(uuid.uuid4())
            _write_transcript(self.root, other_cid, [{'step_index': 0, 'type': 'USER_INPUT', 'content': 'other'}])
            clock.return_value = 12.0
            with mock.patch.object(agy_store, '_MAX_COMPACT_CACHE_BYTES', 8):
                store.read_transcript_page(self.root, other_cid, reuse_compact=True)
            self.assertNotIn(str(logs_dir / 'transcript.jsonl'), store._compact_cache)
            self.assertNotIn(str(full_path), store._full_index_cache)
            self.assertEqual(len(store._compact_cache), 0)

        # Mid-read OSError on compact/full degrades safely without crashing detail read.
        with mock.patch.object(store, '_load_reconciled_steps', side_effect=OSError('stale mount')):
            degraded = store.read_transcript_page(self.root, CID, reuse_compact=True)
            self.assertEqual(degraded['messages'], [])
            degraded_direct = store.read_transcript_page(self.root, CID, reuse_compact=False)
            self.assertEqual(degraded_direct['messages'], [])
        with store._cache_lock:
            store._transcript_cache.clear()
            store._full_index_cache.clear()
        orig_open = Path.open
        def fail_full_open(p_self, *args, **kwargs):
            if p_self == full_path:
                raise OSError('unreadable full')
            return orig_open(p_self, *args, **kwargs)
        with mock.patch.object(Path, 'open', autospec=True, side_effect=fail_full_open):
            fallback = store.read_transcript_page(self.root, CID)
            self.assertEqual(fallback['messages'][-1]['text'], 'short')

        # discover_projects skips paths raising OSError on is_dir; _row_to_summary handles malformed step_count.
        bad_proj = Path(self.tmp.name) / 'stale-proj'
        bad_proj.mkdir()
        _create_surface_db(self.root, [
            self._row(cid=CID, cwd=self.project),
            self._row(cid=str(uuid.uuid4()), cwd=bad_proj),
        ])
        orig_is_dir = Path.is_dir
        def flaky_is_dir(p_self):
            if p_self == bad_proj:
                raise OSError('stale FUSE mount')
            return orig_is_dir(p_self)
        with mock.patch.object(Path, 'is_dir', autospec=True, side_effect=flaky_is_dir):
            projs = store.discover_projects()
            self.assertEqual([p['cwd'] for p in projs], [str(self.project.resolve())])

        malformed = store._row_to_summary('app', self.root, {
            'conversation_id': CID, 'step_count': 'bad-int', 'workspace_uris': '[]',
        })
        self.assertEqual(malformed['stepCount'], 0)

        # read_image rejects symlinked transcript.jsonl and converts OSError on read_bytes to ValueError.
        img_file = Path(self.root) / 'brain' / CID / 'pic.png'
        img_file.write_bytes(b'\x89PNG\r\n\x1a\n')
        (logs_dir / 'transcript.jsonl').write_text(json.dumps({
            'step_index': 0, 'type': 'USER_INPUT', 'media': [{'uri': img_file.as_uri()}],
        }) + '\n')
        with mock.patch.object(Path, 'read_bytes', side_effect=OSError('vanished')):
            with self.assertRaisesRegex(ValueError, '不可读'):
                store.read_image(self.root, CID, {'stepIndex': 0, 'mediaIndex': 0})
        outside_tr = Path(self.tmp.name) / 'outside_tr.jsonl'
        outside_tr.write_text((logs_dir / 'transcript.jsonl').read_text())
        (logs_dir / 'transcript.jsonl').unlink()
        (logs_dir / 'transcript.jsonl').symlink_to(outside_tr)
        with self.assertRaises(ValueError):
            store.read_image(self.root, CID, {'stepIndex': 0, 'mediaIndex': 0})

        # _update_session_settings keeps in-memory state intact and removes .tmp if replace fails.
        adapter = Antigravity(self.bridge_dir, home=self.home)
        self.addCleanup(adapter.close)
        sid = gateway_id('app', CID)
        adapter._update_session_settings(sid, model='gemini-4-neon')
        with mock.patch.object(Path, 'replace', side_effect=OSError('disk full')):
            with self.assertRaises(OSError):
                adapter._update_session_settings(sid, model='broken-model')
        self.assertEqual(adapter._settings[sid]['model'], 'gemini-4-neon')
        self.assertFalse(adapter.settings_file.with_suffix('.tmp').exists())


if __name__ == '__main__':
    unittest.main()
