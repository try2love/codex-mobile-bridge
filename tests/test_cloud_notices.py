import asyncio
import base64
import json
import tempfile
import threading
import time
import unittest
import uuid
from pathlib import Path
from types import SimpleNamespace

from bridge.features.network.cloud_crypto import open_notice, public_key, seal_notice
from bridge.features.network.cloud_notices import reply
from bridge.features.notifications.cloud import CloudNotifications
from bridge.features.notifications.events import MobileEvents
from bridge.features.updates.mobile import MobileUpdates


def encoded(key):
    return base64.b64encode(key).decode('ascii')


class CloudNoticeTests(unittest.TestCase):
    def test_snapshot_and_mark_read_use_local_pins_and_never_need_transport(self):
        directory = tempfile.TemporaryDirectory()
        self.addCleanup(directory.cleanup)
        self.exercise_notices(Path(directory.name))

    def exercise_notices(self, directory):
        origin = 'https://relay.example.test'
        binding, gateway, account = (str(uuid.uuid4()) for _ in range(3))
        config = {'origin': origin, 'gateway_id': gateway, 'account_id': account}
        phone_private, desktop_private = b'\x07' * 32, b'\x09' * 32
        phone_public, desktop_public = public_key(phone_private), public_key(desktop_private)
        pin = {'gateway_id': gateway, 'mobile_public_key': encoded(phone_public),
               'preview_public_key': encoded(public_key(b'\x05' * 32))}
        socket = SimpleNamespace(closed=False)
        rows, permitted = [], True

        def cloud_request(origin_value, path, method, value, token):
            self.assertEqual((origin_value, token), (origin, 'fixture'))
            rows.append((path, method, value))
            if method == 'GET':
                self.assertEqual(path, '/v1/gateway/bindings/' + binding)
                return {'id': binding, 'gateway_id': gateway, 'status': 'active', 'access_revision': 4,
                        'mobile_public_key': encoded(phone_public)}
            self.assertTrue(path.startswith('/v1/gateway/notifications/' + binding + '/reply/'))

        outbox = CloudNotifications(directory)
        self.addCleanup(outbox.close)
        mobile = MobileEvents(directory)
        manager = SimpleNamespace(mobile=mobile, mobile_snapshot=lambda after: {**mobile.read(after, include_title=True), 'enabled': True})
        updates = MobileUpdates(directory)
        self.addCleanup(updates.close)
        updates.announcements.fetch = lambda: [{'version': '2.2.3', 'notes': 'Fixture release', 'size': 123,
                                               'sha256': 'a' * 64, 'prerelease': False}]
        updates.announcements.refresh()
        owner = SimpleNamespace(ws=socket, access_generations={}, access_lock=threading.Lock(),
                                authority_context=lambda: (config, 'fixture', 1),
                                authority_matches=lambda context: context == (config, 'fixture', 1),
                                account_identity=lambda _: (origin, account, gateway),
                                pin=lambda identifier: pin if identifier == binding and permitted else None,
                                accounts=SimpleNamespace(request=cloud_request), notifications=outbox,
                                gateway=SimpleNamespace(notifications=manager, mobile_updates=updates),
                                secret={'control_private': encoded(desktop_private), 'preview_private': encoded(b'\x04' * 32)})
        mobile.append(['synthetic-event'], {'id': 'fixture-chat', 'host': 'local'}, 'Example', 'Body', True,
                      session_title='Private chat name')
        request = str(uuid.uuid4())
        signal = {'origin': origin, 'device_id': gateway, 'account_id': account, 'binding_id': binding,
                  'request_id': request, 'operation': 'snapshot', 'access_revision': 4, 'ciphertext': ''}
        asyncio.run(reply(owner, socket, signal))
        status = rows[-1][2]
        self.assertEqual(status['status'], 200)
        self.assertNotIn('fixture-chat', str(status))
        self.assertNotIn('Private chat name', str(status))
        ciphertext = status['ciphertext']
        value = json.loads(open_notice(origin, binding, request, 'snapshot_reply', phone_private, desktop_public, ciphertext))
        self.assertEqual(value['events'][0]['threadId'], 'fixture-chat')
        self.assertEqual(value['events'][0]['sessionTitle'], 'Private chat name')
        self.assertTrue(value['events'][0]['unread'])
        self.assertEqual(value['appUpdate']['releases'][0]['version'], '2.2.3')
        self.assertNotIn('Fixture release', str(status))
        self.assertGreater(value['events'][0]['notification_expires_at'], time.time())
        with self.assertRaises(Exception):
            open_notice(origin, binding, str(uuid.uuid4()), 'snapshot_reply', phone_private, desktop_public, ciphertext)

        request = str(uuid.uuid4())
        marker = {'provider': 'all', 'streamId': value['streamId'], 'through': value['cursor']}
        sealed = seal_notice(origin, binding, request, 'read', phone_private, desktop_public, json.dumps(marker).encode())
        read_signal = {**signal, 'operation': 'read', 'request_id': request, 'ciphertext': sealed}
        asyncio.run(reply(owner, socket, {**read_signal, 'account_id': str(uuid.uuid4())}))
        self.assertTrue(mobile.read()['events'][0]['unread'])
        permitted = False
        asyncio.run(reply(owner, socket, read_signal))
        self.assertEqual(rows[-1][2], {'status': 403, 'ciphertext': ''})
        self.assertTrue(mobile.read()['events'][0]['unread'])
        permitted = True
        asyncio.run(reply(owner, socket, read_signal))
        self.assertEqual(rows[-1][2]['status'], 200)
        self.assertFalse(mobile.read()['events'][0]['unread'])
        self.assertEqual(json.loads(open_notice(origin, binding, request, 'read_reply', phone_private, desktop_public,
                                               rows[-1][2]['ciphertext']))['cursor'], value['cursor'])

        home = 'codex:' + 'b' * 32
        for host in ('local', 'remote', home, 'desktop:claude'):
            mobile.append([host], {'id': 'fixture-chat', 'host': host}, 'Example', 'Body', True)
        marker = {'provider': 'codex', 'entry': 'codex', 'streamId': value['streamId'], 'through': mobile.checkpoint()['cursor']}
        mobile.append(['later'], {'id': 'other', 'host': 'local'}, 'Example', 'Body', True)
        for change, code in [({'entry': None}, 409), ({'entry': 'all'}, 409), ({'provider': 'claude'}, 409),
                             ({'host': 'local', 'threadId': 'other'}, 409), ({}, 200)]:
            request = str(uuid.uuid4())
            sealed = seal_notice(origin, binding, request, 'read', phone_private, desktop_public,
                                 json.dumps({**marker, **change}).encode())
            asyncio.run(reply(owner, socket, {**read_signal, 'request_id': request, 'ciphertext': sealed}))
            self.assertEqual(rows[-1][2]['status'], code, change)
        self.assertEqual([row['unread'] for row in mobile.read()['events']], [False, False, False, True, True, True])


class CloudNoticeWakeTests(unittest.IsolatedAsyncioTestCase):
    async def test_inbox_change_wakes_pump_without_waiting_for_scan_and_unsubscribes(self):
        from unittest.mock import patch
        from bridge.features.network.cloud_connector import Connector
        with tempfile.TemporaryDirectory() as directory:
            mobile = MobileEvents(directory)
            manager = SimpleNamespace(mobile=mobile, data_dir=directory)
            connector = Connector(directory, SimpleNamespace(notifications=manager))
            connector.ws = SimpleNamespace(closed=False)
            connector.relay_current = lambda: True
            observed = asyncio.Queue()
            async def recheck():
                observed.put_nowait(mobile.version())
            connector.recheck_access = recheck
            with patch('bridge.features.network.cloud_connector.NOTIFICATION_LOCAL_SCAN', 60):
                task = asyncio.create_task(connector.notification_pump())
                try:
                    self.assertEqual(await asyncio.wait_for(observed.get(), 1), 0)
                    await asyncio.to_thread(mobile.append, ['event'], {'id': 'chat', 'host': 'local'}, 'Title', 'Body', True)
                    self.assertEqual(await asyncio.wait_for(observed.get(), 1), 1)
                    # An explicit invalidation still checks authorization even without a new event.
                    connector.notification_wake.set()
                    self.assertEqual(await asyncio.wait_for(observed.get(), 1), 1)
                finally:
                    task.cancel()
                    await asyncio.gather(task, return_exceptions=True)
                    connector.notifications.close()
            self.assertFalse(mobile.listeners)
            connector.notification_wake.clear()
            mobile.changed()
            await asyncio.sleep(0)
            self.assertFalse(connector.notification_wake.is_set())


class CloudNoticeHintTimingTests(unittest.IsolatedAsyncioTestCase):
    async def test_empty_change_hint_precedes_slow_authority_fetch(self):
        from bridge.features.network.cloud_account import scope
        from bridge.features.network.cloud_connector import Connector
        from bridge.features.notifications.channels import write_json
        with tempfile.TemporaryDirectory() as root:
            config = {'origin':'https://cloud.example.test', 'account_id':str(uuid.uuid4()), 'gateway_id':str(uuid.uuid4())}
            binding = str(uuid.uuid4())
            write_json(Path(root)/'cloud-bindings.json', {scope(config['origin'],config['account_id']):{binding:{}}})
            mobile = MobileEvents(root)
            manager = SimpleNamespace(mobile=mobile,data_dir=root,mobile_snapshot=lambda after: {})
            connector = Connector(root, SimpleNamespace(notifications=manager))
            connector.config=config;connector.secret={'preview_private':encoded(b'x'*32)}
            connector.accounts.config=lambda:config
            connector.accounts.secret=lambda config:{'device_token':'fixture'}
            connector.authority_matches=lambda context:True
            connector.pin=lambda identifier: {'allowed':True} if identifier==binding else None
            connector.notification_feed=True
            connector.notifications.drain=lambda *args:None
            hint, reading, release = threading.Event(), threading.Event(), threading.Event()
            def request(path, method='GET', value=None):
                if path.endswith('/changed'):
                    self.assertEqual(value, {'binding_ids':[binding]})
                    hint.set();return {}
                reading.set();release.wait(2);return {'bindings':[]}
            connector.accounts.device_request=request
            task=asyncio.create_task(asyncio.to_thread(connector.drain_notifications))
            try:
                self.assertTrue(await asyncio.to_thread(reading.wait,1))
                self.assertTrue(hint.is_set(), 'Notification hint is held behind a redundant authority roundtrip')
            finally:
                release.set();await task;connector.notifications.close()
