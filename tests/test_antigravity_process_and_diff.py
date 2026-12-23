"""Tests for Antigravity process formatting, system message cleanup, per-turn file diffs, and live progress."""
import json
from pathlib import Path
import tempfile
import unittest
from unittest import mock

from bridge.clients.antigravity.model import format_tool_call, normalize_steps, summarize_tool_title
from bridge.features.sessions.file_changes import diff_hunk as _diff_hunk
from bridge.clients.manager import DesktopSessions
from test_antigravity_adapter import CID, ROOT, _create_surface_db, _write_transcript, gateway_id


class AntigravityProcessAndDiffTests(unittest.TestCase):
    def test_readable_formatting_for_high_frequency_239_tools(self):
        rf = format_tool_call({
            'name': 'read_file',
            'args': {'Path': '"/repo/app.py"', 'StartLine': '10', 'EndLine': '50', 'ByteOffset': '128'},
        })
        self.assertEqual(rf, '文件：/repo/app.py\n行范围：L10-50\n字节偏移：128')

        mt = format_tool_call({
            'name': 'manage_task',
            'args': {'Action': '"send_input"', 'TaskId': '"task-9"', 'Input': '"continue\n"'},
        })
        self.assertIn('操作：send_input', mt)
        self.assertIn('任务：task-9', mt)
        self.assertIn('输入：continue', mt)

        mcp_tc = {
            'name': 'call_mcp_tool',
            'args': {'ServerName': '"box"', 'ToolName': '"list_dir"', 'Arguments': '{"path":"/src"}'},
        }
        self.assertEqual(summarize_tool_title(mcp_tc), 'MCP box: list_dir')
        mcp_body = format_tool_call(mcp_tc)
        self.assertIn('MCP：box.list_dir', mcp_body)
        self.assertIn('"/src"', mcp_body)

        sm_tc = {
            'name': 'search_marketplace',
            'args': {'kind': '"plugin"', 'queries': '["figma","design"]', 'limit': '5'},
        }
        self.assertEqual(summarize_tool_title(sm_tc), 'Searched marketplace: figma, design')
        self.assertIn('关键词：figma, design', format_tool_call(sm_tc))

        self.assertEqual(summarize_tool_title({'name': 'list_plugin_accounts', 'args': {}}), 'Listed plugin accounts')
        self.assertEqual(format_tool_call({'name': 'list_plugin_accounts', 'args': {}}), '列出已连接插件账号')

        rb = format_tool_call({'name': 'read_board', 'args': {'since': '4', 'limit': '20'}})
        self.assertIn('读取协作板：自 #4 起', rb)
        self.assertIn('条数上限：20', rb)
        sw = format_tool_call({'name': 'swarm_wait', 'args': {'since': '9', 'mentions_only': 'false'}})
        self.assertIn('等待协作板：自 #9 起', sw)
        self.assertIn('监听范围：全部消息', sw)

    def test_non_followup_system_message_strips_xml_boilerplate(self):
        preamble = (
            'The following is a <SYSTEM_MESSAGE> not actually sent by the user. '
            'It is provided by the system as important information to pay attention to.\n\n'
            '<SYSTEM_MESSAGE>\n'
        )
        steps = [
            {'step_index': 0, 'type': 'USER_INPUT', 'content': 'Hi'},
            {'step_index': 1, 'type': 'SYSTEM_MESSAGE', 'content': f'{preamble}[swarm] worker finished\n</SYSTEM_MESSAGE>'},
            {'step_index': 2, 'type': 'PLANNER_RESPONSE', 'content': 'Done.'},
        ]
        messages, _, _ = normalize_steps(steps)
        sys_msg = next(m for m in messages if m['id'] == 'step-1-system')
        self.assertEqual(sys_msg['title'], '系统消息')
        self.assertEqual(sys_msg['text'], '[swarm] worker finished')
        self.assertNotIn('not actually sent by the user', sys_msg['text'])

    def test_context_is_not_churn_and_changes_are_not_previews(self):
        before = 'one\ntwo\nold\nfour\n  five  '
        self.assertEqual(_diff_hunk(before, before), (0, 0, ''))
        self.assertEqual(_diff_hunk(before, before.replace('old', 'new'), start_line=10),
                         (1, 1, '@@ -10,5 +10,5 @@\n one\n two\n-old\n+new\n four\n   five  '))
        added, removed, text = _diff_hunk('', '\n'.join(map(str, range(180))), start_line=1)
        self.assertEqual((added, removed), (180, 0))
        self.assertTrue(text.startswith('@@ -0,0 +1,180 @@\n+0\n'))
        self.assertEqual(sum(line.startswith('+') for line in text.splitlines()), 180)
        self.assertTrue(text.endswith('+179'))
        self.assertEqual(_diff_hunk('a', '', start_line=7), (0, 1, '@@ -7,1 +6,0 @@\n-a'))
        repeated = 'same\n' * 250
        added, removed, text = _diff_hunk(repeated+'old\n'+repeated, repeated+'new\n'+repeated, start_line=1)
        self.assertEqual((added, removed), (1, 1))
        self.assertTrue(text.startswith('@@ -248,7 +248,7 @@'))

    def test_only_verified_results_create_recorded_changes(self):
        edit = {'id': 'a', 'name': 'edit_file', 'args': {'Path': '/app', 'Target': 'a', 'Replacement': 'b'}}
        def changes(call, *results):
            _, turns, _ = normalize_steps([
                {'type': 'USER_INPUT', 'content': 'edit'},
                {'type': 'PLANNER_RESPONSE', 'tool_calls': [call]},
                *results,
            ])
            return turns[-1].get('fileChanges', [])
        for status in ('FAILED', 'DENIED', 'WAITING', 'CANCELLED', ''):
            self.assertEqual(changes(dict(edit, status=status)), [])
        result = {'type': 'TOOL_RESPONSE', 'tool_call_id': 'a', 'status': 'DONE'}
        self.assertEqual(changes(edit, result)[0]['path'], '/app')
        self.assertFalse(changes(edit, dict(result, tool_call_id='b')))
        self.assertFalse(changes(dict(edit, status='DONE'), dict(result, status='ERROR')))
        write = {'name': 'write_file', 'status': 'DONE', 'args': {'Path': '/app', 'Content': 'new'}}
        self.assertFalse(changes(write))
        write['args']['OldContent'] = 'old'
        self.assertEqual(changes(write)[0]['removed'], 1)
        many = [{'Target': 'old', 'Replacement': f'new {i}'} for i in range(24)]
        batch = dict(edit, status='DONE', args={'Path': '/app', 'Edits': many})
        self.assertEqual(changes(batch)[0]['added'], 24)
        self.assertIn('+new 23', changes(batch)[0]['diff'])
        many[-1]['truncated'] = True
        self.assertEqual(changes(batch)[0]['added'], 23)
        self.assertNotIn('+new 23', changes(batch)[0]['diff'])
        self.assertFalse(changes(dict(edit, status='DONE', args={'Path': '/app', 'Target': 'not a delete'})))
        self.assertFalse(changes(dict(edit, status='DONE', args={'Path': '/app', 'Target': 'old', 'Replacement': '"partial'})))
        self.assertIn('+  new  ', changes(dict(edit, status='DONE', args={'Path': '/app', 'Target': 'old', 'Replacement': '  new  '}))[0]['diff'])

    def test_completed_turn_file_changes_and_live_progress_round_trip_through_manager_sync(self):
        (ROOT / '.tmp').mkdir(exist_ok=True)
        tmp_dir = tempfile.TemporaryDirectory(dir=ROOT / '.tmp')
        self.addCleanup(tmp_dir.cleanup)
        root = Path(tmp_dir.name).resolve()
        home = root / 'home'
        surf = home / '.gemini/antigravity'
        row = (CID, 'Diff Chat', '[]', 7, '2026-12-10T00:00:00Z', '[]',
               'CASCADE_RUN_STATUS_IDLE', '', '', '', 0, 0, 0, '')
        _create_surface_db(surf, [row])
        settings = root / 'desktop-sessions/settings.json'
        settings.parent.mkdir(parents=True)
        settings.write_text(json.dumps({'antigravityHome': str(home), 'enabled': {'antigravity': True}}))
        steps = [
            {'step_index': 0, 'type': 'USER_INPUT', 'content': 'Update app.py and create note.md'},
            {
                'step_index': 1,
                'type': 'PLANNER_RESPONSE',
                'tool_calls': [
                    {
                        'status': 'DONE', 'name': 'edit_file',
                        'args': {
                            'Path': '"/repo/app.py"',
                            'Edits': json.dumps([
                                {'Target': 'old_a()\nold_b()', 'Replacement': 'new_a()'},
                            ]),
                        },
                    },
                    {
                        'status': 'DONE', 'name': 'multi_replace_file_content',
                        'args': {
                            'TargetFile': '"/repo/app.py"',
                            'ReplacementChunks': json.dumps([
                                {'StartLine': 30, 'TargetContent': 'x = 1', 'ReplacementContent': 'x = 2\ny = 3'},
                            ]),
                        },
                    },
                    {
                        'status': 'DONE', 'name': 'write_file',
                        'args': {'Path': '"/repo/note.md"', 'IsNewFile': True, 'Content': '"line 1\nline 2"'},
                    },
                ],
            },
            {'step_index': 2, 'type': 'PLANNER_RESPONSE', 'content': 'Updated both files.'},
        ]
        _write_transcript(surf, CID, steps)
        manager = DesktopSessions(root)
        self.addCleanup(manager.close)
        sid = gateway_id('app', CID)

        # Direct detail never leaks internal _turnFileChanges markers.
        with mock.patch.object(manager.adapters['antigravity'].cli, 'available', return_value=False):
            for _ in range(2):
                raw_detail = manager.call('antigravity', 'detail', sid, {})
                for group in [raw_detail, *raw_detail['turns']]:
                    for msg in group['messages']:
                        self.assertNotIn('_turnFileChanges', msg)
                        self.assertNotIn('_turnFileChangesBasis', msg)

            synced = manager.history_sync('antigravity', sid, 'recent', {})
            file_row = next((r for r in synced['rows'] if r.get('fileSummary')), None)
            self.assertIsNotNone(file_row)
            summary = file_row['fileSummary']
            self.assertEqual(summary['count'], 2)
            self.assertEqual(summary['added'], 5)
            self.assertEqual(summary['removed'], 3)
            self.assertEqual([f['path'] for f in summary['files']], ['/repo/app.py', '/repo/note.md'])

            patch_app = manager.history_sync('antigravity', sid, 'body', {
                'key': file_row['detailCursor'],
                'version': file_row['version'],
                'fileIndex': 0,
            })
            self.assertIn('-old_a()', patch_app['text'])
            self.assertIn('+new_a()', patch_app['text'])
            self.assertIn('@@ -30,1 +30,2 @@', patch_app['text'])
            patch_note = manager.history_sync('antigravity', sid, 'body', {
                'key': file_row['detailCursor'],
                'version': file_row['version'],
                'fileIndex': 1,
            })
            self.assertIn('+line 1', patch_note['text'])
            self.assertTrue(patch_app['available'] and patch_note['available'])
            for turn in raw_detail['turns']:
                for change in turn.get('fileChanges', []):
                    self.assertNotIn('diff', change)

        # Active turn exposes liveProgress (focus + latest steps), omitted once idle.
        active_steps = [
            {'step_index': 0, 'type': 'USER_INPUT', 'content': 'Work on task'},
            {
                'step_index': 1,
                'type': 'PLANNER_RESPONSE',
                'tool_calls': [
                    {'name': 'update_focus', 'args': {'focus': '"Phase 1"'}},
                    {'name': 'update_steps', 'args': {'steps': json.dumps([
                        {'title': 'Read code', 'status': 'done'},
                        {'title': 'Patch bug', 'status': 'in_progress'},
                    ])}},
                    {'name': 'update_focus', 'args': {'focus': '"Phase 2: running tests"'}},
                ],
            },
        ]
        _write_transcript(surf, CID, active_steps)
        with mock.patch.object(manager.adapters['antigravity'].cli, 'available', return_value=False):
            # Force store row status='active' via DB update
            import sqlite3
            conn = sqlite3.connect(str(surf / 'conversation_summaries.db'))
            conn.execute('UPDATE conversation_summaries SET status = ? WHERE conversation_id = ?',
                         ('CASCADE_RUN_STATUS_RUNNING', CID))
            conn.commit()
            conn.close()
            active_detail = manager.call('antigravity', 'detail', sid, {})
            lp = active_detail['session'].get('liveProgress')
            self.assertEqual(lp, {
                'focus': 'Phase 2: running tests',
                'steps': [
                    {'title': 'Read code', 'status': 'done'},
                    {'title': 'Patch bug', 'status': 'in_progress'},
                ],
            })
            conn = sqlite3.connect(str(surf / 'conversation_summaries.db'))
            conn.execute('UPDATE conversation_summaries SET status = ? WHERE conversation_id = ?',
                         ('CASCADE_RUN_STATUS_IDLE', CID))
            conn.commit()
            conn.close()
            idle_detail = manager.call('antigravity', 'detail', sid, {})
            self.assertNotIn('liveProgress', idle_detail['session'])


if __name__ == '__main__':
    unittest.main()
