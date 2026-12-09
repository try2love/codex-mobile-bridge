"""Real control sockets keep answering pings while cloud operations are slow."""
import asyncio
import json
import tempfile
import unittest
from types import SimpleNamespace
from unittest.mock import AsyncMock, Mock

import aiohttp
from aiohttp import web

from bridge.features.network.cloud_connector import Connector


class CloudControlHeartbeatTests(unittest.IsolatedAsyncioTestCase):
    async def exercise(self, operation, cancel_work=False, access_before_close=False):
        entered, release, finished = asyncio.Event(), asyncio.Event(), asyncio.Event()
        close_requested, cancelled = asyncio.Event(), asyncio.Event()

        async def slow(*args, **kwargs):
            entered.set()
            try:
                await release.wait()
                finished.set()
            finally:
                if not finished.is_set():
                    cancelled.set()

        with tempfile.TemporaryDirectory() as directory:
            owner = Connector(directory, SimpleNamespace())
            config = {'origin': 'https://cloud.test', 'account_id': 'account', 'gateway_id': 'gateway'}
            owner.config = config
            owner.accounts = SimpleNamespace(config=lambda: config,
                secret=lambda _: {'device_token': 'synthetic-private-token'},
                request=Mock(return_value={'transport': {'protocol': 'vnt-v1'}}),
                web_access_state=lambda _: {'allowed': True})
            owner.configure_local_auth = Mock()
            owner.status = Mock()
            owner.desktop_directory_changed = Mock()
            owner.transport.reconcile = AsyncMock(side_effect=slow if operation == 'initial' else None)
            owner.transport.prepare = AsyncMock(side_effect=slow)
            owner.web = SimpleNamespace(prepare=AsyncMock(side_effect=slow))
            async def recheck(**kwargs):
                if operation == 'access' and not (cancel_work and owner.recheck_access.await_count > 1):
                    await slow()
            owner.recheck_access = AsyncMock(side_effect=recheck)
            result = asyncio.get_running_loop().create_future()
            signal = {'origin': config['origin'], 'account_id': config['account_id'],
                      'device_id': config['gateway_id'], 'scope_id': 'scope'}
            if operation in ('mobile', 'web'):
                signal.update(kind='transport_ready',
                    service='bridge.mobile.v1' if operation == 'mobile' else 'bridge.web.v1')
            elif operation == 'directory':
                signal = {'kind': 'directory_changed'}
                calls = 0
                async def reconcile():
                    nonlocal calls
                    calls += 1
                    if calls > 1:
                        await slow()
                owner.transport.reconcile = AsyncMock(side_effect=reconcile)
            else:
                signal['kind'] = 'access_changed'

            async def accept(request):
                ws = web.WebSocketResponse(protocols=('bridge-control-v1',), autoping=False)
                await ws.prepare(request)
                try:
                    if operation != 'initial':
                        await ws.send_json(signal)
                    await asyncio.wait_for(entered.wait(), 2)
                    await ws.ping(b'control-liveness')
                    message = await asyncio.wait_for(ws.receive(), .25)
                    result.set_result(message.type == aiohttp.WSMsgType.PONG and message.data == b'control-liveness')
                    await close_requested.wait()
                    if access_before_close:
                        await ws.send_json({'kind': 'access_changed', 'origin': config['origin'],
                            'account_id': config['account_id'], 'device_id': config['gateway_id']})
                    await ws.close()
                except Exception as error:
                    if not result.done():
                        result.set_exception(error)
                    await ws.close()
                return ws

            app = web.Application()
            app.router.add_get('/v1/ws/gateway', accept)
            runner = web.AppRunner(app)
            await runner.setup()
            site = web.TCPSite(runner, '127.0.0.1', 0)
            await site.start()
            url = f'http://127.0.0.1:{site._server.sockets[0].getsockname()[1]}/v1/ws/gateway'
            async with aiohttp.ClientSession() as session:
                remote = SimpleNamespace(ws_connect=lambda *args, **kwargs: session.ws_connect(url, **kwargs))
                connection = asyncio.create_task(owner.connect(remote))
                try:
                    self.assertTrue(await asyncio.wait_for(result, 3), 'control ping was not answered')
                    self.assertTrue(entered.is_set())
                    self.assertFalse(finished.is_set(), 'ping must not wait for cloud work')
                    self.assertFalse(connection.done())
                    if not cancel_work:
                        release.set()
                    close_requested.set()
                    await asyncio.wait_for(connection, 2)
                    self.assertEqual(finished.is_set(), not cancel_work)
                    self.assertEqual(cancelled.is_set(), cancel_work)
                    if access_before_close:
                        owner.recheck_access.assert_awaited_once_with(authority_only=True)
                    elif cancel_work and operation == 'access':
                        self.assertEqual(owner.recheck_access.await_count, 2)
                finally:
                    release.set()
                    close_requested.set()
                    connection.cancel()
                    await asyncio.gather(connection, return_exceptions=True)
                    await runner.cleanup()
                    owner.notifications.close()

    async def test_initial_reconcile_does_not_block_control_heartbeat(self):
        await self.exercise('initial')

    async def test_mobile_preparation_does_not_block_control_heartbeat(self):
        await self.exercise('mobile')

    async def test_web_preparation_does_not_block_control_heartbeat(self):
        await self.exercise('web')

    async def test_directory_reconcile_does_not_block_control_heartbeat(self):
        await self.exercise('directory')

    async def test_access_recheck_does_not_block_control_heartbeat(self):
        await self.exercise('access')

    async def test_socket_end_cancels_slow_preparation(self):
        await self.exercise('web', cancel_work=True)

    async def test_socket_end_preserves_access_notice_queued_behind_preparation(self):
        await self.exercise('web', cancel_work=True, access_before_close=True)

    async def test_socket_end_finishes_interrupted_access_recheck(self):
        await self.exercise('access', cancel_work=True)

    async def test_full_control_queue_closes_instead_of_accumulating_work(self):
        entered, cancelled = asyncio.Event(), asyncio.Event()
        class Socket:
            async def __aiter__(self):
                await entered.wait()
                for _ in range(65):
                    yield aiohttp.WSMessage(aiohttp.WSMsgType.TEXT,
                        json.dumps({'kind': 'directory_changed'}), '')
        async def blocked():
            entered.set()
            try:
                await asyncio.Event().wait()
            finally:
                cancelled.set()
        with tempfile.TemporaryDirectory() as directory:
            owner = Connector(directory, SimpleNamespace())
            owner.transport.reconcile = AsyncMock(side_effect=blocked)
            try:
                with self.assertRaises(asyncio.QueueFull):
                    await asyncio.wait_for(owner.receive_control(Socket(), aiohttp, set()), 2)
                self.assertTrue(cancelled.is_set())
                owner.transport.reconcile.assert_awaited_once()
            finally:
                owner.notifications.close()

    async def test_overflow_keeps_the_authority_recheck_before_reconnect(self):
        entered = asyncio.Event()
        config = {'origin': 'https://cloud.test', 'account_id': 'account', 'gateway_id': 'gateway'}
        class Socket:
            async def __aiter__(self):
                await entered.wait()
                signals = [{'kind': 'access_changed', 'origin': config['origin'],
                            'account_id': config['account_id'], 'device_id': config['gateway_id']}]
                signals += [{'kind': 'directory_changed'}] * 64
                for signal in signals:
                    yield aiohttp.WSMessage(aiohttp.WSMsgType.TEXT, json.dumps(signal), '')
        async def blocked():
            entered.set()
            await asyncio.Event().wait()
        with tempfile.TemporaryDirectory() as directory:
            owner = Connector(directory, SimpleNamespace())
            owner.config = config
            owner.accounts = SimpleNamespace(config=lambda: config)
            owner.transport.reconcile = AsyncMock(side_effect=blocked)
            owner.recheck_access = AsyncMock()
            try:
                with self.assertRaises(asyncio.QueueFull):
                    await asyncio.wait_for(owner.receive_control(Socket(), aiohttp, set()), 2)
                owner.recheck_access.assert_awaited_once_with(authority_only=True)
            finally:
                owner.notifications.close()
