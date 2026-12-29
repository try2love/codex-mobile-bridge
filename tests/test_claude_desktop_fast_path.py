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


class ClaudeListCache(unittest.IsolatedAsyncioTestCase):
    """列表轮询直接复用上次结果，Desktop mobileList 不再挡在请求路径上。"""

    def setUp(self):
        root = Path(__file__).resolve().parents[1] / '.tmp'
        root.mkdir(exist_ok=True)
        self.temporary = tempfile.TemporaryDirectory(dir=root)
        self.folder = Path(self.temporary.name)
        self.adapter = Claude(self.folder/'claude', auto_connect=False)
        self.adapter.desktop = Mock(connected=True)
        self.adapter.status = lambda: {'connected': True}
        self.adapter.cli.listing = lambda: {'connected': True, 'sessions': [{'id': 'cli-1'}], 'complete': True}
        self.adapter.remote_cli.listing = lambda: {'connected': True, 'sessions': [], 'complete': True}
        self.calls = 0

        async def listing():
            self.calls += 1
            return {'connected': True, 'sessions': [{'id': 'desktop-1', 'round': self.calls, 'backend': 'code'}],
                    'coverage': {'code': True, 'cowork': True}, 'complete': True}

        self.adapter.listing = listing

    def tearDown(self):
        self.temporary.cleanup()

    async def test_repeated_polls_reuse_the_composed_list(self):
        first = await self.adapter.dispatch('list', None, {})
        second = await self.adapter.dispatch('list', None, {})
        self.assertEqual(self.calls, 1)
        self.assertEqual(first['sessions'][0]['id'], 'desktop-1')
        self.assertEqual(second['sessions'][0]['id'], 'desktop-1')
        # A cached list must still refresh the index the detail fast path reads.
        self.assertIn('desktop-1', self.adapter.index)
        self.assertGreater(self.adapter.index_at, 0)
        # Callers must not be able to mutate the cached rows.
        second['sessions'][0]['title'] = 'mutated'
        third = await self.adapter.dispatch('list', None, {})
        self.assertNotIn('title', third['sessions'][0])

    async def test_stale_list_returns_immediately_and_refreshes_behind(self):
        self.adapter.loop = __import__('asyncio').get_running_loop()
        await self.adapter.dispatch('list', None, {})
        self.adapter.list_cache_at -= 10
        stale = await self.adapter.dispatch('list', None, {})
        self.assertEqual(stale['sessions'][0]['round'], 1)
        self.assertEqual(self.calls, 1)
        await self.adapter.list_refresh
        refreshed = await self.adapter.dispatch('list', None, {})
        self.assertEqual(self.calls, 2)
        self.assertEqual(refreshed['sessions'][0]['round'], 2)

    async def test_failed_refresh_keeps_the_last_good_list(self):
        self.adapter.loop = __import__('asyncio').get_running_loop()
        await self.adapter.dispatch('list', None, {})
        original = self.adapter.listing

        async def broken():
            self.calls += 1
            raise RuntimeError('desktop busy')

        self.adapter.listing = broken
        self.adapter.list_cache_at -= 10
        stale = await self.adapter.dispatch('list', None, {})
        await self.adapter.list_refresh
        self.assertEqual(stale['sessions'][0]['round'], 1)
        self.assertEqual((await self.adapter.dispatch('list', None, {}))['sessions'][0]['round'], 1)

    async def test_invalidation_forces_a_fresh_compose(self):
        await self.adapter.dispatch('list', None, {})
        self.adapter.invalidate_listing()
        fresh = await self.adapter.dispatch('list', None, {})
        self.assertEqual(self.calls, 2)
        self.assertEqual(fresh['sessions'][0]['round'], 2)

    async def test_fresh_list_bypasses_the_cache_for_notifications(self):
        await self.adapter.dispatch('list', None, {})
        self.assertEqual(self.calls, 1)
        # Notifications must see the native state at poll time, not the cached rows.
        fresh = await self.adapter.dispatch('list', None, {'fresh': True})
        self.assertEqual(self.calls, 2)
        self.assertEqual(fresh['sessions'][0]['round'], 2)
        # The fresh compose also feeds the next cached poll.
        polled = await self.adapter.dispatch('list', None, {})
        self.assertEqual(self.calls, 2)
        self.assertEqual(polled['sessions'][0]['round'], 2)

    def test_cli_only_listing_honors_fresh(self):
        self.assertIsNone(self.adapter.loop)
        self.assertEqual(self.adapter._call('list', None, {})['sessions'][0]['id'], 'cli-1')
        self.adapter.cli.listing = lambda: {'connected': True, 'sessions': [{'id': 'cli-2'}], 'complete': True}
        self.assertEqual(self.adapter._call('list', None, {})['sessions'][0]['id'], 'cli-1')
        self.assertEqual(self.adapter._call('list', None, {'fresh': True})['sessions'][0]['id'], 'cli-2')

    def test_cli_only_call_without_body_uses_the_list_cache(self):
        self.assertIsNone(self.adapter.loop)
        self.assertEqual(self.adapter.call('list')['sessions'][0]['id'], 'cli-1')
        self.adapter.cli.listing = lambda: {'connected': True, 'sessions': [{'id': 'cli-2'}], 'complete': True}
        self.assertEqual(self.adapter.call('list')['sessions'][0]['id'], 'cli-1')
        self.assertEqual(self.adapter.call('list', body={'fresh': True})['sessions'][0]['id'], 'cli-2')

    def test_sync_composer_retries_when_invalidated_during_compose(self):
        self.assertIsNone(self.adapter.loop)
        values = iter(('pre-write', 'post-write'))

        def compose():
            value = next(values)
            if value == 'pre-write':
                self.adapter.invalidate_listing()
            return {'connected': True, 'sessions': [{'id': value}],
                    'coverage': {'code': False, 'cowork': False, 'cli': True}, 'complete': True}

        self.adapter._compose_cli_listing = compose
        result = self.adapter.call('list')
        self.assertEqual(result['sessions'][0]['id'], 'post-write')
        self.assertEqual(self.adapter.call('list')['sessions'][0]['id'], 'post-write')

    async def test_in_flight_refresh_is_discarded_after_invalidation(self):
        loop = asyncio.get_running_loop()
        self.adapter.loop = loop
        await self.adapter.dispatch('list', None, {})
        self.assertEqual(self.calls, 1)
        started = asyncio.Event()
        release = asyncio.Event()

        async def blocked():
            self.calls += 1
            round_number = self.calls
            started.set()
            await release.wait()
            return {'connected': True, 'sessions': [{'id': 'desktop-1', 'round': round_number, 'backend': 'code'}],
                    'coverage': {'code': True, 'cowork': True}, 'complete': True}

        self.adapter.listing = blocked
        self.adapter.list_cache_at -= 10
        stale = await self.adapter.dispatch('list', None, {})
        self.assertEqual(stale['sessions'][0]['round'], 1)
        refresh = self.adapter.list_refresh
        await started.wait()
        # A rename lands while the refresh is still awaiting the Desktop read.
        self.adapter.invalidate_listing()
        release.set()
        await refresh

        async def post_write():
            self.calls += 1
            return {'connected': True, 'sessions': [{'id': 'desktop-1', 'round': self.calls, 'backend': 'code'}],
                    'coverage': {'code': True, 'cowork': True}, 'complete': True}

        self.adapter.listing = post_write
        result = await self.adapter.dispatch('list', None, {})
        self.assertEqual(result['sessions'][0]['round'], 3)


class ClaudeListingCompleteness(unittest.IsolatedAsyncioTestCase):
    """坏行不展示，但必须让快照标为不完整，避免退出/切换检查把未知状态当成空闲。"""

    def setUp(self):
        root = Path(__file__).resolve().parents[1] / '.tmp'
        root.mkdir(exist_ok=True)
        self.temporary = tempfile.TemporaryDirectory(dir=root)
        self.folder = Path(self.temporary.name)

    def tearDown(self):
        self.temporary.cleanup()

    async def test_malformed_desktop_row_marks_listing_incomplete(self):
        adapter = Claude(self.folder/'claude', auto_connect=False)
        adapter.desktop = Mock(connected=True, capabilities={'code': ['getAll'], 'cowork': []})

        async def call(kind, method, *args):
            if method == 'getAll':
                return [{'sessionId': 'good', 'turnRunning': False}, {'title': 'missing sessionId'}]
            raise AssertionError((kind, method, args))

        adapter.desktop.call = AsyncMock(side_effect=call)
        listing = await adapter.listing()
        self.assertEqual([row['nativeId'] for row in listing['sessions']], ['good'])
        self.assertFalse(listing['coverage']['code'])
        self.assertFalse(listing['complete'])


class ClaudeListingDedupe(unittest.IsolatedAsyncioTestCase):
    """Desktop code 会话和 CLI 历史共用同一份 JSONL，手机列表只保留 Desktop 那一条。"""

    def setUp(self):
        root = Path(__file__).resolve().parents[1] / '.tmp'
        root.mkdir(exist_ok=True)
        self.temporary = tempfile.TemporaryDirectory(dir=root)
        self.folder = Path(self.temporary.name)
        self.adapter = Claude(self.folder/'claude', auto_connect=False)
        self.adapter.status = lambda: {'connected': True}
        self.meta = self.folder/'local-one.json'
        self.meta.write_text(json.dumps({'cliSessionId': 'cli-current', 'priorCliSessionIds': ['cli-old']}),
                             encoding='utf-8')
        self.adapter.cli.listing = lambda: {'connected': True, 'complete': True, 'sessions': [
            {'id': 'cli-row-current', 'nativeId': 'cli-current', 'backend': 'cli', 'connectionState': 'closed'},
            {'id': 'cli-row-old', 'nativeId': 'cli-old', 'backend': 'cli', 'connectionState': 'closed'},
            {'id': 'cli-row-only', 'nativeId': 'cli-only', 'backend': 'cli', 'connectionState': 'closed'},
        ]}
        self.adapter.remote_cli.listing = lambda: {'connected': True, 'complete': True, 'sessions': []}

        async def listing():
            return {'connected': True, 'complete': True, 'coverage': {'code': True, 'cowork': True}, 'sessions': [
                {'id': 'desk-one', 'nativeId': 'local-one', 'backend': 'code'},
                {'id': 'desk-two', 'nativeId': 'local-two', 'backend': 'code'},
            ]}

        self.adapter.listing = listing
        self.patches = [patch('bridge.clients.claude.adapter.metadata_record_path',
                              side_effect=lambda home, surface, native: str(self.meta) if native == 'local-one' else None)]
        for item in self.patches:
            item.start()
            self.addCleanup(item.stop)

    def tearDown(self):
        self.temporary.cleanup()

    async def test_cli_rows_matching_desktop_metadata_are_hidden(self):
        value = await self.adapter._compose_mobile_listing()
        self.assertEqual([row['id'] for row in value['sessions']],
                         ['desk-one', 'desk-two', 'cli-row-only'])

    async def test_dedupe_follows_metadata_rewrite_after_compaction(self):
        await self.adapter._compose_mobile_listing()
        self.meta.write_text(json.dumps({'cliSessionId': 'cli-new', 'priorCliSessionIds': ['cli-current']}),
                             encoding='utf-8')
        self.adapter.cli.listing = lambda: {'connected': True, 'complete': True, 'sessions': [
            {'id': 'cli-row-new', 'nativeId': 'cli-new', 'backend': 'cli', 'connectionState': 'closed'},
            {'id': 'cli-row-current', 'nativeId': 'cli-current', 'backend': 'cli', 'connectionState': 'closed'},
            {'id': 'cli-row-only', 'nativeId': 'cli-only', 'backend': 'cli', 'connectionState': 'closed'},
        ]}
        value = await self.adapter._compose_mobile_listing()
        self.assertEqual([row['id'] for row in value['sessions']],
                         ['desk-one', 'desk-two', 'cli-row-only'])

    async def test_live_cli_owner_is_not_hidden_by_desktop_duplicate(self):
        for state in ('active', 'awaiting', 'ready'):
            self.adapter.cli.listing = lambda state=state: {'connected': True, 'complete': True, 'sessions': [
                {'id': 'cli-row-current', 'nativeId': 'cli-current', 'backend': 'cli',
                 'connectionState': state, 'requests': [{'id': 'approval-1'}]},
                {'id': 'cli-row-only', 'nativeId': 'cli-only', 'backend': 'cli', 'connectionState': 'closed'},
            ]}
            value = await self.adapter._compose_mobile_listing()
            self.assertEqual([row['id'] for row in value['sessions']],
                             ['desk-one', 'desk-two', 'cli-row-current', 'cli-row-only'], state)
            live = next(row for row in value['sessions'] if row['id'] == 'cli-row-current')
            self.assertEqual(live['requests'], [{'id': 'approval-1'}])


class ClaudeProjectsCache(unittest.IsolatedAsyncioTestCase):
    """项目列表缓存要跟随当前选中的 Claude CLI profile。"""

    def setUp(self):
        root = Path(__file__).resolve().parents[1] / '.tmp'
        root.mkdir(exist_ok=True)
        self.temporary = tempfile.TemporaryDirectory(dir=root)
        self.folder = Path(self.temporary.name)
        self.adapter = Claude(self.folder/'claude', auto_connect=False)
        self.profile = {'origin': 'profile-a', 'directory': self.folder/'a', 'binary': '/bin/claude',
                        'managedApi': False}
        self.adapter.cli.profile_resolver = lambda: self.profile
        self.adapter.cli._ready = lambda profile: True
        self.adapter.cli.listing = lambda: {'connected': True, 'sessions': [], 'complete': True}
        self.dir_a = self.folder/'project-a'
        self.dir_b = self.folder/'project-b'
        self.dir_a.mkdir()
        self.dir_b.mkdir()
        self.adapter.cli.index = {'sid-a': {'cwd': str(self.dir_a), 'origin': 'profile-a'}}

    def tearDown(self):
        self.temporary.cleanup()

    def test_switching_cli_profile_does_not_reuse_previous_projects(self):
        first = self.adapter.cli_projects(include_remote=False)
        self.assertEqual([row['cwd'] for row in first], [str(self.dir_a)])
        self.assertEqual(first[0]['origin'], 'profile-a')
        self.profile = {**self.profile, 'origin': 'profile-b', 'directory': self.folder/'b'}
        self.adapter.cli.index = {'sid-b': {'cwd': str(self.dir_b), 'origin': 'profile-b'}}
        second = self.adapter.cli_projects(include_remote=False)
        self.assertEqual([row['cwd'] for row in second], [str(self.dir_b)])
        self.assertEqual(second[0]['origin'], 'profile-b')


class ClaudeRestartGuard(unittest.IsolatedAsyncioTestCase):
    """重启前的空闲检查必须请求 fresh 列表，不能看缓存里的旧 idle。"""

    def setUp(self):
        root = Path(__file__).resolve().parents[1] / '.tmp'
        root.mkdir(exist_ok=True)
        self.temporary = tempfile.TemporaryDirectory(dir=root)
        self.folder = Path(self.temporary.name)

    def tearDown(self):
        self.temporary.cleanup()

    def test_restart_guard_reads_a_fresh_list(self):
        import threading
        adapter = Claude(self.folder/'claude', auto_connect=False)
        adapter.desktop = Mock(lock=threading.Lock(), unconfirmed_mutations=set(), read=lambda: None)
        adapter.status = lambda: {'connected': True}
        adapter.call = Mock(return_value={'sessions': [{'status': 'active'}]})
        with self.assertRaisesRegex(ValueError, '有任务运行或等待确认'):
            adapter.connect(restart=True)
        adapter.call.assert_called_once_with('list', body={'fresh': True})



if __name__ == '__main__':
    unittest.main()
