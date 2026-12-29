import base64
import copy
import json
import tempfile
import threading
import unittest
from collections import OrderedDict
from pathlib import Path
from types import SimpleNamespace
from unittest.mock import Mock, patch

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

    def test_recent_page_stops_at_byte_budget_for_a_giant_turn(self):
        # 超大会话里一个回合可能横跨几十 MB，凑不齐 20 条消息。按字节封顶后
        # 返回已读到的最近一段，而不是让客户端反复 scan 直到超时。
        stamp = [1, 2, 3, 4, 5]
        entries = [{'id': str(i), 'turnId': 'long', 'role': 'activity',
                    'kind': 'commandExecution', 'text': 'command ' + str(i)} for i in range(1000)]
        entries.append({'id': 'answer', 'turnId': 'long', 'role': 'assistant', 'text': 'answer'})

        def cursor(end):
            return base64.urlsafe_b64encode(json.dumps(['origin', stamp, end]).encode()).decode().rstrip('=')

        index_by_end = {100_000_000: len(entries)}

        def native(_provider, action, sid, options):
            self.assertEqual(action, 'detail')
            before = options.get('historyBefore')
            end = (100_000_000 if not before else
                   json.loads(base64.urlsafe_b64decode(before + '=' * (-len(before) % 4)))[2])
            index = index_by_end[end]
            start = max(0, index - options['historyLimit'])
            next_end = end - 4 * 1024 * 1024 if start else 0
            index_by_end[next_end] = start
            return {'session': {'status': 'idle'}, 'messages': copy.deepcopy(entries[start:index]),
                    'history': {'before': cursor(next_end) if start else None, 'hasMore': bool(start)}}

        manager = SimpleNamespace(read_lock=threading.Lock(), history_scans=OrderedDict(), history_views=OrderedDict(),
                                  binding_epochs={'claude': 1}, require_enabled=Mock(), adapters={'claude': object()},
                                  call=Mock(side_effect=native))
        page = DesktopSessions.history_sync(manager, 'claude', 'test', 'recent', {})
        self.assertFalse(page.get('pending'))
        self.assertTrue(page['index'])
        self.assertTrue(page['hasMore'])
        self.assertLessEqual(manager.call.call_count, 5)
        calls = manager.call.call_count
        # 同样的尾部直接复用封顶后的投影：只重新读一次最新页，不再往回扫这 16 MB。
        again = DesktopSessions.history_sync(manager, 'claude', 'test', 'recent', {})
        self.assertFalse(again.get('pending'))
        self.assertEqual(manager.call.call_count, calls + 1)

    def test_cut_head_cursors_survive_loading_older_pages(self):
        # 超大会话的最近页从回合中间截断，没有用户输入，回合 id 只能是 history。
        # 之后加载更早页找到用户输入时，已经发布的行键与过程游标必须保持不变。
        stamp = [1, 2, 3, 4, 5]
        entries = [{'id': 'question', 'role': 'user', 'text': 'original'}]
        entries.extend({'id': f'tool-{i}', 'role': 'activity', 'kind': 'commandExecution',
                        'text': 'command ' + str(i)} for i in range(1200))
        entries.append({'id': 'answer', 'role': 'assistant', 'text': 'answer'})

        def cursor(end):
            return base64.urlsafe_b64encode(json.dumps(['origin', stamp, end]).encode()).decode().rstrip('=')

        index_by_end = {100_000_000: len(entries)}

        def native(_provider, action, sid, options):
            self.assertEqual(action, 'detail')
            before = options.get('historyBefore')
            end = (100_000_000 if not before else
                   json.loads(base64.urlsafe_b64decode(before + '=' * (-len(before) % 4)))[2])
            index = index_by_end[end]
            start = max(0, index - options['historyLimit'])
            next_end = end - 4 * 1024 * 1024 if start else 0
            index_by_end[next_end] = start
            return {'session': {'status': 'idle'}, 'messages': copy.deepcopy(entries[start:index]),
                    'history': {'before': cursor(next_end) if start else None, 'hasMore': bool(start)}}

        manager = SimpleNamespace(read_lock=threading.Lock(), history_scans=OrderedDict(), history_views=OrderedDict(),
                                  history_cuts={}, binding_epochs={'claude': 1}, require_enabled=Mock(),
                                  adapters={'claude': object()}, call=Mock(side_effect=native))
        recent = self.read(manager, 'recent')
        self.assertTrue(recent['hasMore'])
        cut_keys = [row['key'] for row in recent['rows']]
        group = next(turn for turn in recent['turns'] if turn['id'] == 'history')['processes'][0]['key']
        older_cursor = recent['before']
        self.assertTrue(older_cursor)
        # 首次过程读取在截断投影上成功。
        first = self.read(manager, 'process', key=group, limit=100)
        self.assertTrue(first['rows'])
        # 继续向更早翻页，直到把用户输入也读进来。
        older = self.read(manager, 'older', before=older_cursor, limit=20)
        self.assertFalse(older.get('reset'))
        self.assertTrue(older['rows'])
        self.assertTrue(any(row['role'] == 'user' for row in older['rows']))
        # 截断页里的行键与过程分组在新投影中保持不变，旧游标仍可用。
        all_keys = {row['key'] for row in older['rows']}
        self.assertTrue(all_keys)
        self.assertNotIn(older_cursor, all_keys)
        after = self.read(manager, 'process', key=group, limit=100)
        self.assertEqual([row['key'] for row in after['rows']], [row['key'] for row in first['rows']])
        # 再读最近页时，截断回合仍以原来的行键和过程键出现。
        again = self.read(manager, 'recent')
        self.assertEqual([row['key'] for row in again['rows']], cut_keys)
        self.assertIn(group, [p['key'] for turn in again['turns'] for p in turn['processes']])

    def test_watch_only_projection_does_not_publish_a_cut_head(self):
        # 最近页已经读到用户输入，没有截断回合。watch 只看最新一页，投影出的
        # history 回合不能写进截断表；否则下一次 recent 会把回答挪到 history 回合。
        self.entries = [{'id': 'question', 'role': 'user', 'text': 'original'}]
        self.entries.extend({'id': f'tool-{i}', 'role': 'activity', 'kind': 'commandExecution',
                             'text': 'command ' + str(i)} for i in range(70))
        self.entries.append({'id': 'answer', 'role': 'assistant', 'text': 'answer'})
        manager = self.manager()
        first = self.read(manager, 'recent')
        keys = [row['key'] for row in first['rows']]
        self.assertEqual([turn['id'] for turn in first['turns']], ['user:question'])
        self.assertEqual(getattr(manager, 'history_cuts', {}), {})
        self.read(manager, 'watch')
        self.assertEqual(getattr(manager, 'history_cuts', {}), {})
        again = self.read(manager, 'recent')
        self.assertEqual([row['key'] for row in again['rows']], keys)
        self.assertEqual([turn['id'] for turn in again['turns']], ['user:question'])

    def test_empty_byte_capped_recent_scan_resumes_until_an_anchor_exists(self):
        # 超大会话末尾全是不可投影的记录时，字节封顶不能返回 before 为空的空页；
        # 应继续扫描或留作可续扫任务，直到读到更早的有效消息。
        stamp = [1, 2, 3, 4, 5]

        def cursor(end):
            return base64.urlsafe_b64encode(json.dumps(['origin', stamp, end]).encode()).decode().rstrip('=')

        def native(_provider, action, sid, options):
            before = options.get('historyBefore')
            end = (100_000_000 if not before else
                   json.loads(base64.urlsafe_b64decode(before + '=' * (-len(before) % 4)))[2])
            next_end = end - 4 * 1024 * 1024 if end > 76_000_000 else 0
            messages = ([{'id': 'question', 'role': 'user', 'text': 'original'},
                         {'id': 'answer', 'role': 'assistant', 'text': 'answer'}]
                        if end <= 76_000_000 else [])
            return {'session': {'status': 'idle'}, 'messages': copy.deepcopy(messages),
                    'history': {'before': cursor(next_end) if next_end else None, 'hasMore': bool(next_end)}}

        manager = SimpleNamespace(read_lock=threading.Lock(), history_scans=OrderedDict(), history_views=OrderedDict(),
                                  history_cuts={}, binding_epochs={'claude': 1}, require_enabled=Mock(),
                                  adapters={'claude': object()}, call=Mock(side_effect=native))
        first = DesktopSessions.history_sync(manager, 'claude', 'test', 'recent', {})
        self.assertTrue(first.get('pending'))
        self.assertTrue(first.get('scan'))
        value = DesktopSessions.history_sync(manager, 'claude', 'test', 'recent', {'scan': first['scan']})
        while value.get('scan'):
            value = DesktopSessions.history_sync(manager, 'claude', 'test', 'recent', {'scan': value['scan']})
        self.assertFalse(value.get('pending'))
        self.assertEqual([row['text'] for row in value['rows'] if sync.primary(row)], ['original', 'answer'])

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
            manager.call.assert_called_once()
            full.write_text('{"amended":true}\n', encoding='utf8')
            self.entries[1]['text'] = 'amended full transcript'
            newer = self.read(manager, 'process', provider='antigravity', key=key,
                              ifVersion=first['version'])
            self.assertFalse(newer['notModified'])
            self.assertEqual(newer['rows'][0]['text'], 'amended full transcript')


if __name__ == '__main__':
    unittest.main()
