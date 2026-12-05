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


def encoded(key):
    return base64.b64encode(key).decode('ascii')


class CloudNoticeTests(unittest.TestCase):
    def test_snapshot_and_mark_read_use_local_pins_and_never_need_transport(self):
        with tempfile.TemporaryDirectory() as directory:
            self.exercise_notices(Path(directory))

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
        manager = SimpleNamespace(mobile=mobile, mobile_snapshot=lambda after: {**mobile.read(after), 'enabled': True})
        owner = SimpleNamespace(ws=socket, access_generations={}, access_lock=threading.Lock(),
                                authority_context=lambda: (config, 'fixture', 1),
                                authority_matches=lambda context: context == (config, 'fixture', 1),
                                account_identity=lambda _: (origin, account, gateway),
                                pin=lambda identifier: pin if identifier == binding and permitted else None,
                                accounts=SimpleNamespace(request=cloud_request), notifications=outbox,
                                gateway=SimpleNamespace(notifications=manager),
                                secret={'control_private': encoded(desktop_private), 'preview_private': encoded(b'\x04' * 32)})
        mobile.append(['synthetic-event'], {'id': 'fixture-chat', 'host': 'local'}, 'Example', 'Body', True)
        request = str(uuid.uuid4())
        signal = {'origin': origin, 'device_id': gateway, 'account_id': account, 'binding_id': binding,
                  'request_id': request, 'operation': 'snapshot', 'access_revision': 4, 'ciphertext': ''}
        asyncio.run(reply(owner, socket, signal))
        status = rows[-1][2]
        self.assertEqual(status['status'], 200)
        self.assertNotIn('fixture-chat', str(status))
        ciphertext = status['ciphertext']
        value = json.loads(open_notice(origin, binding, request, 'snapshot_reply', phone_private, desktop_public, ciphertext))
        self.assertEqual(value['events'][0]['threadId'], 'fixture-chat')
        self.assertTrue(value['events'][0]['unread'])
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
