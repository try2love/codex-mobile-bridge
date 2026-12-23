"""Historical context must agree with the reviewed edit, including unchanged lines."""
import hashlib
import json
import subprocess
import unittest
from pathlib import Path
from tempfile import TemporaryDirectory
from unittest.mock import patch

from bridge.features.sessions import sync
from bridge.features.sessions.file_changes import text_change, merge_changes
from bridge.features.sessions.timeline import Timeline
from bridge.features.sessions.store import native_turn_file_changes, SessionStore
from bridge.features.sessions.review_context import snapshot_context
from bridge.features.workspace.workspace import operate


def version(text):
    data = text.encode()
    return hashlib.sha1(b'blob %d\0' % len(data) + data).hexdigest()


def example():
    old = ''.join(f'line {n} 内容\n' for n in range(1, 101))
    return old, old.replace('line 26 内容', 'new 26').replace('line 60 内容', 'new 60\nextra')


def timeline_for(*changes, basis='recorded'):
    timeline = Timeline()
    timeline.update({'sequence': 1, 'turns': [{'id': 't', 'status': 'completed', 'messages': [],
                                             'fileChanges': changes, 'fileChangesBasis': basis}]})
    row = timeline.rows[-1]
    return timeline, dict(key=row['key'], version=row['version'], fileIndex=0)


class Reader:
    def __init__(self, timeline, root):
        self.timeline, self.root = timeline, root
        self.reads = 0
        self.reading = False

    @sync.with_file_context
    def timeline_read(self, identifier, mode='page', **options):
        self.reading = True
        try:
            return sync.read(self.timeline, options.pop('sync_mode'), **options)
        finally:
            self.reading = False

    def workspace(self, identifier, action, params):
        assert not self.reading
        self.reads += 1
        return operate(self.root, action, params)


class TurnContextTests(unittest.TestCase):
    def test_bounded_rows_survive_large_unicode_and_obey_version(self):
        old = '😀' * 12400 + '\n\n' + 'y' * 5000 + '\n' + 'safe\n' * 8 + 'before'
        change = text_change('x', old, old.replace('before', 'after'), 1, whole=True)
        timeline, cursor = timeline_for(change)
        first = sync.read(timeline, 'body', **cursor, fileContext=1)
        self.assertEqual((len(first['text']), first['next']), (12402, 2))
        self.assertTrue(sync.read(timeline, 'body', **cursor, fileContext=1, offset=2)['text'].startswith('yyyy'))
        with self.assertRaises(ValueError):
            sync.read(timeline, 'body', **cursor, fileContext=1, offset=990)
        for line in ['x' * 16000, 'x\0y']:
            before = line + '\n' + old
            edit = text_change('x', before, before.replace('before', 'after'), 1, whole=True)
            self.assertNotIn('_context', edit)
            self.assertIn('+after', edit['diff'])

    def test_independent_revisions_are_not_one_complete_file(self):
        before, after = example()
        one = text_change('a.py', before, after, 1, whole=True)
        two = text_change('a.py', after, after.replace('line 48', 'changed'), 1, whole=True)
        change, = merge_changes([one, two])
        self.assertNotIn('_context', change)
        self.assertIn('changed', change['diff'])
        self.assertIn('new 26', change['diff'])
        self.assertTrue(one['_context']['complete'])

    def test_git_spaces_and_utf8_quote_paths_still_require_identical_headers(self):
        old, new = example()
        for path, token in [('a b.py', '{}/a b.py\t'), ('a b.py', '"{}/a b.py"'),
                            ('文 字.py', r'"{}/\346\226\207 \345\255\227.py"' + '\t')]:
            left, right = token.format('a'), token.format('b')
            raw = (f'diff --git {left.rstrip()} {right.rstrip()}\nindex {version(old)}..{version(new)}\n'
                   f'--- {left}\n+++ {right}\n' + text_change(path, old, new, 1)['diff'] + '\n')
            for valid, diff in [(True, raw), (False, raw.replace('diff --git ', 'diff --git other ', 1))]:
                change, = native_turn_file_changes({'diff': diff})
                self.assertEqual(change['path'], path)
                timeline, cursor = timeline_for(change, basis='net')
                reader = Reader(timeline, '')
                with patch.object(reader, 'workspace', return_value=old) as read:
                    page = reader.timeline_read('id', 'sync', sync_mode='body', **cursor)
                    self.assertEqual(page['text'], diff)
                    self.assertEqual('context' in page, valid)
                    self.assertEqual(read.call_count, int(valid))
        renamed = 'diff --git a/one b/a/two\nsimilarity index 100%\nrename from one\nrename to a/two\n'
        self.assertEqual(native_turn_file_changes({'diff': renamed})[0]['path'], 'a/two')

    def test_remote_errors_and_renames_keep_the_patch(self):
        old, new = example()
        patch_text = (f'diff --git a/a.py b/a.py\nindex {version(old)}..{version(new)}\n'
                      '--- a/a.py\n+++ b/a.py\n' + text_change('a.py', old, new, 1)['diff'] + '\n')
        for diff, expected in [(patch_text, 1), (patch_text.replace('b/a.py', 'b/moved.py'), 0)]:
            timeline, cursor = timeline_for(*native_turn_file_changes({'diff': diff}), basis='net')
            reader = Reader(timeline, '')
            with patch.object(reader, 'workspace', side_effect=RuntimeError('offline')) as read:
                raw = reader.timeline_read('id', 'sync', sync_mode='body', **cursor)
                self.assertEqual(raw['text'], diff)
                self.assertNotIn('context', raw)
                self.assertEqual(read.call_count, expected)

    def test_saved_net_is_scoped_to_the_open_turn_and_not_serialized_as_text(self):
        old, new = example()
        raw = (f'diff --git a/a.py b/a.py\nindex {version(old)}..{version(new)}\n'
               '--- a/a.py\n+++ b/a.py\n' + text_change('a.py', old, new, 1)['diff'] + '\n')
        def event(name, **options):
            return {'type': 'event_msg', 'payload': {'type': name, **options}}
        records = [event('task_started', turn_id='one'), event('turn_diff', unified_diff=raw),
                   event('turn_diff', turn_id='other', unified_diff=''), event('task_complete', turn_id='one'),
                   event('turn_diff', unified_diff=''), event('task_started', turn_id='two'),
                   event('turn_diff', thread_id='other', unified_diff=raw), event('task_complete', turn_id='two'),
                   event('task_started', turn_id='three'), event('turn_diff', unified_diff=raw),
                   event('turn_diff', unified_diff=''), event('task_complete', turn_id='three')]
        turns = SessionStore._decode_history('id', {'cwd': '/project'}, records, True)['turns']
        self.assertNotIn('diff', turns[0])
        self.assertEqual(turns[0]['_nativeFileChangesBasis'], 'net')
        self.assertEqual(turns[0]['_nativeFileChanges'][0]['diff'], raw)
        self.assertEqual(turns[1]['_nativeFileChanges'], [])
        self.assertEqual(turns[2]['_nativeFileChanges'], [])

    def test_native_snapshots_preserve_endings_empty_ranges_and_reject_wrong_spans(self):
        source = 'first\r\nsecond\r\nlast'
        diff = '@@ -1,0 +2 @@\n+new\r\n@@ -3 +4 @@\n-last\n\\ No newline at end of file\n+最后\n\\ No newline at end of file\n'
        result = 'first\r\nnew\r\nsecond\r\n最后'
        expected = {'gaps': [1, 1, 0], 'lines': ['first', 'second'], 'complete': True}
        self.assertEqual(snapshot_context(diff, source, other_oid=version(result)), expected)
        self.assertEqual(snapshot_context(diff, result, after=True, other_oid=version(source)), expected)
        for bad in (diff.replace('-3 ', '-2 '), diff.replace('+4 ', '+4,0 '), diff.replace('last', 'LAST'),
                    diff.replace('@@ -3', 'bad\n@@ -3'), diff.replace('+2 ', '+3 ')):
            self.assertIsNone(snapshot_context(bad, source, other_oid=version(result)))

    def test_verified_repository_path_without_following_links_or_accepting_unrelated_blobs(self):
        old, new = example()
        with TemporaryDirectory() as folder:
            root = Path(folder).resolve()
            src = root / 'sub'
            src.mkdir()
            def load(path):
                return operate(str(src), 'review-snapshot', dict(path=path, before=version(old), after=version(new)))
            path = src / 'a.py'
            path.write_bytes(old.encode('utf-8'))
            subprocess.run(['git', 'init', '-q', str(root)], check=True)
            subprocess.run(['git', '-C', str(root), 'add', 'sub/a.py'], check=True)
            path.write_text('subsequent change')
            self.assertEqual(load('a.py'), old)
            path.unlink()
            self.assertEqual(load('a.py'), old)
            (src / 'different').write_text('other')
            self.assertIsNone(load('different'))
            self.assertIsNone(load('.git/config'))
            if hasattr(Path, 'symlink_to'):
                try:
                    (src / 'alias').symlink_to(src / 'different')
                except OSError:
                    return
                with self.assertRaises((ValueError, PermissionError, OSError)):
                    load('alias')

    def test_claude_original_file_and_structured_hunks_must_match(self):
        from bridge.clients.claude.model import _edit_result
        evidence = {'filePath': 'file.js', 'originalFile': 'a\nb\nc\n',
                    'structuredPatch': [{'oldStart': 2, 'oldLines': 1, 'newStart': 2, 'newLines': 1, 'lines': ['-b', '+updated']}]}
        result = _edit_result({'tool_use_id': 'one'}, evidence)['changes'][0]
        self.assertEqual(result['_context'], {'complete': True, 'gaps': [1, 1], 'lines': ['a', 'c']})
        evidence['originalFile'] = 'a\nunrelated\nc\n'
        self.assertNotIn('_context', _edit_result({'tool_use_id': 'one'}, evidence)['changes'][0])

    def test_native_net_context_checks_both_versions_and_only_on_open(self):
        old, new = example()
        body = text_change('a.py', old, new, 1)['diff']
        raw = (f'diff --git a/a.py b/a.py\nindex {version(old)}..{version(new)}\n'
               f'--- a/a.py\n+++ b/a.py\n{body}\n')
        with TemporaryDirectory() as root:
            path = Path(root) / 'a.py'
            path.write_bytes(new.encode('utf-8'))
            timeline, cursor = timeline_for(*native_turn_file_changes({'diff': raw}), basis='net')
            reader = Reader(timeline, root)
            reader.timeline_read('id', 'sync', sync_mode='recent')
            self.assertEqual(reader.reads, 0)
            first = reader.timeline_read('id', 'sync', sync_mode='body', **cursor)
            self.assertEqual(first['context'], {'gaps': [22, 27, 37], 'complete': True})
            self.assertEqual(first['text'], raw)
            path.write_bytes(new.replace('line 8 ', 'unrelated ').encode('utf-8'))
            page = reader.timeline_read('id', 'sync', sync_mode='body', **cursor, fileContext=1)
            self.assertIn('line 8 ', page['text'])
            self.assertEqual(reader.reads, 1)
            for content, diff, basis, reads in [
                (path.read_text(encoding='utf-8'), raw, 'net', 1), (new, raw.replace('line 26 ', 'wrong '), 'net', 1),
                (old, raw.replace('+new 60', '+bad'), 'net', 1),
                (new, raw.replace(version(new), version(new)[:7]), 'net', 0),
                (new, raw, 'recorded', 0), (new, raw.replace('a.py', '../a.py'), 'net', 0),
            ]:
                path.write_bytes(content.encode('utf-8'))
                timeline, cursor = timeline_for(*native_turn_file_changes({'diff': diff}), basis=basis)
                reader = Reader(timeline, root)
                self.assertNotIn('context', reader.timeline_read('id', 'sync', sync_mode='body', **cursor))
                self.assertEqual(reader.reads, reads)
            path.write_bytes(old.encode('utf-8'))
            timeline, cursor = timeline_for(*native_turn_file_changes({'diff': raw}), basis='net')
            self.assertTrue(Reader(timeline, root).timeline_read('id', 'sync', sync_mode='body', **cursor)['context']['complete'])

    def test_context_is_not_in_the_list_or_the_raw_patch_and_is_versioned(self):
        old, new = example()
        change = text_change('a.py', old, new, 1, whole=True)
        timeline, cursor = timeline_for(change)
        self.assertNotIn('line 8 ', json.dumps(sync.read(timeline, 'recent')))
        raw = sync.read(timeline, 'body', **cursor)
        self.assertEqual(raw['text'], change['diff'])
        self.assertNotIn('line 8 ', raw['text'])
        self.assertEqual(raw['context'], {'gaps': [22, 27, 37], 'complete': True})
        seen, offset = [], 0
        while offset is not None:
            part = sync.read(timeline, 'body', **cursor, fileContext=1, offset=offset)
            self.assertEqual(part['files'], [])
            self.assertEqual(part['fileContext'], 1)
            self.assertLessEqual(len(part['text'].splitlines()), 20)
            self.assertLessEqual(len(part['text']), 16000)
            seen.extend(part['text'].splitlines())
            offset = part['next']
        self.assertEqual(seen, old.splitlines()[:22] + old.splitlines()[29:56] + old.splitlines()[63:])
        other = text_change('a.py', old.replace('line 8 ', 'other '), new.replace('line 8 ', 'other '), 1, whole=True)
        self.assertEqual(change['diff'], other['diff'])
        second, revised = timeline_for(other)
        self.assertNotEqual(cursor['version'], revised['version'])
        with self.assertRaises(sync.SyncCursorChanged):
            sync.read(second, 'body', **cursor, fileContext=1)

    def test_unlocated_fragments_are_expandable_without_claiming_whole_file_or_line_numbers(self):
        old, new = example()
        timeline, cursor = timeline_for(merge_changes([text_change('a', old, new)])[0])
        raw = sync.read(timeline, 'body', **cursor)
        self.assertIn('@@ @@', raw['text'])
        self.assertEqual(raw['context'], {'gaps': [22, 27, 37], 'complete': False})
        self.assertNotIn('@@ -', raw['text'])
        single, key = timeline_for(text_change('a', 'x', 'y'))
        self.assertNotIn('context', sync.read(single, 'body', **key))
        self.assertFalse(sync.read(single, 'body', **key, fileContext=1)['available'])

    def test_context_query_requires_a_file_version_and_unique_stream_selector(self):
        query = {'mode': ['body'], 'key': ['a' * 24 + '-0'], 'fileIndex': ['0'],
                 'version': ['b' * 24], 'fileContext': ['1']}
        self.assertEqual(sync.parse_query(query)[1]['fileContext'], 1)
        for changes in [{'fileContext': ['0']}, {'fileContext': ['1', '1']}, {'path': ['a.py']},
                        {'fileIndex': []}, {'version': []}, {'mode': ['recent']}]:
            with self.assertRaises(ValueError):
                sync.parse_query({k: v for k, v in {**query, **changes}.items() if v})
