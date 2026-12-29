import asyncio
import json
import os
import tempfile
import time
import unittest
from pathlib import Path
from unittest.mock import AsyncMock, Mock, patch

from bridge.clients.claude.adapter import Claude
from bridge.clients.claude.model import gateway_id


def with_terminal(handler):
    """Answer the read-only terminal-receipt read without touching Desktop."""
    async def call(kind, method, *args, **kwargs):
        if method == 'mobileTerminal':
            return []
        return await handler(kind, method, *args, **kwargs)
    return call


def error_raiser(message):
    async def call(*args, **kwargs):
        raise AssertionError(message)
    return call


def write_transcript(path, count):
    with path.open('w', encoding='utf-8') as out:
        for index in range(count):
            out.write(json.dumps({
                'type': 'user' if index % 2 == 0 else 'assistant',
                'uuid': f'u{index}', 'sessionId': 'native-one',
                'message': {'role': 'user' if index % 2 == 0 else 'assistant',
                            'content': f'message {index}'},
            }) + '\n')


class ClaudeDesktopFastPath(unittest.IsolatedAsyncioTestCase):
    """Desktop 的 code 会话直接读 Claude Code 的 JSONL，不再等 Desktop 转写 RPC。"""

    def setUp(self):
        root = Path(__file__).resolve().parents[1] / '.tmp'
        root.mkdir(exist_ok=True)
        self.temporary = tempfile.TemporaryDirectory(dir=root)
        self.folder = Path(self.temporary.name)
        self.adapter = Claude(self.folder/'claude', auto_connect=False)
        self.native = 'local-native-one'
        self.sid = gateway_id('code', self.native)
        self.claude_root = self.folder/'claude-root'
        self.path = self.claude_root/'projects'/'project'/'transcript.jsonl'
        self.path.parent.mkdir(parents=True)
        write_transcript(self.path, 12)
        self.adapter.cli.profile_resolver = lambda: {
            'origin': 'fixture', 'directory': str(self.claude_root), 'binary': '/usr/bin/false'}
        self.adapter.desktop_records[self.native] = self.path
        self.adapter.index[self.sid] = {
            'id': self.sid, 'nativeId': self.native, 'backend': 'code', 'title': 'Fixture',
            'cwd': str(self.folder), 'status': 'idle', 'runtimeKnown': True,
            'archived': False, 'requests': [], 'updatedAt': 123.0}
        self.adapter.index_at = time.monotonic()

    def tearDown(self):
        self.temporary.cleanup()

    async def test_detail_and_older_pages_read_the_local_transcript(self):
        async def call(kind, method, *args):
            raise AssertionError('fast path must not ask Desktop for the transcript')

        self.adapter.desktop = Mock(capabilities={'code': ['mobileDetail', 'mobileHistory', 'mobileTerminal']},
                                    call=AsyncMock(side_effect=with_terminal(call)))
        first = await self.adapter.dispatch('detail', self.sid, {'historyLimit': 4})
        self.assertEqual([message['text'] for message in first['messages']],
                         [f'message {index}' for index in (8, 9, 10, 11)])
        self.assertTrue(first['history']['hasMore'])
        self.assertEqual(first['session']['status'], 'idle')
        older = await self.adapter.dispatch('detail', self.sid, {
            'historyLimit': 4, 'historyBefore': first['history']['before']})
        self.assertEqual([message['text'] for message in older['messages']],
                         [f'message {index}' for index in (4, 5, 6, 7)])
        self.assertTrue(older['history']['hasMore'])

    async def test_missing_record_falls_back_to_desktop(self):
        self.adapter.desktop_records.pop(self.native)
        self.adapter._desktop_transcript = lambda native: None
        calls = []

        async def call(kind, method, *args):
            calls.append((kind, method, args))
            return {'session': {'sessionId': self.native, 'cwd': str(self.folder), 'turnRunning': False},
                    'transcript': [{'type': 'user', 'uuid': 'u1',
                                    'message': {'role': 'user', 'content': 'from desktop'}}],
                    'history': {'before': None, 'hasMore': False}}

        self.adapter.desktop = Mock(capabilities={'code': ['mobileDetail', 'mobileHistory', 'mobileTerminal']},
                                    call=AsyncMock(side_effect=with_terminal(call)))
        result = await self.adapter.dispatch('detail', self.sid, {'historyLimit': 40})
        self.assertEqual(result['messages'][0]['text'], 'from desktop')
        self.assertEqual(calls[0][1], 'mobileDetail')

    async def test_foreign_cursor_falls_back_to_desktop(self):
        calls = []

        async def call(kind, method, *args):
            calls.append((kind, method, args))
            return {'session': {'sessionId': self.native, 'cwd': str(self.folder), 'turnRunning': False},
                    'transcript': [], 'history': {'before': None, 'hasMore': False}}

        self.adapter.desktop = Mock(capabilities={'code': ['mobileDetail', 'mobileHistory', 'mobileTerminal']},
                                    call=AsyncMock(side_effect=with_terminal(call)))
        cursor = 'claude.' + __import__('base64').urlsafe_b64encode(json.dumps(
            {'sid': self.sid, 'kind': 'code', 'uuid': 'legacy-desktop-uuid'}).encode()).decode().rstrip('=')
        await self.adapter.dispatch('detail', self.sid, {'historyLimit': 40, 'historyBefore': cursor})
        self.assertEqual(calls[0][1], 'mobileDetail')

    async def test_cached_desktop_usage_replaces_the_local_last_prompt_reading(self):
        self.adapter.context_cache[('code', self.native)] = {
            'updated_at': 123.0, 'usage': {'usedTokens': 900, 'contextWindow': 1000},
            'at': time.monotonic()}
        self.adapter.desktop = Mock(capabilities={'code': ['mobileDetail', 'mobileHistory', 'mobileTerminal', 'getContextUsageSummary']},
                                    call=AsyncMock(side_effect=with_terminal(error_raiser('cached usage needs no round trip'))))
        result = await self.adapter.dispatch('detail', self.sid, {'historyLimit': 4})
        self.assertEqual(result['session']['contextUsage'], {'usedTokens': 900, 'contextWindow': 1000})
        self.assertEqual(result['session']['contextUsageStatus'], 'available')

    async def test_context_usage_is_fetched_behind_the_detail_request(self):
        self.adapter.loop = asyncio.get_running_loop()
        self.adapter.index[self.sid]['status'] = 'active'
        methods = []

        async def call(kind, method, *args, **kwargs):
            methods.append(method)
            if method == 'getContextUsageSummary':
                return {'usedTokens': 400, 'contextWindow': 1000}
            raise AssertionError(f'fast path must not ask Desktop for {method}')

        self.adapter.desktop = Mock(capabilities={'code': ['mobileDetail', 'mobileHistory', 'mobileTerminal', 'getContextUsageSummary']},
                                    call=AsyncMock(side_effect=with_terminal(call)), lock=None)
        first = await self.adapter.dispatch('detail', self.sid, {'historyLimit': 4})
        # 转写里没有 usage 记录，第一次只能用本地读数（无容量）。
        self.assertIsNone(first['session']['contextUsage'])
        for _ in range(3):
            await asyncio.sleep(0)
        second = await self.adapter.dispatch('detail', self.sid, {'historyLimit': 4})
        self.assertEqual(second['session']['contextUsage'], {'usedTokens': 400, 'contextWindow': 1000})
        self.assertEqual(methods, ['getContextUsageSummary'])

    async def test_idle_sessions_do_not_poll_the_desktop_for_usage(self):
        self.adapter.loop = asyncio.get_running_loop()
        stale = time.time() - 3600
        os.utime(self.path, (stale, stale))
        self.adapter.desktop = Mock(capabilities={'code': ['mobileDetail', 'mobileHistory', 'mobileTerminal', 'getContextUsageSummary']},
                                    call=AsyncMock(side_effect=with_terminal(error_raiser('idle sessions have no live context'))),
                                    lock=None)
        await self.adapter.dispatch('detail', self.sid, {'historyLimit': 4})
        for _ in range(3):
            await asyncio.sleep(0)
        self.assertEqual(self.adapter.context_refresh, set())

    async def test_fresh_transcript_refreshes_usage_even_when_the_index_says_idle(self):
        self.adapter.loop = asyncio.get_running_loop()
        methods = []

        async def call(kind, method, *args, **kwargs):
            methods.append(method)
            if method == 'getSession':
                return {'sessionId': self.native, 'cwd': str(self.folder), 'lastActivityAt': 123.0,
                        'turnRunning': False}
            return {'usedTokens': 500, 'contextWindow': 1000}

        self.adapter.desktop = Mock(capabilities={'code': ['mobileDetail', 'mobileHistory', 'mobileTerminal', 'getContextUsageSummary']},
                                    call=AsyncMock(side_effect=with_terminal(call)), lock=None)
        self.assertEqual(self.adapter.index[self.sid]['status'], 'idle')
        await self.adapter.dispatch('detail', self.sid, {'historyLimit': 4})
        for _ in range(3):
            await asyncio.sleep(0)
        self.assertEqual(methods, ['getSession', 'getContextUsageSummary'])
        self.assertEqual(self.adapter._cached_context_usage('code', self.native),
                         {'usedTokens': 500, 'contextWindow': 1000})

    async def test_desktop_transcript_follows_compaction_cli_session_change(self):
        claude_root = self.folder/'claude-root'
        old = claude_root/'projects'/'old-project'/'old-cli.jsonl'
        new = claude_root/'projects'/'new-project'/'new-cli.jsonl'
        meta = self.folder/'local-native-one.json'
        old.parent.mkdir(parents=True)
        new.parent.mkdir(parents=True)
        write_transcript(old, 2)
        write_transcript(new, 4)
        meta.write_text(json.dumps({'cliSessionId': 'old-cli'}), encoding='utf-8')
        self.adapter.cli.profile_resolver = lambda: {'origin': 'fixture', 'directory': str(claude_root), 'binary': '/usr/bin/false'}
        self.adapter.discovery['dataHome'] = str(self.folder)
        self.adapter.desktop = Mock(capabilities={'code': ['mobileDetail', 'mobileHistory', 'mobileTerminal']},
                                    call=AsyncMock(side_effect=with_terminal(error_raiser('fast path must not ask Desktop'))))
        with patch('bridge.clients.claude.adapter.metadata_record_path',
                   side_effect=lambda home, surface, native: str(meta)):
            first = await self.adapter.dispatch('detail', self.sid, {'historyLimit': 4})
            self.assertEqual(first['messages'][-1]['text'], 'message 1')
            # Compact 之后 Desktop 元数据换成新的 cliSessionId，旧 JSONL 还在磁盘上。
            meta.write_text(json.dumps({'cliSessionId': 'new-cli', 'lastActivityAt': 2}), encoding='utf-8')
            second = await self.adapter.dispatch('detail', self.sid, {'historyLimit': 4})
            self.assertEqual([message['text'] for message in second['messages']],
                             [f'message {index}' for index in range(4)])
        self.assertEqual(self.adapter._desktop_transcript(self.native), new)

    async def test_desktop_transcript_keeps_previous_file_until_new_one_lands(self):
        claude_root = self.folder/'claude-root'
        old = claude_root/'projects'/'old-project'/'old-cli.jsonl'
        meta = self.folder/'local-native-one.json'
        old.parent.mkdir(parents=True)
        write_transcript(old, 2)
        meta.write_text(json.dumps({'cliSessionId': 'old-cli'}), encoding='utf-8')
        self.adapter.cli.profile_resolver = lambda: {'origin': 'fixture', 'directory': str(claude_root), 'binary': '/usr/bin/false'}
        self.adapter.discovery['dataHome'] = str(self.folder)
        with patch('bridge.clients.claude.adapter.metadata_record_path',
                   side_effect=lambda home, surface, native: str(meta)):
            self.assertEqual(self.adapter._desktop_transcript(self.native), old)
            meta.write_text(json.dumps({'cliSessionId': 'new-cli', 'lastActivityAt': 2}), encoding='utf-8')
            # 新 JSONL 还没落盘时先继续给旧内容，不能把元数据当成已解析。
            self.assertEqual(self.adapter._desktop_transcript(self.native), old)
            new = claude_root/'projects'/'new-project'/'new-cli.jsonl'
            new.parent.mkdir(parents=True)
            write_transcript(new, 3)
            self.assertEqual(self.adapter._desktop_transcript(self.native), new)

    async def test_fresh_detail_bypasses_stale_index_state_for_write_preflights(self):
        self.adapter.index[self.sid]['permissionMode'] = 'plan'
        calls = []

        async def call(kind, method, *args):
            calls.append((kind, method, args))
            return {'sessionId': self.native, 'cwd': str(self.folder), 'permissionMode': 'default',
                    'lastActivityAt': 123.0, 'turnRunning': False}

        self.adapter.desktop = Mock(capabilities={'code': ['mobileDetail', 'mobileHistory', 'mobileTerminal']},
                                    call=AsyncMock(side_effect=with_terminal(call)))
        result = await self.adapter.dispatch('detail', self.sid, {'fresh': True})
        self.assertEqual(result['session']['permissionMode'], 'default')
        self.assertEqual(calls[0][1], 'getSession')

    async def test_symlinked_transcript_and_project_are_rejected(self):
        outside = self.folder/'outside.jsonl'
        write_transcript(outside, 4)
        meta = self.folder/'local-native-one.json'
        meta.write_text(json.dumps({'cliSessionId': 'linked-cli'}), encoding='utf-8')
        linked_project = self.claude_root/'projects'/'linked'
        linked_project.mkdir(parents=True)
        (linked_project/'linked-cli.jsonl').symlink_to(outside)
        self.adapter.desktop_records.pop(self.native, None)
        self.adapter.desktop_record_links.pop(self.native, None)
        self.adapter.discovery['dataHome'] = str(self.folder)
        with patch('bridge.clients.claude.adapter.metadata_record_path',
                   side_effect=lambda home, surface, native: str(meta)):
            self.assertIsNone(self.adapter._desktop_transcript(self.native))
            # A cached candidate is revalidated after it is replaced by a link.
            self.adapter.desktop_records[self.native] = outside
            self.assertIsNone(self.adapter._desktop_transcript(self.native))
            self.assertNotIn(self.native, self.adapter.desktop_records)
            # A linked project directory cannot expose a transcript outside the profile.
            outside_dir = self.folder/'outside-project'
            outside_dir.mkdir()
            write_transcript(outside_dir/'linked-cli.jsonl', 4)
            (linked_project/'linked-cli.jsonl').unlink()
            linked_project.rmdir()
            (self.claude_root/'projects'/'linked').symlink_to(outside_dir)
            self.assertIsNone(self.adapter._desktop_transcript(self.native))

    async def test_oversized_older_page_reads_a_sparse_local_page(self):
        # 更早一页中间有超过 4 MiB 的单条图片记录时，共享分页在预算内返回
        # 可读的稀疏页并继续向更早推进，不再报错也不再等 Desktop 原生分页。
        events = [
            {'type': 'user', 'uuid': 'u0', 'message': {'role': 'user', 'content': 'zero'}},
            {'type': 'assistant', 'uuid': 'u1', 'message': {'role': 'assistant', 'content': 'one'}},
            {'type': 'assistant', 'uuid': 'u2', 'message': {'role': 'assistant', 'content': [
                {'type': 'image', 'source': {'type': 'base64', 'media_type': 'image/png', 'data': 'A' * (5 * 1024 * 1024)}}]}},
            {'type': 'user', 'uuid': 'u3', 'message': {'role': 'user', 'content': 'three'}},
            {'type': 'user', 'uuid': 'u4', 'message': {'role': 'user', 'content': 'four'}},
            {'type': 'assistant', 'uuid': 'u5', 'message': {'role': 'assistant', 'content': 'five'}},
        ]
        with self.path.open('w', encoding='utf-8') as out:
            for event in events:
                out.write(json.dumps(event) + '\n')
        self.adapter.desktop = Mock(capabilities={'code': ['mobileDetail', 'mobileHistory', 'mobileTerminal']},
                                    call=AsyncMock(side_effect=with_terminal(error_raiser('sparse local page must not ask Desktop'))))
        first = await self.adapter.dispatch('detail', self.sid, {'historyLimit': 2})
        self.assertTrue(first['history']['hasMore'])
        older = await self.adapter.dispatch('detail', self.sid, {
            'historyLimit': 2, 'historyBefore': first['history']['before']})
        self.assertEqual([message['text'] for message in older['messages']], ['three'])
        self.assertTrue(older['history']['hasMore'])
        self.assertTrue(older['history']['before'])

    async def test_local_tool_use_result_output_is_normalized_before_projection(self):
        events = [
            {'type': 'assistant', 'uuid': 'a1', 'message': {'role': 'assistant', 'content': [
                {'type': 'tool_use', 'id': 'tool-1', 'name': 'Bash', 'input': {'command': 'printf hi'}}]}},
            {'type': 'user', 'uuid': 'u1', 'message': {'role': 'user', 'content': [
                {'type': 'tool_result', 'tool_use_id': 'tool-1', 'content': ''}]},
             'toolUseResult': {'stdout': 'native-shell-output'}},
        ]
        with self.path.open('w', encoding='utf-8') as out:
            for event in events:
                out.write(json.dumps(event) + '\n')
        self.adapter.desktop = Mock(capabilities={'code': ['mobileDetail', 'mobileHistory', 'mobileTerminal']},
                                    call=AsyncMock(side_effect=with_terminal(error_raiser('fast path must not ask Desktop'))))
        result = await self.adapter.dispatch('detail', self.sid, {'historyLimit': 4})
        texts = '\n'.join(message.get('text', '') for message in result['messages'])
        self.assertIn('native-shell-output', texts)

    async def test_saved_context_usage_is_stale_when_session_revision_moved(self):
        stale = time.time() - 3600
        os.utime(self.path, (stale, stale))
        self.adapter.context_cache[('code', self.native)] = {
            'updated_at': 100.0, 'usage': {'usedTokens': 900, 'contextWindow': 1000},
            'at': time.monotonic()}
        self.adapter.index[self.sid]['updatedAt'] = 200.0
        self.adapter.desktop = Mock(capabilities={'code': ['mobileDetail', 'mobileHistory', 'mobileTerminal', 'getContextUsageSummary']},
                                    call=AsyncMock(side_effect=with_terminal(error_raiser('stale usage must not be reused'))))
        result = await self.adapter.dispatch('detail', self.sid, {'historyLimit': 4})
        self.assertIsNone(result['session']['contextUsage'])
        self.assertEqual(result['session']['contextUsageStatus'], 'unavailable')

    async def test_live_root_result_receipts_survive_the_disk_fast_path(self):
        calls = []

        async def call(kind, method, *args):
            calls.append(method)
            if method == 'getSession':
                return {'sessionId': self.native, 'cwd': str(self.folder), 'lastActivityAt': 123.0,
                        'turnRunning': False}
            if method == 'mobileTerminal':
                return [
                    {'type': 'result', 'uuid': 'live-result-ok', 'subtype': 'success',
                     'is_error': False, 'num_turns': 2},
                    {'type': 'result', 'uuid': 'live-result-failed', 'subtype': 'error_max_turns',
                     'is_error': True},
                    {'type': 'result', 'uuid': 'sidechain-result', 'subtype': 'success',
                     'is_error': False, 'num_turns': 1, 'isSidechain': True},
                ]
            raise AssertionError(f'fast path must not ask Desktop for {method}')

        self.adapter.desktop = Mock(
            capabilities={'code': ['mobileDetail', 'mobileHistory', 'mobileTerminal']},
            call=AsyncMock(side_effect=call))
        result = await self.adapter.dispatch('detail', self.sid, {'historyLimit': 4})
        self.assertEqual(calls, ['getSession', 'mobileTerminal'])
        self.assertEqual(result['turns'], [
            {'turnId': 'live-result-ok', 'status': 'completed'},
            {'turnId': 'live-result-failed', 'status': 'failed'},
        ])
        # 终端回执只进 turns，不混进消息投影。
        self.assertNotIn('live-result-ok', [message.get('id') for message in result['messages']])

    async def test_terminal_source_failure_is_not_reported_as_empty_history(self):
        # mobileTerminal 读不到时返回 turns=None，通知消费者才不会把空列表缓存成
        # 已确认的完成状态；转写正文仍然可读，恢复后再给出真实回执。
        terminal_calls = 0

        async def call(kind, method, *args):
            nonlocal terminal_calls
            if method == 'mobileTerminal':
                terminal_calls += 1
                if terminal_calls == 1:
                    raise RuntimeError('desktop busy')
                return [{'type': 'result', 'uuid': 'live-result-ok', 'subtype': 'success',
                         'is_error': False, 'num_turns': 1}]
            raise AssertionError('fast path must not ask Desktop for the transcript')

        self.adapter.desktop = Mock(capabilities={'code': ['mobileDetail', 'mobileHistory', 'mobileTerminal']},
                                    call=AsyncMock(side_effect=call))
        failed = await self.adapter.dispatch('detail', self.sid, {'historyLimit': 4})
        self.assertEqual([message['text'] for message in failed['messages']],
                         [f'message {index}' for index in (8, 9, 10, 11)])
        self.assertIsNone(failed['turns'])
        recovered = await self.adapter.dispatch('detail', self.sid, {'historyLimit': 4})
        self.assertEqual(recovered['turns'], [{'turnId': 'live-result-ok', 'status': 'completed'}])

    async def test_missing_terminal_capability_keeps_native_detail_channel(self):
        calls = []

        async def call(kind, method, *args):
            calls.append(method)
            return {'session': {'sessionId': self.native, 'cwd': str(self.folder), 'turnRunning': False},
                    'transcript': [{'type': 'user', 'uuid': 'u1',
                                    'message': {'role': 'user', 'content': 'from desktop'}}],
                    'history': {'before': None, 'hasMore': False}}

        self.adapter.desktop = Mock(capabilities={'code': ['mobileDetail', 'mobileHistory']},
                                    call=AsyncMock(side_effect=call))
        result = await self.adapter.dispatch('detail', self.sid, {'historyLimit': 4})
        self.assertEqual(calls, ['mobileDetail'])
        self.assertEqual(result['messages'][0]['text'], 'from desktop')

    async def test_stale_cursor_version_is_not_translated_in_replaced_transcript(self):
        first = await self._detail_with_empty_terminal({'historyLimit': 2})
        old_before = first['history']['before']
        self.assertIsNotNone(old_before)
        # 等长替换：旧游标的偏移在新文件里仍指向一条记录，但属于另一份历史。
        with self.path.open('w', encoding='utf-8') as out:
            for index in range(12):
                out.write(json.dumps({
                    'type': 'user' if index % 2 == 0 else 'assistant',
                    'uuid': f'n{index}', 'sessionId': 'native-one',
                    'message': {'role': 'user' if index % 2 == 0 else 'assistant',
                                'content': f'history {index}'},
                }) + '\n')
        self.assertEqual(self.path.stat().st_size, len(self.path.read_bytes()))
        with self.assertRaises(ValueError):
            await self._detail_with_empty_terminal({'historyLimit': 2, 'historyBefore': old_before})

    async def _detail_with_empty_terminal(self, body):
        async def call(kind, method, *args):
            if method == 'mobileTerminal':
                return []
            raise AssertionError(f'fast path must not ask Desktop for {method}')

        self.adapter.desktop = Mock(
            capabilities={'code': ['mobileDetail', 'mobileHistory', 'mobileTerminal']},
            call=AsyncMock(side_effect=call))
        return await self.adapter.dispatch('detail', self.sid, body)

    async def test_measured_usage_is_restored_after_a_restart(self):
        directory = self.adapter.directory
        directory.mkdir(parents=True, exist_ok=True)
        (directory/'context-usage.json').write_text(json.dumps({
            f'code:{self.native}': {'updated_at': 123.0, 'usage': {'usedTokens': 700, 'contextWindow': 1000}}}),
            encoding='utf-8')
        restored = Claude(directory, auto_connect=False)
        self.assertEqual(restored._cached_context_usage('code', self.native),
                         {'usedTokens': 700, 'contextWindow': 1000})



    async def test_fast_path_keeps_native_prompt_suggestion_for_idle_sessions(self):
        calls = []

        async def call(kind, method, *args):
            calls.append(method)
            if method == 'getSession':
                return {'sessionId': self.native, 'cwd': str(self.folder), 'lastActivityAt': 123.0,
                        'turnRunning': False, 'promptSuggestion': 'Run the tests'}
            raise AssertionError(f'fast path must not ask Desktop for {method}')

        self.adapter.desktop = Mock(capabilities={'code': ['mobileDetail', 'mobileHistory', 'mobileTerminal']},
                                    call=AsyncMock(side_effect=with_terminal(call)))
        result = await self.adapter.dispatch('detail', self.sid, {'historyLimit': 4})
        self.assertEqual(result['_nativeSuggestion'], 'Run the tests')
        self.assertEqual(calls, ['getSession'])
        # 运行中的会话不需要输入建议，快路径不为此再问 Desktop。
        calls.clear()
        self.adapter.index[self.sid]['status'] = 'active'
        self.adapter.index[self.sid]['requests'] = [{'id': 'r1'}]
        active = await self.adapter.dispatch('detail', self.sid, {'historyLimit': 4})
        self.assertNotIn('_nativeSuggestion', active)
        self.assertEqual(calls, [])

    async def test_long_tool_use_result_output_keeps_full_stored_text(self):
        output = 'x' * 200_000 + 'END-OF-OUTPUT'
        events = [
            {'type': 'assistant', 'uuid': 'a1', 'message': {'role': 'assistant', 'content': [
                {'type': 'tool_use', 'id': 'tool-1', 'name': 'Bash', 'input': {'command': 'printf long'}}]}},
            {'type': 'user', 'uuid': 'u1', 'message': {'role': 'user', 'content': [
                {'type': 'tool_result', 'tool_use_id': 'tool-1', 'content': ''}]},
             'toolUseResult': {'stdout': output}},
        ]
        with self.path.open('w', encoding='utf-8') as out:
            for event in events:
                out.write(json.dumps(event) + '\n')
        self.assertGreater(self.path.stat().st_size, 128 * 1024)

        async def call(kind, method, *args):
            if method == 'getSession':
                return {'sessionId': self.native, 'cwd': str(self.folder), 'lastActivityAt': 123.0,
                        'turnRunning': False}
            raise AssertionError(f'fast path must not ask Desktop for {method}')

        self.adapter.desktop = Mock(capabilities={'code': ['mobileDetail', 'mobileHistory', 'mobileTerminal']},
                                    call=AsyncMock(side_effect=with_terminal(call)))
        result = await self.adapter.dispatch('detail', self.sid, {'historyLimit': 4})
        from bridge.features.sessions.stream_json import text_length
        activity = next(message for message in result['messages']
                        if message.get('role') == 'activity' and message.get('title') == '执行结果')
        text = activity['text']
        self.assertEqual(text_length(text), len(output))
        self.assertEqual(text.slice(len(output) - len('END-OF-OUTPUT'), len(output)), 'END-OF-OUTPUT')

if __name__ == '__main__':
    unittest.main()
