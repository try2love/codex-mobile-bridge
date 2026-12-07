"""Turn-specific evidence stays bounded, read-only, and distinct from tool status."""
import unittest

from bridge.features.sessions.model import normalize_state
from bridge.features.sessions.timeline import Timeline, DETAIL_CHARS
from bridge.features.sessions.sync import body, parse_query


class TurnEvidenceTests(unittest.TestCase):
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
