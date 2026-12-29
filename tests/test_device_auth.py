"""Exercise TLS bootstrap, roaming and possession checks against a private test listener."""
import base64
import hashlib
import hmac
import http.client
import json
import secrets
import socket
import ssl
import tempfile
import threading
import time
import unittest
from pathlib import Path
from unittest.mock import patch

from bridge.api.httpd import GatewayServer
from bridge.features.auth.auth import Auth
from bridge.features.network.discovery import ConnectionDiscovery, mac
from bridge.features.network.lan_tls import LanIdentity, local_probe
from device_signer import DeviceSigner

ROOT = Path(__file__).resolve().parents[1]
HOST = '192.0.2.8:12345'
ORIGIN = 'https://' + HOST
PUBLIC = 'https://gateway.example'
UA = 'BridgeMobile/1.0-HarmonyOS'


class DeviceAccess(unittest.TestCase):
    def setUp(self):
        (ROOT / '.tmp').mkdir(exist_ok=True)
        work = tempfile.TemporaryDirectory(dir=ROOT / '.tmp')
        self.addCleanup(work.cleanup)
        self.directory = Path(work.name)
        cfg = {'auth': {'mode': 'none'}, 'origins': [ORIGIN, PUBLIC, 'http://localhost']}
        self.server = GatewayServer(('127.0.0.1', 0), object(), cfg, ROOT / 'web')
        self.addCleanup(self.server.server_close)
        self.server.connection_discovery = ConnectionDiscovery(self.directory, self.server)
        self.server.lan_identity = LanIdentity(self.directory)
        self.server.lan_tls = self.server.lan_identity.listener('192.0.2.8')
        self.server.lan_host = HOST
        self.server.lan_renew = time.monotonic() + 60
        worker = threading.Thread(target=self.server.serve_forever, args=(0.02,), daemon=True)
        worker.start()
        self.addCleanup(worker.join)
        self.addCleanup(self.server.shutdown)
        self.device = DeviceSigner()
        self.context = local_probe(self.directory)

    def request(self, path='/api/auth', token='', body=None, *, proof=None, tls=True, origin=ORIGIN,
                csrf=None, forwarded=None):
        headers = {'Host': origin.split('://')[1], 'User-Agent': UA, 'Origin': origin}
        if token:
            headers['Cookie'] = self.server.auth.cookie_name + '=' + token
        method = 'GET' if body is None else 'POST'
        if proof is None:
            proof = self.device.sign(self.server, origin, method, path)
        if proof:
            headers['X-CMB-Device'] = proof
        if csrf:
            headers['X-CSRF-Token'] = csrf
        if forwarded:
            headers['X-Forwarded-For'] = forwarded
        if path.startswith('/api/connection/certificate'):
            headers.pop('Origin')
        if body is not None:
            headers['Content-Type'] = 'application/json'
        conn = http.client.HTTPConnection('127.0.0.1', self.server.server_port, timeout=3)
        try:
            if tls:
                stream = socket.create_connection(self.server.server_address, 3)
                conn.sock = self.context.wrap_socket(stream, server_hostname='192.0.2.8')
            conn.request(method, path, None if body is None else json.dumps(body), headers)
            response = conn.getresponse()
            return response.status, json.loads(response.read()), response.getheader('Set-Cookie')
        finally:
            conn.close()

    def grant(self):
        return self.server.pairing.control({'action': 'create', 'url': ORIGIN})['url'].split('#pair=')[1]

    def pair(self, grant=None):
        code, value, cookie = self.request('/api/pair', body={'token': grant or self.grant()})
        self.assertEqual(code, 200, value)
        self.assertIn('; Secure', cookie)
        return cookie.split(';')[0].split('=')[1], value['csrf']

    def certificate(self, secret, code=200):
        challenge = secrets.token_hex(32)
        digest = Auth.key(secret)
        target = '/api/connection/certificate?id=' + Auth.key(digest) + '&challenge=' + challenge
        status, value, cookie = self.request(target, proof='', tls=False)
        self.assertEqual(status, code, value)
        self.assertIsNone(cookie)
        if code == 200:
            self.assertEqual(set(value), {'certificate', 'proof'})
            raw = base64.b64decode(value['certificate'])
            assertion = '\n'.join(('cmb-lan-v1', ORIGIN, challenge, hashlib.sha256(raw).hexdigest()))
            self.assertEqual(hmac.new(digest.encode(), assertion.encode(), hashlib.sha256).hexdigest(), value['proof'])
            self.assertEqual(raw, self.server.lan_identity.certificate)
            self.context = ssl.SSLContext(ssl.PROTOCOL_TLS_CLIENT)
            self.context.load_verify_locations(cadata=raw)

    def test_lan_certificate_origin_and_upgrade(self):
        grant = self.grant()
        self.certificate(grant)
        self.assertEqual(self.request('/api/pair', body={'token': grant}, proof='')[0], 403)
        self.assertEqual(self.request('/api/pair', body={'token': grant}, tls=False)[0], 403)
        self.assertEqual(self.request(tls=False, origin=PUBLIC, forwarded='127.0.0.1')[0], 403)
        self.assertEqual(self.request(tls=False, origin='http://localhost')[0], 403)
        self.assertEqual(self.request(origin=PUBLIC)[0], 403)
        self.assertEqual(self.request('/api/login', body={})[0], 403)
        token, _ = self.pair(grant)
        self.certificate(grant, 403)
        self.certificate(token)
        self.assertTrue(self.request(token=token)[1]['authenticated'])
        identity = LanIdentity(self.directory)
        identity.listener('192.0.2.9')
        self.assertEqual(identity.certificate, self.server.lan_identity.certificate)
        self.server.auth.manage({'action': 'revoke', 'id': Auth.key(token)})
        self.certificate(token, 403)

    def test_copied_cookie_replays_and_wrong_targets_are_inert(self):
        token, csrf = self.pair()
        signature = self.device.sign(self.server, ORIGIN, 'GET', '/api/auth')
        accepted = self.request(token=token, proof=signature)[1]
        self.assertTrue(accepted['authenticated'])
        other = DeviceSigner()
        for bad in ('', signature, other.sign(self.server, ORIGIN, 'GET', '/api/auth'),
                    self.device.sign(self.server, PUBLIC, 'GET', '/api/auth'),
                    self.device.sign(self.server, ORIGIN, 'POST', '/api/auth'),
                    self.device.sign(self.server, ORIGIN, 'GET', '/api/auth?x=1'),
                    self.device.sign(self.server, ORIGIN, 'GET', '/api/auth', clock=self.server.proofs.now()-90)):
            _, info, cookie = self.request(token=token, proof=bad)
            self.assertFalse(info['authenticated'])
            self.assertIsNone(cookie)
            self.assertIsNone(info['csrf'])
            self.assertNotIn('mobileRoutes', info)
            self.assertNotIn('deviceConfirmation', info)
        self.assertEqual(self.request('/api/logout', token, {}, csrf=csrf, proof='')[0], 401)
        self.assertTrue(self.request(token=token)[1]['authenticated'])
        self.assertEqual(self.request('/api/logout', token, {}, csrf=csrf)[0], 200)
        self.assertFalse(self.request(token=token)[1]['authenticated'])

    def test_roaming_scope_and_revocation(self):
        token, _ = self.pair()
        info = self.request(token=token)[1]
        self.assertIn(PUBLIC, info['mobileRoutes']['endpoints'])
        route = 'cmbroute1_' + hmac.new(token.encode(), ('gateway-route-v1\n' + PUBLIC).encode(), 'sha256').hexdigest()
        self.assertFalse(self.request(token=route)[1]['authenticated'])
        # Switch from the direct TLS listener to a local TLS-terminating proxy.
        self.server.lan_tls = None
        for address in ('192.0.2.9', '2001:db8::9', '198.51.100.72'):
            _, value, _ = self.request(token=route, origin=PUBLIC, tls=False, forwarded=address)
            self.assertTrue(value['authenticated'])
            self.assertEqual(value['draftIdentity'], info['draftIdentity'])
            self.assertEqual(self.server.auth.get(token)['ip'], address)
        self.assertFalse(self.request(token=route, origin=PUBLIC, tls=False, proof='')[1]['authenticated'])
        self.assertFalse(self.request(token=token, origin='http://localhost', tls=False, proof='')[1]['authenticated'])
        self.server.auth.manage({'action': 'revoke', 'id': Auth.key(token)})
        self.assertFalse(self.request(token=route, origin=PUBLIC, tls=False)[1]['authenticated'])

    def test_repeated_pairing_groups_only_verified_phone_logins_and_revokes_the_confirmed_set(self):
        auth = self.server.auth
        first, _ = self.pair()
        second, _ = self.pair()
        ids = [Auth.key(first), Auth.key(second)]
        with patch.object(self, 'device', DeviceSigner()):
            other, _ = self.pair()
        legacy, _ = auth.new_session('192.0.2.8', UA)
        browser, _ = auth.new_session('192.0.2.8', 'Browser', device_key=auth.get(first)['deviceKey'])
        before = auth.manage({'action': 'list'})['sessions']
        rows = {row['id']: row for row in before}
        self.assertIn(rows[ids[0]]['deviceId'], ids)
        self.assertEqual(rows[ids[0]]['deviceId'], rows[ids[1]]['deviceId'])
        self.assertEqual(rows[Auth.key(other)]['deviceId'], Auth.key(other))
        for token in (legacy, browser):
            self.assertNotIn('deviceId', rows[Auth.key(token)])
        self.assertNotIn(auth.get(first)['deviceKey'], json.dumps(before))
        for row in before:
            self.assertFalse({'csrf', 'deviceKey', 'routeBindings'} & row.keys())
        request = {'action': 'revoke-device', 'id': ids[0], 'ids': ids}
        for invalid in ([], ids[:1], ids * 2, ids + [Auth.key(other)], [ids[0], Auth.key(browser)], None):
            with self.assertRaises(ValueError):
                auth.manage({**request, 'ids': invalid})
        for token in (legacy, browser):
            with self.assertRaises(ValueError):
                auth.manage({**request, 'id': Auth.key(token), 'ids': [Auth.key(token)]})
        self.assertEqual(auth.manage({})['sessions'], before)

        third, _ = self.pair()
        with self.assertRaisesRegex(ValueError, '重新确认'):
            auth.manage(request)
        self.assertTrue(all(auth.get(token) for token in (first, second, third)))
        auth.manage({'action': 'revoke', 'id': Auth.key(third)})
        self.assertIsNone(auth.get(third))
        self.assertTrue(all(auth.get(token) for token in (first, second)))
        for token in (first, second):
            self.assertIn(PUBLIC, self.request(token=token)[1]['mobileRoutes']['endpoints'])
        self.server.lan_tls = None
        routes = ['cmbroute1_' + hmac.new(token.encode(), ('gateway-route-v1\n' + PUBLIC).encode(),
                                         'sha256').hexdigest() for token in (first, second)]
        for token in routes:
            self.assertTrue(self.request(token=token, origin=PUBLIC, tls=False)[1]['authenticated'])
        after = auth.manage({**request, 'ids': ids[::-1]})['sessions']
        self.assertEqual({row['id'] for row in after}, {Auth.key(t) for t in (other, legacy, browser)})
        for token in [first, second, *routes]:
            self.assertFalse(self.request(token=token, origin=PUBLIC, tls=False)[1]['authenticated'])

    def test_desktop_confirmation_preserves_one_legacy_device_only(self):
        auth = self.server.auth
        token, prior = auth.new_session('192.0.2.7', UA)
        key = auth.key(token)
        auth.manage({'action': 'rename', 'id': key, 'name': 'My phone'})
        self.assertNotIn('deviceConfirmation', self.request(token=token, proof='')[1])
        _, info, cookie = self.request(token=token)
        self.assertIsNone(cookie)
        self.assertFalse(info['authenticated'])
        self.assertTrue(auth.manage({})['sessions'][0]['confirmationPending'])
        proposal = {'action': 'approve-device', 'id': key, 'code': info['deviceConfirmation']}
        with self.assertRaises(ValueError):
            auth.manage({**proposal, 'code': '123'})
        with patch('bridge.features.auth.auth.time.monotonic', return_value=time.monotonic()+301):
            with self.assertRaises(ValueError):
                auth.manage(proposal)
        auth.manage(proposal)
        with self.assertRaises(ValueError):
            auth.manage(proposal)
        self.assertEqual(self.request(token=token)[1]['csrf'], prior['csrf'])
        self.assertEqual(auth.get(token)['name'], 'My phone')
        self.device = DeviceSigner()
        self.assertFalse(self.request(token=token)[1]['authenticated'])

    def test_unknown_cookie_cannot_exhaust_the_replay_cache(self):
        before = len(self.server.proofs.seen)
        for _ in range(3):
            self.assertFalse(self.request(token=secrets.token_urlsafe(32))[1]['authenticated'])
        self.assertEqual(len(self.server.proofs.seen), before)

    def test_https_renewal_keeps_the_active_upgrade_route_until_removed(self):
        root, csrf = self.pair()
        auth = self.server.auth
        binding = auth.get(root)
        old = 'http://' + HOST
        route = 'cmbroute1_' + mac(root, 'gateway-route-v1\n' + old)
        secure = 'cmbroute1_' + mac(root, 'gateway-route-v1\n' + ORIGIN)
        binding['routeBindings'] = {old: Auth.key(route)}
        binding['routeRenewal'] = Auth.key(mac(root, 'gateway-route-renew-v1'))
        info = self.request(token=route)[1]
        self.assertTrue(info['authenticated'])
        self.assertIn(ORIGIN, info['mobileRoutes']['unbound'])
        device = info['mobileRoutes']['deviceId']
        digest = Auth.key(secure)
        message = '\n'.join(('route-grant-v1', device, ORIGIN, digest))
        proposal = {'deviceId': device, 'anchor': PUBLIC, 'bindings': {
            ORIGIN: {'digest': digest, 'proof': mac(binding['routeRenewal'], message)}}}
        self.assertEqual(self.request('/api/connection/routes', route, proposal, csrf=csrf)[0], 200)
        self.assertTrue(self.request(token=route)[1]['authenticated'])
        self.assertTrue(self.request(token=secure)[1]['authenticated'])
        self.assertFalse(self.request(token=route, proof='')[1]['authenticated'])
        self.assertTrue(self.request(token=root)[1]['authenticated'])
        self.certificate(route)
        self.assertFalse(self.server.connection_discovery.resolve_cookie(route, PUBLIC))
        self.assertNotIn('routeUpgrade', auth.manage({})['sessions'][0])
        self.server.connection_discovery.published = lambda: [PUBLIC]
        self.server.connection_discovery.mobile_routes(root)
        self.assertFalse(self.request(token=route)[1]['authenticated'])
        self.assertFalse(self.request(token=secure)[1]['authenticated'])
        self.certificate(route, 403)

    def test_pre_tls_scoped_route_survives_only_for_the_same_authority(self):
        token, _ = self.pair()
        discovery = self.server.connection_discovery
        route = 'cmbroute1_' + secrets.token_hex(32)
        key = Auth.key(route)
        bindings = {'http://' + HOST: key}
        self.server.auth.get(token)['routeBindings'] = bindings
        self.certificate(route)
        proof = discovery.prove(Auth.key(key), 'a'*64, ORIGIN, discovery.gateway_id)
        self.assertEqual(proof['deviceId'], discovery.gateway_id)
        self.assertTrue(self.request(token=route)[1]['authenticated'])
        self.assertFalse(discovery.resolve_cookie(route, PUBLIC))
        bindings[ORIGIN] = secrets.token_hex(32)
        self.assertFalse(discovery.resolve_cookie(route, ORIGIN))
        self.certificate(route, 403)
        with self.assertRaises(PermissionError):
            discovery.prove(Auth.key(key), 'a'*64, ORIGIN, discovery.gateway_id)
