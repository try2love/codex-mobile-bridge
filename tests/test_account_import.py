import base64
import json
import os
import time
import socket
import threading
import unittest
from http.server import BaseHTTPRequestHandler, ThreadingHTTPServer
from unittest.mock import Mock, patch

import test_accounts
from bridge.features.accounts.models import model_ids
from bridge.features.accounts.accounts import private_json


class ImportTests(unittest.TestCase):
    setUp = test_accounts.AccountsTests.setUp
    tearDown = test_accounts.AccountsTests.tearDown

    def scan(self, config, env=None):
        rpc = Mock();rpc.request.return_value = {'config': config}
        with patch('bridge.features.accounts.accounts.ManagedRPC') as cls, patch.dict(os.environ, env or {}, clear=True):
            cls.return_value.__enter__.return_value = rpc
            return self.manager.scan({})

    def config(self, **provider):
        return {'model': 'model-a', 'model_providers': {'custom': {
            'base_url': 'https://fixture.invalid/v1', 'experimental_bearer_token': 'fixture-key', **provider}},
            'profiles': {'second': {'model_provider': 'custom', 'model': 'model-b'}}}

    def identify(self, config, account=None, *, routing=None):
        rpc = Mock()
        def read(method, params):
            if method == 'config/read':
                return {'config': config}
            return {'account': account, 'requiresOpenaiAuth': True, 'workspaceRouting': routing}
        rpc.request.side_effect = read
        native = patch('bridge.features.accounts.accounts.ManagedRPC')
        self.addCleanup(native.stop)
        native.start().return_value.__enter__.return_value = rpc
        self.manager.info.probe()
        status = self.manager.desktop_status()
        self.assertFalse(status['activeId'])
        self.assertFalse(status['externalChange'])
        return {'action': 'scanCurrent', 'kind': status['current']['kind'], 'revision': status['managementRevision']}

    def test_current_import_uses_selected_profile_without_scanning_siblings_or_switching(self):
        config = dict(self.config(), profile='second')
        config['model_providers']['other'] = {'base_url': 'https://other.invalid', 'experimental_bearer_token': 'other-key'}
        before = self.manager.snapshot_files()
        request = self.identify(config)
        with patch('bridge.features.accounts.accounts.model_ids', side_effect=AssertionError('no model request')):
            result = self.manager.control(request)
            row, = result['discovery']['candidates']
            self.assertEqual(row['model'], 'model-b')
            self.assertNotIn('fixture-key', json.dumps(result))
            self.assertNotIn('other.invalid', json.dumps(result))
            saved = self.manager.control({'action': 'import', 'candidateId': row['id'], 'name': 'My API'})
        self.assertEqual(saved['current']['id'], saved['accounts'][0]['id'])
        self.assertEqual(saved['current']['name'], 'My API')
        self.assertEqual(self.manager.snapshot_files(), before)
        self.assertIsNone(self.manager.index['activeId'])
        self.assertNotIn('fixture-key', json.dumps(saved))
        with self.assertRaises(ValueError):
            self.manager.control(request)

    def test_current_import_rechecks_native_login_before_saving(self):
        claims = base64.urlsafe_b64encode(b'{"sub":"native","email":"me@example.test"}').decode().rstrip('=')
        private_json(self.home/'auth.json', {'tokens': {'account_id': 'org', 'id_token': 'e30.'+claims+'.sig',
                     'access_token': 'access-secret', 'refresh_token': 'refresh-secret'}})
        config = {}
        account = {'type': 'chatgpt', 'email': 'me@example.test'}
        request = self.identify(config, account)
        account['email'] = 'another@example.test'
        with self.assertRaises(ValueError):
            self.manager.control(request)
        account['email'] = 'me@example.test'
        config['cli_auth_credentials_store'] = 'keyring'
        with self.assertRaises(ValueError):
            self.manager.control(request)
        config.clear()
        before = self.manager.snapshot_files()
        preview = self.manager.control(request)
        self.assertNotIn('secret', json.dumps(preview))
        row, = preview['discovery']['candidates']
        saved = self.manager.control({'action': 'import', 'candidateId': row['id']})
        self.assertEqual(saved['current']['id'], saved['accounts'][0]['id'])
        self.assertEqual(self.manager.snapshot_files(), before)
        self.assertNotIn('secret', json.dumps(saved))

    def test_official_login_can_be_saved_separately_while_using_a_custom_api(self):
        claims = base64.urlsafe_b64encode(b'{"sub":"native","email":"me@example.test"}').decode().rstrip('=')
        private_json(self.home/'auth.json', {'tokens': {'account_id': 'org', 'id_token': 'e30.'+claims+'.sig',
                     'access_token': 'access-secret', 'refresh_token': 'refresh-secret'}})
        config = dict(self.config(), profile='second')
        route = {'backendOrigin': 'https://chatgpt.com'}
        request = self.identify(config, {'type': 'chatgpt', 'email': 'me@example.test'}, routing=route)
        before = self.manager.snapshot_files()
        api, = self.manager.control(request)['discovery']['candidates']
        status = self.manager.control({'action': 'import', 'candidateId': api['id']})
        self.assertEqual(status['current']['kind'], 'api')
        self.assertTrue(status['loginAccount']['transient'])
        official = {**request, 'kind': 'chatgpt', 'accountKey': status['loginAccount']['accountKey']}
        with self.assertRaises(ValueError):
            self.manager.control({**official, 'accountKey': 'old'})
        route['backendOrigin'] = 'https://other.invalid'
        with self.assertRaises(ValueError):
            self.manager.control(official)
        route['backendOrigin'] = 'https://chatgpt.com'
        login, = self.manager.control(official)['discovery']['candidates']
        self.assertEqual(login['kind'], 'chatgpt')
        saved = self.manager.control({'action': 'import', 'candidateId': login['id']})
        self.assertEqual(saved['activeId'], status['activeId'])
        self.assertEqual(saved['loginAccount']['id'], saved['accounts'][1]['id'])
        self.assertEqual(self.manager.snapshot_files(), before)
        self.assertNotIn('secret', json.dumps(saved))
        self.assertNotIn('fixture-key', json.dumps(saved))

    def test_current_import_blocks_unsupported_provider_stale_selection_and_external_management(self):
        config = dict(self.config(), profile='second')
        request = self.identify(config)
        with self.assertRaises(ValueError):
            self.manager.control({**request, 'source': str(self.root)})
        config['model_providers']['custom']['http_headers'] = {'x-test': 'one'}
        with self.assertRaisesRegex(ValueError, '额外请求'):
            self.manager.control(request)
        del config['model_providers']['custom']['http_headers']
        candidate, = self.manager.control(request)['discovery']['candidates']
        self.manager.index['accessManagement'] = 'external'
        with self.assertRaises(ValueError):
            self.manager.control({'action': 'import', 'candidateId': candidate['id']})
        self.manager.index['accessManagement'] = 'auto'
        (self.home/'config.toml').write_text('# replaced')
        with self.assertRaises(ValueError):
            self.manager.control(request)
        with self.assertRaises(ValueError):
            self.manager.control({'action': 'import', 'candidateId': candidate['id']})
        self.assertEqual(self.manager.index['accounts'], [])

    def test_scan_import_profiles_and_deduplicate_without_changing_current_login(self):
        before = self.manager.snapshot_files()
        result = self.scan(self.config())
        rows = result['discovery']['candidates']
        self.assertEqual([r['model'] for r in rows], ['model-a', 'model-b'])
        self.assertNotIn('fixture-key', json.dumps(result))
        self.assertNotIn('discovery', self.manager.public())
        for row in rows:
            self.manager.control({'action': 'import', 'candidateId': row['id']})
            self.manager.control({'action': 'import', 'candidateId': row['id']})
        self.assertEqual(len(self.manager.index['accounts']), 2)
        self.assertIsNone(self.manager.index['activeId'])
        self.assertEqual(self.manager.snapshot_files(), before)
        self.assertTrue(all(r['imported'] for r in self.manager.desktop_status()['discovery']['candidates']))

    def test_official_file_import_does_not_return_tokens_or_overwrite_source(self):
        claims = base64.urlsafe_b64encode(json.dumps({'sub':'user', 'email':'fixture@example.test'}).encode()).decode().rstrip('=')
        auth = {'tokens': {'account_id':'org', 'id_token':'e30.'+claims+'.sig', 'access_token':'access-secret', 'refresh_token':'refresh-secret'}}
        private_json(self.home/'auth.json', auth)
        before = (self.home/'auth.json').read_bytes()
        row = self.scan({})['discovery']['candidates'][0]
        result = self.manager.import_account({'candidateId':row['id']})
        self.assertEqual(result['accounts'][0]['email'],'fixture@example.test')
        self.assertNotIn('secret', json.dumps(result))
        self.assertEqual((self.home/'auth.json').read_bytes(),before)
        saved = json.loads((self.manager.directory(result['accounts'][0]['id'])/'auth.json').read_text())
        self.assertEqual(saved['tokens'],auth['tokens'])
        self.manager.import_account({'candidateId':row['id']})
        self.assertEqual(len(self.manager.index['accounts']),1)

    def test_explicit_auth_file_is_previewed_without_cli_or_sibling_files_and_rechecked(self):
        claims = base64.urlsafe_b64encode(json.dumps({'sub': 'fixture', 'email': 'fixture@example.test'}).encode()).decode().rstrip('=')
        auth = {'tokens': {'account_id': 'org', 'id_token': 'e30.'+claims+'.sig',
                           'access_token': 'access-secret', 'refresh_token': 'refresh-secret'}}
        path = self.root/'fixture-auth.json'
        private_json(path, auth)
        before = self.manager.snapshot_files()
        with patch('bridge.features.accounts.accounts.ManagedRPC', side_effect=AssertionError('folder scan')):
            value = self.manager.control({'action': 'scanAuth', 'source': str(path)})
            row, = value['discovery']['candidates']
            self.assertEqual(row['email'], 'fixture@example.test')
            self.assertFalse(row['imported'])
            self.assertNotIn('secret', json.dumps(value))
            self.assertNotIn('auth', self.manager.candidates[row['id']])
            self.assertNotIn('discovery', self.manager.public())
            self.assertEqual(self.manager.index['accounts'], [])
            private_json(path, {**auth, 'last_refresh': 'changed'})
            with self.assertRaisesRegex(ValueError, '重新选择'):
                self.manager.control({'action': 'import', 'candidateId': row['id']})
            updated = self.manager.scan_auth({'source': str(path)})['discovery']['candidates'][0]
            self.manager.control({'action': 'import', 'candidateId': updated['id']})
            duplicate = self.manager.scan_auth({'source': str(path)})['discovery']['candidates'][0]
            self.assertTrue(duplicate['imported'])
            self.assertEqual(self.manager.snapshot_files(), before)
            self.assertIsNone(self.manager.index['activeId'])
            self.assertEqual(len(self.manager.index['accounts']), 1)

    def test_rejects_unsafe_or_non_login_files_before_import(self):
        path = self.root/'login.json'
        for blob in ('{}', '[]', '{"tokens":"secret"}', '{"OPENAI_API_KEY":"temp"}', 'x'*262145):
            path.write_text(blob)
            with self.assertRaisesRegex(ValueError, 'auth.json'):
                self.manager.scan_auth({'source': str(path)})
        self.assertFalse(self.manager.index['accounts'])

    def test_missing_environment_and_extra_headers_are_reported_without_partial_import(self):
        for definition in ({'env_key':'MISSING'}, {'http_headers':{'X-Extra':'fixture'}}, {'wire_api':'chat'}):
            row = self.scan(self.config(**definition))['discovery']['candidates'][0]
            self.assertFalse(row['canImport'])
            with self.assertRaises(ValueError):self.manager.import_account({'candidateId':row['id']})
        row = self.scan(self.config(env_key='API_TOKEN'), {'API_TOKEN':'env-secret'})['discovery']['candidates'][0]
        self.assertTrue(row['canImport'])
        self.manager.import_account({'candidateId':row['id']})
        saved = self.manager.index['accounts'][0]
        self.assertEqual(json.loads((self.manager.directory(saved['id'])/'api.json').read_text())['key'],'env-secret')

    def test_source_change_blocks_import_and_models_until_rescan(self):
        row = self.scan(self.config())['discovery']['candidates'][0]
        (self.home/'config.toml').write_text('# updated')
        for method in (self.manager.import_account,self.manager.models):
            with self.assertRaisesRegex(ValueError,'重新扫描'):method({'candidateId':row['id']})

    def test_models_use_saved_or_scanned_secret_but_return_only_model_ids(self):
        row = self.scan(self.config())['discovery']['candidates'][0]
        with patch('bridge.features.accounts.accounts.model_ids', return_value=['model-a']) as lookup:
            result=self.manager.models({'candidateId':row['id']})
            lookup.assert_called_once_with('https://fixture.invalid/v1','fixture-key')
            self.assertEqual(result['models'],['model-a'])
            self.assertNotIn('fixture-key',json.dumps(result))
        self.manager.import_account({'candidateId':row['id']})
        saved=self.manager.index['accounts'][0]
        with patch('bridge.features.accounts.accounts.model_ids', return_value=['model-a']) as lookup:
            self.manager.models({'id':saved['id'],'baseUrl':saved['baseUrl'],'apiKey':''})
            lookup.assert_called_once_with(saved['baseUrl'],'fixture-key')

    def test_keychain_notice_and_missing_model_can_be_completed_on_import(self):
        result=self.scan({'cli_auth_credentials_store':'keyring'})
        self.assertIsNotNone(result['discovery']['notice'])
        config=self.config();config.pop('model');config.pop('profiles')
        row=self.scan(config)['discovery']['candidates'][0]
        self.assertTrue(row['canImport'])
        with self.assertRaisesRegex(ValueError,'模型 ID'):self.manager.import_account({'candidateId':row['id']})
        result=self.manager.import_account({'candidateId':row['id'],'model':'selected-model'})
        self.assertEqual(result['accounts'][0]['model'],'selected-model')


class ModelHTTPTests(unittest.TestCase):
    def setUp(self):
        self.requests=[];self.extra_headers=[];self.status=200;self.body={'data':[{'id':'z'},{'id':'a'},{'id':'a'},{'id':'bad\nmodel'}]}
        owner=self
        class Handler(BaseHTTPRequestHandler):
            def do_GET(self):
                owner.requests.append((self.path,self.headers.get('Authorization')))
                owner.extra_headers.append((self.headers.get('x-api-key'),self.headers.get('anthropic-version')))
                self.send_response(owner.status)
                if owner.status==302:self.send_header('Location','/credential-leak')
                body=json.dumps(owner.body).encode()
                self.send_header('Content-Type','application/json')
                self.send_header('Content-Length',str(len(body)))
                self.send_header('Connection','close')
                self.end_headers();self.wfile.write(body)
            def log_message(self,*args):pass
        self.server=ThreadingHTTPServer(('127.0.0.1',0),Handler)
        self.thread=threading.Thread(target=self.server.serve_forever,daemon=True);self.thread.start()
        time.sleep(.05)
        deadline=time.monotonic()+2
        while time.monotonic()<deadline:
            try:
                with socket.create_connection(('127.0.0.1',self.server.server_port),timeout=.1):break
            except OSError:
                if time.monotonic()>=deadline:raise
                time.sleep(.02)
        self.url='http://127.0.0.1:'+str(self.server.server_port)+'/v1'

    def tearDown(self):
        self.server.shutdown();self.server.server_close();self.thread.join()

    def test_real_http_uses_bearer_and_returns_sorted_unique_ids(self):
        self.assertEqual(model_ids(self.url,'fixture-key'),['a','z'])
        self.assertEqual(self.requests,[('/v1/models','Bearer fixture-key')])

    def test_custom_auth_headers_are_used_without_default_bearer(self):
        self.assertEqual(model_ids(self.url,'fixture-key',headers={
            'x-api-key':'fixture-key','anthropic-version':'2023-06-01'}),['a','z'])
        self.assertEqual(self.requests,[('/v1/models',None)])
        self.assertEqual(self.extra_headers,[('fixture-key','2023-06-01')])

    def test_redirect_is_not_followed_and_error_body_is_not_exposed(self):
        self.status=302;self.body={'error':'fixture-key'}
        with self.assertRaisesRegex(ValueError,'跳转') as error:model_ids(self.url,'fixture-key')
        self.assertNotIn('fixture-key',str(error.exception));self.assertEqual(len(self.requests),1)
        self.status=401
        with self.assertRaisesRegex(ValueError,'拒绝访问') as error:model_ids(self.url,'fixture-key')
        self.assertNotIn('fixture-key',str(error.exception))

    def test_empty_and_incompatible_lists_remain_manual_entry_cases(self):
        self.status=200
        for body in ({'data':[]},{'models':[]},[]):
            self.body=body
            with self.assertRaisesRegex(ValueError,'手动填写'):model_ids(self.url,'fixture-key')
