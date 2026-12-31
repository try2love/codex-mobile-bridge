from __future__ import annotations

import base64
from contextlib import closing, contextmanager
import io
import json
import os
import re
import socket
import sqlite3
import subprocess
import sys
import tempfile
import threading
import time
import unittest
from unittest import mock
import uuid
from pathlib import Path, PureWindowsPath

from bridge.clients.antigravity.accounts import AntigravityAccounts
from bridge.clients.antigravity.adapter import Antigravity
from bridge.clients.antigravity.hook_ipc import HookIPCServer, _write_frame
from bridge.clients.antigravity.setup import PRE_TOOL_MATCHER, disable_plugin, ensure_plugin, inspect_plugin
from bridge.clients.antigravity.store import AntigravityStore, parse_timestamp, local_file_path
from bridge.clients.antigravity.cli_session import AntigravityCli
from bridge.clients.errors import BridgeUnavailable
from bridge.clients.antigravity.model import format_tool_call, gateway_id, normalize_steps
from bridge.platforms import antigravity as native
from bridge.clients.discovery import discover_clients
from bridge.clients.manager import DesktopSessions


ROOT = Path(__file__).resolve().parents[1]
(ROOT/'.tmp').mkdir(exist_ok=True)
CID = '11111111-2222-4333-8444-555555555555'

def _create_surface_db(surface_root: Path, rows: list[tuple]) -> None:
    surface_root.mkdir(parents=True, exist_ok=True)
    db_path = surface_root / 'conversation_summaries.db'
    conn = sqlite3.connect(str(db_path))
    try:
        conn.execute(
            '''
            CREATE TABLE conversation_summaries (
                conversation_id TEXT PRIMARY KEY,
                title TEXT,
                preview TEXT,
                step_count INTEGER,
                last_modified_time TEXT,
                workspace_uris TEXT,
                status TEXT,
                source TEXT,
                project_id TEXT,
                parent_conversation_id TEXT,
                nesting_depth INTEGER,
                not_fully_idle INTEGER,
                killed INTEGER,
                agent_name TEXT
            )
            '''
        )
        conn.executemany(
            '''
            INSERT INTO conversation_summaries (
                conversation_id, title, preview, step_count, last_modified_time,
                workspace_uris, status, source, project_id, parent_conversation_id,
                nesting_depth, not_fully_idle, killed, agent_name
            ) VALUES (?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?)
            ''',
            rows,
        )
        conn.commit()
    finally:
        conn.close()


def _write_transcript(
    surface_root: Path,
    conversation_id: str,
    compact_steps: list[dict],
    full_steps: list[dict] | None = None,
) -> Path:
    logs_dir = surface_root / 'brain' / conversation_id / '.system_generated' / 'logs'
    logs_dir.mkdir(parents=True, exist_ok=True)
    compact_path = logs_dir / 'transcript.jsonl'
    compact_path.write_text(
        '\n'.join(json.dumps(step, ensure_ascii=False) for step in compact_steps) + '\n',
        encoding='utf-8',
    )
    if full_steps is not None:
        full_path = logs_dir / 'transcript_full.jsonl'
        full_path.write_text(
            '\n'.join(json.dumps(step, ensure_ascii=False) for step in full_steps) + '\n',
            encoding='utf-8',
        )
    return logs_dir


class AntigravityStoreTest(unittest.TestCase):
    def test_long_single_turn_is_paged_without_losing_older_steps(self):
        with tempfile.TemporaryDirectory(dir=ROOT/'.tmp') as tmp:
            home = Path(tmp)
            root = home/'.gemini/antigravity'
            steps = [{'step_index': 0, 'type': 'USER_INPUT', 'content': 'long turn'}]
            steps += [{'step_index': i, 'type': 'PLANNER_RESPONSE', 'content': str(i)}
                      for i in range(1, 601)]
            _write_transcript(root, CID, steps)
            store = AntigravityStore(home/'scratch', home=home)
            seen, before = set(), None
            while True:
                page = store.read_transcript_page(root, CID, limit=40, before=before, session_active=True)
                ids = {message['id'] for message in page['messages']}
                self.assertLessEqual(len(ids), 260)
                self.assertFalse(seen & ids)
                seen.update(ids)
                if before is not None:
                    self.assertTrue(all(turn['status'] == 'completed' for turn in page['turns']))
                if not page['history']['hasMore']:
                    break
                next_before = page['history']['before']
                self.assertTrue(before is None or int(next_before) < int(before))
                before = next_before
            self.assertEqual(len(seen), len(steps))
            self.assertIn('step-0-user', seen)

    def test_parse_timestamp_handles_nanoseconds(self):
        ts = parse_timestamp('2026-11-08T01:23:45.123456789Z')
        self.assertGreater(ts, 1700000000.0)
        ts_offset = parse_timestamp('2026-11-08T09:23:45.123456789+08:00')
        self.assertAlmostEqual(ts, ts_offset, places=3)

    def test_message_times_use_native_epoch_milliseconds_without_inventing_missing_times(self):
        messages, _, _ = normalize_steps([
            {'type': 'USER_INPUT', 'content': 'question', 'created_at': '2026-11-08T01:23:45.123456789Z'},
            {'type': 'PLANNER_RESPONSE', 'content': 'reply', 'created_at': '2026-11-08T09:23:46.123456789+08:00'},
            {'type': 'PLANNER_RESPONSE', 'content': 'old reply'},
        ])
        self.assertAlmostEqual(messages[0]['timestamp'], parse_timestamp('2026-11-08T01:23:45.123456Z') * 1000, places=2)
        self.assertEqual(messages[1]['timestamp'] - messages[0]['timestamp'], 1000)
        self.assertIsNone(messages[2]['timestamp'])

    def test_store_reads_summaries_subagents_and_hydrated_transcript(self):
        with tempfile.TemporaryDirectory(dir=ROOT/'.tmp') as tmp:
            home = Path(tmp) / 'home'
            scratch = Path(tmp) / 'scratch'
            app_root = home / '.gemini' / 'antigravity'
            ide_root = home / '.gemini' / 'antigravity-ide'
            project = (home / '项目 %20' / 'codex-mobile-bridge').resolve()
            cid_main = '11111111-2222-4333-8444-555555555555'
            cid_sub = '66666666-7777-4888-8999-aaaaaaaaaaaa'
            cid_ide = 'bbbbbbbb-cccc-4ddd-8eee-ffffffffffff'

            _create_surface_db(
                app_root,
                [
                    (
                        cid_main,
                        'Main Desktop Session',
                        'Preview text',
                        3,
                        '2026-11-08T02:00:00.987654321Z',
                        json.dumps([project.as_uri()]),
                        'CASCADE_RUN_STATUS_IDLE',
                        'CORTEX_TRAJECTORY_SOURCE_CONVERSATION',
                        '',
                        '',
                        0,
                        0,
                        0,
                        '',
                    ),
                    (
                        cid_sub,
                        'Codebase Researcher',
                        '',
                        2,
                        '2026-11-08T01:20:00Z',
                        json.dumps([project.as_uri()]),
                        'CASCADE_RUN_STATUS_RUNNING',
                        'CORTEX_TRAJECTORY_SOURCE_CONVERSATION',
                        '',
                        cid_main,
                        1,
                        1,
                        0,
                        'research',
                    ),
                ],
            )
            _create_surface_db(
                ide_root,
                [
                    (
                        cid_ide,
                        'IDE Refactor Task',
                        '',
                        1,
                        '2026-11-08T01:30:00Z',
                        json.dumps([project.parent.as_uri()]),
                        'CASCADE_RUN_STATUS_IDLE',
                        'CORTEX_TRAJECTORY_SOURCE_CONVERSATION',
                        '',
                        '',
                        0,
                        0,
                        0,
                        '',
                    )
                ],
            )

            img_dir = app_root / 'brain' / cid_main
            img_dir.mkdir(parents=True, exist_ok=True)
            img_path = img_dir / 'preview.png'
            img_bytes = b'\x89PNG\r\n\x1a\n\x00\x00\x00\rIHDR\x00\x00\x00\x01\x00\x00\x00\x01\x08\x06\x00\x00\x00\x1f\x15\xc4\x89'
            img_path.write_bytes(img_bytes)

            compact_steps = [
                {
                    'step_index': 0,
                    'type': 'USER_INPUT',
                    'status': 'DONE',
                    'created_at': '2026-11-08T01:00:01Z',
                    'content': '請幫我檢查架構',
                    'media': [{'mime_type': 'image/png', 'uri': str(img_path)}],
                },
                {
                    'step_index': 1,
                    'type': 'PLANNER_RESPONSE',
                    'status': 'DONE',
                    'created_at': '2026-11-08T01:00:05Z',
                    'thinking': 'short truncated...',
                    'content': 'short content...',
                    'truncated_fields': ['thinking', 'content'],
                    'tool_calls': [
                        {
                            'id': 'call-1',
                            'name': 'run_command',
                            'args': {'CommandLine': 'git status', 'toolSummary': 'Git status check'},
                        }
                    ],
                },
                {
                    'step_index': 2,
                    'type': 'TOOL_RESPONSE',
                    'status': 'DONE',
                    'created_at': '2026-11-08T01:00:06Z',
                    'content': 'On branch main\nnothing to commit',
                },
            ]
            full_steps = [
                compact_steps[0],
                {
                    **compact_steps[1],
                    'thinking': '完整思考內容：先檢查目錄結構與 IPC 邊界',
                    'content': '完整回答內容：架構檢查完畢，可以接入 Antigravity。',
                },
                compact_steps[2],
            ]
            _write_transcript(app_root, cid_main, compact_steps, full_steps)

            store = AntigravityStore(scratch, home=home)
            sessions = store.list_sessions()
            self.assertEqual([row['nativeId'] for row in sessions], [cid_main, cid_ide])
            self.assertEqual(sessions[0]['backend'], 'app')
            self.assertEqual(sessions[0]['cwd'], str(project))
            self.assertEqual(sessions[1]['backend'], 'ide')

            tasks = store.list_tasks(app_root, cid_main)
            self.assertEqual(len(tasks), 1)
            self.assertEqual(tasks[0]['id'], cid_sub)
            self.assertEqual(tasks[0]['status'], 'running')

            page = store.read_transcript_page(app_root, cid_main, limit=40)
            self.assertFalse(page['history']['hasMore'])
            messages = page['messages']
            roles = [m['role'] for m in messages]
            self.assertEqual(roles, ['user', 'reasoning', 'activity', 'assistant'])
            self.assertEqual(messages[1]['text'], '完整思考內容：先檢查目錄結構與 IPC 邊界')
            self.assertEqual(messages[3]['text'], '完整回答內容：架構檢查完畢，可以接入 Antigravity。')
            self.assertEqual(messages[2]['title'], 'Ran Git status check')
            self.assertIn('git status', messages[2]['text'])
            self.assertIn('On branch main', messages[2]['text'])

            attachments = messages[0].get('attachments') or []
            self.assertEqual(len(attachments), 1)
            img_res = store.read_image(app_root, cid_main, {'stepIndex': 0, 'mediaIndex': 0})
            self.assertEqual(base64.b64decode(img_res['data']), img_bytes)
            self.assertEqual(img_res['mediaType'], 'image/png')

    def test_transcript_branch_reconciliation(self):
        with tempfile.TemporaryDirectory(dir=ROOT/'.tmp') as tmp:
            home = Path(tmp) / 'home'
            app_root = home / '.gemini' / 'antigravity'
            cid = '22222222-3333-4444-5555-666666666666'
            steps = [
                {'step_index': 0, 'type': 'USER_INPUT', 'status': 'DONE', 'created_at': '2026-11-08T01:00:00Z', 'content': 'Test 0'},
                {'step_index': 1, 'type': 'PLANNER_RESPONSE', 'status': 'DONE', 'created_at': '2026-11-08T01:00:01Z', 'content': 'Reply 0'},
                {'step_index': 2, 'type': 'USER_INPUT', 'status': 'DONE', 'created_at': '2026-11-08T01:00:02Z', 'content': 'Old 2'},
                {'step_index': 3, 'type': 'PLANNER_RESPONSE', 'status': 'DONE', 'created_at': '2026-11-08T01:00:03Z', 'content': 'Old 3'},
                # Rewind/branch at step 2
                {'step_index': 2, 'type': 'USER_INPUT', 'status': 'DONE', 'created_at': '2026-11-08T01:00:10Z', 'content': 'New 2'},
                {'step_index': 3, 'type': 'PLANNER_RESPONSE', 'status': 'DONE', 'created_at': '2026-11-08T01:00:11Z', 'content': 'New 3'},
            ]
            _write_transcript(app_root, cid, steps)
            store = AntigravityStore(Path(tmp) / 'scratch', home=home)
            page = store.read_transcript_page(app_root, cid, limit=40)
            messages = [m['text'] for m in page['messages'] if m.get('text')]
            self.assertEqual(messages, ['Test 0', 'Reply 0', 'New 2', 'New 3'])


class AntigravitySafetyTests(unittest.TestCase):
    def setUp(self):
        self.temp = tempfile.TemporaryDirectory(dir=ROOT/'.tmp')
        self.addCleanup(self.temp.cleanup)
        self.home = Path(self.temp.name)/'home'
        self.directory = Path(self.temp.name)/'gateway'
        self.root = self.home/'.gemini/antigravity'
        self.row = (CID, 'Task', '', 0, '2026-11-08T02:00:00Z', '[]',
                    'CASCADE_RUN_STATUS_IDLE', 'CORTEX_TRAJECTORY_SOURCE_CONVERSATION',
                    '', '', 0, 0, 0, '')

    def adapter(self):
        _create_surface_db(self.root, [self.row])
        return Antigravity(self.directory, home=self.home)

    def test_file_uris_preserve_drive_unc_spaces_and_literal_percent(self):
        from bridge.clients.antigravity.model import _media_attachments
        local = self.root / 'photo%20one.png'
        images = _media_attachments(12, [{'mime_type': 'image/png', 'uri': value}
                                         for value in (local.as_uri(), str(local))])
        self.assertEqual([image['name'] for image in images], [local.name, local.name])
        for path in (PureWindowsPath('C:/My Project/中文'), PureWindowsPath('//server/share/My Project')):
            self.assertEqual(local_file_path(path.as_uri(), windows=True), str(path))
        for uri in ('file:///q%3A/Work%20Dir/a%2520b', 'file://localhost/q%3a/Work%20Dir/a%2520b'):
            with self.subTest(uri=uri):
                self.assertEqual(PureWindowsPath(local_file_path(uri, windows=True)), PureWindowsPath('Q:/Work Dir/a%20b'))
        self.assertEqual(local_file_path('file:///tmp/a%2520b', windows=False), '/tmp/a%20b')
        self.assertEqual(local_file_path('file://elsewhere/tmp/data', windows=False), '')

    def test_launch_status_probes_only_the_requested_service_without_a_lifecycle_action(self):
        settings = self.directory/'desktop-sessions/settings.json'
        settings.parent.mkdir(parents=True)
        settings.write_text(json.dumps({'antigravityHome': str(self.home), 'enabled': {'antigravity': True}}))
        manager = DesktopSessions(self.directory, gateway_running=True)
        self.addCleanup(manager.close)
        adapter = manager.adapters['antigravity']
        value = {'action': 'antigravity-runtime', 'operation': 'status', 'surface': 'ide'}
        with mock.patch.object(Path, 'home', return_value=self.home), \
                mock.patch.object(adapter.cli, 'available', side_effect=[False, True]) as available, \
                mock.patch.object(adapter, 'control_runtime') as control:
            manager.client_cache = object()
            self.assertFalse(manager.antigravity_runtime(value)['connected'])
            self.assertIsNotNone(manager.client_cache)
            self.assertTrue(manager.antigravity_runtime(value)['connected'])
            self.assertIsNone(manager.client_cache)
            with self.assertRaises(ValueError):
                manager.antigravity_runtime({**value, 'surface': 'invalid'})
            self.assertEqual(available.call_args_list, [mock.call('ide')] * 2)
            control.assert_not_called()

    def test_runtime_respects_source_active_work_and_normal_quit(self):
        from bridge.platforms import antigravity_lifecycle as lifecycle
        adapter = self.adapter()
        app = {'surface': 'app', 'application': '/app', 'executable': '/app/bin'}
        descriptor = {'installations': {'app': app, 'ide': {**app, 'surface': 'ide'}}}
        plan = {'installation': app}
        with mock.patch.object(Path, 'home', return_value=self.home), \
                mock.patch.object(lifecycle, 'installation', return_value=app), \
                mock.patch.object(lifecycle, 'launch') as launch, \
                mock.patch.object(adapter.cli, 'available', return_value=False) as available:
            with self.assertRaises(ValueError):
                adapter.control_runtime(descriptor, 'ide', 'start')
            self.assertFalse(adapter.control_runtime(descriptor, 'app', 'start')['connected'])
            available.return_value = True
            self.assertTrue(adapter.control_runtime(descriptor, 'app', 'start')['connected'])
            launch.assert_called_once_with(app)
            with mock.patch.object(lifecycle, 'prepare', return_value=plan), \
                    mock.patch.object(lifecycle, 'bind_server'), mock.patch.object(lifecycle, 'verify'), \
                    mock.patch.object(lifecycle, 'stop') as stop, \
                    mock.patch('bridge.clients.antigravity.account_switch.endpoint', return_value={'identity': {'pid': 42}}), \
                    mock.patch('bridge.clients.antigravity.account_switch.verify_endpoint'), \
                    mock.patch.object(adapter.cli, 'assert_idle', side_effect=ValueError('active')) as idle:
                with self.assertRaisesRegex(ValueError, 'active'):
                    adapter.control_runtime(descriptor, 'app', 'stop')
                stop.assert_not_called()
                idle.side_effect = None
                adapter.control_runtime(descriptor, 'app', 'stop')
                idle.assert_called_with('app', {'pid': 42})
                stop.assert_called_once_with(plan)

    def test_construct_and_history_reads_do_not_start_hooks_or_send(self):
        with mock.patch('bridge.clients.antigravity.adapter.HookIPCServer') as hooks:
            adapter = self.adapter()
            hooks.assert_not_called()
        self.assertFalse(self.directory.exists())
        _write_transcript(self.root, CID, [{'step_index': 0, 'type': 'USER_INPUT', 'content': 'history'}])
        with mock.patch.object(adapter.cli, 'available', return_value=False), \
                mock.patch.object(adapter.cli, 'send_user_message') as send, \
                mock.patch.object(adapter.cli, 'start_cascade') as start:
            detail = adapter.call('detail', gateway_id('app', CID))
            self.assertEqual(detail['messages'][0]['text'], 'history')
            self.assertFalse(detail['capabilities']['send'])
            send.assert_not_called()
            start.assert_not_called()
        self.assertIsNone(adapter.hooks)

    def test_source_scoped_identity_cannot_select_other_surface(self):
        adapter = self.adapter()
        _create_surface_db(self.home/'.gemini/antigravity-ide', [self.row])
        self.assertIsNone(adapter.store.resolve_session(CID))
        self.assertEqual(adapter.store.resolve_session(gateway_id('ide', CID))['surfaceDirKey'], 'ide')

    def test_shared_accounts_preserve_native_source_and_never_read_secrets(self):
        adapter = self.adapter()
        # Login may be available before the first conversation creates history.
        with mock.patch.object(adapter.cli, 'available', side_effect=lambda surface: surface != 'ide'), \
                mock.patch.object(adapter.cli, 'user_status', side_effect=lambda surface: {
                    'email': surface+'@example.invalid', 'userId': surface,
                    'accessToken': 'must-not-leak', 'name': surface}) as status:
            value = adapter.accounts()
        self.assertEqual([row['surface'] for row in value['accounts']], ['app', 'cli'])
        self.assertEqual(len(set(value['activeIds'])), 2)
        self.assertTrue(value['readOnly'])
        self.assertFalse(value['canSwitch'])
        self.assertFalse(value['canImport'])
        self.assertNotIn('must-not-leak', json.dumps(value))
        self.assertEqual([call.args[0] for call in status.call_args_list], ['app', 'cli'])
        self.assertIn('IDE', value['message'])

    def test_shared_accounts_keep_other_sources_when_one_rpc_fails(self):
        adapter = self.adapter()
        def status(surface):
            if surface == 'app':
                raise BridgeUnavailable('native read failed')
            return {'email': 'same@example.invalid'} if surface == 'cli' else {}
        with mock.patch.object(adapter.cli, 'available', return_value=True), \
                mock.patch.object(adapter.cli, 'user_status', side_effect=status):
            value = adapter.accounts()
        self.assertEqual(len(value['accounts']), 1)
        self.assertEqual(value['accounts'][0]['surface'], 'cli')
        self.assertIn('账号状态暂不可用', value['message'])
        self.assertIn('尚未登录', value['message'])

    def test_shared_accounts_manager_does_not_fall_through_to_deepseek_store(self):
        settings = self.directory/'desktop-sessions/settings.json'
        settings.parent.mkdir(parents=True)
        settings.write_text(json.dumps({'antigravityHome': str(self.home), 'enabled': {'antigravity': True}}))
        manager = DesktopSessions(self.directory)
        self.addCleanup(manager.close)
        with mock.patch.object(manager.adapters['antigravity'].cli, 'available', return_value=False), \
                mock.patch.object(manager, '_account_store', wraps=manager._account_store) as lookup:
            value = manager.client_accounts('antigravity', {'operation': 'list'})
            lookup.assert_called_once_with('antigravity')
            self.assertIsInstance(manager.account_stores[('antigravity', str(self.home))], AntigravityAccounts)
            self.assertEqual(value['accounts'], [])
            self.assertEqual(value['provider'], 'antigravity')
            self.assertFalse(value['canSwitch'])
            for operation in ('import-current', 'save-api'):
                with self.assertRaisesRegex(ValueError, '原客户端'):
                    manager.client_accounts('antigravity', {'operation': operation})
            self.assertTrue(all(call == mock.call('antigravity') for call in lookup.call_args_list))

    def test_account_model_directory_groups_sources_without_history(self):
        adapter = self.adapter()
        with mock.patch.object(adapter.cli, 'available', side_effect=lambda surface: surface != 'ide'), \
                mock.patch.object(adapter, '_account', side_effect=lambda surface, refresh: {
                    'models': [{'id': 'same-model', 'name': surface}], 'notice': ''}) as read:
            value = adapter.call('account')
            self.assertEqual([row['surface'] for row in value['groups']], ['app', 'cli'])
            self.assertEqual([row['models'][0]['name'] for row in value['groups']], ['app', 'cli'])
            read.reset_mock()
            value = adapter.call('account', body={'surface': 'cli'})
            self.assertEqual(value['models'][0]['name'], 'cli')
            read.assert_called_once_with('cli', False)
            with self.assertRaisesRegex(ValueError, '来源无效'):
                adapter.call('account', body={'surface': 'other'})

    def test_account_model_source_failure_keeps_previous_shared_cache(self):
        settings = self.directory/'desktop-sessions/settings.json'
        settings.parent.mkdir(parents=True)
        settings.write_text(json.dumps({'antigravityHome': str(self.home), 'enabled': {'antigravity': True}}))
        manager = DesktopSessions(self.directory)
        self.addCleanup(manager.close)
        adapter = manager.adapters['antigravity']
        with mock.patch.object(manager, '_account_model_identity', return_value='a'*64), \
                mock.patch.object(manager, '_schedule_account_model_refresh'), \
                mock.patch.object(manager, '_read', side_effect=lambda provider, action, sid=None, body=None: adapter.call(action, sid, body)), \
                mock.patch.object(adapter.cli, 'available', side_effect=lambda surface: surface != 'ide'), \
                mock.patch.object(adapter, '_account', return_value={'models': [{'id': 'known'}]}) as read:
            good = manager._account_models('antigravity', refresh=True)
            read.side_effect = lambda surface, refresh: (_ for _ in ()).throw(BridgeUnavailable('offline')) if surface == 'app' else {'models': [{'id': 'new'}]}
            partial = adapter.call('account')
            self.assertIn('原客户端模型暂不可用', partial['modelError'])
            self.assertEqual(partial['groups'][1]['models'][0]['id'], 'new')
            stale = manager._account_models('antigravity', refresh=True)
            self.assertEqual(stale['groups'], good['groups'])
            self.assertEqual(stale['cache']['updatedAt'], good['cache']['updatedAt'])
            self.assertEqual(stale['cache']['state'], 'stale')

    def test_cli_display_source_never_redirects_app_history_to_the_independent_cli_owner(self):
        cli_row = (*self.row[:7], 'CORTEX_TRAJECTORY_SOURCE_CLI', *self.row[8:])
        _create_surface_db(self.root, [cli_row])
        _create_surface_db(self.home/'.gemini/antigravity-cli', [cli_row])
        adapter = Antigravity(self.directory, home=self.home)
        app, cli = gateway_id('app', CID), gateway_id('cli', CID)
        self.assertNotEqual(app, cli)
        with mock.patch.object(adapter.cli, 'available', return_value=True), \
                mock.patch.object(adapter.cli, 'call_ls_rpc', return_value={}), \
                mock.patch.object(adapter.cli, 'send_user_message') as send, \
                mock.patch.object(adapter, '_account', return_value={'models': []}) as account:
            rows = {row['id']: row for row in adapter.call('list')['sessions']}
            self.assertEqual(rows[app]['backend'], 'cli')
            self.assertEqual(rows[app]['surfaceDirKey'], 'app')
            for sid, owner in ((app, 'app'), (cli, 'cli')):
                adapter.call('send', sid, {'text': owner})
                self.assertEqual(send.call_args.kwargs['surface'], owner)
                adapter.call('catalog', sid)
                self.assertEqual(account.call_args.args[0], owner)

    def test_offline_composer_reserves_shared_controls_without_granting_capabilities(self):
        adapter = self.adapter()
        with mock.patch.object(adapter.cli, 'available', return_value=False):
            row = adapter.call('list')['sessions'][0]
            self.assertTrue(row['composerCapabilities']['skills'])
            self.assertTrue(row['composerCapabilities']['plan'])
            self.assertFalse(row['capabilities']['skills'])
            self.assertFalse(row['capabilities']['plan'])
            self.assertFalse(row['capabilities']['send'])
            self.assertEqual(row['permissionLabel'], '本地权限')
            self.assertFalse(row['capabilities']['permissions'])
            self.assertTrue(row['readOnly'])

    def test_management_keeps_source_model_and_permission_writes_scoped(self):
        _create_surface_db(self.root, [self.row])
        _create_surface_db(self.home/'.gemini/antigravity-cli', [self.row])
        settings = self.directory/'desktop-sessions/settings.json'
        settings.parent.mkdir(parents=True)
        settings.write_text(json.dumps({'antigravityHome': str(self.home), 'enabled': {'antigravity': True}}))
        manager = DesktopSessions(self.directory)
        self.addCleanup(manager.close)
        adapter = manager.adapters['antigravity']
        with mock.patch.object(adapter.cli, 'available', side_effect=lambda surface: surface == 'cli'), \
                mock.patch.object(adapter, 'account_scope', return_value='native-account'), \
                mock.patch.object(adapter.cli, 'catalog_models', side_effect=lambda **kw: {
                    'models': [{'id': kw['surface'], 'name': kw['surface'], 'nativeModel': 'MODEL_NATIVE_'+kw['surface'].upper()}], 'userStatus': {}, 'notice': ''}):
            state = manager.control({'action': 'antigravity-management', 'operation': 'list'})
            sources = {row['id']: row for row in state['surfaces']}
            self.assertFalse(sources['app']['connected'])
            self.assertTrue(sources['app']['historyAvailable'])
            self.assertTrue(sources['cli']['connected'])
            self.assertFalse(sources['ide']['historyAvailable'])
            sid = gateway_id('cli', CID)
            request = {'action': 'antigravity-management', 'operation': 'catalog', 'surface': 'cli', 'sessionId': sid}
            catalog = manager.control(request)
            self.assertEqual(catalog['models'][0]['id'], 'cli')
            with mock.patch.object(manager, 'call', wraps=manager.call) as call:
                with self.assertRaisesRegex(ValueError, '来源不匹配'):
                    manager.control({**request, 'surface': 'app'})
                call.assert_not_called()
            result = manager.control({**request, 'operation': 'settings', 'id': str(uuid.uuid4()),
                'model': 'cli', 'modelCatalogIdentity': catalog['cache']['identity']})
            self.assertEqual(result['status'], 'accepted')
            self.assertEqual(adapter._settings, {sid: {'model': 'cli'}})
            result = manager.control({**request, 'operation': 'access', 'id': str(uuid.uuid4()), 'mode': 'mobile-ask'})
            self.assertNotEqual(result['status'], 'accepted')
            self.assertIn('启用 Antigravity', result['message'])

    def test_unknown_idle_and_unreadable_native_database_never_send(self):
        adapter = self.adapter()
        self.assertFalse(adapter.store.is_native_busy(self.root, CID))
        with self.assertRaises(ValueError):
            adapter.store.is_native_busy(self.root, str(uuid.uuid4()))
        conn = sqlite3.connect(self.root/'conversation_summaries.db')
        conn.execute('UPDATE conversation_summaries SET not_fully_idle=NULL')
        conn.commit(); conn.close()
        with mock.patch.object(adapter.cli, 'available', return_value=True), \
                mock.patch.object(adapter.cli, 'send_user_message') as send:
            with self.assertRaises(ValueError):
                adapter.call('send', gateway_id('app', CID), {'text': 'hello'})
            send.assert_not_called()
        with mock.patch('bridge.clients.antigravity.store.sqlite3.connect', side_effect=sqlite3.OperationalError('locked')) as connect:
            self.assertEqual(adapter.store.list_sessions(), [])
            with self.assertRaises(sqlite3.OperationalError):
                adapter.store.is_native_busy(self.root, CID)
            self.assertEqual(connect.call_count, 2)
            self.assertFalse((self.directory/'scratch').exists())

        # 数据库文件头或页面损坏时，被动列表/子任务查询应安全回退为空，但 strict 空闲核验仍必须报错阻止盲目发送。
        (self.root/'conversation_summaries.db').write_bytes(b'corrupted bytes not sqlite')
        self.assertEqual(adapter.store.list_sessions(), [])
        self.assertEqual(adapter.store.list_tasks(self.root, CID), [])
        with self.assertRaises(sqlite3.DatabaseError):
            adapter.store.is_native_busy(self.root, CID)

    @contextmanager
    def _creation_server(self, adapter, replies, *, surface='app', restart_after=None):
        requests = []
        original = {'pid': 123, 'birth': 456, 'image': '/official/language_server'}

        def find_endpoint(source, home):
            self.assertEqual(source, surface)
            self.assertEqual(home, self.home.resolve())
            identity = {**original, 'birth': 789} if len(requests) == restart_after else original
            return {'identity': identity, 'address': 'http://127.0.0.1:12345', 'token': 'fixture'}

        @contextmanager
        def respond(request, *, timeout):
            method = request.full_url.rsplit('/', 1)[-1]
            requests.append((method, json.loads(request.data)))
            self.assertIn(method, replies)
            yield io.BytesIO(json.dumps(replies[method]).encode())

        with mock.patch('bridge.clients.antigravity.cli_session.endpoint', side_effect=find_endpoint), \
                mock.patch('bridge.clients.antigravity.cli_session.verify_endpoint'), \
                mock.patch.object(adapter.cli, 'user_status', return_value={}), \
                mock.patch.object(adapter.cli._opener, 'open', side_effect=respond):
            yield requests

    def _creation_project(self, *, surface='app'):
        project = Path(self.temp.name) / '项目 My Project'
        project.mkdir()
        return ({'directoryProject': {'surface': surface, 'cwd': str(project)}, 'text': 'first'},
                project.resolve().as_uri())

    def _assert_creation_requests(self, requests, expected_methods, uri):
        self.assertEqual([method for method, _ in requests], expected_methods)
        for method, payload in requests:
            if method == 'StartCascade':
                self.assertEqual(payload['workspace_uris'], [uri])
            elif method == 'GetCascadeTrajectory':
                self.assertEqual(payload, {'cascadeId': CID})
            elif method == 'SendUserCascadeMessage':
                self.assertEqual(payload['cascade_id'], CID)
                self.assertEqual(payload['items'], [{'text': 'first'}])

    def test_explicit_creation_binding_is_authoritative(self):
        adapter = Antigravity(self.directory, home=self.home)
        request, uri = self._creation_project()
        _create_surface_db(self.root, [(*self.row[:5], json.dumps([uri]), *self.row[6:])])
        for workspace in ({}, None, {'other': 'field'}, {'workspaceUris': []},
                          {'workspaceUris': ['file:///elsewhere']},
                          {'workspaceUris': [uri], 'workspace_uris': ['file:///elsewhere']}):
            with self.subTest(workspace=workspace):
                replies = {'StartCascade': {'cascadeId': CID, 'projectEnvInfo': workspace}}
                with self._creation_server(adapter, replies) as requests:
                    with self.assertRaisesRegex(BridgeUnavailable, '尚未确认新会话项目绑定'):
                        adapter.call('create', body=request)
                self._assert_creation_requests(requests, ['StartCascade'], uri)

        replies = {'StartCascade': {'cascadeId': CID, 'project_env_info': {'workspace_uris': [uri]}},
                   'SendUserCascadeMessage': {}}
        with self._creation_server(adapter, replies) as requests:
            self.assertEqual(adapter.call('create', body=request)['status'], 'accepted')
        self._assert_creation_requests(requests, ['StartCascade', 'SendUserCascadeMessage'], uri)

    def test_creation_checks_single_database_workspace_on_the_selected_surface(self):
        adapter = Antigravity(self.directory, home=self.home)
        request, uri = self._creation_project(surface='ide')
        _create_surface_db(self.root, [self.row])
        ide_root = self.home / '.gemini/antigravity-ide'
        _create_surface_db(ide_root, [(*self.row[:5], json.dumps([uri]), *self.row[6:])])
        replies = {'StartCascade': {'cascadeId': CID}, 'SendUserCascadeMessage': {}}
        with self._creation_server(adapter, replies, surface='ide') as requests:
            self.assertEqual(adapter.call('create', body=request)['status'], 'accepted')
        self._assert_creation_requests(requests, ['StartCascade', 'SendUserCascadeMessage'], uri)

        # A matching trajectory cannot override an existing contradictory or incomplete row.
        replies['GetCascadeTrajectory'] = {'trajectory': {'metadata': {'workspaceUris': [uri]}}}
        for stored in (None, 'bad json', '[]', json.dumps([uri, uri]), json.dumps(['file:///elsewhere'])):
            with self.subTest(stored=stored):
                connection = sqlite3.connect(ide_root / 'conversation_summaries.db')
                try:
                    connection.execute('UPDATE conversation_summaries SET workspace_uris = ? WHERE conversation_id = ?',
                                       (stored, CID))
                    connection.commit()
                finally:
                    connection.close()
                with self._creation_server(adapter, replies, surface='ide') as requests:
                    with self.assertRaisesRegex(BridgeUnavailable, '尚未确认新会话项目绑定'):
                        adapter.call('create', body=request)
                self._assert_creation_requests(requests, ['StartCascade'], uri)

    def test_omitted_creation_binding_reads_live_trajectory_when_database_has_no_evidence(self):
        adapter = Antigravity(self.directory, home=self.home)
        request, uri = self._creation_project()
        _create_surface_db(self.root, [(str(uuid.uuid4()), *self.row[1:])])
        for database_available in (True, False):
            with self.subTest(database_available=database_available):
                if not database_available:
                    (self.root / 'conversation_summaries.db').write_bytes(b'not a sqlite database')
                metadata = {'workspaces': [{'workspaceFolderAbsoluteUri': uri}]}
                if database_available:
                    metadata['workspaceUris'] = [uri]
                replies = {
                    'StartCascade': {'cascadeId': CID},
                    'GetCascadeTrajectory': {'trajectory': {'metadata': metadata}},
                    'SendUserCascadeMessage': {},
                }
                with self._creation_server(adapter, replies) as requests:
                    self.assertEqual(adapter.call('create', body=request)['status'], 'accepted')
                self._assert_creation_requests(
                    requests, ['StartCascade', 'GetCascadeTrajectory', 'SendUserCascadeMessage'], uri,
                )

    def test_trajectory_binding_rejects_missing_conflicting_or_other_session_evidence(self):
        adapter = Antigravity(self.directory, home=self.home)
        request, uri = self._creation_project()
        for metadata in (
            {},
            {'workspaceUris': ['file:///elsewhere']},
            {'workspaceUris': [uri], 'workspace_uris': ['file:///elsewhere']},
            {'workspaceUris': [uri], 'workspaces': [{'workspaceFolderAbsoluteUri': 'file:///elsewhere'}]},
            {'workspaceUris': [], 'workspaces': [{'workspaceFolderAbsoluteUri': uri}]},
            {'workspaces': [{'workspaceFolderAbsoluteUri': uri}, {'workspaceFolderAbsoluteUri': uri}]},
            {'workspaceUris': [uri], 'cascadeId': str(uuid.uuid4())},
        ):
            with self.subTest(metadata=metadata):
                replies = {
                    'StartCascade': {'cascadeId': CID},
                    'GetCascadeTrajectory': {'trajectory': {'metadata': metadata}},
                }
                with self._creation_server(adapter, replies) as requests:
                    with self.assertRaisesRegex(BridgeUnavailable, '尚未确认新会话项目绑定'):
                        adapter.call('create', body=request)
                self._assert_creation_requests(requests, ['StartCascade', 'GetCascadeTrajectory'], uri)

    def test_creation_does_not_query_or_send_on_a_replacement_endpoint(self):
        adapter = Antigravity(self.directory, home=self.home)
        request, uri = self._creation_project()
        replies = {
            'StartCascade': {'cascadeId': CID},
            'GetCascadeTrajectory': {'trajectory': {'metadata': {'workspaceUris': [uri]}}},
            'SendUserCascadeMessage': {},
        }
        methods = ['StartCascade', 'GetCascadeTrajectory']
        for restart_after in (1, 2):
            with self.subTest(restart_after=restart_after):
                with self._creation_server(adapter, replies, restart_after=restart_after) as requests:
                    with self.assertRaises(BridgeUnavailable):
                        adapter.call('create', body=request)
                self._assert_creation_requests(requests, methods[:restart_after], uri)

    def test_model_catalog_is_native_only_and_surface_specific(self):
        adapter = self.adapter()
        status = {'cascadeModelConfigData': {'clientModelConfigs': [
            {'modelId': 'native-id', 'label': 'Native', 'modelOrAlias': {'model': 'NATIVE_ENUM'}}]}}
        with mock.patch.object(adapter.cli, 'user_status', return_value=status) as query:
            models = adapter.cli.catalog_models(surface='ide')
            self.assertEqual(models['models'][0]['id'], 'native-id')
            self.assertFalse(models['models'][0]['supportsEffort'])
            self.assertNotIn('usage', models)
            query.assert_called_once_with('ide')
        with mock.patch.object(adapter.cli, 'available', side_effect=lambda surface: surface == 'ide'), \
                mock.patch.object(adapter, '_account', return_value={'models': []}) as account:
            _create_surface_db(self.home/'.gemini/antigravity-ide', [self.row])
            adapter.call('account', body={'surface': 'ide'})
            account.assert_called_once_with('ide', False)

    def test_profile_hook_lock_has_one_owner_and_is_released(self):
        path = self.directory/'lock'
        first = native.profile_lease(path)
        try:
            with self.assertRaises(ValueError):
                native.profile_lease(path)
        finally:
            first.close()
        native.profile_lease(path).close()

    def test_rpc_revalidates_before_and_after_without_retry(self):
        cli = AntigravityCli(self.home)
        target = {'address': 'http://127.0.0.1:12345', 'token': 'fixture'}
        response = mock.MagicMock()
        response.__enter__.return_value.read.return_value = b'{"cascadeId":"id"}'
        with mock.patch('bridge.clients.antigravity.cli_session.endpoint', return_value=target), \
                mock.patch('bridge.clients.antigravity.cli_session.verify_endpoint', side_effect=[None, ValueError('changed')]) as verify, \
                mock.patch.object(cli._opener, 'open', return_value=response) as opened:
            with self.assertRaises(BridgeUnavailable):
                cli.call_ls_rpc('SendUserCascadeMessage', {'cascade_id': CID})
            self.assertEqual(verify.call_count, 2)
            self.assertEqual(opened.call_count, 1)

    def test_native_endpoint_rejects_wrong_source_or_changed_identity(self):
        image = '/official/language_server'
        identity = {'pid': 123, 'uid': 1, 'image': image, 'birth': 123}
        args = ['--app_data_dir=antigravity-ide', '--csrf_token='+'a'*32]
        with mock.patch.object(Path, 'home', return_value=self.home), \
                mock.patch.object(native, '_candidates', return_value=[(123, args)]):
            with self.assertRaises(ValueError):
                native.endpoint('app', self.home)
        with mock.patch.object(native, '_identity', return_value={**identity, 'birth': 124}), \
                mock.patch.object(native, '_listener') as listener:
            with self.assertRaises(ValueError):
                native.verify_endpoint({'identity': identity, 'address': 'http://127.0.0.1:12345'})
            listener.assert_not_called()

    def test_uploaded_images_and_files_remain_native_path_references(self):
        from bridge.clients.uploads import DesktopUploads
        uploads = DesktopUploads(self.directory)
        img_file = Path(self.temp.name) / 'photo.png'
        img_file.write_bytes(b'\x89PNG\r\n\x1a\n')
        rows = [{'id': 'image', 'image': 'image/png', 'localPath': str(img_file), 'name': 'photo.png'},
                {'id': 'file', 'image': None, 'localPath': '/tmp/report.txt', 'name': 'report.txt'}]
        with mock.patch.object(uploads.store, 'resolve', return_value=rows):
            images, files = uploads.resolve('antigravity', CID, ['image', 'file'], native_files=True)
        self.assertEqual(len(images), 1)
        self.assertTrue(images[0]['url'].startswith('data:image/png;base64,'))
        self.assertEqual(images[0]['name'], 'photo.png')
        self.assertEqual(Antigravity._prompt({'text': 'inspect', 'resolvedImages': images, 'resolvedFiles': files}),
                         'inspect\n\n@/tmp/report.txt')
        self.assertNotEqual(uploads.scope('claude', CID), uploads.scope('antigravity', CID))

    def test_hook_injection_requires_verified_session_and_native_idle(self):
        server = HookIPCServer(self.directory, session_resolver=lambda payload: 'scoped' if payload.get('verified') else None)
        self.addCleanup(server.close)
        queue = server.enqueue_follow_up('scoped', 'queued')
        server.enqueue_follow_up('scoped', 'steer', mode='steer')
        self.assertEqual(server.dispatch_hook_event('post_invocation', {}), {})
        self.assertEqual(len(server.get_queued_items('scoped')), 2)
        result = server.dispatch_hook_event('post_invocation', {'verified': True})
        self.assertEqual(result['injectSteps'], [{'userMessage': 'steer'}])
        self.assertEqual(server.get_queued_items('scoped')[0]['id'], queue['id'])
        self.assertEqual(server.dispatch_hook_event('post_invocation', {'verified': True}), {})
        self.assertEqual(server.dispatch_hook_event('stop', {'verified': True, 'terminationReason': 'model_stop'}), {})
        self.assertEqual(len(server.get_queued_items('scoped')), 1)
        result = server.dispatch_hook_event('stop', {'verified': True, 'terminationReason': 'model_stop', 'fullyIdle': True})
        self.assertEqual(result['decision'], 'continue')
        self.assertEqual(server.get_queued_items('scoped'), [])
        self.assertEqual(server.dispatch_hook_event('stop', {'verified': True, 'terminationReason': 'model_stop', 'fullyIdle': True}), {})

    def test_hook_commands_support_frozen_gateway_and_stay_isolated(self):
        from bridge.clients.antigravity.setup import build_hooks_manifest
        info = ensure_plugin(self.directory, self.home)
        self.assertFalse((self.home/'.gemini/config/hooks.json').exists())
        self.assertTrue(inspect_plugin(self.directory, self.home)['enabled'])
        self.assertFalse(disable_plugin(self.directory, self.home)['enabled'])
        with mock.patch('bridge.clients.antigravity.setup.sys.frozen', True, create=True):
            manifest = build_hooks_manifest(self.directory, python_executable='/Gateway App/gateway')
            command = manifest['codex-mobile-bridge']['SessionStart'][0]['command']
            self.assertIn('antigravity-hook', command)
            self.assertNotIn('hook_client.py', command)

    def test_manager_unknown_create_receipt_does_not_replay(self):
        _create_surface_db(self.root, [self.row])
        settings = self.directory/'desktop-sessions/settings.json'
        settings.parent.mkdir(parents=True)
        settings.write_text(json.dumps({'antigravityHome': str(self.home), 'enabled': {'antigravity': True}}))
        manager = DesktopSessions(self.directory)
        self.addCleanup(manager.close)
        adapter = manager.adapters['antigravity']
        project = Path(self.temp.name)/'project'; project.mkdir()
        with mock.patch.object(adapter.cli, 'available', return_value=True), \
                mock.patch.object(adapter.cli, 'user_status', return_value={}), \
                mock.patch.object(adapter.cli, 'start_cascade', side_effect=BridgeUnavailable('binding unknown')) as start:
            request = {'id': str(uuid.uuid4()), 'projectKey': 'app:'+str(project), 'firstMessage': 'first'}
            with mock.patch.object(adapter.store, 'discover_projects', return_value=[{'key': request['projectKey'], 'cwd': str(project), 'surface': 'app'}]):
                first = manager.call('antigravity', 'create', body=request)
                second = manager.call('antigravity', 'create', body=request)
            self.assertEqual(first['status'], 'unknown')
            self.assertEqual(first, second)
            self.assertEqual(start.call_count, 1)

    def test_notifications_relay_and_public_icon_use_shared_boundaries(self):
        from bridge.api.assets import STATIC
        from bridge.features.notifications.providers import desktop_provider
        from bridge.features.notifications.push import payload
        from relay.protocol import validate
        self.assertIn('/client-icons/antigravity.png', STATIC)
        self.assertEqual(desktop_provider('desktop:antigravity'), 'antigravity')
        event = {'host': 'desktop:antigravity', 'threadId': CID, 'kind': 'completion', 'sequence': 1}
        self.assertEqual(payload({'kind': 'apns', 'origin': 'https://gateway'}, event)['provider'], 'antigravity')
        for method, action in [('GET', 'list'), ('GET', 'detail'), ('GET', 'catalog'), ('POST', 'send'), ('POST', 'create'), ('POST', 'projects/browse'), ('POST', 'projects/register'), ('POST', 'projects/trust')]:
            validate(method, '/api/desktop-sessions/antigravity/'+action)
        with self.assertRaises(PermissionError):
            validate('POST', '/api/desktop-sessions/antigravity/install')
        with self.assertRaises(PermissionError):
            validate('GET', '/api/desktop-sessions/antigravity/projects/browse')

    def test_source_model_cache_and_settings_identity_stay_separate(self):
        _create_surface_db(self.root, [self.row])
        _create_surface_db(self.home/'.gemini/antigravity-ide', [self.row])
        settings = self.directory/'desktop-sessions/settings.json'
        settings.parent.mkdir(parents=True)
        settings.write_text(json.dumps({'antigravityHome': str(self.home), 'enabled': {'antigravity': True}}))
        manager = DesktopSessions(self.directory)
        self.addCleanup(manager.close)
        adapter = manager.adapters['antigravity']
        app, ide = gateway_id('app', CID), gateway_id('ide', CID)
        with mock.patch.object(adapter, 'account_scope', return_value='native-account'), \
                mock.patch.object(adapter.cli, 'available', return_value=True), \
                mock.patch.object(adapter.cli, 'catalog_models', side_effect=lambda **kw: {
                    'models': [{'id': kw['surface'], 'name': kw['surface'], 'nativeModel': 'MODEL_NATIVE_'+kw['surface'].upper()}], 'userStatus': {}, 'notice': ''}):
            app_models = manager._catalog_models('antigravity', app, {})
            ide_models = manager._catalog_models('antigravity', ide, {})
            self.assertNotEqual(app_models['cache']['identity'], ide_models['cache']['identity'])
            self.assertEqual(app_models['models'][0]['id'], 'app')
            self.assertEqual(ide_models['models'][0]['id'], 'ide')
            creation = manager._desktop_model_directory('antigravity', 'ide')
            self.assertEqual(creation['cache']['identity'], ide_models['cache']['identity'])
            with mock.patch.object(adapter, 'call', wraps=adapter.call) as call:
                with self.assertRaises(ValueError):
                    manager.call('antigravity', 'settings', ide, {'id': str(uuid.uuid4()),
                        'model': 'app', 'modelCatalogIdentity': app_models['cache']['identity']})
                call.assert_not_called()
            result = manager.call('antigravity', 'settings', ide, {'id': str(uuid.uuid4()),
                'model': 'ide', 'modelCatalogIdentity': ide_models['cache']['identity']})
            self.assertEqual(result['status'], 'accepted')

    def test_source_directory_reuses_native_mapping_and_retains_it_on_failure(self):
        settings = self.directory/'desktop-sessions/settings.json'
        settings.parent.mkdir(parents=True)
        settings.write_text(json.dumps({'antigravityHome': str(self.home), 'enabled': {'antigravity': True}}))
        manager = DesktopSessions(self.directory)
        self.addCleanup(manager.close)
        adapter = manager.adapters['antigravity']
        with mock.patch.object(adapter, 'account_scope', return_value='account-a') as identity, \
                mock.patch.object(adapter.cli, 'available', return_value=True), \
                mock.patch.object(adapter.cli, 'catalog_models', return_value={
                    'models': [{'id': 'full-high-id', 'nativeModel': 'MODEL_NATIVE'}],
                    'userStatus': {}, 'notice': ''}) as read:
            first = manager._desktop_model_directory('antigravity', 'app')
            self.assertEqual(adapter.cli._model('full-high-id', 'app'), 'MODEL_NATIVE')
            self.assertEqual(read.call_count, 1)
            read.side_effect = BridgeUnavailable('temporary catalog failure')
            failed = manager._desktop_model_directory('antigravity', 'app', refresh=True)
            self.assertEqual(failed['models'], first['models'])
            self.assertEqual(failed['cache']['updatedAt'], first['cache']['updatedAt'])
            self.assertEqual(failed['cache']['state'], 'stale')
            self.assertTrue(failed['capabilities']['manualModels'])
            with self.assertRaisesRegex(ValueError, 'MODEL_'):
                adapter.cli._model('unknown-display-model', 'app')
            identity.return_value = 'account-b'
            changed = manager._desktop_model_directory('antigravity', 'app')
            self.assertNotEqual(changed['cache']['identity'], first['cache']['identity'])
            self.assertEqual(changed['models'], [])
            self.assertEqual(changed['cache']['state'], 'unavailable')
            self.assertTrue(changed['capabilities']['manualModels'])

    def test_catalog_resolution_reads_at_most_one_live_directory(self):
        settings = self.directory/'desktop-sessions/settings.json'
        settings.parent.mkdir(parents=True)
        settings.write_text(json.dumps({'antigravityHome': str(self.home), 'enabled': {'antigravity': True}}))
        manager = DesktopSessions(self.directory)
        self.addCleanup(manager.close)
        adapter = manager.adapters['antigravity']
        legacy = {'models': [{'id': 'legacy-flat', 'name': 'Legacy'}]}
        existing = {'models': [{'id': 'existing', 'nativeModel': 'MODEL_EXISTING'}]}
        new_model = {'id': 'new-live', 'name': 'New', 'nativeModel': 'MODEL_NEW'}
        new = {'models': [new_model], 'userStatus': {}, 'notice': ''}
        no_match = {**new, 'models': existing['models']}
        flat = {'models': [{'id': 'm-high', 'nativeModel': 'MODEL_M_HIGH'}]}
        grouped = {**new, 'models': [{'id': 'm', 'name': 'M',
            'variants': {'high': {'id': 'm-high', 'nativeModel': 'MODEL_M_HIGH'}}}]}

        for name, cached, payload, model, effort, expected in (
                ('legacy and new model', legacy, new, 'new-live', None, ('MODEL_NEW', 'new-live', '', 'New')),
                ('legacy and still missing', legacy, no_match, 'new-live', None, None),
                ('legacy and refresh failure', legacy, BridgeUnavailable('refresh failed'), 'new-live', None, None),
                ('current schema and new model', existing, new, 'new-live', None, ('MODEL_NEW', 'new-live', '', 'New')),
                ('cold cache and missing model', None, no_match, 'new-live', None, None),
                ('old flat catalog and auto effort', flat, grouped, 'm-high', 'auto', ('MODEL_M_HIGH', 'm', 'high', 'M'))):
            with self.subTest(name=name), \
                    mock.patch.object(adapter, 'account_scope', return_value='account-a'), \
                    mock.patch.object(adapter.cli, 'available', side_effect=lambda surface: surface == 'app'), \
                    mock.patch.object(adapter.cli, 'catalog_models') as read:
                identity = manager._account_model_identity('antigravity', 'app')
                manager.model_store.clear()
                if cached is not None:
                    manager.model_store.write(identity, cached)
                before = manager.model_store.read(identity)
                if isinstance(payload, Exception):
                    read.side_effect = payload
                else:
                    read.return_value = payload
                if expected is not None:
                    self.assertEqual(adapter.cli.canonicalize_model_selection(model, effort), expected)
                else:
                    with self.assertRaisesRegex(ValueError, 'MODEL_'):
                        adapter.cli.canonicalize_model_selection(model, effort)
                read.assert_called_once_with(surface='app', refresh=cached is not None)
                after = manager.model_store.read(identity)
                if isinstance(payload, Exception):
                    self.assertEqual(after, before)
                else:
                    self.assertEqual(after[1]['models'], payload['models'])

    def test_automatic_catalog_refresh_checks_the_selected_surface(self):
        settings = self.directory/'desktop-sessions/settings.json'
        settings.parent.mkdir(parents=True)
        settings.write_text(json.dumps({'antigravityHome': str(self.home), 'enabled': {'antigravity': True}}))
        manager = DesktopSessions(self.directory)
        self.addCleanup(manager.close)
        adapter = manager.adapters['antigravity']
        legacy = {'models': [{'id': 'legacy-flat', 'name': 'Legacy'}]}
        with mock.patch.object(adapter, 'account_scope', return_value='account-a'), \
                mock.patch.object(adapter.cli, 'available', side_effect=lambda surface: surface == 'ide'), \
                mock.patch.object(adapter.cli, 'catalog_models', return_value={
                    'models': [{'id': 'ide', 'nativeModel': 'MODEL_IDE'}], 'userStatus': {}, 'notice': ''}) as read:
            for surface in ('app', 'ide'):
                manager.model_store.write(manager._account_model_identity('antigravity', surface), legacy)
            app = manager._desktop_model_directory('antigravity', 'app')
            self.assertFalse(app['capabilities']['models'])
            self.assertEqual(app['models'], legacy['models'])
            read.assert_not_called()
            ide = manager._desktop_model_directory('antigravity', 'ide')
            self.assertTrue(ide['capabilities']['models'])
            self.assertEqual(ide['models'], [{'id': 'ide', 'nativeModel': 'MODEL_IDE'}])
            read.assert_called_once_with(surface='ide', refresh=True)

    def test_cache_miss_cannot_refresh_after_source_account_changes(self):
        settings = self.directory/'desktop-sessions/settings.json'
        settings.parent.mkdir(parents=True)
        settings.write_text(json.dumps({'antigravityHome': str(self.home), 'enabled': {'antigravity': True}}))
        manager = DesktopSessions(self.directory)
        self.addCleanup(manager.close)
        adapter = manager.adapters['antigravity']
        with mock.patch.object(adapter, 'account_scope', side_effect=['account-a', 'account-a', 'account-b']) as account, \
                mock.patch.object(adapter.cli, 'available', return_value=True), \
                mock.patch.object(adapter.cli, 'catalog_models') as native:
            identity = manager._account_model_identity('antigravity', 'app')
            cached = {'models': [{'id': 'old', 'nativeModel': 'MODEL_OLD'}]}
            manager.model_store.write(identity, cached)
            before = manager.model_store.read(identity)
            with self.assertRaisesRegex(BridgeUnavailable, '账号或配置已变化'):
                adapter.cli.canonicalize_model_selection('new')
            self.assertEqual(manager.model_store.read(identity), before)
            native.assert_not_called()
            self.assertEqual(account.call_args_list, [mock.call('app')] * 3)

    def test_unknown_account_preserves_history_but_cannot_save_manual_models(self):
        _create_surface_db(self.root, [self.row])
        settings = self.directory/'desktop-sessions/settings.json'
        settings.parent.mkdir(parents=True)
        settings.write_text(json.dumps({'antigravityHome': str(self.home), 'enabled': {'antigravity': True}}))
        manager = DesktopSessions(self.directory)
        self.addCleanup(manager.close)
        adapter = manager.adapters['antigravity']
        sid = gateway_id('app', CID)
        with mock.patch.object(adapter.cli, 'available', return_value=True), \
                mock.patch.object(adapter.cli, 'user_status', side_effect=BridgeUnavailable('account offline')):
            detail = manager.call('antigravity', 'detail', sid, {})
            self.assertEqual(detail['session']['id'], sid)
            self.assertEqual(detail['modelCatalogIdentity'], '')
            with self.assertRaises(BridgeUnavailable):
                manager.call('antigravity', 'settings', sid, {'id': str(uuid.uuid4()), 'model': 'MODEL_EXPLICIT'})
            self.assertEqual(adapter._settings, {})
        with mock.patch.object(adapter.cli, 'catalog_models', return_value={'models': []}):
            adapter.cli.model_catalog = None
            for value in ('auto', '', 'unknown'):
                with self.assertRaises(ValueError):
                    adapter.cli._model(value, 'app')

    def test_manual_native_model_is_exact_for_start_and_send(self):
        self.home.mkdir(parents=True, exist_ok=True)
        cli = AntigravityCli(self.home, model_catalog=mock.Mock(side_effect=AssertionError('no guessed catalog')))
        identity = {'pid': 123}
        with mock.patch.object(cli, 'call_ls_rpc', side_effect=[
            ({'cascadeId': CID, 'projectEnvInfo': {'workspaceUris': [self.home.as_uri()]}}, identity), {},
        ]) as call:
            cid, expected_identity = cli.start_cascade(surface='ide', model='MODEL_EXPLICIT_525', cwd=str(self.home))
            self.assertEqual(cid, CID)
            self.assertEqual(call.call_args.args[1]['requested_model'], 'MODEL_EXPLICIT_525')
            cli.send_user_message(cid, 'fixture', model='MODEL_EXPLICIT_525', surface='ide',
                                  expected_identity=expected_identity)
            self.assertEqual(call.call_args.kwargs['expected_identity'], identity)
            self.assertEqual(call.call_args.args[1]['cascade_config']['planner_config']['requested_model'],
                             {'model': 'MODEL_EXPLICIT_525'})
            self.assertEqual(call.call_count, 2)

    def test_model_scope_requires_current_selected_source_account(self):
        adapter = self.adapter()
        with mock.patch.object(adapter.cli, 'user_status', side_effect=lambda surface, **kwargs: {'email': 'account-a'} if surface == 'app' else {}) as read:
            self.assertTrue(adapter.account_scope('app'))
            read.assert_called_once_with('app', refresh=True)
            with self.assertRaisesRegex(BridgeUnavailable, '登录'):
                adapter.account_scope('ide')

    def test_long_multibyte_hook_path_uses_token_authenticated_tcp(self):
        from bridge.clients.antigravity.hook_client import _send_and_recv
        from bridge.clients.antigravity.hook_ipc import _verify_peer_uid
        import socket
        short = tempfile.TemporaryDirectory(dir='/tmp' if os.name != 'nt' else None)
        self.addCleanup(short.cleanup)
        base = Path(short.name)
        count = max(1, (100 - len(os.fsencode(base/'hook.sock')) + 2) // 3)
        state = base/('中'*count)
        self.assertLess(len(str(state/'hook.sock')), 100)
        self.assertGreaterEqual(len(os.fsencode(state/'hook.sock')), 100)
        server = HookIPCServer(state, session_resolver=lambda payload: 'scoped')
        self.addCleanup(server.close)
        endpoint = json.loads(server.endpoint_file.read_text())
        self.assertEqual(endpoint['transport'], 'tcp')
        self.assertEqual(endpoint['host'], '127.0.0.1')
        result = _send_and_recv(endpoint, {'token': endpoint['token'], 'event': 'session_start', 'payload': {}}, 1)
        self.assertEqual(result, {})
        self.assertTrue(server.has_recent_heartbeat('scoped'))
        tcp = mock.Mock(family=socket.AF_INET)
        self.assertTrue(_verify_peer_uid(tcp))
        tcp.getsockopt.assert_not_called()

    def test_ask_question_options_custom_skip_cancel_send_guard_and_fallback(self):
        cid = 'aaaa1111-2222-4333-8444-555555555555'
        other_cid = 'bbbb1111-2222-4333-8444-666666666666'
        traj_id = 'traj-ask-01'
        _create_surface_db(self.root, [
            (cid, 'Ask Session', '', 1, '2026-11-08T02:00:00Z', '[]', 'CASCADE_RUN_STATUS_IDLE', 'CORTEX_TRAJECTORY_SOURCE_CONVERSATION', '', '', 0, 0, 0, ''),
            (other_cid, 'Other Session', '', 1, '2026-11-08T02:00:00Z', '[]', 'CASCADE_RUN_STATUS_IDLE', 'CORTEX_TRAJECTORY_SOURCE_CONVERSATION', '', '', 0, 0, 0, ''),
        ])
        _create_surface_db(self.home / '.gemini/antigravity-ide', [
            (cid, 'IDE Session', '', 1, '2026-11-08T02:00:00Z', '[]', 'CASCADE_RUN_STATUS_IDLE', 'CORTEX_TRAJECTORY_SOURCE_CONVERSATION', '', '', 0, 0, 0, ''),
        ])
        adapter = Antigravity(self.directory, home=self.home)
        self.addCleanup(adapter.close)

        ask_step = {
            'type': 'CORTEX_STEP_TYPE_ASK_USER_QUESTION',
            'status': 'CORTEX_STEP_STATUS_WAITING',
            'askQuestion': {
                'questions': [
                    {
                        'question': 'Deploy target?',
                        'isMultiSelect': False,
                        'options': [{'id': '1', 'text': 'Staging'}, {'id': '2', 'text': 'Production'}],
                    },
                    {
                        'question': 'Select checks',
                        'isMultiSelect': True,
                        'options': [{'id': 'opt-unit', 'text': 'Unit tests'}, {'id': 'opt-e2e', 'text': 'E2E tests'}],
                    },
                ],
            },
        }
        rpc_calls = []
        state = {
            'trajectories': {
                cid: {
                    'trajectoryId': traj_id,
                    'status': 'CASCADE_RUN_STATUS_WAITING_FOR_USER',
                    'waitingSteps': [{'stepIndex': 3, 'step': {**ask_step, 'requestedInteraction': {'askQuestion': ask_step['askQuestion']}}}],
                }
            },
            'traj_steps': {cid: [{}, {}, {}, ask_step]},
        }

        def fake_rpc(method, body=None, *, surface='app', expected_identity=None):
            rpc_calls.append((surface, method, body, expected_identity))
            if method == 'GetUserStatus':
                return {'userStatus': {'email': 'dev@example.com'}} if surface == 'app' else {}
            if method == 'RetrieveUserQuotaSummary':
                return {}
            if method == 'GetAllCascadeTrajectories':
                return {'trajectorySummaries': state['trajectories'] if surface == 'app' else {}}
            if method == 'GetCascadeTrajectory':
                return {'trajectory': {'steps': state['traj_steps'].get((body or {}).get('cascadeId'), [])}}
            if method == 'GetCascadeTrajectoryGeneratorMetadata':
                return {}
            if method == 'HandleCascadeUserInteraction':
                return {}
            raise AssertionError(f'Unexpected RPC: {method}')

        sid = gateway_id('app', cid)
        other_sid = gateway_id('app', other_cid)
        ide_sid = gateway_id('ide', cid)
        req_id = f'agy-wait:app:{cid}:{traj_id}:3'

        with mock.patch.object(adapter.cli, 'available', return_value=True), \
                mock.patch.object(adapter.cli, 'source_identity', return_value='source-app'), \
                mock.patch.object(adapter.cli, 'call_ls_rpc', side_effect=fake_rpc):
            listing = adapter.call('list')
            sess = next(s for s in listing['sessions'] if s['id'] == sid)
            self.assertEqual(sess['status'], 'active')
            self.assertEqual(len(sess['requests']), 1)

            detail = adapter.call('detail', sid)
            req = detail['requests'][0]
            self.assertEqual(req['id'], req_id)
            self.assertTrue(req['needsInput'])
            self.assertTrue(req['canCancel'])
            self.assertEqual(req['cancelLabel'], '取消')
            self.assertTrue(req['exclusiveWriteIn'])
            self.assertTrue(all(q['canSkip'] for q in req['input']['questions']))

            with self.assertRaises(BridgeUnavailable):
                adapter.call('send', sid, {'text': 'cannot bypass waiting question'})

            with self.assertRaises(ValueError):
                adapter.call('respond', other_sid, {'requestId': req_id, 'decision': 'decline'})
            with self.assertRaises(ValueError):
                adapter.call('respond', ide_sid, {'requestId': req_id, 'decision': 'decline'})

            adapter.call('respond', sid, {
                'requestId': req_id,
                'decision': 'accept',
                'answers': {
                    '0': {'answers': ['Staging', 'Canary cluster']},
                    '1': {'answers': ['Unit tests', 'extra lint']},
                },
            })
            _, last_method, last_body, last_ident = rpc_calls[-1]
            self.assertEqual(last_method, 'HandleCascadeUserInteraction')
            self.assertEqual(last_ident, 'source-app')
            ask_resp = last_body['interaction']['askQuestion']
            self.assertFalse(ask_resp['cancelled'])
            self.assertEqual(ask_resp['responses'][0]['writeInResponse'], 'Canary cluster')
            self.assertNotIn('selectedOptionIds', ask_resp['responses'][0])
            self.assertEqual(ask_resp['responses'][1]['selectedOptionIds'], ['opt-unit'])
            self.assertEqual(ask_resp['responses'][1]['writeInResponse'], 'extra lint')

            adapter.call('respond', sid, {
                'requestId': req_id,
                'decision': 'accept',
                'answers': {'0': {'answers': ['Production']}, '1': {'answers': [], 'skipped': True}},
            })
            resps = rpc_calls[-1][2]['interaction']['askQuestion']['responses']
            self.assertEqual(resps[0]['selectedOptionIds'], ['2'])
            self.assertTrue(resps[1]['skipped'])

            adapter.call('respond', sid, {'requestId': req_id, 'decision': 'decline'})
            self.assertEqual(rpc_calls[-1][2]['interaction']['askQuestion'], {'cancelled': True})

            with adapter.cli._lock:
                adapter.cli._waiting_cache.clear()
                adapter.cli._trajectories_cache.clear()
            state['trajectories'] = {}
            with self.assertRaisesRegex(ValueError, '已过期'):
                adapter.call('respond', sid, {
                    'requestId': req_id,
                    'decision': 'accept',
                    'answers': {'0': {'answers': ['Staging']}, '1': {'answers': ['Unit tests']}},
                })
            self.assertEqual(rpc_calls[-1][1], 'GetAllCascadeTrajectories')

        with mock.patch.object(adapter.cli, 'available', return_value=True), \
                mock.patch.object(adapter.cli, 'call_ls_rpc', side_effect=BridgeUnavailable('transient')):
            degraded = adapter.call('detail', sid)
            self.assertEqual(degraded['requests'], [])

    def test_subagent_and_sibling_waiting_interactions(self):
        parent_cid = 'cccc1111-2222-4333-8444-555555555555'
        sub_cid = 'dddd1111-2222-4333-8444-666666666666'
        _create_surface_db(self.root, [
            (parent_cid, 'Parent Conversation', '', 1, '2026-11-08T02:00:00Z', '[]', 'CASCADE_RUN_STATUS_IDLE', 'CORTEX_TRAJECTORY_SOURCE_CONVERSATION', '', '', 0, 0, 0, ''),
        ])
        adapter = Antigravity(self.directory, home=self.home)
        self.addCleanup(adapter.close)

        rpc_calls = []
        waiting_steps = [
            {
                'stepIndex': 1,
                'step': {
                    'type': 'CORTEX_STEP_TYPE_RUN_COMMAND',
                    'status': 'CORTEX_STEP_STATUS_WAITING',
                    'requestedInteraction': {'runCommand': {}},
                    'runCommand': {'proposedCommandLine': 'pytest -q', 'cwd': '/tmp'},
                },
            },
            {
                'stepIndex': 2,
                'step': {
                    'type': 'CORTEX_STEP_TYPE_CODE_ACTION',
                    'status': 'CORTEX_STEP_STATUS_WAITING',
                    'requestedInteraction': {'filePermission': {'absolutePathUri': 'file:///tmp/secret.txt', 'blockReason': 'Outside workspace'}},
                },
            },
            {
                'stepIndex': 3,
                'step': {
                    'type': 'CORTEX_STEP_TYPE_MCP_TOOL',
                    'status': 'CORTEX_STEP_STATUS_WAITING',
                    'requestedInteraction': {
                        'elicitation': {
                            'serverName': 'linear',
                            'message': 'Provide filters',
                            'requestedSchemaJson': json.dumps({
                                'type': 'object',
                                'required': ['count'],
                                'properties': {
                                    'count': {'type': 'integer', 'title': 'Count'},
                                    'enabled': {'type': 'boolean', 'title': 'Enabled'},
                                },
                            }),
                        }
                    },
                },
            },
        ]

        def fake_rpc(method, body=None, *, surface='app', expected_identity=None):
            rpc_calls.append((surface, method, body, expected_identity))
            if method == 'GetUserStatus':
                return {'userStatus': {'email': 'dev@example.com'}} if surface == 'app' else {}
            if method == 'RetrieveUserQuotaSummary':
                return {}
            if method == 'GetAllCascadeTrajectories':
                return {
                    'trajectorySummaries': {
                        parent_cid: {'trajectoryId': 'traj-parent', 'waitingSteps': waiting_steps},
                        sub_cid: {
                            'trajectoryId': 'traj-sub',
                            'status': 'CASCADE_RUN_STATUS_WAITING_FOR_USER',
                            'trajectoryMetadata': {'rootConversationId': parent_cid, 'parentConversationId': parent_cid},
                            'waitingSteps': [{'stepIndex': 5, 'step': {
                                'type': 'CORTEX_STEP_TYPE_ASK_USER_QUESTION',
                                'status': 'CORTEX_STEP_STATUS_WAITING',
                                'requestedInteraction': {'askQuestion': {'questions': [{'question': 'Proceed?', 'options': [{'id': 'y', 'text': 'Yes'}]}]}},
                            }}],
                        },
                    }
                }
            if method == 'GetCascadeTrajectoryGeneratorMetadata':
                return {}
            if method == 'HandleCascadeUserInteraction':
                return {}
            raise AssertionError(f'Unexpected RPC: {method}')

        parent_sid = gateway_id('app', parent_cid)
        with mock.patch.object(adapter.cli, 'available', return_value=True), \
                mock.patch.object(adapter.cli, 'source_identity', return_value='source-app'), \
                mock.patch.object(adapter.cli, 'call_ls_rpc', side_effect=fake_rpc):
            detail = adapter.call('detail', parent_sid)
            reqs = {r['id']: r for r in detail['requests']}
            sub_req = reqs[f'agy-wait:app:{sub_cid}:traj-sub:5']
            self.assertTrue(sub_req['tool'].startswith('子智能体 · '))

            adapter.call('respond', parent_sid, {'requestId': sub_req['id'], 'decision': 'accept', 'answers': {'0': {'answers': ['Yes']}}})
            self.assertEqual(rpc_calls[-1][2]['cascadeId'], sub_cid)

            adapter.call('respond', parent_sid, {'requestId': f'agy-wait:app:{parent_cid}:traj-parent:1', 'decision': 'accept'})
            self.assertEqual(rpc_calls[-1][2]['interaction']['runCommand'], {'confirm': True, 'proposedCommandLine': 'pytest -q', 'submittedCommandLine': 'pytest -q'})

            adapter.call('respond', parent_sid, {'requestId': f'agy-wait:app:{parent_cid}:traj-parent:2', 'decision': 'accept_conversation'})
            self.assertEqual(rpc_calls[-1][2]['interaction']['filePermission']['scope'], 'PERMISSION_SCOPE_CONVERSATION')

            adapter.call('respond', parent_sid, {'requestId': f'agy-wait:app:{parent_cid}:traj-parent:3', 'decision': 'accept', 'answers': {'count': {'answers': ['5']}, 'enabled': {'answers': ['true']}}})
            self.assertEqual(json.loads(rpc_calls[-1][2]['interaction']['elicitation']['contentJson']), {'count': 5, 'enabled': True})

        server = HookIPCServer(self.directory, session_resolver=lambda _: parent_sid)
        self.addCleanup(server.close)
        server.set_permission_mode(parent_sid, 'mobile-ask')
        t = threading.Thread(target=lambda: server.dispatch_hook_event('pre_tool_use', {'toolCall': {'name': 'run_command', 'args': {'CommandLine': 'echo hi'}}}), daemon=True)
        t.start()
        deadline = time.monotonic() + 2.0
        while not server.pending_approvals_for(parent_sid) and time.monotonic() < deadline:
            time.sleep(0.01)
        pending = server.pending_approvals_for(parent_sid)
        self.assertEqual(len(pending), 1)
        self.assertEqual(pending[0]['tool'], 'run_command')
        self.assertEqual(pending[0]['decisions'][0]['id'], 'accept')
        server.resolve_approval(parent_sid, pending[0]['id'], 'decline')
        t.join(timeout=2.0)

    def test_catalog_filters_disabled_exposes_real_quota_and_context_usage(self):
        adapter = self.adapter()
        status = {
            'userTier': {'name': 'Google AI Pro'},
            'planStatus': {'availablePromptCredits': 120, 'availableFlowCredits': 45},
            'cascadeModelConfigData': {
                'clientModelConfigs': [
                    {'modelId': 'm-good', 'label': 'Good', 'modelOrAlias': {'model': 'GOOD_ENUM'},
                     'quotaInfo': {'remainingFraction': 1.0, 'resetTime': '2026-11-14T12:30:00Z'}},
                    {'modelId': 'm-low', 'label': 'Low', 'modelOrAlias': {'model': 'LOW_ENUM'},
                     'quotaInfo': {'remainingFraction': 0.15, 'resetTime': '2026-11-14T12:30:00Z'}},
                    {'modelId': 'm-empty', 'label': 'Empty', 'modelOrAlias': {'model': 'EMPTY_ENUM'},
                     'quotaInfo': {'remainingFraction': 0.0, 'resetTime': '2026-11-14T12:30:00Z'}},
                    {'modelId': 'm-dis-flag', 'label': 'Flag', 'disabled': True, 'modelOrAlias': {'model': 'FLAG_ENUM'}},
                    {'modelId': 'm-unavail', 'label': 'Unavail', 'tagTitle': 'Unavailable', 'modelOrAlias': {'model': 'UNAV_ENUM'}},
                    {'modelId': 'm-legacy-disabled', 'label': 'Legacy', 'modelOrAlias': {'model': 'LEG_ENUM'}},
                ]
            },
        }
        with mock.patch.object(adapter.cli, 'available', return_value=True), \
                mock.patch.object(adapter.cli, 'user_status', return_value=status):
            catalog = adapter.cli.catalog_models(surface='app')
            self.assertEqual([m['id'] for m in catalog['models']], ['m-good', 'm-low', 'm-empty'])
            self.assertNotIn('usage', catalog)
            by_id = {m['id']: m for m in catalog['models']}
            self.assertEqual(by_id['m-good']['quotaTag'], '剩余 100%')
            self.assertEqual(by_id['m-good']['quotaStatus'], 'good')
            self.assertNotIn('resetNote', by_id['m-good'])
            self.assertEqual(by_id['m-low']['quotaTag'], '剩余 15.0%')
            self.assertEqual(by_id['m-low']['quotaStatus'], 'warning')
            self.assertEqual(by_id['m-low']['resetNote'], adapter.cli._format_reset_note('2026-11-14T12:30:00Z'))
            self.assertEqual(by_id['m-empty']['quotaTag'], '已用尽')
            self.assertEqual(by_id['m-empty']['quotaStatus'], 'exhausted')
            summary = catalog['usageSummary']
            self.assertEqual(summary['tier'], 'Google AI Pro')
            self.assertEqual(len(summary['items']), 3)
            self.assertEqual(summary['credits'], '可用 Prompt 点数: 120 · Flow 点数: 45')
            account = adapter.call('account', body={'surface': 'app'})
            self.assertEqual(account['usageSummary'], summary)
            for blocked in ('m-dis-flag', 'm-unavail', 'm-legacy-disabled'):
                with self.assertRaises(ValueError):
                    adapter.cli._model(blocked, 'app')

        bare_status = {'cascadeModelConfigData': {'clientModelConfigs': [
            {'modelId': 'm-plain', 'label': 'Plain', 'modelOrAlias': {'model': 'PLAIN_ENUM'}}]}}
        with mock.patch.object(adapter.cli, 'user_status', return_value=bare_status):
            bare = adapter.cli.catalog_models(surface='app')
            self.assertNotIn('usageSummary', bare)
            self.assertEqual(bare['notice'], '')

        _write_transcript(self.root, CID, [
            {'step_index': 0, 'type': 'USER_INPUT', 'content': 'hi', 'created_at': '2026-11-14T00:00:00Z'},
            {'step_index': 1, 'type': 'PLANNER_RESPONSE', 'content': 'done',
             'input_tokens': 50, 'cache_read_tokens': 100, 'cache_write_tokens': 25, 'output_tokens': 12,
             'created_at': '2026-11-14T00:00:01Z'},
        ])
        with mock.patch.object(adapter.cli, 'available', return_value=False):
            detail = adapter.call('detail', gateway_id('app', CID))
        ctx = detail['session']['contextUsage']
        self.assertEqual(ctx['usedTokens'], 150)
        self.assertIsNone(ctx['contextWindow'])
        self.assertEqual(ctx['outputTokens'], 12)
        self.assertEqual(ctx['cache'], {'inputTokens': 50, 'cacheReadTokens': 100, 'cacheWriteTokens': 25})

    def test_model_normalization_rewound_hydration_and_read_image_safety(self):
        adapter = self.adapter()
        self.assertEqual(
            format_tool_call({'name': 'write_to_file', 'args': {'TargetFile': '/tmp/a.py', 'CodeContent': 'print(1)'}}),
            '写入文件：/tmp/a.py\nprint(1)',
        )
        session_dir = self.root / 'brain' / CID
        session_dir.mkdir(parents=True, exist_ok=True)
        img_bytes = b'\x89PNG\r\n\x1a\n\x00\x00\x00\rIHDR\x00\x00\x00\x01\x00\x00\x00\x01\x08\x06\x00\x00\x00\x1f\x15\xc4\x89'
        old_img = session_dir / 'old.png'
        new_img = session_dir / 'new.png'
        full_img = session_dir / 'full.png'
        old_img.write_bytes(img_bytes + b'old')
        new_img.write_bytes(img_bytes + b'new')
        full_img.write_bytes(img_bytes + b'full')
        sym_leaf = session_dir / 'sym.png'
        sym_leaf.symlink_to(new_img)
        real_sub = session_dir / 'real_sub'
        real_sub.mkdir()
        (real_sub / 'target.png').write_bytes(img_bytes)
        sym_dir = session_dir / 'sym_dir'
        sym_dir.symlink_to(real_sub)

        compact = [
            {'step_index': 0, 'type': 'USER_INPUT', 'content': 'go', 'created_at': '2026-11-14T00:00:00Z'},
            {'step_index': 1, 'type': 'PLANNER_RESPONSE', 'status': 'FAILED', 'error': {'message': 'quota hit'},
             'tool_calls': [{'id': 'c1', 'name': 'run_command', 'args': {'CommandLine': 'shot'}}],
             'created_at': '2026-11-14T00:00:01Z'},
            {'step_index': 2, 'type': 'TOOL_RESPONSE', 'status': 'DONE', 'content': 'old short',
             'truncated_fields': ['content'], 'media': [{'mime_type': 'image/png', 'uri': str(old_img)}],
             'created_at': '2026-11-14T00:00:02Z'},
            # Rewind back to step 2
            {'step_index': 2, 'type': 'TOOL_RESPONSE', 'status': 'DONE', 'content': 'new short',
             'truncated_fields': ['content'], 'media': [{'mime_type': 'image/png', 'uri': str(new_img)}],
             'created_at': '2026-11-14T00:00:03Z'},
            {'step_index': 3, 'type': 'TOOL_RESPONSE', 'status': 'FAILED', 'error_message': 'tool err',
             'truncated_fields': ['media'], 'created_at': '2026-11-14T00:00:04Z'},
            {'step_index': 4, 'type': 'ERROR_MESSAGE', 'error': 'fatal step', 'created_at': '2026-11-14T00:00:05Z'},
            {'step_index': 5, 'type': 'CHECKPOINT', 'content': 'saved snapshot', 'created_at': '2026-11-14T00:00:06Z'},
            {'step_index': 6, 'type': 'USER_INPUT', 'content': 'symlink checks', 'created_at': '2026-11-14T00:00:07Z',
             'media': [
                 {'mime_type': 'image/png', 'uri': str(sym_leaf)},
                 {'mime_type': 'image/png', 'uri': str(sym_dir / 'target.png')},
                 {'mime_type': 'image/png', 'uri': str(session_dir / 'real_sub' / '..' / 'new.png')},
             ]},
        ]
        full = [
            compact[0],
            compact[1],
            {**compact[2], 'content': 'Old hydrated content'},
            {**compact[3], 'content': 'New hydrated content'},
            {**compact[4], 'media': [{'mime_type': 'image/png', 'uri': str(full_img)}]},
            compact[5],
            compact[6],
            compact[7],
        ]
        _write_transcript(self.root, CID, compact, full)
        page = adapter.store.read_transcript_page(self.root, CID, limit=40)
        texts = [m['text'] for m in page['messages']]
        self.assertIn('quota hit', texts)
        self.assertTrue(any('New hydrated content' in t for t in texts))
        self.assertFalse(any('Old hydrated content' in t for t in texts))
        self.assertIn('fatal step', texts)
        self.assertIn('saved snapshot', texts)
        self.assertTrue(any(m.get('attachments') and m['attachments'][0].get('type') == 'image' for m in page['messages']))
        self.assertTrue(any('tool err' in t for t in texts))

        self.assertEqual(base64.b64decode(adapter.store.read_image(self.root, CID, {'stepIndex': 2, 'mediaIndex': 0})['data']), img_bytes + b'new')
        self.assertEqual(base64.b64decode(adapter.store.read_image(self.root, CID, {'stepIndex': 3, 'mediaIndex': 0})['data']), img_bytes + b'full')
        for media_idx in (0, 1, 2):
            with self.assertRaises(ValueError):
                adapter.store.read_image(self.root, CID, {'stepIndex': 6, 'mediaIndex': media_idx})

    def test_task_read_only_boundary_and_hook_queue_reliability(self):
        from relay.protocol import validate as validate_relay
        with self.assertRaises(PermissionError):
            validate_relay('POST', f'/api/desktop-sessions/antigravity/eval?sessionId={gateway_id("app", CID)}', 10)
        self.assertTrue(re.fullmatch(PRE_TOOL_MATCHER, 'call_mcp_tool'))
        self.assertTrue(re.fullmatch(PRE_TOOL_MATCHER, 'send_command_input'))
        self.assertTrue(re.fullmatch(PRE_TOOL_MATCHER, 'browser_click'))
        self.assertTrue(re.fullmatch(PRE_TOOL_MATCHER, 'computer_act'))
        self.assertTrue(re.fullmatch(PRE_TOOL_MATCHER, 'script_run'))

        child_run = '22222222-3333-4444-8555-666666666666'
        child_done = '33333333-4444-4555-8666-777777777777'
        unrelated = '44444444-5555-4666-8777-888888888888'
        self.root.mkdir(parents=True, exist_ok=True)
        (self.root / 'conversation_summaries.db').unlink(missing_ok=True)
        _create_surface_db(self.root, [
            self.row,
            (child_run, 'Child Running', '', 1, '2026-11-14T00:00:01Z', '[]', 'CASCADE_RUN_STATUS_RUNNING',
             'CORTEX_TRAJECTORY_SOURCE_CONVERSATION', '', CID, 1, 1, 0, 'Worker'),
            (child_done, 'Child Done', '', 1, '2026-11-14T00:00:00Z', '[]', 'CASCADE_RUN_STATUS_IDLE',
             'CORTEX_TRAJECTORY_SOURCE_CONVERSATION', '', CID, 1, 0, 0, 'Worker'),
            (unrelated, 'Unrelated', '', 1, '2026-11-14T00:00:01Z', '[]', 'CASCADE_RUN_STATUS_RUNNING',
             'CORTEX_TRAJECTORY_SOURCE_CONVERSATION', '', '', 0, 1, 0, 'Other'),
        ])
        adapter = Antigravity(self.directory, home=self.home)
        self.addCleanup(adapter.close)
        tasks = adapter.store.list_tasks(self.root, CID)
        self.assertEqual([(t['id'], t['cancellable']) for t in tasks], [(child_run, False), (child_done, False)])
        sid = gateway_id('app', CID)
        with mock.patch.object(adapter.cli, 'available', return_value=True), \
                mock.patch.object(adapter.cli, 'source_identity', return_value='source'), \
                mock.patch.object(adapter.cli, 'stop') as stop_mock, \
                mock.patch.object(adapter.cli, 'call_ls_rpc', side_effect=lambda method, *args, **kwargs: (
                    {'trajectorySummaries': {child_run: {
                        'status': 'CASCADE_RUN_STATUS_RUNNING', 'trajectoryMetadata': {'parentCascadeId': CID},
                    }}} if method == 'GetAllCascadeTrajectories' else {}
                )) as rpc_mock:
            with self.assertRaises(ValueError):
                adapter.call('stop-task', sid, {'taskId': unrelated})
            with self.assertRaises(ValueError):
                adapter.call('stop-task', sid, {'taskId': child_done})
            adapter.hooks = mock.MagicMock()
            adapter.hooks.permission_mode.return_value = 'desktop'
            result = adapter.call('stop-task', sid, {'taskId': child_run})
            self.assertEqual(result, {'status': 'accepted'})
            stop_mock.assert_not_called()
            adapter.hooks.request_stop.assert_called_once_with(gateway_id('app', child_run))
            self.assertEqual(
                [call.args[0] for call in rpc_mock.call_args_list if call.args[0] != 'GetAllCascadeTrajectories'],
                ['CancelCascadeInvocation', 'ForceStopCascadeTree'],
            )

        resolved_count = 0
        def resolve_once(payload):
            nonlocal resolved_count
            resolved_count += 1
            return 'scoped-cid' if payload.get('verified') else None

        server = HookIPCServer(self.directory, session_resolver=resolve_once)
        self.addCleanup(server.close)
        q_steer = server.enqueue_follow_up('scoped-cid', 'steer 1', mode='steer')
        q_queue = server.enqueue_follow_up('scoped-cid', 'queue 2', mode='queue')
        client_sock, server_sock = socket.socketpair()
        self.addCleanup(client_sock.close)
        _write_frame(client_sock, {'token': server.token, 'event': 'post_invocation', 'payload': {'verified': True}})
        client_sock.shutdown(socket.SHUT_WR)
        with mock.patch('bridge.clients.antigravity.hook_ipc._write_frame', side_effect=OSError('broken pipe')):
            server._handle_client(server_sock)
        self.assertEqual(resolved_count, 1)
        restored = server.get_queued_items('scoped-cid')
        self.assertEqual([item['id'] for item in restored], [q_queue['id']])
        reloaded = json.loads(server.queues_file.read_text(encoding='utf-8'))
        self.assertEqual([item['id'] for item in reloaded['scoped-cid']], [q_queue['id']])

    def _sample_slash_commands(self):
        return [
            {'id': 'goal', 'name': 'goal', 'title': 'goal', 'description': 'Run goal',
             'category': 'system', 'type': 'SLASH_COMMAND_TYPE_SYSTEM',
             'info': {'name': 'goal', 'type': 'SLASH_COMMAND_TYPE_SYSTEM'}},
            {'id': 'compact', 'name': 'compact', 'title': 'compact', 'description': 'Compact conversation',
             'category': 'system', 'type': 'SLASH_COMMAND_TYPE_SYSTEM',
             'info': {'name': 'compact', 'type': 'SLASH_COMMAND_TYPE_SYSTEM'}},
            {'id': 'plan', 'name': 'plan', 'title': 'plan', 'description': 'Plan carefully',
             'category': 'system', 'type': 'SLASH_COMMAND_TYPE_SYSTEM',
             'info': {'name': 'plan', 'type': 'SLASH_COMMAND_TYPE_SYSTEM'}},
            {'id': 'boost', 'name': 'boost', 'title': 'boost', 'description': 'Invoke Boost',
             'category': 'system', 'type': 'SLASH_COMMAND_TYPE_SYSTEM',
             'info': {'name': 'boost', 'type': 'SLASH_COMMAND_TYPE_SYSTEM'}},
            {'id': 'teamwork', 'name': 'teamwork', 'title': 'teamwork', 'description': 'Invoke Team',
             'category': 'system', 'type': 'SLASH_COMMAND_TYPE_SYSTEM',
             'info': {'name': 'teamwork', 'type': 'SLASH_COMMAND_TYPE_SYSTEM'}},
            {'id': 'gdrive', 'name': 'gdrive', 'title': 'gdrive', 'description': 'Drive skill',
             'category': 'skill', 'type': 'SLASH_COMMAND_TYPE_SKILL',
             'info': {'name': 'gdrive', 'type': 'SLASH_COMMAND_TYPE_SKILL'}},
            {'id': 'generative_ui', 'name': 'generative_ui', 'title': 'generative_ui', 'description': 'Render widgets',
             'category': 'skill', 'type': 'SLASH_COMMAND_TYPE_SKILL',
             'info': {'name': 'generative_ui', 'type': 'SLASH_COMMAND_TYPE_SKILL'}},
            {'id': 'deploy-flow', 'name': 'deploy-flow', 'title': 'deploy-flow', 'description': 'Deploy workflow',
             'category': 'workflow', 'type': 'SLASH_COMMAND_TYPE_WORKFLOW',
             'info': {'name': 'deploy-flow', 'type': 'SLASH_COMMAND_TYPE_WORKFLOW'}},
        ]

    def test_local_review_actions_never_become_native_prompts(self):
        for name in ('undo', 'rewind', 'fork', 'artifacts'):
            for field in ('text', 'firstMessage'):
                with self.subTest(name=name, field=field), self.assertRaisesRegex(ValueError, '指令'):
                    Antigravity._prompt({field: f'  /{name} extra  '})
        self.assertEqual(Antigravity._prompt({'text': '/undo-install'}), '/undo-install')
        self.assertEqual(Antigravity._prompt({'text': 'explain /fork'}), 'explain /fork')

    def test_cli_slash_commands_rpc_payload_and_normalization(self):
        cli = AntigravityCli(self.home)
        project = (self.directory / 'proj').resolve()
        project.mkdir(parents=True, exist_ok=True)
        calls = []

        def fake_rpc(method, payload=None, *, surface='app'):
            calls.append((method, payload, surface))
            if method == 'GetUserStatus':
                return {'userStatus': {'cascadeModelConfigData': {
                    'defaultOverrideModelConfig': {'modelOrAlias': {'model': 'MODEL_PLACEHOLDER_DEF'}},
                    'clientModelConfigs': [
                        {'modelId': 'm-live', 'modelOrAlias': {'model': 'MODEL_PLACEHOLDER_LIVE'}},
                    ],
                }}}
            if method == 'GetSlashCommands':
                return {'commands': [
                    {'info': {'name': 'boost', 'type': 'SLASH_COMMAND_TYPE_SYSTEM', 'icon': 'bolt'},
                     'title': 'boost', 'description': 'Invoke Boost'},
                    {'info': {'name': 'generative_ui', 'type': 'SLASH_COMMAND_TYPE_SKILL'},
                     'title': 'generative_ui', 'description': 'HTML widgets'},
                    {'info': {'name': 'boost', 'type': 'SLASH_COMMAND_TYPE_SYSTEM'},
                     'title': 'duplicate', 'description': 'Ignore dup'},
                    {'info': {'name': 'custom-wf', 'type': 'SLASH_COMMAND_TYPE_WORKFLOW'},
                     'title': 'custom-wf', 'description': 'User workflow'},
                    {'info': {'name': '文档:核对', 'type': 'SLASH_COMMAND_TYPE_WORKFLOW'}},
                    {'info': {'name': 'blocked', 'disabled': True}},
                    {'info': {'name': 'disabled'}, 'enabled': False},
                    {'info': {'name': 'path/to/file'}},
                    {'info': {'name': 'ambiguous name'}},
                ]}
            return {'ok': True}

        with mock.patch.object(cli, 'call_ls_rpc', side_effect=fake_rpc):
            cmds = cli.slash_commands(surface='app', conversation_id=CID, model='auto', cwd=str(project))
            self.assertEqual([c['id'] for c in cmds], ['boost', 'generative_ui', 'custom-wf', '文档:核对'])
            self.assertEqual([c['category'] for c in cmds], ['system', 'skill', 'workflow', 'workflow'])
            slash_call = [p for m, p, _ in calls if m == 'GetSlashCommands'][-1]
            self.assertEqual(slash_call, {
                'enablePersonal': True,
                'cascadeId': CID,
                'workspaceUris': [project.as_uri()],
                'cascadeConfig': {'plannerConfig': {'requestedModel': {'model': 'MODEL_PLACEHOLDER_DEF'}}},
            })

            cli.slash_commands(surface='ide', model='m-live')
            ide_call = [p for m, p, s in calls if m == 'GetSlashCommands' and s == 'ide'][-1]
            self.assertEqual(ide_call['cascadeConfig'], {'plannerConfig': {'requestedModel': {'model': 'MODEL_PLACEHOLDER_LIVE'}}})

            items = [{'item': {'slashCommand': {'info': cmds[0]['info']}}}, {'text': ' fix bugs'}]
            cli.send_user_message(CID, '/boost fix bugs', model='m-live', surface='app', items=items)
            send_call = [p for m, p, _ in calls if m == 'SendUserCascadeMessage'][-1]
            self.assertEqual(send_call['items'], items)
            self.assertEqual(send_call['cascade_config']['planner_config']['requested_model'], {'model': 'MODEL_PLACEHOLDER_LIVE'})

    def test_adapter_live_slash_commands_catalog_skills_compact_and_modes(self):
        adapter = self.adapter()
        sid = gateway_id('app', CID)
        cmds = self._sample_slash_commands()
        project = (self.directory / 'proj').resolve()
        project.mkdir(parents=True, exist_ok=True)
        with mock.patch.object(adapter.cli, 'available', return_value=True), \
                mock.patch.object(adapter.cli, 'waiting_state_by_cid', return_value=({}, set())), \
                mock.patch.object(adapter.cli, 'user_status', return_value={}), \
                mock.patch.object(adapter.cli, 'slash_commands', return_value=cmds) as slash_mock, \
                mock.patch.object(adapter.cli, 'catalog_models', return_value={'models': [{'id': 'm1', 'name': 'M1', 'nativeModel': 'MODEL_M1'}], 'userStatus': {}, 'notice': ''}), \
                mock.patch.object(adapter.cli, 'send_user_message') as send_mock, \
                mock.patch.object(adapter.cli, 'start_cascade', return_value=(CID, None)):
            detail = adapter.call('detail', sid)
            for cap in ('skills', 'multiSkills', 'slashCommands', 'compact', 'plan', 'goal'):
                self.assertTrue(detail['capabilities'][cap], cap)

            models_cat = adapter.call('catalog', sid, {'section': 'models'})
            self.assertEqual(models_cat['skills'], [])
            slash_mock.assert_not_called()

            cmd_cat = adapter.call('catalog', sid, {'section': 'commands'})
            self.assertEqual([c['id'] for c in cmd_cat['commands']], [c['id'] for c in cmds])
            self.assertEqual([s['id'] for s in cmd_cat['skills']], ['gdrive', 'generative_ui'])

            all_cat = adapter.call('catalog', sid, {'section': 'all'})
            self.assertEqual([s['id'] for s in all_cat['skills']], ['gdrive', 'generative_ui'])
            self.assertEqual([c['id'] for c in all_cat['commands']], [c['id'] for c in cmds])

            # Gracefully degrade catalog if GetSlashCommands fails
            with mock.patch.object(adapter.cli, 'slash_commands', side_effect=BridgeUnavailable('ls down')):
                degraded = adapter.call('catalog', sid, {'section': 'commands'})
                self.assertEqual(degraded['commands'], [])
                self.assertEqual(degraded['skills'], [])
                self.assertIn('pluginError', degraded)

            with mock.patch.object(adapter.cli, 'slash_commands', return_value=[{
                'id': '文档:核对', 'name': '文档:核对', 'category': 'workflow',
                'info': {'name': '文档:核对', 'type': 'SLASH_COMMAND_TYPE_WORKFLOW'},
            }]):
                adapter.call('send', sid, {'text': '/文档:核对 > reference\n\n参数',
                                           'nativeCommand': {'id': '文档:核对', 'category': 'workflow'}})
                parts = send_mock.call_args.kwargs['items']
                self.assertEqual(parts[0]['item']['slashCommand']['info']['name'], '文档:核对')
                self.assertEqual(parts[1], {'text': ' > reference\n\n参数'})
                send_mock.reset_mock()
            # Leading slash command + create + skills + path pass-through
            adapter.call('send', sid, {'text': '/boost refactor auth'})
            self.assertEqual(send_mock.call_args.kwargs['items'], [
                {'item': {'slashCommand': {'info': {'name': 'boost', 'type': 'SLASH_COMMAND_TYPE_SYSTEM'}}}},
                {'text': ' refactor auth'},
            ])

            send_mock.reset_mock()
            adapter.call('send', sid, {'text': '/generative_ui chart'})
            self.assertEqual(send_mock.call_args.kwargs['items'], [
                {'item': {'slashCommand': {'info': {'name': 'generative_ui', 'type': 'SLASH_COMMAND_TYPE_SKILL'}}}},
                {'text': ' chart'},
            ])

            send_mock.reset_mock()
            adapter.call('send', sid, {'text': '/compact'})
            self.assertEqual(send_mock.call_args.kwargs['items'], [
                {'item': {'slashCommand': {'info': {'name': 'compact', 'type': 'SLASH_COMMAND_TYPE_SYSTEM'}}}},
            ])

            send_mock.reset_mock()
            adapter.call('send', sid, {'text': 'check files', 'plugins': ['gdrive', 'generative_ui']})
            self.assertEqual(send_mock.call_args.kwargs['items'], [
                {'item': {'slashCommand': {'info': {'name': 'gdrive', 'type': 'SLASH_COMMAND_TYPE_SKILL'}}}},
                {'item': {'slashCommand': {'info': {'name': 'generative_ui', 'type': 'SLASH_COMMAND_TYPE_SKILL'}}}},
                {'text': ' check files'},
            ])

            with self.assertRaises(ValueError):
                adapter.call('send', sid, {'text': 'bad', 'plugins': ['missing-skill']})

            send_mock.reset_mock()
            adapter.call('send', sid, {'text': '/Users/me/app.py'})
            self.assertNotIn('items', send_mock.call_args.kwargs)

            send_mock.reset_mock()
            adapter.call('send', sid, {'text': '/unknown-custom arg'})
            self.assertNotIn('items', send_mock.call_args.kwargs)

            # A selected workflow cannot silently become a plain prompt or a same-name skill.
            send_mock.reset_mock()
            expected = {'id': 'deploy-flow', 'category': 'workflow'}
            for prompt in ('/unknown-custom arg', '/gdrive arg', 'quoted text'):
                with self.assertRaisesRegex(BridgeUnavailable, '指令'):
                    adapter.call('send', sid, {'text': prompt, 'nativeCommand': expected})
            with self.assertRaisesRegex(BridgeUnavailable, '指令'):
                adapter.call('send', sid, {'text': '/deploy-flow arg', 'nativeCommand': {**expected, 'category': 'skill'}})
            with mock.patch.object(adapter.cli, 'slash_commands', return_value=[]):
                with self.assertRaisesRegex(BridgeUnavailable, '指令'):
                    adapter.call('send', sid, {'text': '/deploy-flow arg', 'nativeCommand': expected})
            send_mock.assert_not_called()
            adapter.call('send', sid, {'text': '/deploy-flow arg', 'nativeCommand': expected})
            self.assertEqual(send_mock.call_args.kwargs['items'][0]['item']['slashCommand']['info'],
                             {'name': 'deploy-flow', 'type': 'SLASH_COMMAND_TYPE_WORKFLOW'})

            send_mock.reset_mock()
            adapter.call('create', None, {'firstMessage': '/teamwork audit repo', 'directoryProject': {'surface': 'app', 'cwd': str(project)}})
            self.assertEqual(send_mock.call_args.kwargs['items'], [
                {'item': {'slashCommand': {'info': {'name': 'teamwork', 'type': 'SLASH_COMMAND_TYPE_SYSTEM'}}}},
                {'text': ' audit repo'},
            ])

            # Compact, settings + work-mode + goal
            send_mock.reset_mock()
            self.assertEqual(adapter.call('compact', sid, {'id': str(uuid.uuid4())})['status'], 'accepted')
            self.assertEqual(send_mock.call_args.kwargs['items'], [
                {'item': {'slashCommand': {'info': {'name': 'compact', 'type': 'SLASH_COMMAND_TYPE_SYSTEM'}}}},
            ])

            adapter.call('work-mode', sid, {'mode': 'plan'})
            adapter.call('settings', sid, {'model': 'm1'})
            self.assertEqual(adapter._settings[sid], {'workMode': 'plan', 'model': 'm1'})
            send_mock.reset_mock()
            adapter.call('send', sid, {'text': 'design api'})
            self.assertEqual(send_mock.call_args.kwargs['items'], [
                {'item': {'slashCommand': {'info': {'name': 'plan', 'type': 'SLASH_COMMAND_TYPE_SYSTEM'}}}},
                {'text': ' design api'},
            ])
            send_mock.reset_mock()
            adapter.call('send', sid, {'text': '/boost bypass plan'})
            self.assertEqual(send_mock.call_args.kwargs['items'][0]['item']['slashCommand']['info']['name'], 'boost')
            adapter.call('work-mode', sid, {'mode': 'default'})
            self.assertEqual(adapter._settings[sid], {'model': 'm1'})

            send_mock.reset_mock()
            self.assertEqual(adapter.call('goal', sid, {'operation': 'set', 'objective': 'ship v2'})['status'], 'accepted')
            self.assertEqual(send_mock.call_args.kwargs['items'], [
                {'item': {'slashCommand': {'info': {'name': 'goal', 'type': 'SLASH_COMMAND_TYPE_SYSTEM'}}}},
                {'text': ' ship v2'},
            ])

    def test_adapter_busy_queue_and_steer_strictly_reject_slash_commands_and_skills(self):
        adapter = self.adapter()
        sid = gateway_id('app', CID)
        cmds = self._sample_slash_commands()
        adapter.hooks = mock.MagicMock()
        adapter.hooks.permission_mode.return_value = 'desktop'
        adapter.hooks.has_pending_approvals.return_value = False
        adapter.hooks.has_recent_heartbeat.return_value = True
        adapter.hooks.enqueue_follow_up.return_value = {'id': 'q1'}
        with mock.patch.object(adapter.cli, 'available', return_value=True), \
                mock.patch.object(adapter.store, 'is_native_busy', return_value=True), \
                mock.patch.object(adapter, '_waiting_state', return_value=({}, {CID})), \
                mock.patch.object(adapter.cli, 'slash_commands', return_value=cmds):
            for bad_body in (
                {'text': '/boost now', 'mode': 'queue'},
                {'text': '/compact', 'mode': 'steer'},
                {'text': '/deploy-flow prod', 'mode': 'queue'},
                {'text': '/gone arg', 'mode': 'queue', 'nativeCommand': {'id': 'gone', 'category': 'workflow'}},
                {'text': 'use skill', 'mode': 'queue', 'plugins': ['gdrive']},
                {'text': 'plan', 'mode': 'steer', 'workMode': 'plan'},
            ):
                with self.assertRaises(BridgeUnavailable):
                    adapter.call('send', sid, bad_body)
            with self.assertRaises(BridgeUnavailable):
                adapter.call('compact', sid, {})
            adapter.hooks.enqueue_follow_up.assert_not_called()

            queued = adapter.call('send', sid, {'text': 'plain follow-up', 'mode': 'queue'})
            self.assertEqual(queued, {'status': 'queued', 'id': 'q1', 'delivery': 'hook-queue'})
            adapter.hooks.enqueue_follow_up.assert_called_once_with(sid, 'plain follow-up', mode='queue')

    def test_busy_follow_up_keeps_persisted_mode_and_unknown_command_semantics(self):
        adapter = self.adapter()
        sid = gateway_id('app', CID)
        adapter.hooks = mock.MagicMock()
        adapter.hooks.permission_mode.return_value = 'desktop'
        adapter.hooks.has_pending_approvals.return_value = False
        adapter.hooks.has_recent_heartbeat.return_value = True
        adapter.hooks.enqueue_follow_up.return_value = {'id': 'q1'}
        with mock.patch.object(adapter.cli, 'available', return_value=True), \
                mock.patch.object(adapter.store, 'is_native_busy', return_value=True), \
                mock.patch.object(adapter, '_waiting_state', return_value=({}, {CID})), \
                mock.patch.object(adapter.cli, 'slash_commands', side_effect=BridgeUnavailable('catalog unavailable')):
            for mode in ('queue', 'steer'):
                with self.subTest(mode=mode, case='unknown workflow'):
                    with self.assertRaises(BridgeUnavailable):
                        adapter.call('send', sid, {'text': '/deploy-flow prod', 'mode': mode})
                adapter._settings[sid] = {'workMode': 'plan'}
                with self.subTest(mode=mode, case='persisted plan'):
                    with self.assertRaises(BridgeUnavailable):
                        adapter.call('send', sid, {'text': 'design api', 'mode': mode})
                adapter._settings.pop(sid)
            adapter.hooks.enqueue_follow_up.assert_not_called()
            # A normal prompt or an absolute path needs no command catalog.
            for prompt in ('plain follow-up', '/usr/bin/python inspect.py'):
                self.assertEqual(adapter.call('send', sid, {'text': prompt, 'mode': 'queue'})['status'], 'queued')
            self.assertEqual(adapter.hooks.enqueue_follow_up.call_count, 2)

    def test_plan_mode_requires_current_native_command_before_saving(self):
        adapter = self.adapter()
        sid = gateway_id('app', CID)
        adapter._update_session_settings(sid, model='chosen-model')
        original = adapter.settings_file.read_bytes()
        with mock.patch.object(adapter.cli, 'available', return_value=True), \
                mock.patch.object(adapter, '_waiting_state', return_value=({}, set())), \
                mock.patch.object(adapter.cli, 'slash_commands', return_value=[]) as commands:
            with self.assertRaises(BridgeUnavailable):
                adapter.call('work-mode', sid, {'mode': 'plan'})
            self.assertEqual(adapter.settings_file.read_bytes(), original)
            self.assertEqual(adapter._settings[sid], {'model': 'chosen-model'})
            commands.return_value = self._sample_slash_commands()
            self.assertEqual(adapter.call('work-mode', sid, {'mode': 'plan'})['mode'], 'plan')
            self.assertEqual(commands.call_args.kwargs['model'], 'chosen-model')
            # Leaving a no-longer-available mode must not require that command.
            commands.side_effect = BridgeUnavailable('catalog unavailable')
            self.assertEqual(adapter.call('work-mode', sid, {'mode': 'default'})['mode'], 'default')
            self.assertEqual(adapter._settings[sid], {'model': 'chosen-model'})

    def test_desktop_sessions_routes_antigravity_compact_goal_and_work_mode(self):
        _create_surface_db(self.root, [self.row])
        settings = self.directory / 'desktop-sessions/settings.json'
        settings.parent.mkdir(parents=True, exist_ok=True)
        settings.write_text(json.dumps({'antigravityHome': str(self.home), 'enabled': {'antigravity': True}}))
        manager = DesktopSessions(self.directory)
        self.addCleanup(manager.close)
        adapter = manager.adapters['antigravity']
        sid = gateway_id('app', CID)
        cmds = self._sample_slash_commands()
        with mock.patch.object(adapter.cli, 'available', return_value=True), \
                mock.patch.object(adapter.cli, 'waiting_state_by_cid', return_value=({}, set())), \
                mock.patch.object(adapter.cli, 'slash_commands', return_value=cmds), \
                mock.patch.object(adapter.cli, 'user_status', return_value={}), \
                mock.patch.object(adapter, 'account_scope', return_value='scope-1'), \
                mock.patch.object(adapter.cli, 'catalog_models', return_value={'models': [], 'userStatus': {}, 'notice': ''}), \
                mock.patch.object(adapter.cli, 'send_user_message') as send_mock:
            compact_res = manager.call('antigravity', 'compact', sid, {'id': str(uuid.uuid4())})
            self.assertEqual(compact_res['status'], 'accepted')
            self.assertEqual(send_mock.call_args.kwargs['items'][0]['item']['slashCommand']['info']['name'], 'compact')

            send_mock.reset_mock()
            goal_res = manager.call('antigravity', 'send', sid, {'id': str(uuid.uuid4()), 'text': 'finish release', 'workMode': 'goal'})
            self.assertEqual(goal_res['status'], 'accepted')
            self.assertEqual(send_mock.call_args.kwargs['items'][0]['item']['slashCommand']['info']['name'], 'goal')

            send_mock.reset_mock()
            plan_res = manager.call('antigravity', 'send', sid, {'id': str(uuid.uuid4()), 'text': 'design schema', 'workMode': 'plan'})
            self.assertEqual(plan_res['status'], 'accepted')
            self.assertEqual(send_mock.call_args.kwargs['items'][0]['item']['slashCommand']['info']['name'], 'plan')

            # Reset back to default mode
            send_mock.reset_mock()
            def_res = manager.call('antigravity', 'send', sid, {'id': str(uuid.uuid4()), 'text': 'normal message', 'workMode': 'default'})
            self.assertEqual(def_res['status'], 'accepted')
            self.assertNotIn('items', send_mock.call_args.kwargs)

            cmd_catalog = manager.call('antigravity', 'catalog', sid, {'section': 'commands'})
            self.assertIn('teamwork', [row['id'] for row in cmd_catalog['commands']])
            self.assertEqual([row['id'] for row in cmd_catalog['skills']], ['gdrive', 'generative_ui'])
            self.assertTrue(cmd_catalog['capabilities']['slashCommands'])
            full_catalog = manager.call('antigravity', 'catalog', sid, {})
            self.assertIn('boost', [row['id'] for row in full_catalog['commands']])
            self.assertEqual([row['id'] for row in full_catalog['skills']], ['gdrive', 'generative_ui'])

    def test_stop_kills_background_tasks_forces_tree_and_clears_hook_heartbeat(self):
        adapter = self.adapter()
        self.addCleanup(adapter.close)
        sid = gateway_id('app', CID)
        rpc_calls = []

        def fake_rpc(method, payload=None, *, surface='app'):
            rpc_calls.append((surface, method, payload))
            if method == 'CancelCascadeInvocation' and payload.get('cascade_id') == CID:
                # Even if soft cancel raises (e.g., idle root with running descendant), ForceStopCascadeTree stops the tree.
                raise BridgeUnavailable('root invocation idle')
            if method == 'ForceStopCascadeTree':
                return {'stoppedConversationIds': [CID, 'child-1']}
            return {}

        adapter.ensure_plugin()
        adapter.hooks.set_permission_mode(sid, 'mobile-ask')
        transcript = self.root / 'brain' / CID / '.system_generated' / 'logs' / 'transcript.jsonl'
        transcript.parent.mkdir(parents=True, exist_ok=True)
        transcript.write_text('{"step_index":0,"type":"USER_INPUT","content":"hi"}\n', encoding='utf-8')
        # Also verify _hook_session resolves a new session present in brain/ before DB flush.
        unflushed_cid = '99999999-8888-4777-8666-555555555555'
        unflushed_log = self.root / 'brain' / unflushed_cid / '.system_generated' / 'logs' / 'transcript.jsonl'
        unflushed_log.parent.mkdir(parents=True, exist_ok=True)
        unflushed_log.write_text('{}\n', encoding='utf-8')
        self.assertEqual(
            adapter._hook_session({'conversationId': unflushed_cid, 'transcriptPath': str(unflushed_log)}),
            gateway_id('app', unflushed_cid),
        )

        tool = {'conversationId': CID, 'transcriptPath': str(transcript), 'toolCall': {'name': 'run_command', 'args': {}}}
        with mock.patch('bridge.clients.antigravity.hook_ipc.APPROVAL_TIMEOUT', 0.01):
            self.assertEqual(adapter.hooks.dispatch_hook_event('pre_tool_use', tool), {'decision': 'ask'})
        self.assertFalse(adapter.hooks.pending_approvals_for(sid))
        self.assertTrue(adapter.hooks.has_recent_heartbeat(sid))

        with mock.patch.object(adapter.cli, 'available', return_value=True), \
                mock.patch.object(adapter.cli, 'call_ls_rpc', side_effect=fake_rpc), \
                mock.patch.object(adapter.cli, 'waiting_state_by_cid', return_value=({}, set())):
            res = adapter.call('stop', sid)
            self.assertEqual(res, {'status': 'accepted'})
            self.assertEqual(adapter.hooks.dispatch_hook_event('pre_tool_use', tool)['decision'], 'deny')
            self.assertFalse(adapter.hooks.has_recent_heartbeat(sid))
            self.assertEqual(rpc_calls, [
                ('app', 'CancelCascadeInvocation', {'cascade_id': CID, 'kill_background_tasks': True}),
                ('app', 'ForceStopCascadeTree', {'conversationId': CID}),
            ])
            detail = adapter.call('detail', sid)
            self.assertEqual(detail['session']['status'], 'idle')
            term = adapter.hooks.dispatch_hook_event('post_invocation', {'conversationId': CID, 'transcriptPath': str(transcript)})
            self.assertEqual(term, {'terminationBehavior': 'terminate'})

            # Normal path where both CancelCascadeInvocation and ForceStopCascadeTree succeed
            rpc_calls.clear()
            with mock.patch.object(adapter.cli, 'call_ls_rpc', return_value={'stoppedConversationIds': [CID]}) as rpc_ok:
                stopped = adapter.cli.stop(CID, surface='ide')
                self.assertEqual(stopped['stoppedConversationIds'], [CID])
                self.assertEqual([c.args for c in rpc_ok.call_args_list], [
                    ('CancelCascadeInvocation', {'cascade_id': CID, 'kill_background_tasks': True}),
                    ('ForceStopCascadeTree', {'conversationId': CID}),
                ])

            # ForceStopCascadeTree 超时或失败时必须清理轨迹缓存，同时仍向上抛出 BridgeUnavailable
            adapter.cli._trajectories_cache['ide'] = (time.monotonic(), {}, {CID})
            adapter.cli._trajectories_cache['app'] = (time.monotonic(), {}, {CID})
            def fail_tree(method, payload=None, *, surface='app'):
                if method == 'ForceStopCascadeTree':
                    raise BridgeUnavailable('tree stop timed out')
                return {}
            with mock.patch.object(adapter.cli, 'call_ls_rpc', side_effect=fail_tree):
                with self.assertRaises(BridgeUnavailable):
                    adapter.cli.stop(CID, surface='ide')
            self.assertNotIn('ide', adapter.cli._trajectories_cache)
            self.assertIn('app', adapter.cli._trajectories_cache)

    def test_antigravity_groups_effort_variants_by_base_model_and_preserves_legacy_ids(self):
        _create_surface_db(self.root, [self.row])
        settings = self.directory / 'desktop-sessions/settings.json'
        settings.parent.mkdir(parents=True, exist_ok=True)
        settings.write_text(json.dumps({'antigravityHome': str(self.home), 'enabled': {'antigravity': True}}))
        manager = DesktopSessions(self.directory)
        self.addCleanup(manager.close)
        adapter = manager.adapters['antigravity']
        sid = gateway_id('app', CID)
        status = {
            'email': 'user@example.com',
            'userTier': {'name': 'Google AI Pro'},
            'planStatus': {'availablePromptCredits': 500, 'availableFlowCredits': 100},
            'cascadeModelConfigData': {
                'defaultOverrideModelConfig': {'modelOrAlias': {'model': 'MODEL_PLACEHOLDER_M418'}},
                'clientModelConfigs': [
                    {'modelId': 'gemini-4-argon-high', 'label': 'Gemini 4 Argon (High)',
                     'modelOrAlias': {'model': 'MODEL_PLACEHOLDER_M417'},
                     'quotaInfo': {'remainingFraction': 0.5, 'resetTime': '2026-11-21T05:35:17Z'}},
                    {'modelId': 'gemini-4-argon-medium', 'label': 'Gemini 4 Argon (Medium)',
                     'modelOrAlias': {'model': 'MODEL_PLACEHOLDER_M418'},
                     'quotaInfo': {'remainingFraction': 0.5, 'resetTime': '2026-11-21T05:35:17Z'}},
                    {'modelId': 'gemini-4-argon-low', 'label': 'Gemini 4 Argon (Low)',
                     'modelOrAlias': {'model': 'MODEL_PLACEHOLDER_M419'},
                     'quotaInfo': {'remainingFraction': 0.5, 'resetTime': '2026-11-21T05:35:17Z'}},
                    {'modelId': 'gemini-4-hydrogen-xhigh', 'label': 'Gemini 4 Hydrogen (XHigh)',
                     'modelOrAlias': {'model': 'MODEL_PLACEHOLDER_M528'},
                     'quotaInfo': {'remainingFraction': 0.8, 'resetTime': '2026-11-16T13:21:24Z'}},
                    {'modelId': 'gemini-4-hydrogen-low', 'label': 'Gemini 4 Hydrogen (Low)',
                     'modelOrAlias': {'model': 'MODEL_PLACEHOLDER_M527'},
                     'quotaInfo': {'remainingFraction': 0.8, 'resetTime': '2026-11-16T13:21:24Z'}},
                    {'modelId': 'gpt-oss-120b-medium', 'label': 'GPT-OSS 120B (Medium)',
                     'modelOrAlias': {'model': 'MODEL_OPENAI_GPT_OSS_120B_MEDIUM'},
                     'quotaInfo': {'remainingFraction': 1.0, 'resetTime': '2026-11-16T14:07:38Z'}},
                    {'modelId': 'gemini-4-carbon-disabled', 'label': 'Gemini 4 Carbon',
                     'disabled': True, 'modelOrAlias': {'model': 'MODEL_PLACEHOLDER_M670'}},
                ],
            },
        }
        rpc_calls = []

        def fake_rpc(method, payload=None, *, surface='app'):
            rpc_calls.append((method, payload, surface))
            if method == 'GetUserStatus':
                return {'userStatus': status}
            if method == 'GetAllCascadeTrajectories':
                return {'trajectorySummaries': {}}
            if method == 'StartCascade':
                return {'cascadeId': CID, 'projectEnvInfo': {'workspaceUris': [self.directory.resolve().as_uri()]}}
            return {}

        with mock.patch.object(adapter.cli, 'available', return_value=True), \
                mock.patch.object(adapter.cli, 'call_ls_rpc', side_effect=fake_rpc):
            cat = manager.call('antigravity', 'catalog', sid, {'section': 'models'})
            self.assertTrue(cat['capabilities']['effort'])
            self.assertFalse(cat['capabilities']['manualEffort'])
            self.assertEqual([m['id'] for m in cat['models']], ['gemini-4-argon', 'gemini-4-hydrogen', 'gpt-oss-120b'])
            self.assertEqual([m['name'] for m in cat['models']], ['Gemini 4 Argon', 'Gemini 4 Hydrogen', 'GPT-OSS 120B'])
            self.assertEqual(cat['models'][0]['efforts'], ['low', 'medium', 'high'])
            self.assertEqual(cat['models'][0]['defaultEffort'], 'medium')
            self.assertEqual(cat['models'][1]['efforts'], ['low', 'xhigh'])
            self.assertEqual([item['name'] for item in cat['usageSummary']['items']], ['Gemini 4 Argon', 'Gemini 4 Hydrogen', 'GPT-OSS 120B'])

            # Missing or unsupported effort is rejected cleanly as preflight blocked (not permanent unknown)
            with self.assertRaisesRegex(ValueError, '思考强度'):
                adapter.call('settings', sid, {'model': 'gemini-4-hydrogen'})
            bad_missing = manager.call('antigravity', 'settings', sid, {
                'id': str(uuid.uuid4()), 'model': 'gemini-4-hydrogen',
                'modelCatalogIdentity': cat['cache']['identity'],
            })
            self.assertEqual(bad_missing['status'], 'blocked')
            self.assertIn('思考强度', bad_missing['message'])
            bad_unsupported = manager.call('antigravity', 'settings', sid, {
                'id': str(uuid.uuid4()), 'model': 'gemini-4-hydrogen', 'effort': 'medium',
                'modelCatalogIdentity': cat['cache']['identity'],
            })
            self.assertEqual(bad_unsupported['status'], 'blocked')
            self.assertIn('不支持此思考强度', bad_unsupported['message'])

            # Grouped model + effort saves canonically & projects modelDisplayName
            saved = manager.call('antigravity', 'settings', sid, {
                'id': str(uuid.uuid4()), 'model': 'gemini-4-hydrogen', 'effort': 'xhigh',
                'modelCatalogIdentity': cat['cache']['identity'],
            })
            self.assertEqual(saved, {'status': 'accepted', 'model': 'gemini-4-hydrogen', 'effort': 'xhigh'})
            detail = manager.call('antigravity', 'detail', sid, {})
            self.assertEqual(detail['session']['model'], 'gemini-4-hydrogen')
            self.assertEqual(detail['session']['effort'], 'xhigh')
            self.assertEqual(detail['session']['modelDisplayName'], 'Gemini 4 Hydrogen')
            self.assertTrue(detail['capabilities']['effort'])

            # Antigravity management control also accepts effort
            mgmt = manager.control({
                'action': 'antigravity-management', 'operation': 'settings',
                'surface': 'app', 'sessionId': sid, 'id': str(uuid.uuid4()),
                'model': 'gemini-4-argon', 'effort': 'high',
                'modelCatalogIdentity': cat['cache']['identity'],
            })
            self.assertEqual(mgmt, {'status': 'accepted', 'model': 'gemini-4-argon', 'effort': 'high'})

            # Sending resolves grouped (base, effort) -> exact native enum on wire
            manager.call('antigravity', 'send', sid, {'id': str(uuid.uuid4()), 'text': 'hello grouped'})
            send_call = [p for m, p, _ in rpc_calls if m == 'SendUserCascadeMessage'][-1]
            self.assertEqual(send_call['cascade_config']['planner_config']['requested_model'], {'model': 'MODEL_PLACEHOLDER_M417'})

            # Creation with grouped model + effort resolves exact native enum on StartCascade & SendUserCascadeMessage
            project = (self.directory / 'proj').resolve()
            project.mkdir(exist_ok=True)
            with mock.patch.object(adapter.store, 'discover_projects', return_value=[{'key': f'app:{project}', 'surface': 'app', 'cwd': str(project), 'name': 'proj'}]):
                projects_res = manager.call('antigravity', 'projects')
                env_key = projects_res['environments'][0]['key']
                create_cat = manager.call('antigravity', 'create-models', body={'environment': env_key, 'projectKey': f'app:{project}'})
                self.assertTrue(create_cat['capabilities']['effort'])
                self.assertFalse(create_cat['capabilities']['manualEffort'])
                def create_rpc(method, payload=None, *, surface='app', expected_identity=None, return_identity=False):
                    if method == 'StartCascade':
                        return {'cascadeId': CID, 'projectEnvInfo': {'workspaceUris': [project.as_uri()]}}, {'pid': 123}
                    return fake_rpc(method, payload, surface=surface)

                with mock.patch.object(adapter.cli, 'call_ls_rpc', side_effect=create_rpc) as rpc_create:
                    created = manager.call('antigravity', 'create', body={
                        'id': str(uuid.uuid4()), 'projectKey': f'app:{project}', 'environment': env_key,
                        'firstMessage': 'hi grouped', 'model': 'gemini-4-hydrogen', 'effort': 'xhigh',
                        'modelCatalogIdentity': create_cat['cache']['identity'],
                    })
                    self.assertEqual(created['status'], 'accepted', created)
                    start_payload = [c.args[1] for c in rpc_create.call_args_list if c.args[0] == 'StartCascade'][-1]
                    self.assertEqual(start_payload['requested_model'], 'MODEL_PLACEHOLDER_M528')

            # Legacy flat modelId in persisted session-settings.json still projects cleanly & maps to native enum
            adapter._update_session_settings(sid, model='gemini-4-hydrogen-xhigh', effort='')
            adapter.cli._variant_cache.clear()
            adapter.cli._base_cache.clear()
            legacy_detail = manager.call('antigravity', 'detail', sid, {})
            self.assertEqual(legacy_detail['session']['model'], 'gemini-4-hydrogen')
            self.assertEqual(legacy_detail['session']['effort'], 'xhigh')
            self.assertEqual(legacy_detail['session']['modelDisplayName'], 'Gemini 4 Hydrogen')

    def test_resolve_session_uses_indexed_lookup_and_invalidates_stale_entries(self):
        adapter = self.adapter()
        sid = gateway_id('app', CID)
        listed = adapter.store.list_sessions()
        self.assertEqual([item['id'] for item in listed], [sid])

        # Subsequent resolve_session hits the O(1) index without rescanning all sessions.
        with mock.patch.object(adapter.store, 'list_sessions', side_effect=AssertionError('unexpected full list scan')):
            resolved = adapter.store.resolve_session(sid)
            self.assertIsNotNone(resolved)
            self.assertEqual(resolved['nativeId'], CID)
            self.assertEqual(resolved['title'], 'Task')

        # Cold brain session is indexed on first fallback lookup and later picks up DB rows.
        cold_cid = str(uuid.uuid4())
        cold_sid = gateway_id('app', cold_cid)
        _write_transcript(self.root, cold_cid, [{'step_index': 0, 'type': 'USER_INPUT', 'content': 'cold start'}])
        cold_resolved = adapter.store.resolve_session(cold_sid)
        self.assertIsNotNone(cold_resolved)
        self.assertFalse(cold_resolved['runtimeKnown'])
        with mock.patch.object(adapter.store, 'list_sessions', side_effect=AssertionError('unexpected full list scan')):
            self.assertEqual(adapter.store.resolve_session(cold_sid)['nativeId'], cold_cid)

        (self.root / 'conversation_summaries.db').unlink(missing_ok=True)
        _create_surface_db(self.root, [
            self.row,
            (cold_cid, 'Flushed Task', '', 1, '2026-11-08T03:00:00Z', '[]',
             'CASCADE_RUN_STATUS_IDLE', 'CORTEX_TRAJECTORY_SOURCE_CONVERSATION',
             '', '', 0, 0, 0, ''),
        ])
        with mock.patch.object(adapter.store, 'list_sessions', side_effect=AssertionError('unexpected full list scan')):
            flushed = adapter.store.resolve_session(cold_sid)
            self.assertTrue(flushed['runtimeKnown'])
            self.assertEqual(flushed['title'], 'Flushed Task')

        # Subagent rows are excluded from top-level indexed resolution, and deleted rows invalidate the cache.
        child_cid = str(uuid.uuid4())
        child_sid = gateway_id('app', child_cid)
        _write_transcript(self.root, child_cid, [{'step_index': 0, 'type': 'USER_INPUT', 'content': 'child history'}])
        adapter.store._remember_sids({child_sid: ('app', self.root, child_cid)})
        (self.root / 'conversation_summaries.db').unlink(missing_ok=True)
        _create_surface_db(self.root, [
            (child_cid, 'Child Task', '', 1, '2026-11-08T04:00:00Z', '[]',
             'CASCADE_RUN_STATUS_IDLE', 'CORTEX_TRAJECTORY_SOURCE_CONVERSATION',
             '', CID, 1, 0, 0, ''),
        ])
        self.assertIsNone(adapter.store.resolve_session(child_sid))
        self.assertIsNone(adapter.store.resolve_session(sid))
        self.assertNotIn(sid, adapter.store._sid_index)

    def test_residual_brain_history_does_not_resurrect_deleted_native_session(self):
        adapter = self.adapter()
        sid = gateway_id('app', CID)
        _write_transcript(self.root, CID, [{'step_index': 0, 'type': 'USER_INPUT', 'content': 'native history'}])
        self.assertTrue(adapter.store.resolve_session(sid)['runtimeKnown'])
        with closing(sqlite3.connect(self.root / 'conversation_summaries.db')) as db, db:
            db.execute('DELETE FROM conversation_summaries WHERE conversation_id = ?', (CID,))
        for _ in range(2):
            self.assertIsNone(adapter.store.resolve_session(sid))
        self.assertNotIn(sid, adapter.store._sid_index)

        # A newly created, never-flushed conversation remains readable.
        cold_cid = str(uuid.uuid4())
        _write_transcript(self.root, cold_cid, [{'step_index': 0, 'type': 'USER_INPUT', 'content': 'new history'}])
        cold_sid = gateway_id('app', cold_cid)
        self.assertFalse(adapter.store.resolve_session(cold_sid)['runtimeKnown'])

        # Native recreation of the same top-level ID clears the missing state.
        with closing(sqlite3.connect(self.root / 'conversation_summaries.db')) as db, db:
            db.execute('INSERT INTO conversation_summaries VALUES (' + ','.join('?' for _ in self.row) + ')', self.row)
        self.assertTrue(adapter.store.resolve_session(sid)['runtimeKnown'])

    def test_cold_brain_fallback_rejects_nested_row_without_prior_index(self):
        adapter = self.adapter()
        sid = gateway_id('app', CID)
        _write_transcript(self.root, CID, [{'step_index': 0, 'type': 'USER_INPUT', 'content': 'child history'}])
        with closing(sqlite3.connect(self.root / 'conversation_summaries.db')) as db, db:
            db.execute('UPDATE conversation_summaries SET nesting_depth = 1, parent_conversation_id = ?', ('parent',))
        self.assertIsNone(adapter.store.resolve_session(sid))

    def test_native_database_preflight_classifies_locked_and_unreadable_errors(self):
        from bridge.clients.errors import ResumePreflightBlocked
        adapter = self.adapter()
        sid = gateway_id('app', CID)
        with mock.patch.object(adapter.cli, 'available', return_value=True), \
                mock.patch.object(adapter.cli, 'source_identity', return_value={'pid': 123}), \
                mock.patch.object(adapter.cli, 'fork_conversation') as fork_rpc, \
                mock.patch.object(adapter.cli, 'send_user_message') as send_rpc:
            cases = [
                (sqlite3.OperationalError('database is locked'), '暂时不可读'),
                (sqlite3.OperationalError('no such column: status'), '检查会话数据库'),
                (sqlite3.OperationalError('unable to open database file'), '检查会话数据库'),
                (sqlite3.DatabaseError('file is not a database'), '检查会话数据库'),
            ]
            for error, message in cases:
                with self.subTest(error=str(error)), mock.patch.object(adapter.store, 'is_native_busy', side_effect=error):
                    for action, body in [('fork', {'messageId': '0'}), ('send', {'text': 'hello'})]:
                        with self.assertRaisesRegex(ResumePreflightBlocked, message):
                            adapter.call(action, sid, body)
            fork_rpc.assert_not_called()
            send_rpc.assert_not_called()

    def test_default_model_goal_and_compact_normalize_empty_model_and_preflight_blocks(self):
        from bridge.clients.errors import ResumePreflightBlocked
        _create_surface_db(self.root, [self.row])
        adapter = Antigravity(self.directory, home=self.home)
        self.addCleanup(adapter.close)
        sid = gateway_id('app', CID)
        sent_calls = []

        def fake_rpc(method, payload=None, *, surface='app', expected_identity=None):
            if method == 'GetAllCascadeTrajectories':
                return {'trajectorySummaries': {CID: {'status': 'CASCADE_RUN_STATUS_IDLE'}}}
            if method == 'GetUserStatus':
                return {'userStatus': {'cascadeModelConfigData': {'clientModelConfigs': []}}}
            if method == 'GetSlashCommands':
                return {'commands': [
                    {'info': {'name': 'goal', 'type': 'SLASH_COMMAND_TYPE_SYSTEM'}},
                    {'info': {'name': 'compact', 'type': 'SLASH_COMMAND_TYPE_SYSTEM'}},
                ]}
            if method == 'SendUserCascadeMessage':
                sent_calls.append(payload)
                return {}
            return {}

        with mock.patch.object(adapter.cli, 'available', return_value=True), \
                mock.patch.object(adapter.cli, 'call_ls_rpc', side_effect=fake_rpc):
            self.assertEqual(adapter.call('goal', sid, {'operation': 'set', 'objective': 'ship it'})['status'], 'accepted')
            self.assertEqual(adapter.call('compact', sid, {})['status'], 'accepted')
            self.assertEqual(len(sent_calls), 2)
            for payload in sent_calls:
                self.assertNotIn('cascade_config', payload)

            # Preflight errors raise ResumePreflightBlocked before any native mutation
            with self.assertRaises(ResumePreflightBlocked):
                adapter.call('goal', sid, {'operation': 'pause'})
            with self.assertRaises(ResumePreflightBlocked):
                adapter.call('work-mode', sid, {'mode': 'invalid'})
            with self.assertRaises(ResumePreflightBlocked):
                adapter.call('work-mode', sid, {'mode': 'plan'})

    def test_hook_session_resolves_alternate_paths_without_list_scan_and_enforces_containment(self):
        _create_surface_db(self.root, [self.row])
        adapter = Antigravity(self.directory, home=self.home)
        self.addCleanup(adapter.close)
        app_sid = gateway_id('app', CID)

        conv_dir = self.root / 'brain' / CID
        full_log = conv_dir / '.system_generated' / 'logs' / 'transcript_full.jsonl'
        artifact_dir = conv_dir / '.system_generated' / 'artifacts'
        pb_file = self.root / 'conversations' / f'{CID}.pb'
        full_log.parent.mkdir(parents=True, exist_ok=True)
        artifact_dir.mkdir(parents=True, exist_ok=True)
        pb_file.parent.mkdir(parents=True, exist_ok=True)
        full_log.write_text('{}\n', encoding='utf-8')
        pb_file.write_bytes(b'pb')

        with mock.patch.object(adapter.store, 'list_sessions', side_effect=AssertionError('must not scan 300 rows')):
            self.assertEqual(adapter._hook_session({'conversation_id': CID, 'transcript_path': str(full_log)}), app_sid)
            self.assertEqual(adapter._hook_session({'conversationId': CID, 'artifactDirectoryPath': str(artifact_dir)}), app_sid)
            self.assertEqual(adapter._hook_session({'conversationId': CID, 'transcriptPath': str(pb_file)}), app_sid)
            self.assertEqual(adapter._hook_session({'conversationId': CID, 'transcriptPath': ''}), app_sid)
            self.assertIsNone(
                adapter._hook_session({'conversationId': CID, 'transcriptPath': '/workspace/demo/.gemini/antigravity/transcript.jsonl'}),
            )
            self.assertIsNone(
                adapter._hook_session({'conversationId': CID, 'transcriptPath': '/workspace/demo/.gemini/antigravity-ide/transcript.jsonl'}),
            )
            # Foreign path with no surface match must not fall back to pathless resolution
            self.assertIsNone(
                adapter._hook_session({'conversationId': CID, 'transcriptPath': '/tmp/unrelated/transcript.jsonl'}),
            )
            # Symlink leaf inside brain/<cid> is rejected
            outside = Path(self.temp.name) / 'outside.jsonl'
            outside.write_text('{}\n', encoding='utf-8')
            sym_leaf = conv_dir / '.system_generated' / 'logs' / 'link.jsonl'
            sym_leaf.symlink_to(outside)
            self.assertIsNone(adapter._hook_session({'conversationId': CID, 'transcriptPath': str(sym_leaf)}))

        # Multi-surface ambiguity: add identical CID in ide surface
        ide_root = self.home / '.gemini' / 'antigravity-ide'
        _create_surface_db(ide_root, [self.row])
        ide_sid = gateway_id('ide', CID)
        self.assertIsNone(adapter._hook_session({'conversationId': CID, 'transcriptPath': ''}))
        self.assertIsNone(
            adapter._hook_session({'conversationId': CID, 'transcriptPath': '/workspace/demo/.gemini/antigravity-ide/transcript.jsonl'}),
        )

        # Unreadable other surface DB fails closed on pathless lookup
        with mock.patch.object(adapter.store, 'find_surfaces_for_cid', return_value=([{'key': 'app', 'root': self.root}], {'ide'})):
            self.assertIsNone(adapter._hook_session({'conversationId': CID, 'transcriptPath': ''}))

        # Symlinked brain/<cid> is rejected
        sym_cid = '88888888-7777-4666-8555-444444444444'
        sym_target = Path(self.temp.name) / 'outside-brain'
        sym_target.mkdir()
        (self.root / 'brain' / sym_cid).symlink_to(sym_target)
        self.assertIsNone(
            adapter._hook_session({'conversationId': sym_cid, 'transcriptPath': str(sym_target / 'transcript.jsonl')}),
        )

    def test_hook_queue_atomic_save_synthesized_id_queued_count_and_preflight_block(self):
        from bridge.clients.errors import ResumePreflightBlocked
        from bridge.clients.antigravity import hook_ipc
        _create_surface_db(self.root, [self.row])
        self.assertEqual(hook_ipc.HEARTBEAT_TTL, 300.0)
        settings = self.directory / 'desktop-sessions/settings.json'
        settings.parent.mkdir(parents=True, exist_ok=True)
        settings.write_text(json.dumps({'antigravityHome': str(self.home), 'enabled': {'antigravity': True}}))
        sid = gateway_id('app', CID)
        with mock.patch.object(HookIPCServer, '_start_server'):
            hooks = HookIPCServer(self.directory)
        self.addCleanup(hooks.close)
        hooks.enqueue_follow_up(sid, 'legacy entry')
        hooks._queues[sid].insert(0, 'corrupt-entry')
        hooks._queues[sid][1].pop('id', None)

        # Failed atomic save must not mutate in-memory queue
        with mock.patch.object(hooks, '_save_json', side_effect=OSError('disk full')):
            with self.assertRaises(OSError):
                hooks.update_queue_mode(sid, 'q-1', 'steer')
        self.assertEqual(hooks.get_queued_items(sid)[0]['mode'], 'queue')

        # Synthesized q-1 ID matches for both update and remove
        updated = hooks.update_queue_mode(sid, 'q-1', 'steer')
        self.assertEqual(updated['mode'], 'steer')
        removed = hooks.remove_queued_item(sid, 'q-1')
        self.assertEqual(removed['text'], 'legacy entry')
        self.assertEqual(hooks.get_queued_items(sid), [])

        hooks.enqueue_follow_up(sid, 'queued item 1', mode='queue')
        hooks.enqueue_follow_up(sid, 'steer item 2', mode='steer')
        with self.assertRaisesRegex(ValueError, 'Task\\(2条\\)'):
            hooks.assert_account_idle(session_label=lambda s: 'Task' if s == sid else '')

        manager = DesktopSessions(self.directory, gateway_running=True)
        self.addCleanup(manager.close)
        adapter = manager.adapters['antigravity']
        adapter.hooks = hooks
        with mock.patch.object(adapter.cli, 'available', return_value=False):
            listed = adapter.call('list')
            self.assertEqual(listed['sessions'][0]['queuedCount'], 2)
            detail = adapter.call('detail', sid)
            self.assertEqual(detail['session']['queuedCount'], 2)
            self.assertEqual(len(detail['queued']), 2)
            self.assertTrue(all({'id', 'text', 'mode', 'createdAt'} <= set(item) for item in detail['queued']))
        with self.assertRaises(ResumePreflightBlocked):
            adapter.call('queue-action', sid, {'operation': 'cancel', 'queueId': 'missing-id'})
        res = manager.call('antigravity', 'queue-action', sid, {'id': str(uuid.uuid4()), 'operation': 'cancel', 'queueId': 'missing-id'})
        self.assertEqual(res['status'], 'blocked')

    def test_account_scope_skips_unavailable_surfaces_and_refreshes_identity(self):
        adapter = self.adapter()
        with mock.patch.object(adapter.cli, 'available', side_effect=lambda s: s == 'app'), \
                mock.patch.object(adapter.cli, 'source_identity', return_value='proc-1'), \
                mock.patch.object(adapter.cli, 'call_ls_rpc', return_value={'userStatus': {'email': 'a@example.test'}}) as rpc:
            scope1 = adapter.account_scope()
            scope2 = adapter.account_scope()
            self.assertTrue(scope1)
            self.assertEqual(scope1, scope2)
            self.assertEqual(rpc.call_count, 2)
            adapter.cli._invalidate_trajectories_cache()
            self.assertFalse(adapter.cli._user_status_cache)
            adapter.account_scope()
            self.assertEqual(rpc.call_count, 3)

    def test_catalog_preserves_false_effort_capability_and_send_queue_respects_pending_approvals(self):
        from bridge.clients.errors import ResumePreflightBlocked
        from bridge.clients.antigravity import setup as agy_setup
        self.assertFalse(hasattr(agy_setup, 'discover_agy_binary'))

        adapter = self.adapter()
        sid = gateway_id('app', CID)
        with mock.patch.object(HookIPCServer, '_start_server'):
            adapter.hooks = HookIPCServer(self.directory / 'hooks')
        no_effort_models = {
            'models': [{'id': 'flat-1', 'name': 'Flat 1', 'efforts': [], 'supportsEffort': False, 'nativeModel': 'MODEL_FLAT'}],
            'userStatus': {'name': 'User'},
            'notice': '',
        }
        with mock.patch.object(adapter.cli, 'available', return_value=True), \
                mock.patch.object(adapter.cli, 'catalog_models', return_value=no_effort_models), \
                mock.patch.object(adapter.cli, 'slash_commands', return_value=[]):
            models_cat = adapter.call('catalog', sid, {'section': 'models'})
            full_cat = adapter.call('catalog', sid, {})
            self.assertFalse(models_cat['capabilities']['effort'])
            self.assertFalse(full_cat['capabilities']['effort'])

        # Pending approval with momentarily idle native_busy & empty active_cids must NOT bypass into SendUserCascadeMessage
        with mock.patch.object(adapter.cli, 'available', return_value=True), \
                mock.patch.object(adapter.store, 'is_native_busy', return_value=False), \
                mock.patch.object(adapter.cli, 'waiting_state_by_cid', return_value=({}, set())), \
                mock.patch.object(adapter.hooks, 'has_pending_approvals', return_value=True), \
                mock.patch.object(adapter.hooks, 'has_recent_heartbeat', return_value=False), \
                mock.patch.object(adapter.cli, 'send_user_message') as send_rpc:
            with self.assertRaises(ResumePreflightBlocked):
                adapter.call('send', sid, {'text': 'cannot bypass', 'mode': 'queue'})
            send_rpc.assert_not_called()

        # When heartbeat IS active while approval is pending, mode='queue' enqueues instead of direct SendUserCascadeMessage
        with mock.patch.object(adapter.cli, 'available', return_value=True), \
                mock.patch.object(adapter.store, 'is_native_busy', return_value=False), \
                mock.patch.object(adapter.cli, 'waiting_state_by_cid', return_value=({}, set())), \
                mock.patch.object(adapter.hooks, 'has_pending_approvals', return_value=True), \
                mock.patch.object(adapter.hooks, 'has_recent_heartbeat', return_value=True), \
                mock.patch.object(adapter.cli, 'send_user_message') as send_rpc:
            res = adapter.call('send', sid, {'text': 'queue safely', 'mode': 'queue'})
            self.assertEqual(res['status'], 'queued')
            send_rpc.assert_not_called()

    def test_invalidate_trajectories_cache_clears_all_caches_and_switch_account_calls_it(self):
        from bridge.clients.antigravity.account_switch import switch_account
        adapter = self.adapter()
        cli = adapter.cli
        cli._trajectories_cache['app'] = (1.0, {}, set())
        cli._annotations_cache['app'] = {CID: {'title': 'T'}}
        cli._context_window_cache[('app', CID)] = (1.0, 1, {'contextWindow': 1000}, True)
        cli._waiting_cache['agy-wait:app:1:t:0'] = {'surface': 'app'}
        cli._variant_cache['app'] = {'v': ('b', 'high', 'B')}
        cli._base_cache['app'] = {'b': {'name': 'B'}}
        cli._quota_cache['app'] = (('p', 'u'), 1.0, {'groups': []})
        cli._user_status_cache['app'] = ('p', 1.0, {'email': 'a@b'})

        cli._invalidate_trajectories_cache('app')
        for cache in (cli._trajectories_cache, cli._annotations_cache, cli._context_window_cache,
                      cli._waiting_cache, cli._variant_cache, cli._base_cache, cli._quota_cache, cli._user_status_cache):
            self.assertEqual(cache, {})

        # Verify switch_account invalidates caches after restore
        cli._user_status_cache['app'] = ('p', 1.0, {'email': 'old@b'})
        store = mock.Mock(lock=threading.RLock())
        store.restore.return_value = {'accounts': [], 'activeIds': [], 'message': 'ok'}
        with mock.patch('bridge.clients.antigravity.account_switch.native.prepare', return_value=None):
            switch_account(store, adapter, {}, 'saved')
        self.assertEqual(cli._user_status_cache, {})
