import concurrent.futures
import http.client
import json
import sys
import tempfile
import threading
import time
import unittest
from device_signer import DeviceSigner
from pathlib import Path
from unittest.mock import patch

from bridge.features.auth.auth import Auth, password_record
from bridge.app.desktop import Desktop
from bridge.api.httpd import GatewayServer
from bridge.app.lifecycle import GatewayControl, private_json, read_record, request_pairing
from bridge.features.auth.pairing import Pairing, phone_origin

ROOT = Path(__file__).resolve().parents[1]
(ROOT / '.tmp').mkdir(exist_ok=True)
ORIGIN = 'https://192.0.2.1:8787'
LOCAL = 'http://127.0.0.1:8787'


class PairingTests(unittest.TestCase):
    def setUp(self):
        self.auth = Auth({'mode': 'none'})
        self.pairing = Pairing(self.auth, {ORIGIN, 'https://example.com'})

    def grant(self, origin=ORIGIN):
        return self.pairing.control({'action': 'create', 'url': origin})

    def redeem(self, grant, origin=ORIGIN):
        return self.pairing.exchange(grant['url'].split('#pair=')[1], origin, 'client')

    def test_replay_refresh_origin_and_session_lifetime(self):
        first = self.grant()
        with self.assertRaises(PermissionError): self.redeem(first, 'https://example.com')
        session_token, session = self.redeem(first)
        self.assertAlmostEqual(session['expires'] - time.time(), 43200, delta=2)
        with self.assertRaises(PermissionError): self.redeem(first)
        self.assertEqual(self.pairing.control({'action': 'status', 'id': first['id']})['state'], 'used')
        old = self.grant(); fresh = self.grant()
        with self.assertRaises(PermissionError): self.redeem(old)
        self.redeem(fresh)
        self.assertIsNotNone(self.auth.get(session_token))

    def test_expiry_revoke_restart_and_hash_storage(self):
        grant = self.grant()
        raw = grant['url'].split('#pair=')[1]
        self.assertNotIn(raw, str(self.pairing.grants))
        with patch('bridge.features.auth.pairing.time.time', return_value=grant['expires']+1):
            with self.assertRaises(PermissionError): self.redeem(grant)
            self.assertEqual(self.pairing.control({'action': 'status', 'id': grant['id']})['state'], 'expired')
        fresh = self.grant()
        self.pairing.control({'action': 'revoke', 'id': fresh['id']})
        with self.assertRaises(PermissionError): self.redeem(fresh)
        restarted = Pairing(self.auth, {ORIGIN})
        with self.assertRaises(PermissionError): restarted.exchange(raw, ORIGIN, 'new-client')

    def test_mobile_pairing_trusts_device_and_resets_password_failures(self):
        self.auth.failures['192.0.2.7'] = 3
        grant = self.grant()
        token, row = self.pairing.exchange(grant['url'].split('#pair=')[1], ORIGIN,
                                          '192.0.2.7', 'BridgeMobile/0.1-iOS')
        self.assertEqual(row['expires'], 0)
        self.assertEqual(self.auth.login_status('192.0.2.7')['attemptsRemaining'], 5)
        self.auth.manage({'action': 'revoke', 'id': self.auth.key(token)})
        self.assertIsNone(self.auth.get(token))

    def test_scan_starts_mobile_lifetime_at_redemption(self):
        self.auth = Auth({'mode': 'none', 'mobileHours': 1})
        self.pairing = Pairing(self.auth, {ORIGIN})
        with patch('bridge.features.auth.pairing.time.time', return_value=1000):
            grant = self.grant()
        with patch('bridge.features.auth.pairing.time.time', return_value=1050):
            token, row = self.pairing.exchange(grant['url'].split('#pair=')[1], ORIGIN,
                                               '192.0.2.7', 'BridgeMobile/1-HarmonyOS')
            self.assertEqual(row['expires'], 4650)
            self.assertTrue(row['trustedDevice'])
        with patch('bridge.features.auth.auth.time.time', return_value=4650):
            self.assertFalse(self.auth.session_active(self.auth.key(token)))
            self.assertFalse(self.auth.manage({})['sessions'])

    def test_concurrent_redemption_has_exactly_one_winner(self):
        grant = self.grant()
        def redeem(_):
            try: self.redeem(grant); return True
            except PermissionError: return False
        with concurrent.futures.ThreadPoolExecutor(max_workers=12) as pool:
            self.assertEqual(sum(pool.map(redeem, range(12))), 1)

    def test_multiple_entries_independent_and_guesses_limited(self):
        lan, public = self.grant(), self.grant('https://example.com')
        self.pairing.control({'action': 'revoke', 'id': lan['id']})
        self.redeem(public, 'https://example.com')
        for _ in range(8):
            with self.assertRaises(PermissionError): self.pairing.exchange('x'*43, ORIGIN, 'attacker')
        with self.assertRaisesRegex(PermissionError, '5'): self.pairing.exchange('x'*43, ORIGIN, 'attacker')
        for url in ['http://localhost:8787', 'http://127.0.0.1', 'http://[::1]', 'https://a.localhost', 'https://evil.test', ORIGIN+'/?token=abc']:
            with self.assertRaises(ValueError): self.grant(url)

    def test_terminal_pairing_and_legacy_approval_use_only_private_control(self):
        from run import phone_control
        with tempfile.TemporaryDirectory(dir=ROOT / '.tmp') as name:
            control = GatewayControl(name)
            control.start(lambda: None, self.pairing.control, 'fixture', self.auth)
            try:
                with patch('sys.stdout.isatty', return_value=False), self.assertRaises(ValueError):
                    phone_control(name, ORIGIN)
                self.assertFalse(self.pairing.grants)
                with patch('sys.stdout.isatty', return_value=True), patch('sys.stdin.isatty', return_value=True), \
                        patch('builtins.print') as output:
                    with self.assertRaises(ValueError):
                        phone_control(name, LOCAL)
                    phone_control(name, ORIGIN)
                    link = output.call_args.args[0]
                    self.assertTrue(link.startswith(ORIGIN + '/#pair='))
                    self.redeem({'url': link})
                    old, session = self.auth.new_session('192.0.2.9', 'BridgeMobile/1-Android')
                    key = DeviceSigner().public
                    code = self.auth.request_device(old, key, '192.0.2.9')
                    with patch('getpass.getpass', return_value=code):
                        phone_control(name, None)
                    self.assertEqual(session['deviceKey'], key)
                    self.assertNotIn(code, output.call_args.args[0])
                self.assertEqual(list(control.pairing_dir.iterdir()), [])
            finally:
                control.close()

    def test_local_control_requests_are_private_and_cleaned(self):
        with tempfile.TemporaryDirectory(dir=ROOT/'.tmp') as name:
            control = GatewayControl(name)
            control.start(lambda: None, self.pairing.control, 'instance-test')
            try:
                grant = request_pairing(name, {'action': 'create', 'url': ORIGIN})
                self.redeem(grant)
                status = request_pairing(name, {'action': 'status', 'ids': [grant['id']]})
                self.assertEqual(status['states'][grant['id']], 'used')
                self.assertEqual(list(control.pairing_dir.iterdir()), [])
                self.assertNotIn(grant['url'], Path(name, 'gateway-control.json').read_text())
                import os
                if os.name != 'nt': self.assertEqual(control.pairing_dir.stat().st_mode & 0o777, 0o700)
            finally: control.close()
            self.assertFalse(control.pairing_dir.exists())

    @unittest.skipUnless(sys.platform == 'darwin', 'macOS vnode notifications')
    def test_control_directory_notifies_after_atomic_publication(self):
        from bridge.platforms.macos.directory_events import directory_wait
        with tempfile.TemporaryDirectory(dir=ROOT/'.tmp') as name:
            directory = Path(name)
            published = directory/'status.request'
            with directory_wait(directory, lambda _: self.fail('directory notification unavailable')) as wait:
                private_json(published, {'fixture': True})
                self.assertTrue(wait(1))
            self.assertEqual(read_record(published), {'fixture': True})

    def test_desktop_checks_actual_instance_before_minting(self):
        desktop = Desktop(ROOT/'.tmp/pairing-controller-test')
        desktop.snapshot = lambda: {'runtime': {'running': True, 'instanceId': 'expected'}, 'urls': ['https://example.com/']}
        with patch('bridge.features.network.access.read_auth', return_value={'instanceId': 'other'}), patch('bridge.app.desktop.request_pairing') as request:
            with self.assertRaisesRegex(ValueError, '当前网关'): desktop.pairing({'action': 'create', 'url': 'https://example.com/'})
            request.assert_not_called()
        with patch('bridge.features.network.access.read_auth', return_value={'instanceId': 'expected'}), patch('bridge.app.desktop.request_pairing', return_value={}) as request:
            desktop.pairing({'action': 'create', 'url': 'https://example.com/'})
            request.assert_called_once()


class PairingHTTPTests(unittest.TestCase):
    @classmethod
    def setUpClass(cls):
        cls.password = {'mode': 'password', 'username': 'test', **password_record('test-password-long')}

    def setUp(self):
        self.device = DeviceSigner()
        self.server = GatewayServer(('127.0.0.1', 0), object(), {'auth': self.password, 'origins': [ORIGIN, LOCAL, 'https://example.com']}, ROOT/'web')
        self.worker = threading.Thread(target=self.server.serve_forever, daemon=True); self.worker.start()

    def tearDown(self):
        self.server.shutdown(); self.worker.join(); self.server.server_close()

    def request(self, path, body=None, origin=ORIGIN, cookie=None, host='192.0.2.1:8787', user_agent=''):
        connection = http.client.HTTPConnection('127.0.0.1', self.server.server_port, timeout=3)
        headers = {'Host': host, 'X-CMB-Device': self.device.sign(self.server, origin or ORIGIN, 'POST' if body is not None else 'GET', path)}
        if origin: headers['Origin'] = origin
        if cookie: headers['Cookie'] = cookie
        if user_agent: headers['User-Agent'] = user_agent
        if body is not None: headers['Content-Type'] = 'application/json'
        connection.request('POST' if body is not None else 'GET', path, json.dumps(body) if body is not None else None, headers)
        response = connection.getresponse(); data = json.loads(response.read()); code = response.status; cookies = response.getheader('Set-Cookie'); connection.close()
        return code, data, cookies

    def test_mobile_qr_login_survives_time_restart_and_missing_background_ua(self):
        # Exercise actual issuance, HTTP redemption and cookie renewal. Only
        # the isolated server clock advances; no real device/account is used.
        for platform in ('Android', 'iOS'):
            for origin, host in ((ORIGIN, '192.0.2.1:8787'), ('https://example.com', 'example.com')):
                with self.subTest(platform=platform, origin=origin), tempfile.TemporaryDirectory(dir=ROOT/'.tmp') as directory:
                    self.server.auth = Auth(self.password, directory)
                    self.server.pairing = Pairing(self.server.auth, {origin})
                    ua = 'Mozilla/5.0 BridgeMobile/0.1-' + platform
                    grant = self.server.pairing.control({'action': 'create', 'url': origin})
                    code, _, cookie = self.request('/api/pair', {'token': grant['url'].split('#pair=')[1]}, origin=origin, host=host, user_agent=ua)
                    self.assertEqual(code, 200)
                    self.assertIn('Max-Age=34560000', cookie)
                    self.assertEqual('Secure' in cookie, origin.startswith('https:'))
                    cookie = cookie.split(';')[0]
                    token = cookie.split('=', 1)[1]
                    created = self.server.auth.get(token)['created']
                    for delay in (12 * 3600 + 1, 30 * 86400, 401 * 86400):
                        with patch('bridge.features.auth.auth.time.time', return_value=created + delay):
                            self.server.auth = Auth(self.password, directory)
                            for agent in ('', ua):
                                code, value, refreshed = self.request('/api/auth', origin=origin, host=host, cookie=cookie, user_agent=agent)
                                self.assertEqual(code, 200)
                                self.assertTrue(value['authenticated'])
                                self.assertTrue(value['trustedDevice'])
                                self.assertIn('Max-Age=34560000', refreshed)
                    self.server.auth.manage({'action': 'revoke', 'id': Auth.key(token)})
                    self.server.auth = Auth(self.password, directory)
                    self.assertFalse(self.request('/api/auth', origin=origin, host=host, cookie=cookie, user_agent=ua)[1]['authenticated'])
                    self.assertFalse(self.request('/api/auth', origin=origin, host=host, user_agent=ua)[1]['authenticated'])

    def test_legacy_mobile_cookie_upgrades_only_while_still_valid(self):
        with tempfile.TemporaryDirectory(dir=ROOT/'.tmp') as directory:
            self.server.auth = Auth(self.password, directory)
            ua = 'Mozilla/5.0 BridgeMobile/0.1-Android'
            token, session = self.server.auth.new_session('192.0.2.2', ua)
            cookie = Auth.COOKIE + '=' + token
            with patch('bridge.features.auth.auth.time.time', return_value=session['created'] + 11 * 3600):
                self.server.auth = Auth(self.password, directory)
                _, pending, refreshed = self.request('/api/auth', cookie=cookie, user_agent=ua)
                self.assertFalse(pending['authenticated'])
                self.assertIsNone(refreshed)
                self.assertEqual(pending['authStatus'], 'confirmationPending')
                self.server.auth.manage({'action': 'approve-device', 'id': Auth.key(token), 'code': pending['deviceConfirmation']})
                _, value, refreshed = self.request('/api/auth', cookie=cookie, user_agent=ua)
                self.assertTrue(value['trustedDevice'])
                self.assertIn('Max-Age=34560000', refreshed)
            with patch('bridge.features.auth.auth.time.time', return_value=session['created'] + 401 * 86400):
                self.server.auth = Auth(self.password, directory)
                self.assertTrue(self.request('/api/auth', cookie=cookie, user_agent=ua)[1]['authenticated'])

            expired, row = self.server.auth.new_session('127.0.0.1', 'Legacy mobile browser')
            with patch('bridge.features.auth.auth.time.time', return_value=row['expires'] + 1):
                self.assertFalse(self.request('/api/auth', cookie=Auth.COOKIE+'='+expired, user_agent=ua)[1]['authenticated'])

    def test_exchange_cookie_csrf_and_password_path(self):
        self.assertEqual(self.request('/api/sessions')[0], 401)
        grant = self.server.pairing.control({'action': 'create', 'url': ORIGIN})
        token = grant['url'].split('#pair=')[1]
        self.assertEqual(self.request('/api/pair', {'token': token}, origin=None)[0], 403)
        self.assertEqual(self.request('/api/pair', {'token': token}, origin='https://example.com')[0], 403)
        code, data, cookie = self.request('/api/pair', {'token': token})
        self.assertEqual(code, 200); self.assertTrue(data['csrf']); self.assertIn('HttpOnly', cookie); self.assertIn('SameSite=Strict', cookie)
        cookie = cookie.split(';')[0]
        self.assertTrue(self.request('/api/auth', cookie=cookie)[1]['authenticated'])
        self.assertEqual(self.request('/api/pair', {'token': token})[0], 403)
        # Neither unauthenticated nor signed-in HTTP clients can mint grants.
        self.assertEqual(self.request('/api/pair/create', {}, cookie=cookie)[0], 403)
        self.assertEqual(self.request('/api/login', {'username': 'test', 'password': 'incorrect'})[0], 403)
        self.assertEqual(self.request('/api/login', {'username': 'test', 'password': 'test-password-long'})[0], 200)
        public = self.server.pairing.control({'action': 'create', 'url': 'https://example.com'})
        code, _, cookie = self.request('/api/pair', {'token': public['url'].split('#pair=')[1]}, origin='https://example.com', host='example.com')
        self.assertEqual(code, 200); self.assertIn('Secure', cookie)

    def test_external_proxy_requires_matching_origin_and_preserves_local_access_boundary(self):
        self.server.local_access = False
        public = 'https://example.com'
        self.assertEqual(self.request('/api/auth', origin=public, host='example.com')[0], 200)
        self.assertEqual(self.request('/api/login', {'username': 'test', 'password': 'test-password-long'},
                                      origin=public, host='example.com')[0], 200)
        self.assertEqual(self.request('/api/auth', origin=ORIGIN, host='example.com')[0], 403)
        self.assertEqual(self.request('/api/login', {'username': 'test', 'password': 'test-password-long'},
                                      origin=ORIGIN, host='example.com')[0], 403)
        self.assertEqual(self.request('/api/auth', origin=public, host='192.0.2.1:8787')[0], 403)
        self.assertEqual(self.request('/api/auth', origin=LOCAL, host='127.0.0.1:8787')[0], 403)
        connection = http.client.HTTPConnection('127.0.0.1', self.server.server_port, timeout=3)
        connection.putrequest('GET', '/api/auth', skip_host=True)
        connection.putheader('Host', 'example.com')
        connection.putheader('Origin', public)
        connection.putheader('Origin', public)
        connection.endheaders()
        response = connection.getresponse()
        self.assertEqual(response.status, 403)
        response.read(); connection.close()

    def test_custom_port_requires_exact_host_origin_pair(self):
        self.server.local_access = False
        public = 'https://bridge.example:8443'
        ordinary = 'https://bridge.example'
        self.server.origins.update((public, ordinary))
        self.server.hosts.update(('bridge.example:8443', 'bridge.example'))
        self.server.secure_hosts.update(('bridge.example:8443', 'bridge.example'))
        self.assertEqual(self.request('/api/auth', origin=public, host='bridge.example:8443')[0], 200)
        self.assertEqual(self.request('/api/auth', origin=ordinary, host='bridge.example')[0], 200)
        self.assertEqual(self.request('/api/auth', origin=public, host='bridge.example')[0], 403)
        self.assertEqual(self.request('/api/auth', origin=ordinary, host='bridge.example:8443')[0], 403)
        code, _, cookie = self.request('/api/login', {'username': 'test', 'password': 'test-password-long'},
                                       origin=public, host='bridge.example:8443')
        self.assertEqual(code, 200)
        self.assertIn('Secure', cookie)

    def test_forbidden_local_response_closes_before_reusing_client_for_public_entry(self):
        self.server.local_access = False
        connection = http.client.HTTPConnection('127.0.0.1', self.server.server_port, timeout=3)
        try:
            connection.request('GET', '/api/auth', headers={'Host': '127.0.0.1:8787', 'Origin': LOCAL})
            rejected = connection.getresponse()
            self.assertEqual(rejected.status, 403)
            self.assertEqual(rejected.getheader('Connection'), 'close')
            rejected.read()
            connection.request('GET', '/api/auth', headers={'Host': 'example.com', 'Origin': 'https://example.com'})
            accepted = connection.getresponse()
            self.assertEqual(accepted.status, 200)
            self.assertFalse(json.loads(accepted.read())['authenticated'])
        finally:
            connection.close()
