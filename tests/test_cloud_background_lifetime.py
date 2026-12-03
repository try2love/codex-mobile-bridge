"""Idle cloud workers must survive ordinary asyncio timeouts on supported Python."""
import asyncio
import threading
import unittest
from types import SimpleNamespace
from unittest.mock import AsyncMock, patch

from bridge.features.network.cloud_connector import Connector
from bridge.features.network.cloud_web import CloudWeb


class CloudBackgroundLifetimeTests(unittest.IsolatedAsyncioTestCase):
    async def test_web_scope_expiry_is_collected_after_an_idle_timeout(self):
        owner = SimpleNamespace(closed=threading.Event())
        web = CloudWeb(owner)
        current = True
        entry = {'scope': SimpleNamespace(current=lambda: current),
                 'process': SimpleNamespace(returncode=None)}
        web.scopes['scope'] = entry
        web.stop = AsyncMock()
        wait_for = asyncio.wait_for
        waits = 0

        async def short_wait(awaitable, timeout):
            nonlocal current, waits
            waits += 1
            if waits == 1:
                try:
                    return await wait_for(awaitable, .001)
                finally:
                    current = False
            owner.closed.set()
            web.wake.set()
            return await wait_for(awaitable, timeout)

        with patch('bridge.features.network.cloud_web.asyncio.wait_for', short_wait):
            await web.run(None)
        self.assertEqual(waits, 2)
        self.assertEqual(web.scopes, {})
        web.stop.assert_awaited_once_with(entry)

    async def test_detached_transport_rechecks_authority_after_idle_timeout(self):
        checks = 0
        owner = SimpleNamespace(closed=threading.Event(), notification_wake=asyncio.Event(),
            ws=None, transport=SimpleNamespace(active=lambda: True), relay_current=lambda: True,
            gateway=SimpleNamespace(notifications=None))

        async def recheck():
            nonlocal checks
            checks += 1
            if checks == 2:
                owner.closed.set()
                owner.notification_wake.set()

        owner.recheck_access = recheck
        with patch('bridge.features.network.cloud_connector.NOTIFICATION_LOCAL_SCAN', .001):
            await Connector.notification_pump(owner)
        self.assertEqual(checks, 2)

    async def test_cancellation_remains_cancellation(self):
        owner = SimpleNamespace(closed=threading.Event())
        web = CloudWeb(owner)
        web.disconnect = AsyncMock()
        task = asyncio.create_task(web.run(None))
        await asyncio.sleep(0)
        task.cancel()
        with self.assertRaises(asyncio.CancelledError):
            await task
        web.disconnect.assert_awaited_once()


class CloudRuntimeConstructionTests(unittest.TestCase):
    def test_connector_constructs_without_a_loop_and_binds_waiters_to_worker(self):
        import concurrent.futures
        import tempfile
        from pathlib import Path

        def worker(directory):
            connector = Connector(directory, None)
            async def exercise():
                wake = connector.notification_wake
                waiting = asyncio.create_task(wake.wait())
                asyncio.get_running_loop().call_soon(wake.set)
                await asyncio.wait_for(waiting, 1)
                lock = connector.transport.lock
                await lock.acquire()
                queued = asyncio.create_task(lock.acquire())
                await asyncio.sleep(0)
                self.assertFalse(queued.done())
                lock.release()
                await asyncio.wait_for(queued, 1)
                lock.release()
            try:
                asyncio.run(exercise())
            finally:
                connector.notifications.close()

        parent = Path(__file__).resolve().parents[1] / '.tmp'
        parent.mkdir(exist_ok=True)
        with tempfile.TemporaryDirectory(dir=parent) as directory, concurrent.futures.ThreadPoolExecutor(max_workers=1) as pool:
            pool.submit(worker, directory).result(timeout=5)
