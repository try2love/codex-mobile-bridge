"""Turn-specific evidence stays bounded, read-only, and distinct from tool status."""
import unittest

from bridge.features.sessions.model import normalize_state
from bridge.features.sessions.timeline import Timeline, DETAIL_CHARS
from bridge.features.sessions.sync import body, parse_query
from bridge.features.sessions.store import native_file_changes


class TurnEvidenceTests(unittest.TestCase):
    def test_only_settled_codex_changes_can_claim_a_completed_edit(self):
        item = {'type': 'fileChange', 'changes': [{'path': 'a.py', 'diff': '+attempt'}]}
        for fields in [{'status': status} for status in
                       ('running', 'pending', 'declined', 'denied', 'cancelled', 'canceled', 'failed', 'error',
                        'rejected', 'skipped', 'interrupted', 'inProgress', 'pendingApproval', 'futureState')] + [
                {'status': 'completed', 'success': False}, {'status': 'completed', 'error': 'cancelled'}]:
            with self.subTest(fields=fields):
                self.assertFalse(native_file_changes([{**item, **fields}]))
        self.assertEqual(native_file_changes([item])[0]['diff'], '+attempt')
        for flag in ({'status': 'unknown'}, {'success': False}, {'truncated': True}, {'error': 'stopped'}, {'is_error': True}):
            with self.subTest(flag=flag):
                self.assertFalse(native_file_changes([{**item, 'changes': [{**item['changes'][0], **flag}]}]))
        timeline = Timeline()
        timeline.update({'sequence': 1, 'turns': [{'id': 'stale', 'status': 'unknown', 'messages': [],
                        'fileChanges': native_file_changes([item]), 'fileChangesBasis': 'recorded'}]})
        self.assertFalse(timeline.rows)

    def test_native_add_delete_diff_is_file_content_not_patch_syntax(self):
        source = '# Notes\n-item\n+++literal\n@@ source, not a hunk\nlast'
        for kind, prefix in [('add', '+'), ('delete', '-')]:
            with self.subTest(kind=kind):
                change = native_file_changes([{'type': 'fileChange', 'status': 'completed', 'changes': [
                    {'path': 'notes.md', 'kind': {'type': kind}, 'diff': source}]}])[0]
                self.assertEqual((change['added'], change['removed']), (5, 0) if kind == 'add' else (0, 5))
                lines = change['diff'].splitlines()
                self.assertEqual(lines[0], '@@ -0,0 +1,5 @@' if kind == 'add' else '@@ -1,5 +0,0 @@')
                self.assertEqual(lines[1:6], [prefix + line for line in source.splitlines()])
                self.assertEqual(lines[6], '\\ No newline at end of file')

    def test_created_then_updated_file_preserves_order_and_native_counts(self):
        update = '@@ -1 +1 @@\n-old\n+new\n'
        changes = native_file_changes([
            {'type': 'fileChange', 'id': 'create', 'changes': [{'path': 'file.js', 'kind': {'type': 'add'}, 'diff': 'old\n\n'}]},
            {'type': 'fileChange', 'id': 'edit', 'changes': [{'path': 'file.js', 'kind': {'type': 'update'}, 'diff': update}]},
        ])
        self.assertEqual(len(changes), 1)
        self.assertEqual((changes[0]['added'], changes[0]['removed']), (3, 1))
        self.assertEqual(changes[0]['diff'], '@@ -0,0 +1,2 @@\n+old\n+\n\n' + update)

    def test_patch_chunks_are_scoped_to_turn_and_file_and_invalidate_equal_count_edits(self):
        patch = '@@ -1 +1 @@\n-old\n+' + 'x' * (DETAIL_CHARS * 2)
        turns = [{'id': name, 'status': 'completed', 'messages': [], 'fileChanges': [
            {'path': '../../outside.py', 'added': 1, 'removed': 1, 'diff': value},
            {'path': 'deleted.py', 'added': 0, 'removed': 1, 'diff': '-deleted'},
        ]} for name, value in [('old', patch), ('new', '+other-turn')]]
        timeline = Timeline();timeline.update({'sequence': 1, 'turns': turns})
        row = timeline.rows[0];parts = [];offset = 0
        while offset is not None:
            page = body(timeline, key=row['key'], fileIndex=0, offset=offset, version=row['version'])
            self.assertLessEqual(len(page['text']), DETAIL_CHARS)
            self.assertEqual(page['fileIndex'], 0)
            self.assertEqual(page['files'], [])
            parts.append(page['text']);offset = page['next']
        self.assertEqual(''.join(parts), patch)
        self.assertEqual(body(timeline, key=row['key'], fileIndex=1)['text'], '-deleted')
        self.assertNotIn(patch, str(timeline.page()))
        for index in (-1, 2, True, '0'):
            with self.assertRaises(ValueError):
                body(timeline, key=row['key'], fileIndex=index)
        turns[0]['fileChanges'][0]['diff'] = '+new-evidence'
        timeline.update({'sequence': 2, 'turns': turns})
        page = body(timeline, key=row['key'], fileIndex=0, offset=16000, version=row['version'])
        self.assertNotEqual(page['version'], row['version'])
        self.assertEqual(page['offset'], 0)
        self.assertEqual(page['text'], '+new-evidence')

    def test_patch_query_rejects_paths_and_negative_or_duplicate_file_indices(self):
        key = 'a' * 24 + '-0'
        mode, options = parse_query({'mode': ['body'], 'key': [key], 'fileIndex': ['1']})
        self.assertEqual((mode, options['fileIndex']), ('body', 1))
        for query in ({'fileIndex': ['-1']}, {'fileIndex': ['0', '1']}, {'fileIndex': ['../file']}, {'path': ['secret']}):
            with self.assertRaises(ValueError):
                parse_query({'mode': ['body'], 'key': [key], **query})

    def test_collaboration_call_completion_does_not_complete_the_child(self):
        for include_body in (True, False):
            view = normalize_state({'turns': [{'id': 'turn', 'items': [{
                'id': 'spawn', 'type': 'collabAgentToolCall', 'tool': 'spawnAgent', 'status': 'completed',
                'receiverThreadIds': ['child'], 'agentsStates': {'child': {'status': 'running'}},
            }]}]}, process_bodies=include_body)
            event = view['turns'][0]['messages'][0]['agentEvent']
            self.assertEqual(event['agents'][0]['status'], 'running')

    def test_only_live_compaction_changes_the_progress_and_finished_row_version(self):
        from bridge.features.sessions.sync import read
        item = {'type': 'contextCompaction', 'id': 'c'}
        turn = {'turnId': 't', 'status': 'inProgress', 'items': [item]}
        state = {'threadRuntimeStatus': {'type': 'active'}, 'turns': [turn]}
        for source in ('automatic', 'manual'):
            item.update(source=source, completed=False)
            timeline = Timeline()
            view = normalize_state(state, process_bodies=False)
            self.assertTrue(view.get('contextCompacting'))
            self.assertFalse(normalize_state(state, connected=False).get('contextCompacting'))
            timeline.update(dict(view, sequence=1), conversation=True)
            first = read(timeline, 'recent')
            row, = first['rows']
            self.assertEqual(row['title'], '正在压缩上下文')
            item['completed'] = True
            timeline.update(dict(normalize_state(state), sequence=2), conversation=True)
            page = read(timeline, 'recent', known={row['key']: row['version']})
            self.assertFalse(page['meta'].get('contextCompacting'))
            self.assertNotEqual(first['sourceVersion'], page['sourceVersion'])
            self.assertEqual(page['rows'][0]['title'], '已整理上下文')
        del item['completed']
        self.assertFalse(normalize_state(state).get('contextCompacting'))
        item.update(completed=False, completedAtMs=1700000000000)
        self.assertFalse(normalize_state(state).get('contextCompacting'))
        del item['completedAtMs']
        turn['items'].append({'type': 'contextCompaction', 'id': 'end', 'completed': True})
        self.assertFalse(normalize_state(state).get('contextCompacting'))
        turn['items'].pop()
        item['completed'] = False
        turn['status'] = 'interrupted'
        self.assertFalse(normalize_state(state).get('contextCompacting'))
        turn['status'] = 'inProgress'
        state['turns'].append({'turnId': 'new', 'status': 'inProgress', 'items': []})
        self.assertFalse(normalize_state(state).get('contextCompacting'))

    def test_native_agent_lifecycle_and_compaction_stay_outside_process_pages(self):
        items = [{'type': 'subAgentActivity', 'id': str(i), 'kind': event,
                  'agentThreadId': 'child', 'agentPath': '/root/review'}
                 for i, event in enumerate(('started', 'interacted', 'completed', 'interrupted'))]
        items.append({'type': 'contextCompaction', 'id': 'compact'})
        view = normalize_state({'turns': [{'id': 'turn', 'items': items}]}, process_bodies=False)
        view['sequence'] = 1
        timeline = Timeline();timeline.update(view, conversation=True)
        self.assertEqual([r.get('agentEvent', {}).get('event') for r in timeline.conversation_rows],
                         ['started', None, 'completed', 'interrupted', None])
        self.assertEqual(timeline.conversation_rows[1]['kind'], 'processPage')
        self.assertEqual(timeline.conversation_rows[-1]['kind'], 'contextCompaction')


if __name__ == '__main__':
    unittest.main()
