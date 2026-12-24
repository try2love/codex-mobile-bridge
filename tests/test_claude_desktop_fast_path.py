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
        self.path = self.folder/'transcript.jsonl'
        write_transcript(self.path, 12)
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

        self.adapter.desktop = Mock(capabilities={'code': ['mobileDetail', 'mobileHistory']},
                                    call=AsyncMock(side_effect=call))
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

        self.adapter.desktop = Mock(capabilities={'code': ['mobileDetail', 'mobileHistory']},
                                    call=AsyncMock(side_effect=call))
        result = await self.adapter.dispatch('detail', self.sid, {'historyLimit': 40})
        self.assertEqual(result['messages'][0]['text'], 'from desktop')
        self.assertEqual(calls[0][1], 'mobileDetail')

    async def test_foreign_cursor_falls_back_to_desktop(self):
        calls = []

        async def call(kind, method, *args):
            calls.append((kind, method, args))
            return {'session': {'sessionId': self.native, 'cwd': str(self.folder), 'turnRunning': False},
                    'transcript': [], 'history': {'before': None, 'hasMore': False}}

        self.adapter.desktop = Mock(capabilities={'code': ['mobileDetail', 'mobileHistory']},
                                    call=AsyncMock(side_effect=call))
        cursor = 'claude.' + __import__('base64').urlsafe_b64encode(json.dumps(
            {'sid': self.sid, 'kind': 'code', 'uuid': 'legacy-desktop-uuid'}).encode()).decode().rstrip('=')
        await self.adapter.dispatch('detail', self.sid, {'historyLimit': 40, 'historyBefore': cursor})
        self.assertEqual(calls[0][1], 'mobileDetail')

    async def test_cached_desktop_usage_replaces_the_local_last_prompt_reading(self):
        self.adapter.context_cache[('code', self.native)] = {
            'updated_at': 123.0, 'usage': {'usedTokens': 900, 'contextWindow': 1000},
            'at': time.monotonic()}
        self.adapter.desktop = Mock(capabilities={'code': ['mobileDetail', 'mobileHistory', 'getContextUsageSummary']},
                                    call=AsyncMock(side_effect=AssertionError('cached usage needs no round trip')))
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

        self.adapter.desktop = Mock(capabilities={'code': ['mobileDetail', 'mobileHistory', 'getContextUsageSummary']},
                                    call=AsyncMock(side_effect=call), lock=None)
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
        self.adapter.desktop = Mock(capabilities={'code': ['mobileDetail', 'mobileHistory', 'getContextUsageSummary']},
                                    call=AsyncMock(side_effect=AssertionError('idle sessions have no live context')),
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
            return {'usedTokens': 500, 'contextWindow': 1000}

        self.adapter.desktop = Mock(capabilities={'code': ['mobileDetail', 'mobileHistory', 'getContextUsageSummary']},
                                    call=AsyncMock(side_effect=call), lock=None)
        self.assertEqual(self.adapter.index[self.sid]['status'], 'idle')
        await self.adapter.dispatch('detail', self.sid, {'historyLimit': 4})
        for _ in range(3):
            await asyncio.sleep(0)
        self.assertEqual(methods, ['getContextUsageSummary'])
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
        self.adapter.desktop = Mock(capabilities={'code': ['mobileDetail', 'mobileHistory']},
                                    call=AsyncMock(side_effect=AssertionError('fast path must not ask Desktop')))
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

    async def test_measured_usage_is_restored_after_a_restart(self):
        directory = self.adapter.directory
        directory.mkdir(parents=True, exist_ok=True)
        (directory/'context-usage.json').write_text(json.dumps({
            f'code:{self.native}': {'updated_at': 123.0, 'usage': {'usedTokens': 700, 'contextWindow': 1000}}}),
            encoding='utf-8')
        restored = Claude(directory, auto_connect=False)
        self.assertEqual(restored._cached_context_usage('code', self.native),
                         {'usedTokens': 700, 'contextWindow': 1000})



if __name__ == '__main__':
    unittest.main()
