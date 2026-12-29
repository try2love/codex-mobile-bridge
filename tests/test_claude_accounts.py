import json
import io
import threading
from http.server import BaseHTTPRequestHandler, ThreadingHTTPServer
import base64
import hashlib
import importlib.util
import os
import sqlite3
import tempfile
import time
import unittest
import uuid
from datetime import datetime, timezone
from contextlib import closing
from pathlib import Path
from unittest.mock import Mock, patch

from bridge.clients.claude.accounts import ClaudeAccounts, CONFIG, _cookies, _decrypt_cookie, _NoRedirect, _web_json

ROOT = Path(__file__).resolve().parents[1]
MODULE = 'bridge.clients.claude.accounts.'


class ClaudeAccountSnapshots(unittest.TestCase):
    def setUp(self):
        self.temp = tempfile.TemporaryDirectory(dir=ROOT/'.tmp')
        self.addCleanup(self.temp.cleanup)
        self.root = Path(self.temp.name)
        environment = patch.dict(os.environ, {'APPDATA': str(self.root), 'LOCALAPPDATA': str(self.root)})
        environment.start(); self.addCleanup(environment.stop)
        self.home = self.root/'Claude'
        self.home.mkdir()
        self.threep = self.root/'Claude-3p'
        self.accounts = ClaudeAccounts(self.root/'accounts', self.home)
        self.assertEqual(self.accounts.home, self.home)
        self.assertEqual(self.accounts.threep, self.threep)
        self.login('first')

    def write(self, path, value):
        path.parent.mkdir(parents=True, exist_ok=True)
        path.write_text(json.dumps(value))

    def login(self, identifier):
        self.write(self.home/CONFIG, {'deploymentMode': '1p', 'nativeSetting': identifier})
        self.write(self.home/'config.json', {'oauth:tokenCache': 'TOKEN-'+identifier, 'theme': identifier})
        with closing(sqlite3.connect(self.home/'Cookies')) as db, db:
            db.execute('CREATE TABLE IF NOT EXISTS cookies (host_key TEXT,name TEXT,value TEXT,encrypted_value BLOB,expires_utc INTEGER)')
            db.execute('DELETE FROM cookies')
            db.executemany('INSERT INTO cookies VALUES (?,?,?,?,?)', [
                ('.claude.ai', 'sessionKey', 'COOKIE-'+identifier, b'', 0),
                ('.claude.ai', 'lastActiveOrg', 'ORG-'+identifier, b'', 0),
                ('.unrelated.test', 'sessionKey', 'NEVER-SEND', b'', 0)])
        self.write(self.home/'Local Storage'/'state.json', {'login': identifier})
        self.write(self.home/'local-sessions'/'conversation.json', {'history': 'DO-NOT-COPY'})

    def save(self, name=''):
        result = self.accounts.import_current(name)
        return result['activeId']

    def gateway(self, secret='API-SECRET'):
        config_id = str(uuid.uuid4())
        self.write(self.home/CONFIG, {'deploymentMode': '3p', 'nativeSetting': 'preserve'})
        self.write(self.threep/CONFIG, {'deploymentMode': '3p', 'thirdPartySetting': 'preserve'})
        self.write(self.threep/'configLibrary'/'_meta.json', {'appliedId': config_id, 'entries': [{'id': config_id, 'name': 'Provider'}], 'nativeMeta': True})
        self.write(self.threep/'configLibrary'/(config_id+'.json'), {'inferenceProvider': 'gateway',
                   'inferenceGatewayBaseUrl': 'https://provider.test/v1?private=query',
                   'inferenceGatewayApiKey': secret, 'inferenceGatewayAuthScheme': 'bearer',
                   'inferenceModels': [{'name': 'actual-upstream-model'}]})
        return config_id

    def test_switch_checks_saved_contents_before_backup_and_again_on_restore(self):
        self.gateway()
        saved = self.save()
        self.accounts.validate_saved(saved)
        path = self.accounts.directory/'profiles'/saved/'gateway.json'
        data = json.loads(path.read_text())
        data['config']['inferenceGatewayBaseUrl'] = 'https://other.invalid/v1'
        self.write(path, data)
        with patch.object(self.accounts, '_backup') as backup:
            for check in (self.accounts.validate_saved, self.accounts.restore):
                with self.assertRaisesRegex(ValueError, '快照'):
                    check(saved)
            backup.assert_not_called()

    def test_current_desktop_api_catalog_uses_native_gateway_key_and_preserves_upstream_efforts(self):
        config_id = self.gateway('DESKTOP-GATEWAY-SECRET')
        config_path = self.threep/'configLibrary'/(config_id+'.json')
        config = json.loads(config_path.read_text())
        config['inferenceGatewayBaseUrl'] = 'https://provider.test/v1'
        self.write(config_path, config)
        rows = [{'id': 'provider/model', 'name': 'Provider model', 'efforts': ['high'], 'defaultEffort': 'high'}]
        with patch(MODULE+'model_catalog', return_value=rows) as query:
            result = self.accounts.models()
        query.assert_called_once_with('https://provider.test/v1', 'DESKTOP-GATEWAY-SECRET', headers={
            'Authorization': 'Bearer DESKTOP-GATEWAY-SECRET', 'anthropic-version': '2023-06-01'})
        self.assertEqual(result['groups'][0]['models'], rows)
        self.assertEqual(result['groups'][0]['source'], 'upstream-api')

    def test_desktop_api_model_request_uses_v1_path_version_and_selected_auth_scheme(self):
        config_id = self.gateway('DESKTOP-GATEWAY-SECRET')
        config_path = self.threep/'configLibrary'/(config_id+'.json')
        for base, scheme in (('https://provider.test', 'bearer'),
                             ('https://provider.test/v1', 'x-api-key')):
            with self.subTest(base=base, scheme=scheme):
                config = json.loads(config_path.read_text())
                config['inferenceGatewayBaseUrl'] = base
                config['inferenceGatewayAuthScheme'] = scheme
                self.write(config_path, config)
                with patch('bridge.features.accounts.models.build_opener') as factory:
                    factory.return_value.open.return_value = io.BytesIO(
                        b'{"data":[{"id":"provider/model","display_name":"Provider model"}]}')
                    result = self.accounts.models()
                request = factory.return_value.open.call_args.args[0]
                self.assertEqual(request.full_url, 'https://provider.test/v1/models')
                self.assertEqual(request.get_header('Anthropic-version'), '2023-06-01')
                self.assertEqual(request.get_header('Authorization'),
                                 'Bearer DESKTOP-GATEWAY-SECRET' if scheme == 'bearer' else None)
                self.assertEqual(request.get_header('X-api-key'),
                                 'DESKTOP-GATEWAY-SECRET' if scheme == 'x-api-key' else None)
                self.assertEqual(result['groups'][0]['models'][0]['id'], 'provider/model')
                self.assertNotIn('DESKTOP-GATEWAY-SECRET', json.dumps(result))

    def test_desktop_api_model_request_reaches_only_local_fixture_with_expected_path_and_headers(self):
        received = []
        class Handler(BaseHTTPRequestHandler):
            def do_GET(self):
                received.append((self.path, self.headers.get('Authorization'),
                                 self.headers.get('x-api-key'), self.headers.get('anthropic-version')))
                payload = b'{"data":[{"id":"local-model","capabilities":{"effort":{"supported":true,"low":{"supported":true},"high":{"supported":false}}}}]}'
                self.send_response(200)
                self.send_header('Content-Type', 'application/json')
                self.send_header('Content-Length', str(len(payload)))
                self.end_headers()
                self.wfile.write(payload)

            def log_message(self, *args):
                pass

        server = ThreadingHTTPServer(('127.0.0.1', 0), Handler)
        thread = threading.Thread(target=server.serve_forever, daemon=True)
        thread.start()
        try:
            config_id = self.gateway('LOCAL-FIXTURE-KEY')
            path = self.threep/'configLibrary'/(config_id+'.json')
            for suffix, scheme in (('', 'bearer'), ('/v1', 'x-api-key')):
                config = json.loads(path.read_text())
                config['inferenceGatewayBaseUrl'] = f'http://127.0.0.1:{server.server_port}{suffix}'
                config['inferenceGatewayAuthScheme'] = scheme
                self.write(path, config)
                result = self.accounts.models()
                self.assertEqual(result['models'][0]['efforts'], ['low'])
            self.assertEqual(received, [
                ('/v1/models', 'Bearer LOCAL-FIXTURE-KEY', None, '2023-06-01'),
                ('/v1/models', None, 'LOCAL-FIXTURE-KEY', '2023-06-01')])
        finally:
            server.shutdown()
            thread.join(2)
            server.server_close()

    def test_slow_model_catalog_does_not_block_account_panel_snapshot(self):
        config_id = self.gateway('FIXTURE-KEY')
        path = self.threep/'configLibrary'/(config_id+'.json')
        config = json.loads(path.read_text())
        config['inferenceGatewayBaseUrl'] = 'https://provider.test/v1'
        self.write(path, config)
        entered, release, panel_done = threading.Event(), threading.Event(), threading.Event()
        errors = []
        def slow_catalog(*args, **kwargs):
            entered.set()
            if not release.wait(3):
                raise AssertionError('catalog fixture timed out')
            return [{'id': 'fixture-model', 'name': 'Fixture', 'efforts': []}]
        def read_models():
            try:
                self.accounts.models()
            except Exception as exc:
                errors.append(exc)
        def read_panel():
            try:
                self.accounts.public()
            except Exception as exc:
                errors.append(exc)
            finally:
                panel_done.set()
        with patch(MODULE+'model_catalog', side_effect=slow_catalog):
            model_thread = threading.Thread(target=read_models)
            model_thread.start()
            self.assertTrue(entered.wait(1))
            panel_thread = threading.Thread(target=read_panel)
            panel_thread.start()
            try:
                self.assertTrue(panel_done.wait(.5), 'account panel waited on the upstream model request')
            finally:
                release.set()
                model_thread.join(3)
                panel_thread.join(3)
        self.assertEqual(errors, [])

    def test_official_desktop_catalog_has_no_invented_models_or_network_call(self):
        with patch(MODULE+'model_catalog') as query:
            result = self.accounts.models()
        self.assertEqual(result['models'], [])
        self.assertEqual(result['groups'], [])
        self.assertIn('未提供可离线读取', result['notice'])
        query.assert_not_called()

    def test_import_keeps_native_profile_and_excludes_conversations_and_cli(self):
        before = (self.home/'Cookies').read_bytes()
        identifier = self.save('Work')
        snapshot = self.root/'accounts'/'profiles'/identifier
        self.assertEqual((self.home/'Cookies').read_bytes(), before)
        self.assertFalse((snapshot/'local-sessions').exists())
        self.assertEqual(json.loads((snapshot/'auth.json').read_text(encoding='utf-8')), {'oauth:tokenCache': 'TOKEN-first'})
        self.assertFalse((snapshot/'config.json').exists())
        self.assertTrue(self.accounts.public()['accounts'][0]['active'])
        self.assertEqual(self.save(), identifier, 'saving the same login must update its existing slot')
        if os.name != 'nt':
            self.assertEqual((snapshot/'Cookies').stat().st_mode & 0o777, 0o600)
            self.assertEqual((self.root/'accounts').stat().st_mode & 0o777, 0o700)

    def test_cookie_read_closes_database_before_profile_move(self):
        opened = []
        connect = sqlite3.connect

        def capture(*args, **kwargs):
            db = connect(*args, **kwargs)
            opened.append(db)
            return db

        try:
            with patch(MODULE+'sqlite3.connect', side_effect=capture):
                self.assertEqual(len(_cookies(self.home)), 2)
            self.assertEqual(len(opened), 1)
            with self.assertRaises(sqlite3.ProgrammingError):
                opened[0].execute('SELECT 1')
            moved = self.home.with_name('Claude-moved')
            self.home.rename(moved)
            moved.rename(self.home)
        finally:
            for db in opened:
                db.close()

    def test_manual_native_login_change_clears_saved_current_identity(self):
        first = self.save()
        self.login('second')
        self.assertEqual(self.accounts.public()['activeId'], 'current')
        self.assertFalse(self.accounts.public()['current']['saved'])
        second = self.save('Personal')
        self.assertNotEqual(first, second)
        self.assertEqual(self.accounts.public()['accounts'][0]['id'], second)

    def test_restore_is_reversible_and_preserves_current_native_settings_and_history(self):
        first = self.save('First')
        self.login('second')
        second = self.save('Second')
        self.write(self.home/'Session Storage'/'only-second', {'private': True})
        token = self.accounts.restore(first)
        self.assertEqual(self.accounts.public()['activeId'], first)
        self.assertFalse((self.home/'Session Storage').exists(), 'missing target auth store must remove the previous login store')
        self.assertEqual(json.loads((self.home/'config.json').read_text(encoding='utf-8')), {'oauth:tokenCache': 'TOKEN-first', 'theme': 'second'})
        self.assertEqual(json.loads((self.home/'local-sessions'/'conversation.json').read_text(encoding='utf-8')), {'history': 'DO-NOT-COPY'})
        self.accounts.rollback(token)
        self.assertEqual(self.accounts.public()['activeId'], second)
        self.assertTrue((self.home/'Session Storage'/'only-second').is_file())
        self.assertFalse(self.threep.exists() and (self.threep/CONFIG).exists(), 'rollback restores absent config files too')
        self.accounts.commit(token)
        self.assertFalse((self.root/'accounts'/'transactions'/token).exists())

    def test_partial_native_write_failure_rolls_back_before_returning_error(self):
        first = self.save()
        self.login('second')
        second = self.save()
        from bridge.clients.claude.accounts import private_json
        failed = False
        def fail_once(path, value):
            nonlocal failed
            if Path(path) == self.home/CONFIG and not failed:
                failed = True
                raise OSError('PRIVATE-NATIVE-ERROR')
            return private_json(path, value)
        with patch(MODULE+'private_json', side_effect=fail_once):
            with self.assertRaisesRegex(ValueError, '已恢复原接入') as caught:
                self.accounts.restore(first)
        self.assertNotIn('PRIVATE-NATIVE-ERROR', str(caught.exception))
        self.assertEqual(self.accounts.public()['activeId'], second)

    def test_api_snapshot_uses_desktop_gateway_and_keeps_other_provider_entries(self):
        official = self.save('Official')
        config_id = self.gateway()
        api = self.save('Upstream')
        result = self.accounts.public()
        self.assertEqual(result['current']['kind'], 'api')
        self.assertEqual(result['current']['baseUrl'], 'https://provider.test')
        self.accounts.commit(self.accounts.restore(official))
        other_id = str(uuid.uuid4())
        library = self.threep/'configLibrary'
        self.write(library/(other_id+'.json'), {'untouched': True})
        self.write(library/'_meta.json', {'entries': [{'id': other_id, 'name': 'Other'}], 'nativeMeta': True})
        token = self.accounts.restore(api)
        meta = json.loads((library/'_meta.json').read_text(encoding='utf-8'))
        self.assertEqual(meta['appliedId'], config_id)
        self.assertTrue(meta['nativeMeta'])
        self.assertEqual(len(meta['entries']), 2)
        self.assertEqual(json.loads((self.home/CONFIG).read_text(encoding='utf-8'))['deploymentMode'], '3p')
        self.assertEqual(json.loads((self.threep/CONFIG).read_text(encoding='utf-8'))['deploymentMode'], '3p')
        self.assertEqual(self.accounts.public()['activeId'], api)
        self.accounts.rollback(token)
        self.assertEqual(self.accounts.public()['activeId'], official)

    def test_public_data_never_contains_native_secret_or_profile_path(self):
        self.save('Official')
        self.gateway()
        self.save('Gateway')
        text = json.dumps(self.accounts.public())
        for private in ('COOKIE-', 'TOKEN-', 'API-SECRET', 'private=query', str(self.home), 'fingerprint'):
            self.assertNotIn(private, text)

    def api_options(self, **changes):
        return {'name': 'Gateway', 'baseUrl': 'https://gateway.test/v1', 'apiKey': 'private-api-key',
                'models': ['claude-compatible-model'], 'authScheme': 'x-api-key', **changes}

    def test_create_edit_and_apply_api_use_native_schema_without_exposing_key(self):
        original = (self.home/CONFIG).read_bytes()
        result = self.accounts.save_api(self.api_options())
        identifier = next(row['id'] for row in result['accounts'] if row['saved'])
        self.assertEqual((self.home/CONFIG).read_bytes(), original)
        self.assertEqual(result['activeId'], 'current', 'saving must not apply credentials')
        editor = self.accounts.edit(identifier)
        self.assertEqual(editor['api'], {'baseUrl': 'https://gateway.test/v1', 'authScheme': 'x-api-key',
                                       'models': ['claude-compatible-model'], 'hasKey': True})
        self.assertNotIn('private-api-key', json.dumps([result, editor]))
        for change in ({'baseUrl': 'https://other.invalid'}, {'authScheme': 'bearer'}):
            with self.assertRaisesRegex(ValueError, '重新填写 API Key'):
                self.accounts.save_api(self.api_options(id=identifier, apiKey='', **change))
        self.accounts.save_api(self.api_options(id=identifier, name='Updated', apiKey=''))
        with self.assertRaises(ValueError):
            self.accounts.suggestion_credentials()
        token = self.accounts.restore(identifier)
        self.assertEqual(self.accounts.suggestion_credentials()['apiKey'], 'private-api-key')
        native = self.accounts._gateway()['config']
        self.assertEqual(native['inferenceCredentialKind'], 'static')
        self.assertEqual(native['inferenceGatewayApiKey'], 'private-api-key')
        self.assertEqual(native['inferenceModels'], ['claude-compatible-model'])
        self.assertEqual(self.accounts.public()['activeId'], identifier)
        self.accounts.rollback(token)

    def test_edit_api_preserves_native_model_metadata_and_unrelated_fields(self):
        self.gateway()
        gateway = self.accounts._gateway()
        config = gateway['config']
        config['inferenceGatewayBaseUrl'] = 'https://gateway.test/v1'
        config['inferenceGatewayAuthScheme'] = 'x-api-key'
        config['inferenceModels'] = [{'name': 'claude-compatible-model', 'contextWindow': 200000}]
        config['nativeSetting'] = {'untouched': True}
        self.write(self.threep/'configLibrary'/(gateway['id']+'.json'), config)
        identifier = self.save()
        self.accounts.save_api(self.api_options(id=identifier, apiKey=''))
        saved = json.loads((self.root/'accounts'/'profiles'/identifier/'gateway.json').read_text())['config']
        self.assertEqual(saved['inferenceModels'], config['inferenceModels'])
        self.assertEqual(saved['nativeSetting'], config['nativeSetting'])

    def test_api_model_add_remove_and_reorder_preserve_retained_native_entries(self):
        self.gateway()
        gateway = self.accounts._gateway()
        config = gateway['config']
        config['inferenceGatewayBaseUrl'] = 'https://gateway.test/v1'
        config['inferenceGatewayAuthScheme'] = 'x-api-key'
        first = {'name': 'model-one', 'contextWindow': 200000, 'capabilities': {'vision': True}}
        second = {'name': 'model-two', 'contextWindow': 1000000, 'defaultEffort': 'high'}
        config['inferenceModels'] = [first, second]
        self.write(self.threep/'configLibrary'/(gateway['id']+'.json'), config)
        identifier = self.save()
        snapshot = self.root/'accounts'/'profiles'/identifier/'gateway.json'
        for requested, expected in ((['model-one', 'model-two', 'model-new'], [first, second, 'model-new']),
                                    (['model-two', 'model-one', 'model-new'], [second, first, 'model-new']),
                                    (['model-two', 'model-new'], [second, 'model-new'])):
            with self.subTest(requested=requested):
                self.accounts.save_api(self.api_options(id=identifier, apiKey='', models=requested))
                saved = json.loads(snapshot.read_text())['config']['inferenceModels']
                self.assertEqual(saved, expected)
        self.assertEqual(self.accounts._gateway()['config']['inferenceModels'], [first, second],
                         'editing the saved copy must not modify the active native model list')

    def test_rename_and_remove_active_snapshot_leave_native_login_untouched(self):
        identifier = self.save()
        before = (self.home/'Cookies').read_bytes()
        self.accounts.rename(identifier, 'Renamed')
        self.assertEqual(self.accounts.public()['current']['name'], 'Renamed')
        result = self.accounts.remove(identifier)
        self.assertEqual((self.home/'Cookies').read_bytes(), before)
        self.assertEqual(result['activeId'], 'current')
        self.assertFalse((self.root/'accounts'/'profiles'/identifier).exists())

    def test_api_editor_rejects_unsafe_or_unusable_inputs(self):
        for patch_value in ({'baseUrl': 'http://remote.test'}, {'baseUrl': 'https://u:p@remote.test'},
                            {'baseUrl': 'https://remote.test/?token=private'}, {'baseUrl': 'file:///tmp/key'},
                            {'baseUrl': 'https://remote.test:invalid'}, {'models': []},
                            {'models': ['bad\nmodel']}, {'apiKey': 'key\r\nheader'}, {'authScheme': 'shell'}):
            with self.subTest(patch_value=patch_value), self.assertRaises(ValueError):
                self.accounts.save_api(self.api_options(**patch_value))
        self.assertFalse((self.root/'accounts'/'index.json').exists())

    def test_failed_api_index_save_restores_previous_snapshot(self):
        result = self.accounts.save_api(self.api_options())
        identifier = next(row['id'] for row in result['accounts'] if row['saved'])
        target = self.root/'accounts'/'profiles'/identifier/'gateway.json'
        before = target.read_bytes()
        with patch.object(self.accounts, '_save', side_effect=OSError('write failed')):
            with self.assertRaises(OSError):
                self.accounts.save_api(self.api_options(id=identifier, apiKey='other-key'))
        self.assertEqual(target.read_bytes(), before)

    def test_imported_private_or_interactive_gateway_exposes_only_name_editor(self):
        self.gateway()
        identifier = self.save()
        self.assertEqual(set(self.accounts.edit(identifier)), {'id', 'name', 'kind'})
        with self.assertRaisesRegex(ValueError, '仅支持修改名称'):
            self.accounts.save_api(self.api_options(id=identifier))

    def test_invalid_ids_and_linked_profile_data_are_rejected(self):
        identifier = self.save()
        for action in (self.accounts.restore, self.accounts.details, self.accounts.rollback):
            with self.assertRaises(ValueError):
                action('../outside')
        outside = self.root/'outside'
        outside.write_text('untouched')
        try:
            (self.home/'Preferences').symlink_to(outside)
        except OSError as exc:
            if getattr(exc, 'winerror', None) == 1314:
                self.skipTest('Windows symbolic-link privilege unavailable')
            raise
        with self.assertRaises(ValueError):
            self.accounts.restore(identifier)
        self.assertEqual(outside.read_text(encoding='utf-8'), 'untouched')

    def test_stale_or_missing_login_is_not_imported(self):
        (self.home/'Cookies').unlink()
        with self.assertRaisesRegex(ValueError, '已登录'):
            self.save()
        self.assertEqual(self.accounts.public()['accounts'], [])

    def test_passive_details_reads_snapshot_and_only_explicit_refresh_queries(self):
        identifier = self.save()
        data = {'five_hour': {'utilization': 25, 'resets_at': '2026-10-09T12:00:00Z'}, 'seven_day': {'utilization': 50}}
        with patch(MODULE+'_web_json', return_value=data) as fetch, patch(MODULE+'_decrypt_cookie') as decrypt:
            self.assertNotIn('usage', self.accounts.details(identifier)['current'])
            fetch.assert_not_called()
            decrypt.assert_not_called()
            first = self.accounts.details(identifier, refresh=True)
            usage = first['current']['usage']
            self.assertEqual(usage['status'], 'ready')
            self.assertIsInstance(usage['checkedAt'], (int, float))
            self.assertAlmostEqual(usage['checkedAt'], time.time(), delta=5)
            self.assertEqual(usage['limits'][0]['windows'][0]['resetsAt'], 1791547200)
            self.assertEqual(usage['limits'][0]['windows'][0]['remainingPercent'], 75)
            self.assertEqual(fetch.call_args.args[0], '/api/organizations/ORG-first/usage')
            self.assertNotIn('NEVER-SEND', json.dumps(fetch.call_args.args))
            self.assertEqual(self.accounts.details(identifier), first)
            self.accounts.details(identifier, refresh=True)
            self.assertEqual(fetch.call_count, 2)

    @unittest.skipUnless(importlib.util.find_spec('keyring'), 'bundled desktop keyring dependency required')
    def test_passive_current_with_encrypted_cookie_never_opens_keyring(self):
        with closing(sqlite3.connect(self.home/'Cookies')) as db, db:
            db.execute("UPDATE cookies SET value='', encrypted_value=? WHERE name='sessionKey'", (b'v10synthetic',))
        with patch(MODULE+'sys.platform', 'darwin'), patch('keyring.backends.macOS.Keyring') as vault, \
                patch(MODULE+'_web_json') as fetch:
            result = self.accounts.details('current')
        self.assertEqual(result['activeId'], 'current')
        vault.assert_not_called()
        fetch.assert_not_called()

    def test_failed_explicit_query_preserves_last_success_and_does_not_retry_passively(self):
        identifier = self.save()
        with patch(MODULE+'_web_json', return_value={'five_hour': {'utilization': 25}}):
            original = self.accounts.details(identifier, refresh=True)['current']['usage']
        with patch(MODULE+'_web_json', side_effect=RuntimeError('PRIVATE-SERVER-BODY COOKIE-first')) as fetch:
            result = self.accounts.details(identifier, refresh=True)
            self.accounts.details(identifier)
            self.assertEqual(fetch.call_count, 1)
            usage = result['current']['usage']
            self.assertEqual(usage['status'], 'error')
            self.assertEqual(usage['checkedAt'], original['checkedAt'])
            self.assertEqual(usage['limits'], original['limits'])
            self.assertNotIn('PRIVATE', json.dumps(result))
            self.assertEqual(ClaudeAccounts(self.root/'accounts', self.home).public()['current']['usage']['checkedAt'], original['checkedAt'])
            self.assertEqual(fetch.call_count, 1)

    def test_unrecognized_response_keeps_successful_saved_and_current_snapshots(self):
        saved = self.save()
        for identifier in (saved, 'current'):
            with self.subTest(identifier=identifier):
                if identifier == 'current':
                    self.login('unsaved')
                with patch(MODULE+'_web_json', return_value={'five_hour': {'utilization': 25}}):
                    original = self.accounts.details(identifier, refresh=True)['current']['usage']
                with patch(MODULE+'_web_json', return_value={'unrecognized': 'private'}):
                    result = self.accounts.details(identifier, refresh=True)
                usage = result['current']['usage']
                self.assertEqual(usage['status'], 'error')
                self.assertEqual(usage['checkedAt'], original['checkedAt'])
                self.assertEqual(usage['limits'], original['limits'])
                recreated = ClaudeAccounts(self.root/'accounts', self.home)
                self.assertEqual(recreated.public()['current']['usage'], usage)

    def test_api_has_no_subscription_quota_request(self):
        self.gateway()
        identifier = self.save()
        with patch(MODULE+'_web_json') as fetch:
            result = self.accounts.details(identifier, refresh=True)
        fetch.assert_not_called()
        self.assertEqual(result['current']['usage']['status'], 'unsupported')

    def test_current_alias_resolves_saved_account_and_detected_threep_profile(self):
        identifier = self.save()
        with patch(MODULE+'_web_json', return_value={'five_hour': {'utilization': 30}}):
            result = self.accounts.details('current', refresh=True)
        self.assertEqual(result['current']['id'], identifier)
        self.assertEqual(result['current']['usage']['status'], 'ready')
        self.gateway()
        api = self.save('Gateway')
        detected = ClaudeAccounts(self.root/'accounts', self.threep)
        self.assertEqual(detected.home, self.home)
        self.assertEqual(detected.public()['activeId'], api)

    def windows_store_profiles(self):
        environment = patch.dict(os.environ, {'APPDATA': str(self.root/'Roaming'), 'LOCALAPPDATA': str(self.root/'Local')})
        environment.start(); self.addCleanup(environment.stop)
        platform = patch(MODULE+'sys.platform', 'win32')
        platform.start(); self.addCleanup(platform.stop)
        self.family = 'Claude_fixturepublisher'
        self.executable = self.root/'WindowsApps/Claude_1.0.0.0_x64__fixturepublisher/app/Claude.exe'
        self.home = self.root/'Local/Packages'/self.family/'LocalCache/Roaming/Claude'
        self.threep = self.root/'Local/Claude-3p'
        self.home.mkdir(parents=True)
        self.login('store')

    def test_windows_store_thirdparty_mode_switch_and_rollback_use_same_profiles(self):
        self.windows_store_profiles()
        self.accounts = ClaudeAccounts(self.root/'accounts', self.home, executable=self.executable)
        official = self.save('Official')
        self.gateway()
        self.accounts = ClaudeAccounts(self.root/'accounts', self.threep, executable=self.executable)
        api = self.save('Gateway')
        self.assertEqual(self.accounts.home, self.home)
        self.assertEqual(self.accounts.threep, self.threep)
        token = self.accounts.restore(official)
        self.assertEqual(self.accounts.public()['activeId'], official)
        for home in (self.home, self.threep):
            self.assertEqual(json.loads((home/CONFIG).read_text(encoding='utf-8'))['deploymentMode'], '1p')
        self.accounts.rollback(token)
        self.assertEqual(self.accounts.public()['activeId'], api)
        self.assertFalse((self.root/'Roaming/Claude').exists())
        self.assertFalse((self.root/'Local/Claude-Data').exists())

    def test_windows_detected_active_mode_beats_stale_official_selector(self):
        self.windows_store_profiles()
        self.gateway()
        self.write(self.home/CONFIG, {'deploymentMode': '1p'})
        accounts = ClaudeAccounts(self.root/'accounts', self.threep, executable=self.executable)
        self.assertEqual(accounts.public()['current']['kind'], 'api')
        self.assertEqual(json.loads((self.home/CONFIG).read_text(encoding='utf-8')), {'deploymentMode': '1p'})

    def test_windows_empty_migration_directory_does_not_override_store_profile(self):
        self.windows_store_profiles()
        (self.root/'Local/Claude-Data').mkdir()
        self.gateway()
        accounts = ClaudeAccounts(self.root/'accounts', self.threep, executable=self.executable)
        self.assertEqual(accounts.home, self.home)

    def test_windows_ambiguous_counterpart_is_readable_but_never_written(self):
        self.windows_store_profiles()
        self.gateway()
        modern = self.root/'Local/Claude-Data'
        self.write(modern/CONFIG, {'deploymentMode': '3p', 'fixture': 'other profile'})
        accounts = ClaudeAccounts(self.root/'accounts', self.threep, executable=self.executable)
        saved = accounts.import_current()['activeId']
        before = {home: (home/CONFIG).read_bytes() for home in (self.home, self.threep, modern)}
        with self.assertRaisesRegex(ValueError, '多个.*目录'):
            accounts.restore(saved)
        self.assertEqual(before, {home: (home/CONFIG).read_bytes() for home in before})
        self.assertFalse((self.root/'accounts/transactions').exists())

    def test_missing_scan_fallback_never_creates_a_phantom_official_profile(self):
        self.windows_store_profiles()
        self.gateway()
        self.write(self.root/'Local/Claude-Data'/CONFIG, {'deploymentMode': '3p'})
        fallback = self.root/'Roaming/Claude'
        accounts = ClaudeAccounts(self.root/'accounts', fallback, executable=self.executable)
        self.assertIsNone(accounts.public()['current'])
        with self.assertRaisesRegex(ValueError, '多个.*目录'):
            accounts.restore('f'*32)
        self.assertFalse(fallback.exists())
        self.assertFalse((self.root/'accounts/transactions').exists())

    def test_non_windows_thirdparty_profile_preserves_official_mode_selector(self):
        self.gateway()
        (self.threep/CONFIG).unlink()
        with patch(MODULE+'sys.platform', 'darwin'):
            accounts = ClaudeAccounts(self.root/'accounts', self.threep)
            self.assertEqual(accounts.public()['current']['kind'], 'api')

    def test_windows_modern_official_profile_pairs_with_local_thirdparty(self):
        self.windows_store_profiles()
        self.home = self.root/'Local/Claude-Data'
        self.home.mkdir()
        self.login('modern')
        accounts = ClaudeAccounts(self.root/'accounts', self.home, executable=self.executable)
        self.assertEqual(accounts.home, self.home)
        self.assertEqual(accounts.threep, self.threep)
        self.assertEqual(accounts.public()['current']['kind'], 'official')

    def test_explicit_and_unrelated_profiles_never_pair_by_basename(self):
        self.windows_store_profiles()
        for home, explicit in ((self.threep, True), (self.home, True), (self.root/'custom/Claude', False)):
            with self.subTest(home=home, explicit=explicit):
                accounts = ClaudeAccounts(self.root/'accounts', home, executable=self.executable, explicit_home=explicit)
                self.assertEqual(accounts.home, home)
                self.assertEqual(accounts.threep, home)
                self.assertEqual({root for _, root, _ in accounts._targets()}, {home})

    def test_manager_preserves_installation_and_explicit_profile_selection(self):
        from bridge.clients.manager import DesktopSessions
        self.windows_store_profiles()
        manager = DesktopSessions.__new__(DesktopSessions)
        manager.directory, manager.adapters, manager.account_stores = self.root/'manager', {'claude': object()}, {}
        descriptor = {'installed': True, 'dataDirectory': str(self.threep),
                      'executable': str(self.root/'Claude.exe'), 'packageFamilyName': self.family}
        manager.config = {'discovered': {'claude': descriptor}}
        paired = manager._account_store('claude')
        self.assertEqual(paired.home, self.home)
        descriptor['dataDirectoryExplicit'] = True
        explicit = manager._account_store('claude')
        self.assertIsNot(paired, explicit)
        self.assertEqual(explicit.home, self.threep)
        self.assertEqual(explicit.threep, self.threep)

    def test_unknown_usage_payload_never_implies_full_remaining_quota(self):
        identifier = self.save()
        with patch(MODULE+'_web_json', return_value={'unrecognized': 'private'}):
            result = self.accounts.details(identifier, refresh=True)
        self.assertEqual(result['current']['usage']['status'], 'error')
        self.assertEqual(result['current']['usage']['limits'], [])
        self.assertNotIn('checkedAt', result['current']['usage'])

    def test_unsaved_current_can_query_quota_without_enrollment_or_a_profile_snapshot(self):
        self.assertEqual(self.accounts.public()['activeId'], 'current')
        with patch(MODULE+'_web_json', return_value={'five_hour': {'utilization': 10}}) as fetch:
            result = self.accounts.details('current', refresh=True)
            self.accounts.details('current')
        self.assertEqual(fetch.call_count, 1)
        self.assertEqual(result['current']['usage']['status'], 'ready')
        self.assertFalse(result['current']['saved'])
        self.assertFalse(result['current']['canSwitch'])
        self.assertFalse((self.root/'accounts'/'index.json').exists())
        self.assertFalse((self.root/'accounts'/'profiles').exists())
        with self.assertRaises(ValueError):
            self.accounts.restore('current')

    def test_unsaved_current_cache_is_bound_to_native_identity_across_manager_recreation(self):
        with patch(MODULE+'_web_json', return_value={'five_hour': {'utilization': 10}}) as fetch:
            self.accounts.details('current', refresh=True)
            recreated = ClaudeAccounts(self.root/'accounts', self.home)
            recreated.details('current')
            self.assertEqual(fetch.call_count, 1)
            self.login('second')
            self.assertNotIn('usage', recreated.public()['current'])
            recreated.details('current', refresh=True)
            self.assertEqual(fetch.call_count, 2)
        (self.home/'Cookies').unlink()
        result = self.accounts.details('current', refresh=True)
        self.assertIsNone(result['current'])
        self.assertTrue(result['notice'])

    def test_legacy_iso_cache_stays_fresh_but_public_timestamps_are_epoch_seconds(self):
        identifier = self.save()
        old_usage = {'status': 'ready', 'checkedAt': datetime.now(timezone.utc).isoformat(),
                     'limits': [{'name': '5h', 'windows': [{'remainingPercent': 80, 'resetsAt': '2026-10-09T12:00:00Z'}]}]}
        index = json.loads((self.root/'accounts'/'index.json').read_text(encoding='utf-8'))
        index['accounts'][0]['usage'] = old_usage
        self.write(self.root/'accounts'/'index.json', index)
        with patch(MODULE+'_web_json') as fetch:
            usage = self.accounts.details(identifier)['current']['usage']
        fetch.assert_not_called()
        self.assertIsInstance(usage['checkedAt'], (int, float))
        self.assertEqual(usage['limits'][0]['windows'][0]['resetsAt'], 1791547200)
        self.login('unsaved')
        _, fingerprint, _ = self.accounts._current()
        self.write(self.root/'accounts'/'current-usage.json', {'kind': 'official', 'fingerprint': fingerprint, 'usage': old_usage})
        with patch(MODULE+'_web_json') as fetch:
            usage = self.accounts.details('current')['current']['usage']
        fetch.assert_not_called()
        self.assertIsInstance(usage['checkedAt'], (int, float))
        self.assertEqual(usage['limits'][0]['windows'][0]['resetsAt'], 1791547200)

    def test_native_identity_change_during_query_never_displays_previous_accounts_balance(self):
        def query(*args):
            self.login('second')
            return {'five_hour': {'utilization': 10}}
        with patch(MODULE+'_web_json', side_effect=query):
            result = self.accounts.details('current', refresh=True)
        self.assertNotIn('usage', result['current'])

    def test_current_usage_limits_schema_preserves_scopes_and_skips_missing_values(self):
        data = {'limits': [
            {'kind': 'session', 'group': 'session', 'percent': 42.4, 'resets_at': '2026-09-01T12:00:00Z'},
            {'kind': 'weekly', 'percent': 18, 'resets_at': 1788264000},
            {'group': 'weekly', 'percent': '9', 'scope': {'model': {'display_name': 'Claude Sonnet'}}},
            {'group': 'weekly'}, {'group': 'weekly', 'percent': float('nan')},
        ]}
        with patch(MODULE+'_web_json', return_value=data):
            result = self.accounts.details('current', refresh=True)
        limits = result['current']['usage']['limits']
        self.assertEqual(len(limits), 3)
        self.assertEqual(limits[0]['windows'][0]['remainingPercent'], 57.6)
        self.assertEqual(limits[2]['name'], 'Claude Sonnet · 7d')
        self.assertEqual(limits[2]['windows'][0]['remainingPercent'], 91)

    def test_expired_login_never_sends_a_quota_request(self):
        identifier = self.save()
        with closing(sqlite3.connect(self.home/'Cookies')) as db, db:
            db.execute('UPDATE cookies SET expires_utc=1')
        with patch(MODULE+'_web_json') as fetch:
            result = self.accounts.details(identifier, refresh=True)
        fetch.assert_not_called()
        self.assertEqual(result['current']['usage']['status'], 'error')

    def test_quota_redirect_handler_never_forwards_native_cookies(self):
        self.assertIsNone(_NoRedirect().redirect_request(None, None, 302, 'moved', {}, 'https://elsewhere.test'))

    def test_quota_https_uses_bundled_ca_context_and_rejects_redirects(self):
        context, handler = object(), object()
        response = Mock()
        response.read.return_value = b'{"five_hour":{"utilization":25}}'
        with patch(MODULE+'client_context', return_value=context) as trust, \
                patch(MODULE+'request.HTTPSHandler', return_value=handler) as https, \
                patch(MODULE+'request.build_opener') as build:
            build.return_value.open.return_value.__enter__.return_value = response
            result = _web_json('/api/organizations/test/usage', {'sessionKey': 'fixture'}, 'test')
        trust.assert_called_once_with()
        https.assert_called_once_with(context=context)
        self.assertIsInstance(build.call_args.args[0], _NoRedirect)
        self.assertIs(build.call_args.args[1], handler)
        self.assertEqual(result['five_hour']['utilization'], 25)

    def test_quota_certificate_configuration_failure_does_not_fall_back_to_unverified_https(self):
        with patch(MODULE+'client_context', side_effect=OSError('PRIVATE-CA-PATH')), patch(MODULE+'request.build_opener') as build:
            with self.assertRaisesRegex(ValueError, '稍后重试') as caught:
                _web_json('/api/organizations/test/usage', {'sessionKey': 'fixture'}, 'test')
        build.assert_not_called()
        self.assertNotIn('PRIVATE', str(caught.exception))

    @unittest.skipUnless(importlib.util.find_spec('cryptography') and importlib.util.find_spec('keyring'), 'bundled desktop crypto dependencies required')
    def test_mac_cookie_decryption_is_in_memory_and_bound_to_the_claude_vault_entry(self):
        from cryptography.hazmat.primitives import padding
        from cryptography.hazmat.primitives.ciphers import Cipher, algorithms, modes
        password, host = 'fixture-vault-password', '.claude.ai'
        key = hashlib.pbkdf2_hmac('sha1', password.encode(), b'saltysalt', 1003, dklen=16)
        plain = hashlib.sha256(host.encode()).digest()+b'fixture-session'
        padder = padding.PKCS7(128).padder()
        padded = padder.update(plain)+padder.finalize()
        encryptor = Cipher(algorithms.AES(key), modes.CBC(b' '*16)).encryptor()
        encrypted = b'v10'+encryptor.update(padded)+encryptor.finalize()
        with patch(MODULE+'sys.platform', 'darwin'), patch('keyring.backends.macOS.Keyring') as vault:
            vault.return_value.get_password.side_effect = [None, password]
            keys = {}
            self.assertEqual(_decrypt_cookie(host, encrypted, self.home, keys), 'fixture-session')
            self.assertEqual(_decrypt_cookie(host, encrypted, self.home, keys), 'fixture-session')
            self.assertEqual(vault.return_value.get_password.call_count, 2, 'one lookup per keychain item in one query')
            self.assertEqual(vault.return_value.get_password.call_args_list[0].args, ('Claude Safe Storage', 'Claude'))
            self.assertEqual(vault.return_value.get_password.call_args_list[1].args, ('Claude Safe Storage', 'Claude Key'))

    @unittest.skipUnless(importlib.util.find_spec('cryptography'), 'bundled desktop crypto dependencies required')
    def test_windows_cookie_envelope_uses_dpapi_key_and_authenticates_gcm_tag(self):
        from cryptography.hazmat.primitives.ciphers.aead import AESGCM
        key, nonce, host = b'K'*32, b'N'*12, '.claude.ai'
        self.write(self.home/'Local State', {'os_crypt': {'encrypted_key': base64.b64encode(b'DPAPIwrapped-fixture-key').decode()}})
        plain = hashlib.sha256(host.encode()).digest()+b'fixture-windows-session'
        encrypted = b'v10'+nonce+AESGCM(key).encrypt(nonce, plain, None)
        with patch(MODULE+'sys.platform', 'win32'), patch(MODULE+'_unprotect', return_value=key) as native:
            self.assertEqual(_decrypt_cookie(host, encrypted, self.home), 'fixture-windows-session')
            native.assert_called_once_with(b'wrapped-fixture-key')
            with self.assertRaises(Exception):
                _decrypt_cookie(host, encrypted[:-1]+bytes([encrypted[-1]^1]), self.home)
            with self.assertRaisesRegex(ValueError, '暂不支持'):
                _decrypt_cookie(host, b'v20unsupported', self.home)


if __name__ == '__main__':
    unittest.main()
