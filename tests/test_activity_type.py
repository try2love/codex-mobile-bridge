"""Native operation tags survive shared presentation without parsing display text."""
import copy
import json
import unittest

from bridge.clients.antigravity.model import normalize_steps
from bridge.clients.claude.model import transcript
from bridge.clients.deepseek.adapter import messages as dsh_messages
from bridge.clients.manager import DesktopSessions
from bridge.features.sessions import sync
from bridge.features.sessions.model import normalize_item
from bridge.features.sessions.timeline import Timeline


def project(messages, sequence=1):
    timeline = Timeline()
    timeline.update({'sequence': sequence, 'turns': DesktopSessions._history_turns(messages, {})}, conversation=True)
    return timeline


class NativeActivityTypes(unittest.TestCase):
    def test_codex_file_operation_tags_distinguish_create_delete_edit_move_and_mixed_patches(self):
        for change, expected in (
                ({'kind': {'type': 'add'}, 'diff': 'new content'}, 'file-create'),
                ({'kind': {'type': 'delete'}, 'diff': 'old content'}, 'file-delete'),
                ({'kind': {'type': 'update', 'move_path': None}, 'diff': '+new'}, 'file-edit'),
                ({'kind': {'type': 'update', 'move_path': 'moved.py'}, 'diff': '+new'}, 'file-move'),
                ({'type': 'add', 'content': 'new content'}, 'file-create'),
                ({'type': 'delete', 'content': 'old content'}, 'file-delete'),
                ({'type': 'update', 'move_path': 'moved.py', 'unified_diff': '+new'}, 'file-move'),
                ({'type': 'update', 'diff': '*** Add File: guessed.py'}, 'file-edit'),
                ({'diff': '*** Delete File: guessed.py'}, 'file-diff'),
                ({'kind': {'type': ['add']}, 'diff': '+new'}, 'file-diff')):
            for shape in ('list', 'dict'):
                with self.subTest(change=change, shape=shape):
                    changes = [{**change, 'path': 'file.py'}] if shape == 'list' else {'file.py': change}
                    native = {'type': 'fileChange', 'id': 'native-patch', 'status': 'completed', 'changes': changes}
                    before = copy.deepcopy(native)
                    full = normalize_item(native)
                    lazy = normalize_item(native, include_body=False)
                    self.assertEqual((full['activityType'], lazy['activityType']), (expected, expected))
                    self.assertEqual((full['id'], full['status']), ('native-patch', 'completed'))
                    self.assertEqual(native, before)
        mixed = normalize_item({'type': 'fileChange', 'changes': [
            {'path': 'one.py', 'kind': {'type': 'add'}, 'diff': 'new'},
            {'path': 'two.py', 'kind': {'type': 'delete'}, 'diff': 'old'}]})
        self.assertEqual(mixed['activityType'], 'file-diff')

    def test_codex_web_action_tags_are_explicit_and_unknown_actions_do_not_borrow_query_semantics(self):
        for action, expected in (({'type': 'search'}, 'web-search'), ({'type': 'openPage'}, 'web-read'),
                                 ({'type': 'findInPage'}, 'web-read'), ({'type': 'other'}, None),
                                 ({'type': ['search']}, None), (None, None)):
            with self.subTest(action=action):
                source = {'type': 'webSearch', 'id': 'web', 'query': 'search openPage checkpoint', 'action': action}
                full, lazy = normalize_item(source), normalize_item(source, include_body=False)
                self.assertEqual(full.get('activityType'), expected)
                self.assertEqual(lazy.get('activityType'), expected)
                self.assertEqual(json.loads(full['text']), source)
        self.assertNotIn('activityType', normalize_item({'type': 'futureOperation', 'title': 'checkpoint', 'text': 'search'}))

    def test_codex_command_actions_keep_only_native_discriminants_including_unknown_positions(self):
        native = {'id': 'command', 'type': 'commandExecution', 'command': 'opaque command',
                  'aggregatedOutput': 'unchanged result', 'commandActions': [
                      {'type': 'read', 'command': 'secret command', 'path': '/private/path', 'name': 'name'},
                      {'type': 'listFiles', 'path': 'hidden'}, {'type': 'search', 'query': 'hidden'},
                      {'type': 'unknown', 'command': 'do not reparse'}, {'other': 'hidden'}]}
        before = copy.deepcopy(native)
        full = normalize_item(native)
        self.assertEqual(full['commandActions'], [{'type': value} for value in ('read', 'listFiles', 'search', 'unknown')] + [{}])
        self.assertEqual(full['commandActions'], normalize_item(native, include_body=False)['commandActions'])
        self.assertEqual((full['text'], full['output']), ('opaque command', 'unchanged result'))
        self.assertNotIn('activityType', full)
        self.assertEqual(native, before)

    def test_antigravity_native_checkpoint_context_and_orphan_output_ignore_display_words(self):
        rows, _, _ = normalize_steps([
            {'step_index': 1, 'type': 'CHECKPOINT', 'content': 'delete_file search'},
            {'step_index': 2, 'type': 'SYSTEM_MESSAGE', 'content': 'create_file checkpoint'},
            {'step_index': 3, 'type': 'TOOL_RESPONSE', 'content': 'invoke_subagent completed'},
        ])
        self.assertEqual([row['activityType'] for row in rows], ['checkpoint', 'context', 'tool-output'])
        self.assertEqual([row['id'] for row in rows], ['step-1-checkpoint', 'step-2-system', 'step-3-output'])
        self.assertEqual([row['text'] for row in rows], ['delete_file search', 'create_file checkpoint', 'invoke_subagent completed'])
        self.assertFalse(any(row.get('agentEvent') or row.get('fileSummary') for row in rows))

    def test_claude_write_is_an_edit_operation_and_an_unmatched_receipt_is_only_output(self):
        rows = transcript([
            {'type': 'assistant', 'uuid': 'call', 'message': {'role': 'assistant', 'content': [
                {'type': 'tool_use', 'id': 'tool', 'name': 'Write', 'input': {'file_path': 'existing.py', 'content': 'new text'}}]}},
            {'type': 'user', 'uuid': 'receipt', 'message': {'role': 'user', 'content': [
                {'type': 'tool_result', 'tool_use_id': 'unmatched', 'content': 'Created a file'}]}},
        ])
        self.assertEqual((rows[1]['id'], rows[1]['text'], rows[1]['changeType'], rows[1]['activityType']),
                         ('call:code:0', 'new text', 'write', 'file-edit'))
        self.assertEqual(rows[2]['activityType'], 'tool-output')
        self.assertNotIn('toolName', rows[2])
        self.assertFalse(any(row.get('activityType') == 'file-create' for row in rows))
        linked = transcript([
            {'type': 'assistant', 'uuid': 'call', 'message': {'role': 'assistant', 'content': [
                {'type': 'tool_use', 'id': 'tool', 'name': 'Read', 'input': {'file_path': 'existing.py'}}]}},
            {'type': 'user', 'uuid': 'receipt', 'message': {'role': 'user', 'content': [
                {'type': 'tool_result', 'tool_use_id': 'tool', 'content': 'native output'}]}},
        ])
        self.assertEqual(linked[-1]['toolName'], 'Read')
        self.assertNotIn('activityType', linked[-1])

    def test_dsh_native_result_todo_and_context_types_do_not_invent_a_tool_name(self):
        rows = dsh_messages([{'event': {'seq': i, 'type': kind, 'data': data}} for i, kind, data in (
            (1, 'tool/result', {'text': 'Read created a file'}),
            (2, 'todo/write', {'todos': []}),
            (3, 'user/message', {'source': {'kind': 'context'}, 'content': 'checkpoint'}))])
        self.assertEqual([row['activityType'] for row in rows], ['tool-output', 'plan', 'context'])
        self.assertNotIn('toolName', rows[0])
        self.assertEqual(json.loads(rows[0]['text']), {'text': 'Read created a file'})
        for key in ('name', 'toolName'):
            named, = dsh_messages([{'event': {'seq': 4, 'type': 'tool/result', 'data': {key: 'web_search', 'text': 'native output'}}}])
            self.assertEqual(named['toolName'], 'web_search')
            self.assertNotIn('activityType', named)


class ActivityMetadataTransport(unittest.TestCase):
    def test_tool_identity_only_change_invalidates_body_process_and_watch(self):
        message = {'id': 'native', 'role': 'activity', 'kind': 'step', 'text': 'unchanged body', 'toolName': 'read'}
        timeline = project([message])
        group, = timeline.process_groups
        before = sync.process(timeline, key=group)
        original, = before['rows']
        watch = sync.watch(timeline)['version']
        message['toolName'] = 'write'
        timeline.update({'sequence': 2, 'turns': DesktopSessions._history_turns([message], {})}, conversation=True)
        current = sync.process(timeline, key=group, known={original['key']: original['version']}, ifVersion=before['version'])
        updated, = current['rows']
        self.assertEqual((updated['key'], updated['text'], updated['toolName']), (original['key'], original['text'], 'write'))
        self.assertNotEqual(updated['version'], original['version'])
        self.assertNotEqual(sync.watch(timeline)['version'], watch)
        self.assertNotIn('notModified', sync.body(timeline, key=updated['key'], ifVersion=original['version']))

    def test_lazy_process_and_cached_detail_return_the_same_classification(self):
        source = {'id': 'web', 'type': 'webSearch', 'query': 'query', 'action': {'type': 'openPage', 'url': 'https://example.com'}}
        timeline = project([normalize_item(source, include_body=False)])
        group, = timeline.process_groups
        row, = sync.process(timeline, key=group)['rows']
        self.assertEqual(row['activityType'], 'web-read')
        detail = sync.body(timeline, key=row['key'])
        self.assertEqual(detail['activityType'], 'web-read')
        self.assertEqual(json.loads(detail['text']), source)
        cached = sync.body(timeline, key=row['key'], ifVersion=detail['version'])
        self.assertTrue(cached['notModified'])
        self.assertEqual(cached['activityType'], 'web-read')

    def test_metadata_only_changes_keep_identity_and_invalidate_process_body_and_watch(self):
        message = {'id': 'native', 'role': 'activity', 'kind': 'step', 'text': 'unchanged body', 'activityType': 'checkpoint'}
        timeline = project([message])
        group, = timeline.process_groups
        before = sync.process(timeline, key=group)
        original, = before['rows']
        version = sync.watch(timeline)['version']
        message['activityType'] = 'context'
        timeline.update({'sequence': 2, 'turns': DesktopSessions._history_turns([message], {})}, conversation=True)
        current = sync.process(timeline, key=group, known={original['key']: original['version']}, ifVersion=before['version'])
        updated, = current['rows']
        self.assertEqual((updated['key'], updated['text'], updated['activityType']), (original['key'], original['text'], 'context'))
        self.assertNotEqual(updated['version'], original['version'])
        self.assertNotEqual(sync.watch(timeline)['version'], version)
        detail = sync.body(timeline, key=updated['key'], ifVersion=original['version'])
        self.assertEqual(detail['activityType'], 'context')
        self.assertNotIn('notModified', detail)

    def test_native_command_action_metadata_and_cached_prefix_survive_every_body_route(self):
        messages = [normalize_item({'id': str(i), 'type': 'commandExecution', 'command': 'unchanged command',
                                    'commandActions': [{'type': 'read', 'command': 'not copied'}]}, include_body=False) for i in range(3)]
        for message in messages:
            message.update(turnId='native', turnStatus='inProgress', activityType='tool-output')
        timeline = project(messages)
        group, = timeline.process_groups
        previous = sync.process(timeline, key=group)
        result = sync.process(timeline, key=group, limit=1, known={row['key']: row['version'] for row in previous['index']})
        self.assertEqual(len(result['index']), 3)
        self.assertEqual(result['rows'], [])
        for row in result['index']:
            self.assertEqual((row['activityType'], row['commandActions']), ('tool-output', [{'type': 'read'}]))
            body = sync.body(timeline, key=row['key'])
            self.assertEqual(body['commandActions'], [{'type': 'read'}])
            cached = sync.body(timeline, key=row['key'], ifVersion=body['version'])
            self.assertEqual(cached['commandActions'], [{'type': 'read'}])

    def test_recent_index_and_file_patch_details_keep_explicit_activity_type(self):
        timeline = Timeline()
        timeline.update({'sequence': 1, 'turns': [{'id': 'native', 'status': 'completed', 'messages': [
            {'id': 'answer', 'role': 'assistant', 'text': 'answer'}],
            'fileChanges': [{'path': 'file.py', 'added': 1, 'removed': 1, 'diff': '@@ -1 +1 @@\n-old\n+new'}]}]}, conversation=True)
        recent = sync.read(timeline, 'recent')
        row = next(row for row in recent['rows'] if row.get('fileSummary'))
        index = next(entry for entry in recent['index'] if entry['key'] == row['key'])
        self.assertEqual((row['activityType'], index['activityType']), ('file-diff', 'file-diff'))
        self.assertEqual(sync.body(timeline, key=row['key'], fileIndex=0)['activityType'], 'file-diff')


if __name__ == '__main__':
    unittest.main()
