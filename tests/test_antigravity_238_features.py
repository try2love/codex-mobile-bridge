"""Tests for Antigravity 2.38.0 model catalog, quota pools, and transcript tool formatting."""
import json
import unittest
from unittest import mock

from bridge.clients.antigravity.cli_session import AntigravityCli
from bridge.clients.antigravity.model import format_tool_call, normalize_steps, summarize_tool_title
from bridge.clients.antigravity.quota import overlay as overlay_quota, quota_groups


class Antigravity238ToolFormattingTests(unittest.TestCase):
    def test_edit_file_edits_json_string_and_list_render_diffs(self):
        edits = [
            {'Target': 'old_a()\nold_b()', 'Replacement': 'new_a()\nnew_b()'},
            {'Target': 'foo = 1', 'Replacement': 'foo = 2'},
        ]
        for raw_edits in (json.dumps(edits), edits):
            tc = {
                'name': 'edit_file',
                'args': {'Path': '"/home/user/app/gridlines.js"', 'Edits': raw_edits},
            }
            self.assertEqual(summarize_tool_title(tc), 'Edited gridlines.js')
            formatted = format_tool_call(tc)
            self.assertIn('文件：/home/user/app/gridlines.js', formatted)
            self.assertIn('- old_a()', formatted)
            self.assertIn('+ new_a()', formatted)
            self.assertIn('- foo = 1', formatted)
            self.assertIn('+ foo = 2', formatted)

        # Truncated compact-log Edits string still preserves preview instead of empty body
        tc_trunc = {
            'name': 'edit_file',
            'args': {'Path': '"/a.js"', 'Edits': '[{"Replacement":"const x = 1;\\n'},
        }
        self.assertIn('const x = 1;', format_tool_call(tc_trunc))

        # Truncated compact-log JSON string unquotes cleanly
        tc_plan_trunc = {'name': 'exit_plan_mode', 'args': {'plan': '"# Plan\\nLine 1'}}
        self.assertEqual(format_tool_call(tc_plan_trunc), '# Plan\nLine 1')

    def test_replacement_chunks_preserve_diff_or_bounded_truncated_preview(self):
        chunks = [{'TargetContent': 'old()', 'ReplacementContent': 'new()'}]
        for raw in (chunks, json.dumps(chunks)):
            with self.subTest(raw=raw):
                text = format_tool_call({'name': 'multi_replace_file_content',
                                         'args': {'Path': '/a.js', 'ReplacementChunks': raw}})
                self.assertIn('- old()', text)
                self.assertIn('+ new()', text)
        raw = '[{"ReplacementContent":"tail preview' + '\nextra line' * 30
        text = format_tool_call({'name': 'multi_replace_file_content',
                                 'args': {'Path': '/a.js', 'ReplacementChunks': raw}})
        self.assertIn('tail preview', text)
        self.assertLessEqual(text.count('extra line'), 19)
        self.assertNotIn('+ tail preview', text, 'an incomplete JSON value is not a parsed diff')
        for raw in ('', '[]', 'null', None):
            with self.subTest(empty=raw):
                text = format_tool_call({'name': 'multi_replace_file_content',
                                         'args': {'Path': '/a.js', 'ReplacementChunks': raw}})
                self.assertEqual(text, '文件：/a.js')

    def test_update_steps_focus_and_plan_mode_tools(self):
        steps_payload = [
            {'status': 'done', 'title': 'Audit live RPCs'},
            {'status': 'in_progress', 'title': 'Patch model formatting'},
            {'status': 'pending', 'title': 'Run unit tests'},
            {'status': 'skipped', 'title': 'Legacy fallback'},
            {'status': 'failed', 'title': 'Old probe'},
        ]
        tc_steps = {'name': 'update_steps', 'args': {'steps': json.dumps(steps_payload)}}
        self.assertEqual(summarize_tool_title(tc_steps), 'Updated steps (1/5)')
        body_steps = format_tool_call(tc_steps)
        self.assertEqual(
            body_steps,
            '[x] Audit live RPCs\n'
            '[~] Patch model formatting\n'
            '[ ] Run unit tests\n'
            '[-] Legacy fallback\n'
            '[!] Old probe',
        )

        tc_focus = {'name': 'update_focus', 'args': {'focus': '"Inspecting AGY 2.38.0 tools"'}}
        self.assertEqual(summarize_tool_title(tc_focus), 'Focus: Inspecting AGY 2.38.0 tools')
        self.assertEqual(format_tool_call(tc_focus), 'Inspecting AGY 2.38.0 tools')

        tc_enter = {'name': 'enter_plan_mode', 'args': {'reason': '"Need architectural review"'}}
        self.assertEqual(summarize_tool_title(tc_enter), 'Entered plan mode')
        self.assertEqual(format_tool_call(tc_enter), 'Need architectural review')

        tc_exit = {'name': 'exit_plan_mode', 'args': {'plan': '"# Plan\\n1. Step one"'}}
        self.assertEqual(summarize_tool_title(tc_exit), 'Exited plan mode')
        self.assertEqual(format_tool_call(tc_exit), '# Plan\n1. Step one')

    def test_swarm_subagent_schedule_and_question_tools(self):
        tc_swarm = {
            'name': 'swarm',
            'args': {
                'action': '"add"',
                'name': '"perf-store"',
                'workspace': '"inherit"',
                'tasks': json.dumps(['store.py', 'adapter.py']),
                'brief': '"Optimize read latency."',
            },
        }
        self.assertEqual(summarize_tool_title(tc_swarm), 'Swarm add: perf-store')
        swarm_text = format_tool_call(tc_swarm)
        self.assertIn('add perf-store', swarm_text)
        self.assertIn('workspace: inherit', swarm_text)
        self.assertIn('tasks: store.py, adapter.py', swarm_text)
        self.assertIn('Optimize read latency.', swarm_text)

        tc_post = {'name': 'post_message', 'args': {'text': '"@coordinator [done] Verified"'}}
        self.assertEqual(summarize_tool_title(tc_post), 'Posted to swarm board')
        self.assertEqual(format_tool_call(tc_post), '@coordinator [done] Verified')

        tc_read = {'name': 'read_board', 'args': {'since': '4'}}
        self.assertEqual(summarize_tool_title(tc_read), 'Read swarm board (since #4)')

        tc_wait = {'name': 'swarm_wait', 'args': {'mentions_only': 'true', 'since': '9'}}
        self.assertEqual(summarize_tool_title(tc_wait), 'Waiting on swarm board (since #9)')

        tc_sub = {
            'name': 'invoke_subagent',
            'args': {'Role': '"Verifier"', 'TypeName': '"worker"', 'Model': '"flash"', 'Prompt': '"Check UI"'},
        }
        self.assertEqual(summarize_tool_title(tc_sub), 'Subagent: Verifier')
        self.assertIn('Role: Verifier · TypeName: worker · Model: flash', format_tool_call(tc_sub))

        tc_msg = {'name': 'send_message', 'args': {'Recipient': '"parent"', 'Message': '"All green"'}}
        self.assertEqual(summarize_tool_title(tc_msg), 'Sent message to parent')
        self.assertEqual(format_tool_call(tc_msg), 'To: parent\nAll green')

        tc_sched = {
            'name': 'schedule',
            'args': {'DurationSeconds': '60', 'TimerCondition': '"cid/task-1"', 'Prompt': '"Check status"'},
        }
        self.assertEqual(summarize_tool_title(tc_sched), 'Scheduled timer (60s)')
        self.assertIn('Duration: 60s', format_tool_call(tc_sched))

        tc_manage = {'name': 'manage_task', 'args': {'Action': '"status"', 'TaskId': '"cid/task-67"'}}
        self.assertEqual(summarize_tool_title(tc_manage), 'Task status: cid/task-67')

        tc_search = {'name': 'search_web', 'args': {'query': '"antigravity rpc"', 'domain': '"example.com"'}}
        self.assertEqual(summarize_tool_title(tc_search), 'Searched web: antigravity rpc')
        self.assertEqual(format_tool_call(tc_search), 'antigravity rpc\nDomain: example.com')

        tc_ask = {
            'name': 'ask_question',
            'args': {'questions': json.dumps([{'question': 'Proceed?', 'options': ['Yes', 'No']}])},
        }
        self.assertEqual(summarize_tool_title(tc_ask), 'Asked question')
        self.assertIn('1. Proceed?\n  - Yes\n  - No', format_tool_call(tc_ask))

        tc_mcp = {'name': 'mcp_chrome_devtools_list_pages', 'args': {'toolSummary': '"List open browser pages"'}}
        self.assertEqual(summarize_tool_title(tc_mcp), 'Ran List open browser pages')

    def test_normalize_steps_handles_all_238_step_types(self):
        steps = [
            {'step_index': 0, 'type': 'USER_INPUT', 'content': '<USER_REQUEST>\nCheck 2.38\n</USER_REQUEST>'},
            {
                'step_index': 1,
                'type': 'PLANNER_RESPONSE',
                'thinking': 'Inspecting files',
                'tool_calls': [{'name': 'edit_file', 'args': {'Path': '"/a.py"', 'Edits': json.dumps([{'Target': 'a', 'Replacement': 'b'}])}}],
            },
            {'step_index': 2, 'type': 'GENERIC', 'content': 'Made 1 replacement'},
            {'step_index': 3, 'type': 'CHECKPOINT', 'content': '# Resuming from a compaction'},
            {'step_index': 4, 'type': 'ERROR_MESSAGE', 'error': 'stream reading error: EOF'},
            {'step_index': 5, 'type': 'SYSTEM_MESSAGE', 'content': '[swarm] new board message #5'},
            {'step_index': 6, 'type': 'PLANNER_RESPONSE', 'content': 'All checks complete.'},
        ]
        messages, turns, _ = normalize_steps(steps)
        self.assertEqual(len(turns), 1)
        self.assertEqual(messages[0]['role'], 'user')
        self.assertEqual(messages[1]['role'], 'reasoning')
        self.assertEqual(messages[2]['title'], 'Edited a.py')
        self.assertIn('+ b', messages[2]['text'])
        self.assertIn('--- Output ---\nMade 1 replacement', messages[2]['text'])
        self.assertEqual(messages[3]['title'], '检查点')
        self.assertEqual(messages[4]['role'], 'error')
        self.assertEqual(messages[5]['title'], '系统消息')
        self.assertEqual(messages[6]['role'], 'assistant')
        self.assertEqual(messages[6]['phase'], 'final_answer')


class Antigravity238CatalogAndQuotaTests(unittest.TestCase):
    def test_238_models_with_xhigh_orchestrators_and_dual_quota_pools(self):
        configs = [
            {'label': 'Gemini 4 Neon (High)', 'modelId': 'gemini-4-neon-high', 'modelOrAlias': {'model': 'MODEL_PLACEHOLDER_M532'}, 'quotaInfo': {'remainingFraction': 0.92}},
            {'label': 'Gemini 4 Neon (XHigh)', 'modelId': 'gemini-4-neon-xhigh', 'modelOrAlias': {'model': 'MODEL_PLACEHOLDER_M535'}, 'quotaInfo': {'remainingFraction': 0.92}},
            {'label': 'Gemini 4 Neon (Medium)', 'modelId': 'gemini-4-neon-medium', 'modelOrAlias': {'model': 'MODEL_PLACEHOLDER_M533'}, 'quotaInfo': {'remainingFraction': 0.92}},
            {'label': 'Gemini 4 Neon (Low)', 'modelId': 'gemini-4-neon-low', 'modelOrAlias': {'model': 'MODEL_PLACEHOLDER_M534'}, 'quotaInfo': {'remainingFraction': 0.92}},
            {'label': 'Orchestrator (Neon)', 'modelId': 'gemini-pro-orchestrator-neon', 'modelOrAlias': {'model': 'MODEL_PLACEHOLDER_M537'}, 'quotaInfo': {'remainingFraction': 0.92}},
            {'label': 'Orchestrator (Carbon)', 'modelId': 'gemini-pro-orchestrator', 'modelOrAlias': {'model': 'MODEL_PLACEHOLDER_M667'}, 'quotaInfo': {'remainingFraction': 0.92}},
            {'label': 'Orchestrator (Argon)', 'modelId': 'gemini-pro-orchestrator-argon', 'modelOrAlias': {'model': 'MODEL_PLACEHOLDER_M681'}, 'quotaInfo': {'remainingFraction': 0.92}},
            {'label': 'Claude Opus 5.5 (Medium)', 'modelId': 'claude-opus-5-5-medium', 'modelOrAlias': {'model': 'MODEL_PLACEHOLDER_M401'}, 'quotaInfo': {'remainingFraction': 1}},
            {'label': 'Claude Opus 5.5 (High)', 'modelId': 'claude-opus-5-5-high', 'modelOrAlias': {'model': 'MODEL_PLACEHOLDER_M402'}, 'quotaInfo': {'remainingFraction': 1}},
        ]
        user_status = {
            'email': 'ks@example.test',
            'userTier': {'name': 'Google AI Pro'},
            'cascadeModelConfigData': {
                'clientModelConfigs': configs,
                'defaultOverrideModelConfig': {'modelOrAlias': {'model': 'MODEL_PLACEHOLDER_M532'}},
            },
        }
        quota_raw = {
            'groups': [
                {
                    'displayName': 'Gemini Models',
                    'description': 'Models within this group: Gemini 4 Neon, Orchestrator (Neon), Orchestrator (Carbon), Orchestrator (Argon)',
                    'buckets': [
                        {'bucketId': 'gemini-weekly', 'window': 'weekly', 'remainingFraction': 0.977, 'resetTime': '2026-12-12T22:48:28Z'},
                        {'bucketId': 'gemini-5h', 'window': '5h', 'remainingFraction': 0.908, 'resetTime': '2026-12-06T19:30:59Z'},
                    ],
                },
                {
                    'displayName': 'Claude and GPT models',
                    'description': 'Models within this group: Claude Opus 5.5',
                    'buckets': [
                        {'bucketId': '3p-weekly', 'window': 'weekly', 'remainingFraction': 0.5, 'resetTime': '2026-12-12T10:57:47Z'},
                        {'bucketId': '3p-5h', 'window': '5h', 'remainingFraction': 1},
                    ],
                },
            ],
        }
        cli = AntigravityCli()
        with mock.patch.object(cli, 'user_status', return_value=user_status), \
                mock.patch.object(cli, 'quota_snapshot', return_value={'groups': quota_groups(quota_raw), 'status': 'ready', 'checkedAt': 100.0}):
            cat = cli.catalog_models(surface='app')
        by_id = {m['id']: m for m in cat['models']}
        self.assertEqual(by_id['gemini-4-neon']['efforts'], ['low', 'medium', 'high', 'xhigh'])
        self.assertEqual(by_id['gemini-4-neon']['defaultEffort'], 'high')
        self.assertEqual(by_id['gemini-pro-orchestrator-neon']['nativeModel'], 'MODEL_PLACEHOLDER_M537')
        self.assertEqual([w['id'] for w in by_id['gemini-pro-orchestrator-neon']['quotaWindows']], ['gemini-5h', 'gemini-weekly'])
        self.assertEqual([w['remainingPercent'] for w in by_id['claude-opus-5-5']['quotaWindows']], [100.0, 50.0])


if __name__ == '__main__':
    unittest.main()
