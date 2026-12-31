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

    def test_empty_claude_pages_continue_across_scan_budget_without_losing_turn_identity(self):
        from bridge.clients.claude import history, model
        manager = self.manager()
        with tempfile.TemporaryDirectory() as directory, patch.object(history, 'MAX_PAGE_BYTES', 1200), \
                patch.object(sync, 'RECENT_SCAN_BYTES', 1000):
            path = Path(directory)/'fixture.jsonl'
            events = [{'type': 'user', 'uuid': 'first', 'message': {'content': 'original'}},
                      *[{'type': 'api-request-blob', 'payload': 'x'*900} for _ in range(9)],
                      {'type': 'assistant', 'uuid': 'last', 'message': {'content': 'answer'}}]
            path.write_text(''.join(json.dumps(event)+'\n' for event in events), encoding='utf-8')

            def native(provider, action, sid, options):
                rows, before, more = history.page(path, sid, options.get('historyBefore'), options['historyLimit'])
                return {'session': {'status': 'idle'}, 'messages': model.transcript(rows),
                        'history': {'before': before, 'hasMore': more}}

            manager.call.side_effect = native
            first = DesktopSessions.history_sync(manager, 'claude', 'test', 'recent', {})
            self.assertTrue(first.get('pending'))
            self.assertNotIn('rows', first)
            page = self.read(manager, 'recent', scan=first['scan'])
            self.assertEqual([row['text'] for row in page['rows'] if sync.primary(row)], ['original', 'answer'])
            self.assertEqual({row['turnId'] for row in page['rows']}, {'user:first:text:0'})

    def test_recent_counts_invisible_file_bytes_after_finding_a_stable_prompt(self):
        from bridge.clients.claude import history, model
        manager = self.manager()
        with tempfile.TemporaryDirectory() as directory, patch.object(history, 'MAX_PAGE_BYTES', 1200), \
                patch.object(sync, 'RECENT_SCAN_BYTES', 3000):
            path = Path(directory)/'fixture.jsonl'
            events = [{'type': 'user', 'uuid': 'old', 'message': {'content': 'previous'}},
                      *[{'type': 'api-request-blob', 'payload': 'x'*900} for _ in range(12)],
                      {'type': 'user', 'uuid': 'q', 'message': {'content': 'question'}},
                      {'type': 'assistant', 'uuid': 'a', 'message': {'content': 'answer'}}]
            path.write_text(''.join(json.dumps(event)+'\n' for event in events), encoding='utf-8')

            def native(provider, action, sid, options):
                rows, before, more = history.page(path, sid, options.get('historyBefore'), options['historyLimit'])
                return {'session': {'status': 'idle'}, 'messages': model.transcript(rows),
                        'history': {'before': before, 'hasMore': more}}

            manager.call.side_effect = native
            recent = self.read(manager, 'recent')
            self.assertLessEqual(manager.call.call_count, 4)
            self.assertEqual([r['text'] for r in recent['rows']], ['question', 'answer'])
            self.assertTrue(recent['before'])
            manager.call.reset_mock()
            self.assertTrue(self.read(manager, 'recent', ifVersion=recent['version'])['notModified'])
            manager.call.assert_called_once()
            older = self.read(manager, 'older', before=recent['before'])
            self.assertEqual([r['text'] for r in older['rows']], ['previous'])
            self.assertFalse(older['hasMore'])

    def test_oversized_older_record_cannot_hide_an_aligned_tail_or_be_skipped_on_scroll(self):
        from bridge.clients.claude import history, model
        from bridge.clients.errors import HistoryPageTooLarge, BridgeUnavailable
        with tempfile.TemporaryDirectory() as root:
            path = Path(root) / 'history.jsonl'
            def row(role, text):
                return json.dumps({'type': role, 'uuid': role + text[:1], 'message': {'role': role, 'content': text}}) + '\n'

            def native(provider, action, sid, options):
                records, cursor, more = history.page(path, sid, options.get('historyBefore'), options['historyLimit'])
                return {'session': {'status': 'idle'}, 'messages': model.transcript(records),
                        'history': {'before': cursor, 'hasMore': more}}

            body = 'x' * (history.MAX_PAGE_BYTES + 1) + '结束'
            huge = row('assistant', body)
            path.write_text(row('user', 'previous') + huge + row('user', 'question') + row('assistant', 'answer'))
            manager = self.manager()
            manager.call.side_effect = native
            recent = self.read(manager, 'recent', turnLimit=1)
            self.assertEqual([r['text'] for r in recent['rows']], ['question', 'answer'])
            self.assertTrue(recent['hasMore'])
            older = self.read(manager, 'older', before=recent['before'])
            self.assertEqual(older['rows'][0]['text'], 'previous')
            answer = older['rows'][1]
            self.assertTrue(answer['truncated'])
            end = self.read(manager, 'body', key=answer['key'], version=answer['version'], offset=len(body) - 2)
            self.assertEqual(end['text'], '结束')
            self.assertIsNone(end['next'])
            path.write_text(huge + row('assistant', 'orphan'))
            self.assertEqual(self.read(manager, 'recent')['rows'][-1]['text'], 'orphan')

        # The shared rule applies to a native transport limit only after page
        # shrinking is exhausted. Other failures must never publish stale data.
        for error in (HistoryPageTooLarge('oversize'), BridgeUnavailable('access changed')):
            manager = self.manager('deepseek')
            def detail(provider, action, sid, options):
                if 'historyBefore' in options:
                    raise error
                return {'session': {'status': 'idle'}, 'history': {'before': 'cursor', 'hasMore': True},
                        'messages': [{'id': 'q', 'role': 'user', 'text': 'question'},
                                     {'id': 'a', 'role': 'assistant', 'text': 'answer'}]}
            manager.call.side_effect = detail
            if isinstance(error, HistoryPageTooLarge):
                recent = self.read(manager, 'recent', provider='deepseek')
                self.assertEqual([r['text'] for r in recent['rows']], ['question', 'answer'])
                self.assertEqual(manager.call.call_args.args[3]['historyLimit'], 1)
                self.assertTrue(recent['hasMore'])
            else:
                with self.assertRaisesRegex(BridgeUnavailable, 'access changed'):
                    self.read(manager, 'recent', provider='deepseek')
                self.assertFalse(manager.history_views)

    def test_matching_continuations_do_not_read_the_whole_message_again(self):
        from bridge.features.sessions.stream_json import keep_text
        self.revision = None
        self.entries = [self.entries[0], dict(self.entries[-1], text=keep_text('x' * 250000 + 'a'))]
        manager = self.manager()
        row = self.read(manager, 'recent')['rows'][-1]
        first = self.read(manager, 'body', key=row['key'], version=row['version'])
        manager.call.reset_mock()
        next_part = self.read(manager, 'body', key=row['key'], version=row['version'], offset=first['next'])
        self.assertEqual(next_part['offset'], first['next'])
        manager.call.assert_not_called()
        self.entries[-1]['text'] = keep_text('x' * 250000 + 'b')
        changed = self.read(manager, 'recent')['rows'][-1]
        self.assertNotEqual(changed['version'], row['version'])
        latest = self.read(manager, 'body', key=changed['key'], version=changed['version'], offset=250000)
        self.assertEqual(latest['text'], 'b')

    def test_batched_reply_continuations_share_a_snapshot_but_not_a_new_read_or_binding(self):
        self.revision = None
        self.entries = [self.entries[0], dict(self.entries[-1], text='中' * 180000)]
        for provider in ('claude', 'deepseek', 'zcode', 'antigravity'):
            with self.subTest(provider=provider):
                manager = self.manager(provider)
                row = self.read(manager, 'recent', provider)['rows'][-1]
                params = {'key': row['key'], 'version': row['version'], 'blocks': 4}
                page = self.read(manager, 'body', provider, offset=0, **params)
                manager.call.reset_mock()
                page = self.read(manager, 'body', provider, offset=page['next'], **params)
                self.assertEqual(page['offset'], 64000)
                manager.call.assert_not_called()
                manager.binding_epochs[provider] += 1
                self.read(manager, 'body', provider, offset=page['next'], **params)
                manager.call.assert_called_once()
                manager.call.reset_mock()
                self.read(manager, 'body', provider, offset=0, **params)
                manager.call.assert_called_once()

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

    def test_quiet_live_watch_observes_completion_without_another_file_write(self):
        # The last message can arrive before the native client clears busy.
        # The first detail still sees a live task. There is no later disk event.
        self.entries = [self.entries[0], self.entries[-1]]
        for provider in ('antigravity', 'claude', 'zcode', 'deepseek'):
            with self.subTest(provider=provider), tempfile.TemporaryDirectory(dir='.tmp') as area:
                path = Path(area).resolve() / 'history.jsonl'
                path.write_text('unchanged')
                adapter = SimpleNamespace(record_path=lambda sid: str(path))
                manager = self.manager(provider, adapter)
                source = manager.call.side_effect
                state = {'status': 'active'}
                manager.call.side_effect = lambda *args: {**source(*args), 'session': dict(state)}
                probe, wait, _ = DesktopSessions.sync_watch_source(manager, provider, 'test')
                self.addCleanup(wait.close)
                with patch('bridge.clients.manager.time.monotonic', return_value=10) as now:
                    before = probe()
                    page = self.read(manager, 'recent', provider)
                    self.assertEqual(page['session']['status'], 'active')
                    self.assertEqual(before, probe())
                    manager.call.reset_mock()
                    state['status'] = 'idle'
                    if provider == 'antigravity':
                        manager.history_views.clear()  # A second open chat can evict the page.
                    for _ in range(10):
                        self.assertEqual(before, probe())
                    manager.call.assert_not_called()
                    now.return_value += 3
                    after = probe()
                    self.assertNotEqual(before, after)
                    self.assertEqual(manager.call.call_count, 1)
                    self.assertEqual(manager.call.call_args.args[-1]['historyLimit'], 1)
                    result = self.read(manager, 'recent', provider, known={x['key']: x['version'] for x in page['index']})
                    self.assertEqual(result['session']['status'], 'idle')
                    self.assertEqual(result['rows'], [])
                    manager.call.reset_mock()
                    for _ in range(5):
                        now.return_value += 10
                        self.assertEqual(after, probe())
                    manager.call.assert_not_called()

    def test_quiet_live_watch_distinguishes_replaced_approvals_and_revocation(self):
        self.entries = [self.entries[0], self.entries[-1]]
        for provider in ('antigravity', 'claude', 'zcode', 'deepseek'):
            with self.subTest(provider=provider), tempfile.TemporaryDirectory(dir='.tmp') as area:
                path = Path(area).resolve() / 'history.jsonl'
                path.write_text('unchanged')
                manager = self.manager(provider, SimpleNamespace(record_path=lambda sid: str(path)))
                source = manager.call.side_effect
                state = {'status': 'active', 'requests': [{'id': 'one', 'input': 'private'}]}
                manager.call.side_effect = lambda *args: {**source(*args), 'session': dict(state)}
                probe, wait, _ = DesktopSessions.sync_watch_source(manager, provider, 'test')
                self.addCleanup(wait.close)
                with patch('bridge.clients.manager.time.monotonic', return_value=10) as now:
                    page = self.read(manager, 'recent', provider)
                    before = probe()
                    self.assertNotIn('private', repr(before))
                    for pending in ([{'id': 'two'}], []):
                        state['requests'] = pending
                        now.return_value += 3
                        self.assertNotEqual(before, probe())
                        page = self.read(manager, 'recent', provider,
                                         known={x['key']: x['version'] for x in page['index']})
                        self.assertEqual(page['session']['requests'], pending)
                        self.assertEqual(page['rows'], [])
                        before = probe()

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

    def test_watch_revokes_idle_slice_without_waiting_for_a_disk_update(self):
        self.revision = None
        with tempfile.TemporaryDirectory(dir='.tmp') as area:
            path = Path(area).resolve() / 'transcript.jsonl'
            path.write_text('{}\n', encoding='utf8')
            manager = self.manager('antigravity', SimpleNamespace(record_path=lambda sid: str(path)))
            source = manager.call.side_effect
            for session in ({'status': 'active'}, {'status': 'idle', 'requests': [{'id': 'ask'}]}, {}):
                with self.subTest(session=session):
                    manager.call.side_effect = source
                    main = self.read(manager, 'recent', provider='antigravity')
                    key = main['turns'][0]['processes'][0]['key']
                    manager.call.side_effect = lambda *args: {**source(*args), 'session': session}
                    self.read(manager, 'watch', provider='antigravity')
                    for _ in range(2):
                        manager.call.reset_mock()
                        self.read(manager, 'process', provider='antigravity', key=key)
                        self.assertTrue(manager.call.called)
                        self.assertTrue(manager.call.call_args_list[0].args[-1]['background'])

    def test_discard_an_idle_slice_evicted_during_file_verification(self):
        self.revision = None
        with tempfile.TemporaryDirectory(dir='.tmp') as area:
            path = Path(area).resolve() / 'transcript.jsonl'
            path.write_text('{}\n', encoding='utf8')
            manager = self.manager('antigravity', SimpleNamespace(record_path=lambda sid: str(path)))
            main = self.read(manager, 'recent', provider='antigravity')
            key = main['turns'][0]['processes'][0]['key']
            revision = next(iter(manager.history_views.values()))['revision']

            def evict(*args):
                with manager.read_lock:
                    manager.history_views.clear()
                return revision

            with patch.object(DesktopSessions, '_history_transcript_revision', side_effect=evict):
                result = DesktopSessions.history_sync(manager, 'antigravity', 'test', 'process', {'key': key})
            self.assertEqual(result, {'pending': True, 'scanReset': True})
            self.assertFalse(manager.history_views)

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

    def test_antigravity_active_session_with_live_step_count_rechecks_even_with_same_step_count(self):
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
            manager.call.assert_called_once()
            manager.call.reset_mock()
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


if __name__ == '__main__':
    unittest.main()
