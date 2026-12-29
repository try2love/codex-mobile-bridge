import copy
import json
import os
import tempfile
import unittest
from contextlib import nullcontext
from pathlib import Path, PurePosixPath, PureWindowsPath
from unittest import mock

from bridge.clients.antigravity import artifacts, review
from bridge.clients.antigravity.cli_session import AntigravityCli
from bridge.clients.antigravity.model import normalize_steps
from bridge.clients.antigravity.store import parse_timestamp
from bridge.clients.manager import DesktopSessions
from test_antigravity_fork import CID, CHILD_CID

STAMP = '2026-11-19T10:01:02.254381Z'
ROOT = Path(__file__).resolve().parents[1]


def edit(path, index=2):
    return {
        'type': 'CORTEX_STEP_TYPE_CODE_ACTION',
        'status': 'CORTEX_STEP_STATUS_DONE',
        'metadata': {'createdAt': STAMP, 'sourceTrajectoryStepInfo': {'stepIndex': index}},
        'codeAction': {'actionResult': {'edit': {
            'absoluteUri': path.as_uri(), 'diff': {'startLine': 4, 'unifiedDiff': {'lines': [
                {'type': 'UNIFIED_DIFF_LINE_TYPE_UNCHANGED', 'text': 'context'},
                {'type': 'UNIFIED_DIFF_LINE_TYPE_DELETE', 'text': 'before'},
                {'type': 'UNIFIED_DIFF_LINE_TYPE_INSERT', 'text': 'after'},
            ]}},
        }}},
    }


class RecordedEdits(unittest.TestCase):
    def setUp(self):
        self.path = ROOT / 'example entry.txt'
        self.raw = edit(self.path)
        self.candidates = [(2, int(parse_timestamp(STAMP)), (str(self.path),))]

    def test_generic_receipt_needs_matching_index_timestamp_path_and_success(self):
        self.assertEqual(review.matched_changes(self.candidates, 2, [self.raw]), {2: {
            'path': str(self.path), 'added': 1, 'removed': 1, 'diff': '@@ -5,2 +5,2 @@\n context\n-before\n+after',
        }})
        for raw in [None, [], {}, edit(ROOT / 'other.txt'), edit(self.path, 0), dict(self.raw, error=True),
                    dict(self.raw, status='CORTEX_STEP_STATUS_ERROR'),
                    dict(self.raw, metadata={'createdAt': '2026-11-19T10:01:03Z'}),
                    dict(self.raw, codeAction=dict(self.raw['codeAction'], isArtifactFile=True)),
                    dict(self.raw, type='CORTEX_STEP_TYPE_PLANNER_RESPONSE')]:
            with self.subTest(raw=raw):
                self.assertEqual(review.matched_changes(self.candidates, 2, [raw]), {})
        for invalid in ('https://example.org/file', 'file:relative.txt', 'file:///tmp/x%00a', 'file:///tmp/x?y=z'):
            raw = edit(self.path)
            raw['codeAction']['actionResult']['edit']['absoluteUri'] = invalid
            self.assertIsNone(review.native_change(raw))
        self.assertFalse(self.path.exists())

    def test_split_lines_count_as_displayed_and_partial_receipts_are_not_edits(self):
        data = self.raw['codeAction']['actionResult']['edit']['diff']['unifiedDiff']
        data['lines'][-1]['text'] = 'after\nsecond'
        self.assertEqual(review.native_change(self.raw), {
            'path': str(self.path), 'added': 2, 'removed': 1,
            'diff': '@@ -5,2 +5,3 @@\n context\n-before\n+after\n+second'})
        data['truncated'] = True
        self.assertIsNone(review.native_change(self.raw))
        del data['truncated']
        data['lines'][-1]['truncated'] = True
        self.assertIsNone(review.native_change(self.raw))
        del data['lines'][-1]['truncated']
        self.raw['codeAction']['actionResult']['success'] = False
        self.assertIsNone(review.native_change(self.raw))

    def test_rejected_planner_never_qualifies_a_proposal_for_review(self):
        for status in ('REJECTED', 'INTERRUPTED', 'DECLINED', 'CANCELED', 'SKIPPED'):
            for tool in ({'status': 'DONE'}, {}):
                call = dict(tool, name='edit_file', args={'Path': str(self.path), 'Target': 'a', 'Replacement': 'b'})
                _, turns, _ = normalize_steps([
                    {'type': 'USER_INPUT', 'step_index': 0, 'content': 'edit'},
                    {'type': 'PLANNER_RESPONSE', 'step_index': 1, 'tool_calls': [call], 'status': status},
                    {'type': 'GENERIC', 'step_index': 2, 'status': 'DONE', 'created_at': STAMP},
                ])
                self.assertFalse(turns[0].get('fileChanges') or turns[0].get('_editCandidates'), status)

    def test_full_receipt_survives_paging_and_repeated_edits(self):
        payload = self.raw['codeAction']['actionResult']['edit']['diff']['unifiedDiff']
        payload['lines'] = [{'type': 'UNIFIED_DIFF_LINE_TYPE_INSERT', 'text': str(n) + '字' * 63}
                            for n in range(410)]
        item = review.native_change(self.raw)
        self.assertEqual(item['added'], 410)
        self.assertEqual(len(item['diff'].splitlines()), 411)
        page = {'turns': [{'messages': [{'id': 'last'}], 'status': 'completed',
                           '_editCandidates': [(1, 0, ()), (2, 0, ())]}], 'messages': [{'id': 'last'}]}
        review.apply_changes(page, {1: item, 2: item})
        change, = page['turns'][0]['fileChanges']
        self.assertEqual(change['diff'], item['diff'] + '\n' + item['diff'])
        self.assertEqual(change['added'], 820)

    def test_generic_review_is_bounded_cached_and_never_reads_a_workspace_file(self):
        cli = AntigravityCli(home=ROOT / '.tmp')
        with mock.patch.object(cli, 'source_identity', return_value='owner') as owner, \
                mock.patch.object(cli, 'call_ls_rpc', return_value={'steps': [self.raw]}) as rpc:
            self.assertEqual(cli.recorded_edits(CID, self.candidates, 80, surface='app'), {})
            owner.assert_not_called()
            for _ in range(2):
                result = cli.recorded_edits(CID, self.candidates, 3, surface='app')
                self.assertEqual(result[2]['added'], 1)
            rpc.assert_called_once_with('GetCascadeTrajectorySteps', {'cascadeId': CID, 'stepOffset': 2},
                                        surface='app', expected_identity='owner')
            owner.return_value = 'replacement'
            rpc.return_value = {'steps': [self.raw, self.raw]}
            self.assertFalse(cli.recorded_edits(CID, self.candidates, 3, surface='app'))
            self.assertEqual(rpc.call_count, 2)

    def test_target_matching_and_undo_use_the_same_host_path_rules_without_file_access(self):
        first = {'type': 'USER_INPUT', 'step_index': 0, 'content': 'hello', 'created_at': STAMP}
        user = {'type': 'CORTEX_STEP_TYPE_USER_INPUT', 'metadata': {'createdAt': STAMP}, 'userInput': {'userResponse': 'hello'}}
        for flavour, target, uri, other, matching in [
            (PureWindowsPath, 'Q:/Work Dir/项目.py', 'file:///q%3a/work%20dir/%E9%A1%B9%E7%9B%AE.py',
             'file:///Q:/Work%20Dir/项目.py', True),
            (PureWindowsPath, r'\\Server\Share\folder\a%20b.py', 'file://server/share/Folder/a%2520b.py',
             'file://Server/Share/folder/a%2520b.py', True),
            (PureWindowsPath, r'C:\code\a.py', 'file:///d:/code/a.py', 'file:///C:/code/a.py', False),
            (PureWindowsPath, r'\\server\share\a.py', 'file://other/share/a.py', 'file://server/share/a.py', False),
            (PurePosixPath, '/home/src/项目.py', 'file:///home/src/%E9%A1%B9%E7%9B%AE.py',
             'file:///home/src/项目.py', True),
            (PurePosixPath, '/src/main.py', 'file:///src/Main.py', 'file:///src/main.py', False),
            (PurePosixPath, '/src/a%20b', 'file:///src/a%20b', 'file:///src/a%2520b', False),
        ]:
            with self.subTest(target=target, uri=uri), mock.patch('bridge.features.workspace.paths.HOST_PATH', flavour), \
                    mock.patch.object(Path, 'resolve', side_effect=AssertionError('no path probes')), \
                    mock.patch.object(Path, 'stat', side_effect=AssertionError('no stat')):
                steps = [first, {'type': 'PLANNER_RESPONSE', 'step_index': 1, 'tool_calls': [
                    {'name': 'edit_file', 'args': {'Path': target}}]},
                    {'type': 'GENERIC', 'step_index': 2, 'status': 'DONE', 'created_at': STAMP},
                    {'type': 'GENERIC', 'step_index': 3, 'status': 'DONE', 'created_at': STAMP}]
                messages, turns, _ = normalize_steps(steps, session_active=False)
                receipts = [edit(flavour(target), i) for i in (2, 3)]
                for row, ref in zip(receipts, (uri, other)):
                    row['codeAction']['actionResult']['edit']['absoluteUri'] = ref
                changes = review.matched_changes(turns[0]['_editCandidates'], 2, receipts)
                self.assertEqual(set(changes), {2, 3} if matching else {3})
                review.apply_changes({'messages': messages, 'turns': turns}, changes)
                self.assertEqual(len(turns[0]['fileChanges']), 1)
                self.assertEqual(turns[0]['fileChanges'][0]['added'], len(changes))
                summary = review.preview(steps, [user, {'type': 'CORTEX_STEP_TYPE_PLANNER_RESPONSE'}, *receipts], 4, 'rev')
                self.assertTrue(summary['complete'])
                self.assertEqual(summary['fileCount'], 1 if matching else 2)
                self.assertEqual(sum(item['added'] for item in summary['files']), 2)
                self.assertIn(flavour(target).name, {item['name'] for item in summary['files']})

    def test_multiple_edits_merge_once_and_carry_to_the_timeline_without_proposals(self):
        steps = [{'type': 'USER_INPUT', 'step_index': 0, 'content': 'Edit file'},
                 {'type': 'PLANNER_RESPONSE', 'step_index': 1, 'tool_calls': [
                     {'name': 'edit_file', 'args': {'Path': str(self.path), 'Edits': [{'Target': 'x', 'Replacement': 'y'}]}}]},
                 {'type': 'GENERIC', 'step_index': 2, 'status': 'DONE', 'created_at': STAMP},
                 {'type': 'GENERIC', 'step_index': 3, 'status': 'DONE', 'created_at': STAMP},
                 {'type': 'PLANNER_RESPONSE', 'step_index': 4, 'content': 'Finished'}]
        messages, turns, _ = normalize_steps(steps, session_active=False)
        candidates = turns[0]['_editCandidates']
        self.assertEqual(len(candidates), 2)
        self.assertFalse(turns[0].get('fileChanges'))
        page = {'messages': copy.deepcopy(messages), 'turns': turns}
        changes = review.matched_changes(candidates, 2, [self.raw, edit(self.path, 3)])
        review.apply_changes(page, changes)
        self.assertNotIn('_editCandidates', json.dumps(page))
        projected = DesktopSessions._history_turns(page['messages'], {'status': 'idle'})
        self.assertEqual(projected[0]['fileChanges'], turns[0]['fileChanges'])
        self.assertEqual(len(projected[0]['fileChanges']), 1)
        self.assertEqual(projected[0]['fileChanges'][0]['added'], 2)
        self.assertNotIn('+y', projected[0]['fileChanges'][0]['diff'])

    def test_undo_summary_excludes_artifacts_and_does_not_expose_paths_or_diff_contents(self):
        prompt = {'type': 'USER_INPUT', 'step_index': 0, 'content': 'hello', 'created_at': STAMP}
        user = {'type': 'CORTEX_STEP_TYPE_USER_INPUT', 'metadata': {'createdAt': STAMP}, 'userInput': {'userResponse': 'hello'}}
        artifact = edit(ROOT / 'task.md', 1)
        artifact['codeAction']['isArtifactFile'] = True
        result = review.preview([prompt], [user, artifact, self.raw, user, edit(self.path, 4)], 5, 'opaque')
        self.assertTrue(result['complete'])
        self.assertEqual(result['laterPrompts'], 1)
        self.assertEqual(result['files'], [{'name': self.path.name, 'added': 2, 'removed': 2}])
        self.assertNotIn(str(ROOT), json.dumps(result))
        self.assertNotIn('before', json.dumps(result))
        self.assertFalse(review.preview([prompt], [], 4000, 'opaque')['complete'])
        with self.assertRaises(ValueError):
            review.preview([prompt], [dict(user, userInput={'userResponse': 'another'})], 1, 'opaque')


class NativeArtifacts(unittest.TestCase):
    def setUp(self):
        (ROOT / '.tmp').mkdir(exist_ok=True)
        temp = tempfile.TemporaryDirectory(dir=ROOT / '.tmp')
        self.addCleanup(temp.cleanup)
        self.root = Path(temp.name).resolve()
        self.row = {'nativeId': CID, 'surfaceRoot': self.root}
        self.directory = self.root / 'brain' / CID
        self.directory.mkdir(parents=True)
        self.plan = self.directory / 'implementation_plan.md'
        self.plan.write_bytes(b'# Title\r\nTest document')
        self.meta = self.directory / 'implementation_plan.md.metadata.json'
        self.meta.write_text(json.dumps({'userFacing': True, 'requestFeedback': True, 'summary': 'private'}))
        self.version = artifacts.documents(self.row, [])[0]['version']

    def test_only_user_facing_documents_and_their_actual_assistant_links_are_exposed(self):
        for name in ('walkthrough.md', 'task.md', 'other.md'):
            (self.directory / name).write_text('doc')
            (self.directory / (name + '.metadata.json')).write_text('{"userFacing":true}')
        docs = artifacts.documents(self.row, [{'role': 'user', 'text': self.plan.as_uri()}])
        self.assertEqual([v['id'] for v in docs], ['plan', 'tasks', 'walkthrough'])
        self.assertTrue(docs[0]['needsFeedback'])
        self.assertFalse(docs[1]['needsFeedback'])
        self.assertNotIn('reference', docs[0])
        self.assertNotIn('private', json.dumps(docs))
        self.assertNotIn('Test document', json.dumps(docs))
        ref = self.plan.as_uri()
        docs = artifacts.documents(self.row, [{'role': 'assistant', 'text': '[Plan](' + ref + ')'}])
        self.assertEqual(docs[0]['reference'], ref)
        self.assertEqual(artifacts.read_document(self.row, 'plan', self.version)['text'].encode('utf-8'), self.plan.read_bytes())
        for name in ['../implementation_plan.md', 'other', '/tmp/x', None, 0]:
            with self.assertRaises(ValueError):
                artifacts.read_document(self.row, name, self.version)

    def test_edit_or_metadata_change_rejects_old_link_and_disallows_large_and_hidden_content(self):
        self.plan.write_text('different')
        with self.assertRaises(ValueError):
            artifacts.read_document(self.row, 'plan', self.version)
        for raw in ['{', '[]', '{}', '{"userFacing":false}', '{"userFacing":1}', ' ' * 17000]:
            self.meta.write_text(raw)
            self.assertFalse(artifacts.documents(self.row, []))
        self.meta.write_text('{"userFacing":true}')
        self.plan.write_bytes(b'a' * (256 * 1024 + 1))
        self.assertFalse(artifacts.documents(self.row, []))
        self.plan.write_bytes(b'bad\x00content')
        with self.assertRaises(ValueError):
            artifacts.read_document(self.row, 'plan', artifacts.documents(self.row, [])[0]['version'])

    def test_document_links_preserve_verified_spellings_and_do_not_cross_sessions(self):
        for directory, good, other in [
            (PureWindowsPath('R:/User Name/brain') / CID, 'file:///r%3A/USER%20NAME/brain/', 'file:///s:/User%20Name/brain/'),
            (PurePosixPath('/home/user/brain') / CID, 'file://localhost/home/user/brain/', 'file:///home/User/brain/'),
        ]:
            # Only the simulated directory differs. File metadata checks are covered on the real host above.
            with self.subTest(directory=directory), mock.patch.object(artifacts, '_directory', return_value=nullcontext((directory, None))), \
                    mock.patch.object(artifacts, '_document', side_effect=lambda d, fd, k, read: {'name': artifacts._DOCUMENTS[k]}):
                name = '/implementation_plan.md'
                ref = good + CID + name
                canonical = (directory / self.plan.name).as_uri()
                bad = [other + CID + name, good + CHILD_CID + name, ref + '?q=a', ref + '#next', ref + '.bak',
                       good + 'other/../' + CID + name, good + CID + '/%252e%252e' + name]
                messages = [{'role': 'assistant', 'text': ' '.join('[Plan](' + s + ')' for s in bad)},
                            {'role': 'user', 'text': '[Plan](' + ref + ')'}]
                self.assertNotIn('reference', artifacts.documents(self.row, messages)[0])
                messages.append({'role': 'assistant', 'text': f'[Plan]({ref}) [Again](<{canonical}>) [Plan]({ref})'})
                doc = artifacts.documents(self.row, messages)[0]
                self.assertEqual(doc['reference'], ref)
                self.assertEqual(doc['references'], [ref, canonical])

    @unittest.skipIf(os.name == 'nt', 'symlink creation requires Windows Developer Mode')
    def test_anchors_prevent_redirects_and_reject_linked_files(self):
        target = self.root / 'outside'
        target.write_text('outside')
        self.plan.unlink()
        self.plan.symlink_to(target)
        self.assertFalse(artifacts.documents(self.row, []))
        self.plan.unlink()
        os.link(target, self.plan)
        self.assertFalse(artifacts.documents(self.row, []))
        self.plan.unlink()
        self.plan.write_text('safe')
        self.meta.rename(target)
        self.meta.symlink_to(target)
        self.assertFalse(artifacts.documents(self.row, []))
        self.meta.unlink()
        target.rename(self.meta)
        (self.directory.parent / CHILD_CID).symlink_to(self.directory)
        self.assertFalse(artifacts.documents(dict(self.row, nativeId=CHILD_CID), []))
        self.assertFalse(artifacts.documents(dict(self.row, nativeId='../'), []))
