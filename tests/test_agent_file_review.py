"""Project each provider's own edit evidence through the shared review API."""
import json
from pathlib import Path
import threading
from types import SimpleNamespace
import unittest
from unittest.mock import Mock, patch

from agent_edit_fixture import HUNK, PATH, agent_edits, claude, harness, zcode
from bridge.clients.claude.model import transcript
from bridge.clients.deepseek.adapter import messages
from bridge.clients.manager import DesktopSessions
from bridge.clients.zcode.history import _process_part
from bridge.features.sessions import sync


def project(*batches):
    return DesktopSessions._project_history(list(reversed(batches)), {'session': {'status': 'idle'}}, False, True)


def summaries(timeline):
    return [row for row in sync.read(timeline, 'recent')['rows'] if row.get('fileSummary')]


class AgentFileReview(unittest.TestCase):
    def test_four_providers_keep_omitted_lines_private_and_preserve_their_scope(self):
        from bridge.clients.antigravity.model import normalize_steps
        old = ''.join(f'marker-{i}\n' for i in range(15))
        new = old.replace('marker-7\n', 'new\n')
        agy = normalize_steps([
            {'type': 'USER_INPUT', 'content': 'edit'},
            {'type': 'PLANNER_RESPONSE', 'tool_calls': [{'id': 'e', 'name': 'write_file', 'status': 'DONE',
             'args': {'Path': PATH, 'OldContent': old, 'Content': new}}]},
            {'type': 'PLANNER_RESPONSE', 'content': 'done'}])[0]
        saved = _process_part({'id': 'p', 'data': json.dumps({'type': 'tool', 'tool': 'edit', 'state': {
            'status': 'completed', 'input': {'filePath': PATH}, 'output': 'done',
            'metadata': {'filediff': {'file': PATH, 'before': old, 'after': new}}}})}, {'turnId': 't'})
        entries = [('claude', transcript(claude({'filePath': PATH, 'originalFile': old, 'content': new})), True),
                   ('deepseek', messages(harness({'diffs': [{'path': PATH, 'oldText': old, 'newText': new}]})), False),
                   ('antigravity', agy, True), ('zcode', [saved], True)]
        for provider, rows, whole in entries:
            with self.subTest(provider=provider):
                timeline = project(rows)
                footer, = summaries(timeline)
                cursor = dict(key=footer['detailCursor'], version=footer['version'], fileIndex=0)
                raw = sync.read(timeline, 'body', **cursor)
                self.assertNotIn('marker-0', json.dumps(footer))
                self.assertNotIn('marker-0', raw['text'])
                self.assertEqual(raw['context'], {'complete': whole, 'gaps': [4, 4]})
                self.assertEqual(sync.read(timeline, 'body', **cursor, fileContext=1)['text'].splitlines(),
                                 old.splitlines()[:4] + old.splitlines()[11:])

    def read(self, timeline, index=0):
        row, = summaries(timeline)
        self.assertNotIn('diff', row['fileSummary']['files'][index])
        self.assertNotIn('_turnFileChanges', json.dumps(row))
        page = sync.read(timeline, 'body', key=row['detailCursor'], version=row['version'], fileIndex=index)
        self.assertEqual(page['files'], [])
        self.assertTrue(page['available'])
        return page['text']

    def test_public_detail_strips_evidence_from_both_copies_without_mutating_the_read(self):
        for provider in ('claude', 'deepseek', 'antigravity', 'zcode'):
            messages_in = agent_edits(provider)
            value = {'messages': messages_in, 'session': {'id': 's', 'status': 'idle'},
                     'turns': [{'id': 't', 'messages': [dict(row) for row in messages_in]}]}
            manager = SimpleNamespace(read_lock=threading.Lock(), db_lock=threading.Lock(), closed=threading.Event(),
                                      reads={}, adapters={provider: object()}, read_epochs={provider: 0},
                                      binding_epochs={provider: 0}, read_changes={provider: False}, _receipts=Mock(),
                                      _composer_capabilities=DesktopSessions._composer_capabilities,
                                      history_images=Mock(), _adapter_call=Mock(return_value=value))
            with self.subTest(provider=provider), patch('bridge.features.workspace.files.workspace_references', return_value=[]), \
                    patch('bridge.clients.zcode.attachments.bind_project_files'):
                detail = DesktopSessions._read(manager, provider, 'detail', 's')
                for key in ('_editCall', '_editResult', '_turnFileChanges'):
                    self.assertNotIn(key, json.dumps(detail))
                self.assertIn('+after', self.read(project(messages_in)))

    def test_claude_join_across_pages_requires_success_and_matches_result(self):
        source = claude({'filePath': PATH, 'structuredPatch': [HUNK]})
        for timeline in [project(transcript(source)), project(transcript(source[:2]), transcript(source[2:]))]:
            self.assertEqual(self.read(timeline), '@@ -12,2 +12,2 @@\n context\n-before\n+after')
            self.assertEqual(summaries(timeline)[0]['turnStatus'], 'unknown')
        for invalid in (claude(error=True), claude(error=None), claude({'filePath': 'other', 'structuredPatch': [HUNK]}),
                        claude(replace_all=True), claude(name='Write', content='overwrite')):
            self.assertFalse(summaries(project(transcript(invalid))))
        self.assertFalse(summaries(project(transcript(source[2:]))))
        self.assertFalse(summaries(project(transcript(source[:2]), transcript(claude()[:1] + source[2:]))))
        self.assertIn('-before\n+after', self.read(project(transcript(claude()))))
        self.assertIn('+created', self.read(project(transcript(claude(
            {'type': 'create', 'filePath': PATH, 'content': 'created'}, name='Write', content='created')))))

    def test_child_and_recap_edits_do_not_cross_into_the_parent(self):
        for flag in ({'isSidechain': True}, {'isCompactSummary': True}, {'parent_tool_use_id': 'parent'},
                     {'isSyntheticResult': True}, {'isVirtual': True}, {'is_virtual': True},
                     {'cut_for_size': 'throughout'}, {'truncated': True}):
            for index in (1, 2):
                with self.subTest(flag=flag, index=index):
                    source = claude({'filePath': PATH, 'structuredPatch': [HUNK]})
                    source[index].update(flag)
                    self.assertFalse(summaries(project(transcript(source))))

    def test_invalid_inner_record_overrides_an_outer_success(self):
        for fields in ({'truncated': True}, {'isError': True}, {'success': False}, {'error': 'denied'}):
            for index in (1, 2):
                for layer in ('message', 'block'):
                    with self.subTest(index=index, layer=layer, fields=fields):
                        source = claude({'filePath': PATH, 'structuredPatch': [HUNK]})
                        message = source[index]['message']
                        (message if layer == 'message' else message['content'][0]).update(fields)
                        self.assertFalse(summaries(project(transcript(source))))

    def test_claude_relative_path_uses_the_directory_of_the_original_call(self):
        base = Path.cwd()
        source = claude({'filePath': str(base / PATH), 'structuredPatch': [HUNK]})
        source[1]['cwd'] = str(base)
        self.assertIn('+after', self.read(project(transcript(source[:2]), transcript(source[2:]))))
        source[1]['cwd'] = str(base.parent)
        self.assertFalse(summaries(project(transcript(source))))
        del source[1]['cwd']
        self.assertFalse(summaries(project(transcript(source))))

    def test_optional_error_flag_requires_the_actual_result_not_an_edit_proposal(self):
        for evidence in [None, {'filePath': PATH}, {'filePath': PATH, 'structuredPatch': []}]:
            source = claude(evidence)
            del source[2]['message']['content'][0]['is_error']
            self.assertFalse(summaries(project(transcript(source))))
        source = claude({'filePath': PATH, 'structuredPatch': [HUNK]}, replace_all=True)
        del source[2]['message']['content'][0]['is_error']
        source[2]['sourceToolAssistantUUID'] = 'a'
        self.assertIn('@@ -12', self.read(project(transcript(source[:2]), transcript(source[2:]))))
        source[2]['sourceToolAssistantUUID'] = 'different'
        self.assertFalse(summaries(project(transcript(source[:2]), transcript(source[2:]))))
        source[2]['sourceToolAssistantUUID'] = 'a'
        for invalid in (None, True, 'false', 0):
            source[2]['message']['content'][0]['is_error'] = invalid
            self.assertFalse(summaries(project(transcript(source))))

    def test_transcript_errors_partial_hunks_and_replays_never_become_applied_edits(self):
        for evidence in ({'error': 'denied'}, {'success': False}, {'truncated': True, 'structuredPatch': [HUNK]},
                         {'structuredPatch': [{**HUNK, 'newLines': 5}]}):
            with self.subTest(evidence=evidence):
                self.assertFalse(summaries(project(transcript(claude({'filePath': PATH, **evidence})))))
        source = claude()
        repeated = source[:3] + source[1:]
        self.assertEqual(summaries(project(transcript(repeated)))[0]['fileSummary']['added'], 1)
        duplicate = source[:2] + source[1:]
        self.assertFalse(summaries(project(transcript(duplicate))))
        patch = self.read(project(transcript(claude(name='MultiEdit', edits=[
            {'old_string': 'a', 'new_string': 'b'}, {'old_string': 'c', 'new_string': 'd'}]))))
        self.assertIn('-a\n+b', patch)
        self.assertIn('-c\n+d', patch)

    def test_harness_reads_applied_hunks_once_including_create_and_multiple_files(self):
        hunk = {'path': PATH, 'oldText': 'context\nbefore', 'newText': 'context\nafter'}
        source = harness({'diffs': [hunk, {**hunk, 'oldText': 'x', 'newText': 'y'},
                                    {'path': 'other.txt', 'oldText': None, 'newText': 'created'}]}, name='apply_patch')
        for timeline in [project(messages(source)), project(messages(source[:3]), messages(source[3:]))]:
            self.assertEqual(summaries(timeline)[0]['fileSummary']['count'], 2)
            self.assertEqual(summaries(timeline)[0]['fileSummary']['added'], 3)
            self.assertIn('-before\n+after', self.read(timeline))
            self.assertNotIn('proposal', self.read(timeline))
            self.assertIn('+created', self.read(timeline, 1))
        create = harness({'path': PATH, 'operation': 'create', 'diffs': []}, name='write')
        self.assertIn('+created', self.read(project(messages(create))))
        for records in [harness({'diffs': [hunk]}, failed=True), harness({'diffs': []}), harness({'diffs': [hunk]}, name='read')]:
            self.assertFalse(summaries(project(messages(records))))
        source[3]['event']['data']['message']['source']['callId'] = 'someone-else'
        self.assertFalse(summaries(project(messages(source))))

    def test_relative_request_matches_absolute_receipt_only_in_its_own_workspace(self):
        cwd = str(Path.cwd())
        full = str(Path(cwd) / PATH)
        for meta in ({'operation': 'create', 'diffs': [], 'path': full},
                     {'diffs': [{'path': full, 'oldText': 'a', 'newText': 'created'}]}):
            records = harness(meta, name='write')
            self.assertIn('+created', self.read(project(messages(records, cwd=cwd))))
            self.assertFalse(summaries(project(messages(records, cwd=str(Path(cwd).parent)))))
            self.assertFalse(summaries(project(messages(records))))

    def test_harness_does_not_match_a_failed_or_truncated_tool_call(self):
        for flag in ({'error': 'denied'}, {'truncated': True}):
            source = harness({'diffs': [{'path': PATH, 'oldText': 'a', 'newText': 'b'}]})
            source[2]['event']['data'].update(flag)
            self.assertFalse(summaries(project(messages(source))))

    def test_harness_stopped_patch_keeps_only_the_recorded_effects(self):
        stopped = harness({'stopped': True, 'diffs': [
            {'path': PATH, 'oldText': 'a', 'newText': 'b'},
            {'path': 'unknown', 'oldText': 'a', 'newText': 'b', 'status': 'unknown'},
            {'path': 'skip', 'oldText': 'a', 'newText': 'b', 'status': 'skipped'},
        ]}, name='apply_patch')
        timeline = project(messages(stopped))
        self.assertEqual(summaries(timeline)[0]['fileSummary']['count'], 1)
        self.assertIn('-a\n+b', self.read(timeline))
        self.assertFalse(summaries(project(messages(harness({'stopped': True, 'diffs': []}, name='apply_patch')))))
        self.assertFalse(summaries(project(messages(harness(
            {'stopped': True, 'operation': 'create', 'diffs': []}, name='write')))))

    def test_fragment_does_not_claim_to_start_at_the_first_line_of_the_file(self):
        for entries in (transcript(claude()), messages(harness(
                {'diffs': [{'path': PATH, 'oldText': 'x', 'newText': 'y'}]}))):
            self.assertNotIn('@@ -1,', self.read(project(entries)))
        self.assertTrue(self.read(project(messages(harness(
            {'operation': 'create', 'path': PATH, 'diffs': []}, name='write')))).startswith('@@ -0,0 +1,1 @@'))

    def test_unlocated_edits_keep_their_boundaries_and_header_like_text(self):
        patch = self.read(project(messages(harness({'diffs': [
            {'path': PATH, 'oldText': '-- old', 'newText': '++ new'},
            {'path': PATH, 'oldText': 'text', 'newText': 'other'},
        ]}))))
        self.assertEqual(patch, '@@ @@\n--- old\n+++ new\n@@ @@\n-text\n+other')

    def test_ignored_or_incomplete_receipts_do_not_become_patch_previews(self):
        hunk = {'path': PATH, 'oldText': 'before', 'newText': 'after'}
        for flag in ({'error': 'denied'}, {'success': False}, {'truncated': True}, {'isError': True}):
            with self.subTest(flag=flag):
                self.assertFalse(summaries(project(messages(harness({'diffs': [hunk], **flag})))))
                self.assertFalse(summaries(project(messages(harness({'diffs': [{**hunk, **flag}]})))))
                self.assertFalse(summaries(project(zcode(**flag))))
                self.assertFalse(summaries(project(transcript(claude({'filePath': PATH, **flag})))))
        mismatched = harness({'diffs': [{**hunk, 'path': 'unrelated.py'}]}, name='write')
        self.assertFalse(summaries(project(messages(mismatched))))

    def test_zcode_live_and_saved_explicit_completion_only(self):
        self.assertEqual(self.read(project(zcode())), '@@ -12,2 +12,2 @@\n context\n-before\n+after')
        for status in ('running', 'pendingApproval', 'cancelled', 'error'):
            self.assertFalse(summaries(project(zcode(status))))
        self.assertFalse(summaries(project(zcode(truncated=True))))
        self.assertFalse(summaries(project(zcode(structuredPatch=[{**HUNK, 'newLines': 4}]))))
        def saved(status, path=PATH, **flags):
            return _process_part({'id': 'p', 'data': json.dumps({'type': 'tool', 'tool': 'edit', 'state': {
                'status': status, 'input': {'filePath': path}, 'output': 'done',
                'metadata': {'filediff': {'file': PATH, 'before': 'before', 'after': 'after'}, **flags}}})}, {'turnId': 't'})
        self.assertIn('-before\n+after', self.read(project([saved('completed')])))
        self.assertFalse(summaries(project([saved('error')])))
        self.assertFalse(summaries(project([saved('completed', truncated=True)])))
        self.assertFalse(summaries(project([saved('completed', path='other.txt')])))
