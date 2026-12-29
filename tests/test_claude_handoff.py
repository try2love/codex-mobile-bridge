"""Synthetic receipts for an idle Claude renderer handoff."""
import asyncio
import json
import tempfile
import threading
import time
import unittest
from pathlib import Path
from unittest.mock import patch

from bridge.clients.claude.mailbox import CONNECTOR_REVISION, FileDesktop
from bridge.clients.errors import BridgeUnavailable, HistoryPageTooLarge

ROOT = Path(__file__).resolve().parents[1]


class ClaudeHandoff(unittest.IsolatedAsyncioTestCase):
    async def asyncSetUp(self):
        self.temp = tempfile.TemporaryDirectory(dir=ROOT/'.tmp')
        self.addCleanup(self.temp.cleanup)
        self.directory = Path(self.temp.name)
        self.desktop = FileDesktop(self.directory, 'fixture-token')
        self.addCleanup(self.desktop.close)
        self.reply(seq=0)

    def reply(self, **fields):
        value = {'generation': self.desktop.generation, 'timestamp': time.time(),
                 'connected': True, 'connectorRevision': CONNECTOR_REVISION,
                 'surfaces': {'code': ['getAll', 'sendMessage']}, **fields}
        (self.directory/'response.json').write_text(self.desktop.pack(value), encoding='utf-8')

    def request(self):
        for _ in range(50):
            try:
                return json.loads(json.loads((self.directory/'request.json').read_text(encoding='utf-8'))['payload'])
            except PermissionError:
                time.sleep(.01)
        return json.loads(json.loads((self.directory/'request.json').read_text(encoding='utf-8'))['payload'])

    async def wait_request(self, kind):
        for _ in range(100):
            if self.request()['type'] == kind:
                return self.request()
            await asyncio.sleep(.01)
        self.fail('request type not observed: '+kind)

    async def test_different_revision_cannot_confirm_a_write_or_release_the_mailbox(self):
        call = asyncio.create_task(self.desktop.call('code', 'sendMessage', 'session', 'text', timeout=2))
        request = await self.wait_request('request')
        self.assertEqual(request['connectorRevision'], CONNECTOR_REVISION)
        self.reply(seq=request['seq'], done=True, result=True, connectorRevision=CONNECTOR_REVISION-1)
        with self.assertRaises(BridgeUnavailable):
            await call
        self.assertIn(request['seq'], self.desktop.unconfirmed_mutations)
        self.assertEqual(self.request(), request)
        self.reply(seq=request['seq'], done=True, result=True)
        self.assertTrue(self.desktop.connected)
        await self.wait_request('idle')
        self.reply(seq=request['seq'], connected=False, handoffId='invalid', connectorRevision=None)
        await asyncio.sleep(.3)
        self.assertEqual(self.request()['type'], 'idle')
        self.assertFalse(self.desktop.stopped)

    async def test_confirmed_result_is_acknowledged_before_an_idle_handoff(self):
        call = asyncio.create_task(self.desktop.call('code', 'getAll', timeout=1))
        request = await self.wait_request('request')
        self.reply(seq=request['seq'], done=True, result=[])
        self.assertEqual(await call, [])
        self.assertEqual(self.request()['type'], 'idle')
        self.assertEqual(self.request()['seq'], request['seq'])
        self.reply(seq=request['seq'], done=True, result=[], connected=False,
                   handoffId='offer-1')
        acknowledgement = await self.wait_request('handoff-ack')
        self.assertEqual(acknowledgement['handoffId'], 'offer-1')
        self.assertTrue(self.desktop.stopped)
        with self.assertRaises(BridgeUnavailable):
            await self.desktop.call('code', 'sendMessage', 'session', 'text')
        self.assertEqual(self.request(), acknowledgement)
        self.desktop.close()
        self.assertEqual(self.request(), acknowledgement)

    async def test_only_explicit_paged_detail_size_errors_allow_smaller_reads(self):
        for options, signal, expected in (([{'historyLimit': 20}], True, HistoryPageTooLarge),
                                          ([{'historyLimit': 20}], False, BridgeUnavailable),
                                          ([], True, BridgeUnavailable)):
            self.reply(seq=self.desktop.seq, surfaces={'code': ['mobileDetail', 'mobileHistory']})
            call = asyncio.create_task(self.desktop.call('code', 'mobileDetail', 'session', *options, timeout=2))
            request = await self.wait_request('request')
            self.reply(seq=request['seq'], done=True, historyPageTooLarge=signal,
                       error='会话内容超过 32 MiB，请在桌面查看')
            with self.assertRaises(BridgeUnavailable) as failure:
                await call
            self.assertIs(type(failure.exception), expected)
            self.assertEqual(self.request()['type'], 'idle')

    async def test_known_workspace_trust_rejection_is_acknowledged_without_hiding_unknown_errors(self):
        self.reply(seq=0, surfaces={'code': ['start', 'mobileFork']})
        call = asyncio.create_task(self.desktop.call('code', 'start', {}, timeout=1))
        request = await self.wait_request('request')
        self.reply(seq=request['seq'], done=True,
                   error="Error invoking remote method '$eipc_message$_5c55def3-2e9e-44fa-af10-a18b58800855_$_claude.web_$_LocalSessions_$_start': WorkspaceTrustError: Workspace requires trust approval before starting a session. [ccdErrorCategory:trust_required]")
        with self.assertRaisesRegex(BridgeUnavailable, 'requires trust'):
            await call
        self.assertEqual(self.desktop.unconfirmed_mutations, set())
        self.assertEqual(self.request()['type'], 'idle')
        self.reply(seq=request['seq'], surfaces={'code': ['start', 'mobileFork']})
        call = asyncio.create_task(self.desktop.call('code', 'mobileFork', 'parent', {}, timeout=1))
        request = await self.wait_request('request')
        self.reply(seq=request['seq'], done=True,
                   error='Workspace requires trust approval before starting a session.')
        with self.assertRaises(BridgeUnavailable):
            await call
        self.assertEqual(self.desktop.unconfirmed_mutations, {request['seq']})

    async def test_uncertain_mutation_blocks_handoff_and_keeps_request(self):
        with self.assertRaisesRegex(BridgeUnavailable, '响应超时'):
            await self.desktop.call('code', 'sendMessage', 'session', 'text', timeout=.03)
        request = self.request()
        self.assertEqual(request['type'], 'request')
        self.assertEqual(self.desktop.unconfirmed_mutations, {request['seq']})
        self.reply(seq=request['seq'], done=True, error='结果待核对', connected=False,
                   handoffId='offer-2')
        await asyncio.sleep(.35)
        self.assertFalse(self.desktop.stopped)
        self.assertEqual(self.request(), request)

    async def test_late_success_acknowledges_only_the_matching_request(self):
        with self.assertRaisesRegex(BridgeUnavailable, '响应超时'):
            await self.desktop.call('code', 'sendMessage', 'session', 'text', timeout=.03)
        request = self.request()
        self.reply(seq=request['seq'], done=True, result=True)
        idle = await self.wait_request('idle')
        self.assertEqual(idle['seq'], request['seq'])
        self.assertEqual(self.desktop.unconfirmed_mutations, set())

    async def test_cancelling_during_idle_write_keeps_lock_until_write_finishes(self):
        original = self.desktop.write
        entered, release = threading.Event(), threading.Event()
        def held(value):
            if value.get('type') == 'idle' and value.get('seq') == 1:
                entered.set()
                release.wait(2)
            return original(value)
        with patch.object(self.desktop, 'write', side_effect=held):
            call = asyncio.create_task(self.desktop.call('code', 'getAll', timeout=1))
            request = await self.wait_request('request')
            self.reply(seq=request['seq'], done=True, result=[])
            for _ in range(100):
                if entered.is_set(): break
                await asyncio.sleep(.01)
            self.assertTrue(entered.is_set())
            call.cancel()
            self.reply(seq=request['seq'], done=True, result=[], connected=False,
                       handoffId='offer-3')
            await asyncio.sleep(.3)
            self.assertTrue(self.desktop.lock.locked())
            self.assertFalse(self.desktop.stopped)
            release.set()
            with self.assertRaises(asyncio.CancelledError):
                await call
            acknowledgement = await self.wait_request('handoff-ack')
            self.assertEqual(acknowledgement['handoffId'], 'offer-3')

    async def test_close_fences_an_inflight_and_a_queued_idle_write(self):
        entered, release = threading.Event(), threading.Event()
        closing, stopped = threading.Event(), threading.Event()
        original = self.desktop.write
        idle = {'generation': self.desktop.generation, 'type': 'idle', 'seq': 0}

        def hold_idle(value):
            if value['type'] == 'idle':
                entered.set()
                if not release.wait(3):
                    raise TimeoutError('idle write was not released')
            original(value)
            if value['type'] == 'stop':
                stopped.set()

        def close():
            closing.set()
            self.desktop.close()

        with patch.object(self.desktop, 'write', side_effect=hold_idle):
            writer = asyncio.create_task(self.desktop._write_locked(idle))
            try:
                self.assertTrue(await asyncio.to_thread(entered.wait, 1))
                shutdown = asyncio.create_task(asyncio.to_thread(close))
                self.assertTrue(await asyncio.to_thread(closing.wait, 1))
                await asyncio.to_thread(stopped.wait, .2)
            finally:
                release.set()
            await asyncio.gather(writer, shutdown)
        self.assertEqual(self.request()['type'], 'stop')
        with self.assertRaises(OSError):
            await self.desktop._write_locked(idle)
        self.assertEqual(self.request()['type'], 'stop')

    async def test_failed_idle_write_does_not_stop_the_monitor(self):
        original = self.desktop.write
        def failed(value):
            if value.get('type') == 'idle' and value.get('seq') == 1:
                raise OSError('fixture write failure')
            return original(value)
        with patch.object(self.desktop, 'write', side_effect=failed):
            call = asyncio.create_task(self.desktop.call('code', 'getAll', timeout=1))
            request = await self.wait_request('request')
            self.reply(seq=request['seq'], done=True, result=[])
            self.assertEqual(await call, [])
            self.reply(seq=request['seq'], done=True, result=[], connected=False,
                       handoffId='offer-4')
            await asyncio.sleep(.35)
            self.assertFalse(self.desktop.monitor.done())
            self.assertFalse(self.desktop.stopped)
            self.assertEqual(self.request()['type'], 'request')

    async def test_cancelling_request_write_preserves_uncertain_mutation(self):
        original = self.desktop.write
        entered, release = threading.Event(), threading.Event()
        def held(value):
            if value.get('type') == 'request':
                entered.set()
                release.wait(2)
            return original(value)
        with patch.object(self.desktop, 'write', side_effect=held):
            call = asyncio.create_task(self.desktop.call('code', 'sendMessage',
                                                         'session', 'text', timeout=1))
            for _ in range(100):
                if entered.is_set(): break
                await asyncio.sleep(.01)
            self.assertTrue(entered.is_set())
            call.cancel()
            self.reply(seq=0, connected=False, handoffId='offer-5')
            await asyncio.sleep(.3)
            self.assertTrue(self.desktop.lock.locked())
            self.assertFalse(self.desktop.stopped)
            release.set()
            with self.assertRaises(asyncio.CancelledError):
                await call
            await asyncio.sleep(.3)
            self.assertEqual(self.request()['type'], 'request')
            self.assertEqual(self.desktop.unconfirmed_mutations, {1})
            self.assertFalse(self.desktop.stopped)


if __name__ == '__main__':
    unittest.main()
