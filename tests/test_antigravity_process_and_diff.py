"""Tests for Antigravity process formatting, system message cleanup, per-turn file diffs, and live progress."""
import json
from pathlib import Path
import tempfile
import unittest
from unittest import mock

from bridge.clients.antigravity.model import (
    _diff_hunk,
    _tool_file_changes,
    format_tool_call,
    normalize_steps,
    summarize_tool_title,
)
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
                        'name': 'edit_file',
                        'args': {
                            'Path': '"/repo/app.py"',
                            'Edits': json.dumps([
                                {'Target': 'old_a()\nold_b()', 'Replacement': 'new_a()'},
                            ]),
                        },
                    },
                    {
                        'name': 'multi_replace_file_content',
                        'args': {
                            'TargetFile': '"/repo/app.py"',
                            'ReplacementChunks': json.dumps([
                                {'StartLine': 30, 'TargetContent': 'x = 1', 'ReplacementContent': 'x = 2\ny = 3'},
                            ]),
                        },
                    },
                    {
                        'name': 'write_file',
                        'args': {'Path': '"/repo/note.md"', 'Content': '"line 1\nline 2"'},
                    },
                ],
            },
            {'step_index': 2, 'type': 'PLANNER_RESPONSE', 'content': 'Updated both files.'},
        ]
        _write_transcript(surf, CID, steps)
        manager = DesktopSessions(root)
        self.addCleanup(manager.close)
        sid = gateway_id('app', CID)

        # Direct detail never leaks internal _turnFileChanges markers in messages or turns (cold or cached).
        with mock.patch.object(manager.adapters['antigravity'].cli, 'available', return_value=False):
            for _ in range(2):
                raw_detail = manager.call('antigravity', 'detail', sid, {})
                for msg in raw_detail['messages']:
                    self.assertNotIn('_turnFileChanges', msg)
                    self.assertNotIn('_turnFileChangesBasis', msg)
                for turn in raw_detail['turns']:
                    for msg in turn.get('messages') or []:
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
            self.assertNotIn('- old_a()', patch_app['text'])
            self.assertNotIn('+ new_a()', patch_app['text'])
            self.assertIn('@@ -30,1 +30,2 @@', patch_app['text'])
            patch_note = manager.history_sync('antigravity', sid, 'body', {
                'key': file_row['detailCursor'],
                'version': file_row['version'],
                'fileIndex': 1,
            })
            self.assertIn('@@ -0,0 +1,2 @@', patch_note['text'])
            self.assertIn('+line 1', patch_note['text'])
            self.assertNotIn('+ line 1', patch_note['text'])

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

    def test_diff_hunk_computes_minimal_unified_diff_and_clean_truncation(self):
        old_block = 'line1\nline2\nold_mid\nline4\nline5'
        new_block = 'line1\nline2\nnew_mid\nline4\nline5'
        added, removed, hunk = _diff_hunk(old_block, new_block, start_line=10)
        self.assertEqual((added, removed), (1, 1))
        self.assertEqual(
            hunk,
            '@@ -10,5 +10,5 @@\n line1\n line2\n-old_mid\n+new_mid\n line4\n line5',
        )

        # Identical target and replacement produces no diff.
        self.assertEqual(_diff_hunk(old_block, old_block, start_line=10), (0, 0, ''))

        # Truncation keeps exact counts and uses meta-line prefix so ChatTurnReview does not count it as context.
        many_lines = '\n'.join(f'row_{i}' for i in range(180))
        added_t, removed_t, hunk_t = _diff_hunk('', many_lines, start_line=1, max_lines=160)
        self.assertEqual((added_t, removed_t), (180, 0))
        self.assertIn('@@ -0,0 +1,180 @@\n+row_0', hunk_t)
        self.assertIn('\n\\ ...（已省略其余 20 行新增）', hunk_t)

    def test_tool_file_changes_ignores_empty_or_malformed_edits_json(self):
        for tc in (
            {'name': 'edit_file', 'args': {'Path': '"/repo/a.py"', 'Edits': '"[]"'}},
            {'name': 'edit_file', 'args': {'Path': '"/repo/a.py"', 'Edits': '[{"Target":"a","Replacement":"b' }},
            {'name': 'replace_file_content', 'args': {'TargetFile': '"/repo/a.py"', 'Edits': '"[]"'}},
            {'name': 'multi_replace_file_content', 'args': {'TargetFile': '"/repo/a.py"', 'ReplacementChunks': '"[]"'}},
            {'name': 'multi_replace_file_content', 'args': {'TargetFile': '"/repo/a.py"', 'ReplacementChunks': '[{"TargetContent":"x' }},
        ):
            with self.subTest(tc=tc):
                self.assertEqual(_tool_file_changes(tc), [])

    def test_failed_or_canceled_edit_tool_responses_are_excluded_from_file_changes(self):
        steps = [
            {'step_index': 0, 'type': 'USER_INPUT', 'content': 'Apply edits'},
            {
                'step_index': 1,
                'type': 'PLANNER_RESPONSE',
                'tool_calls': [
                    {'name': 'update_focus', 'args': {'focus': '"Editing files"'}},
                    {'name': 'edit_file', 'args': {'Path': '"/repo/ok.py"', 'Target': '"a = 1"', 'Replacement': '"a = 2"'}},
                    {'name': 'edit_file', 'args': {'Path': '"/repo/bad.py"', 'Target': '"x = 1"', 'Replacement': '"x = 2"'}},
                    {'name': 'write_file', 'args': {'Path': '"/repo/denied.py"', 'Content': '"secret"'}},
                ],
            },
            # Empty-output GENERIC for update_focus must still advance FIFO alignment.
            {'step_index': 2, 'type': 'GENERIC', 'status': 'DONE', 'content': ''},
            {'step_index': 3, 'type': 'TOOL_RESPONSE', 'status': 'DONE', 'content': 'ok'},
            {'step_index': 4, 'type': 'TOOL_RESPONSE', 'status': 'ERROR', 'content': 'Target not found'},
            {'step_index': 5, 'type': 'TOOL_RESPONSE', 'status': 'CANCELLED', 'content': 'Denied'},
            {'step_index': 6, 'type': 'PLANNER_RESPONSE', 'status': 'DONE', 'content': 'Only ok.py changed.'},
        ]
        _, turns, _ = normalize_steps(steps)
        self.assertEqual(len(turns), 1)
        changes = turns[0].get('fileChanges') or []
        self.assertEqual([c['path'] for c in changes], ['/repo/ok.py'])
        self.assertEqual((changes[0]['added'], changes[0]['removed']), (1, 1))
        self.assertEqual(changes[0]['diff'], '-a = 1\n+a = 2')


if __name__ == '__main__':
    unittest.main()
