import hashlib
import json
import sys
import tempfile
import types
import unittest
from pathlib import Path
from unittest.mock import Mock, patch

from bridge.features.notifications import huawei
from bridge.features.notifications.events import MobileEvents
from bridge.features.notifications.push import MobilePush, send_provider
from bridge.features.notifications.channels import write_json


class HuaweiPushTests(unittest.TestCase):
    def setUp(self):
        self.temp = tempfile.TemporaryDirectory()
        self.addCleanup(self.temp.cleanup)
        self.root = Path(self.temp.name)
        self.account = {'project_id': '123456', 'key_id': 'fixture', 'sub_account': 'fixture-account', 'private_key': 'TEST ONLY'}
        (self.root/'account.json').write_text(json.dumps(self.account))
        self.config = {'credentialsFile': str(self.root/'account.json'), 'category': 'WORK', 'testMessage': True}
        self.device = {'deviceId': '12345678-1234-4234-9234-123456789012', 'kind': 'huawei', 'token': 'fixture-token-1234567890', 'route': 'a'*64}
        self.event = {'streamId': 'b'*32, 'sequence': 7, 'kind': 'attention', 'title': 'private title', 'body': 'secret command', 'threadId': 'private thread', 'host': 'local'}

    def test_payload_minimizes_data_and_matches_native_dedupe(self):
        value = huawei.payload(self.config, self.device, self.event)
        notification = value['payload']['notification']
        key = hashlib.sha256(('a'*64+':'+'b'*32+':7').encode()).hexdigest()
        self.assertEqual(notification['appMessageId'], key)
        self.assertEqual(notification['notifyId'], int(key[:7], 16))
        self.assertFalse(notification['foregroundShow'])
        self.assertEqual(notification['clickAction']['data'], {'bridgePushRoute': 'a'*64, 'bridgePushStream': 'b'*32, 'bridgePushSequence': '7'})
        self.assertNotIn('secret', json.dumps(value))
        self.assertNotIn('private', json.dumps(value))
        self.assertEqual(value['pushOptions']['ttl'], 3600)
        for kind, text in [('completion', '本轮已结束'), ('request', '有任务等待你确认'), ('attention', '运行遇到问题，需要你处理')]:
            self.assertEqual(huawei.payload(self.config, self.device, {**self.event, 'kind': kind})['payload']['notification']['body'], text)

    def test_configuration_is_not_ready_without_keys_or_dependencies(self):
        for config in (None, {}, {'category': 'WORK'}, {**self.config, 'category': 'any/url'}):
            self.assertFalse(huawei.configured(config))
        with patch.object(huawei.importlib.util, 'find_spec', return_value=None):
            self.assertFalse(huawei.configured(self.config))
        with patch.object(huawei.importlib.util, 'find_spec', return_value=True):
            self.assertTrue(huawei.configured(self.config))
        (self.root/'account.json').write_text(json.dumps({**self.account, 'project_id': '../elsewhere'}))
        with self.assertRaises(ValueError): huawei.credentials(self.config)
        for invalid in (None, [], 'not an account'):
            (self.root/'account.json').write_text(json.dumps(invalid))
            self.assertFalse(huawei.configured(self.config))

    def test_signed_v3_fixed_endpoint_and_provider_acknowledgement(self):
        client = Mock(); client.__enter__ = Mock(return_value=client); client.__exit__ = Mock(return_value=False)
        client.post.return_value = types.SimpleNamespace(status_code=200, json=lambda: {'code': '80000000'})
        factory = Mock(return_value=client); encode = Mock(return_value='fixture-jwt')
        with patch.dict(sys.modules, {'httpx': types.SimpleNamespace(Client=factory), 'jwt': types.SimpleNamespace(encode=encode)}):
            send_provider({'huawei': self.config}, self.device, self.event)
            kwargs = client.post.call_args.kwargs
            self.assertEqual(client.post.call_args.args[0], 'https://push-api.cloud.huawei.com/v3/123456/messages:send')
            self.assertFalse(factory.call_args.kwargs['follow_redirects'])
            self.assertEqual(kwargs['headers'], {'Authorization': 'Bearer fixture-jwt', 'push-type': '0'})
            claims = encode.call_args.args[0]
            self.assertEqual(claims['iss'], self.account['sub_account'])
            self.assertEqual(claims['exp']-claims['iat'], 3600)
            self.assertEqual(encode.call_args.kwargs['algorithm'], 'PS256')
            self.assertEqual(encode.call_args.kwargs['headers']['kid'], 'fixture')
            for status, code in [(200, '80300007'), (200, '80100000'), (302, '80000000'), (503, '80000000')]:
                client.post.return_value = types.SimpleNamespace(status_code=status, json=lambda: {'code': code, 'msg': 'secret token'})
                with self.assertRaisesRegex(RuntimeError, '^华为推送服务未接受请求$'):
                    send_provider({'huawei': self.config}, self.device, self.event)

    def test_registration_reuses_revocation_retry_and_private_cursor(self):
        feed = MobileEvents(self.root); sender = Mock()
        push = MobilePush(self.root, feed, sender); push.session_valid = lambda key: key == 'owner'
        write_json(self.root/'mobile-push.json', {'huawei': self.config})
        with patch.object(huawei, 'configured', return_value=True):
            for route in ('https://evil.example', '', '../route'):
                with self.assertRaises(ValueError): push.register({**self.device, 'route': route}, 'owner', 'https://gateway.example')
            push.register(self.device, 'owner', 'https://gateway.example')
        feed.append(['fixture'], {'id': self.device['deviceId'], 'host': 'local'}, 'title', 'body', True)
        sender.side_effect = RuntimeError('secret token'); push.drain(True)
        row = next(iter(push.devices.values())); self.assertEqual(row['cursor'], 0); self.assertNotIn('secret', row['error'])
        row['next'] = 0; sender.side_effect = None; push.drain(True); push.drain(True)
        self.assertEqual(sender.call_count, 2)
        self.assertEqual(next(iter(push.devices.values()))['route'], self.device['route'])
        push.session_valid = lambda key: False; push.drain(True)
        self.assertEqual(push.devices, {})
        with patch.object(huawei, 'configured', return_value=False):
            self.assertEqual(push.register({**self.device, 'enabled': False}, 'owner', 'https://gateway.example'), {'registered': False})


if __name__ == '__main__': unittest.main()
