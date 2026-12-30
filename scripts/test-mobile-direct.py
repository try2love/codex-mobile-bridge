#!/usr/bin/env python3
"""Check the compiled mobile core against two transient, same-host-only TLS listeners."""
import argparse
import contextlib
import ctypes as c
import hmac
import http.client
import ipaddress
import json
import secrets
import socket
import sys
import tempfile
import threading
from pathlib import Path
from urllib.parse import urlsplit

ROOT = Path(__file__).resolve().parents[1]
sys.path.insert(0, str(ROOT))

from bridge.api.httpd import GatewayServer
from bridge.features.auth.auth import Auth, password_record
from bridge.features.auth.device import DeviceProofs
from bridge.features.network.discovery import ConnectionDiscovery
from bridge.features.network.interfaces import eligible_lan_addresses
from bridge.features.network.lan_tls import LanIdentity


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument('library', type=Path, help='Locally built libcmb_cloud dynamic library')
    args = parser.parse_args()
    lib = c.CDLL(str(args.library.resolve(strict=True)))
    cb = c.CFUNCTYPE(c.c_int, c.c_char_p, c.c_void_p)
    lib.cmb_cloud_call.restype = c.c_void_p
    lib.cmb_cloud_call.argtypes = [c.c_char_p, c.c_char_p, cb, c.c_void_p]
    lib.cmb_cloud_free.argtypes = [c.c_void_p]
    state = b''

    @cb
    def save(raw, ctx):
        nonlocal state
        state = bytes(raw)
        return 1

    def action(op, **kw):
        args = {'op': op, 'stateRoot': str(data.absolute()), **kw}
        res = lib.cmb_cloud_call(json.dumps(args).encode(), state, save, None)
        try:
            value = json.loads(c.string_at(res))
        finally:
            lib.cmb_cloud_free(res)
        assert value['ok'], value.get('error')
        return value['result']

    def send(base, path='/api/auth', body=None, view=True, cookie=None, nonce=None, csrf=None, expect=200):
        addr = urlsplit(base)
        conn = http.client.HTTPConnection(addr.hostname, addr.port, timeout=10)
        headers = {'Origin': 'http://' + addr.netloc, 'User-Agent': 'BridgeMobile/1-Android'}
        if cookie:
            headers['Cookie'] = cookie
        if view:
            headers['X-CMB-Cloud-View'] = addr.path.split('/')[-1]
        else:
            path = addr.path + path
        if nonce:
            headers['X-CMB-Channel'] = nonce
        if csrf:
            headers['X-CSRF-Token'] = csrf
        if body is not None:
            headers['Content-Type'] = 'application/json'
        conn.request(
            'GET' if body is None else 'POST',
            path,
            None if body is None else json.dumps(body).encode(),
            headers,
        )
        res = conn.getresponse()
        raw = res.read()
        conn.close()
        assert res.status == expect, (path.split('?')[0], res.status, expect)
        if view:
            assert res.getheader('Set-Cookie') is None
        return json.loads(raw)

    def document(base, path='/', expect=200):
        addr = urlsplit(base)
        with contextlib.closing(http.client.HTTPConnection(addr.hostname, addr.port, timeout=10)) as conn:
            conn.request('GET', addr.path + path)
            response = conn.getresponse()
            assert response.status == expect, (path, response.status, expect)
            if expect == 200:
                assert b'/cmb-cloud-host.js' in response.read()

    # No saved installation, certificate, server port or account is used.
    (ROOT / '.tmp').mkdir(exist_ok=True)
    with tempfile.TemporaryDirectory(dir=ROOT / '.tmp') as tmp, contextlib.ExitStack() as stack:
        data = Path(tmp)
        addr = next(
            (
                ip
                for ip in eligible_lan_addresses()
                if ipaddress.ip_address(ip).version == 4 and ipaddress.ip_address(ip).is_private
            ),
            None,
        )
        if not addr:
            raise SystemExit('A private IPv4 interface is required')
        cfg = {
            'auth': {'mode': 'password', 'username': 'fixture', **password_record(secrets.token_urlsafe(36))},
            'origins': [],
        }

        def launch(parent=None):
            gateway = GatewayServer((addr, 0), object(), cfg, ROOT / 'web', shared=parent)
            gateway.verify_request = lambda request, client: client[0] == addr
            stack.callback(gateway.server_close)
            gateway.connection_discovery = ConnectionDiscovery(data, gateway)
            gateway.hosts.add(gateway.lan_host)
            gateway.secure_hosts.add(gateway.lan_host)
            gateway.origins.add('https://' + gateway.lan_host)
            th = threading.Thread(target=gateway.serve_forever, args=(0.02,), daemon=True)
            th.start()
            stack.callback(th.join)
            stack.callback(gateway.shutdown)
            return gateway, 'https://' + gateway.lan_host

        server, origin = launch()
        other, origin2 = launch(server)
        secret = server.pairing.control({'action': 'create', 'url': origin})['url'].split('#pair=')[1]
        base = action('directOpen', origin=origin, secret=secret)['base']
        assert set(json.loads(state)) == {'profiles', 'device_signer'}
        assert not send(base)['authenticated']
        print('Signed metadata over pinned TLS')
        csrf = send(base, '/api/pair', {'token': secret})['csrf']
        auth = send(base)
        assert auth['authenticated'] and auth['trustedDevice'] and auth['csrf'] == csrf
        print('One-use pairing and authenticated reads')
        scope = [auth['draftIdentity'], 'claude', 'account', 'local', 'chat']
        draft = {'key': 'composer-v1:draft:' + json.dumps(scope), 'value': '{"text":"会议纪要📌"}'}
        send(base, '/cmb-cloud-state', draft)
        cookie = action('directCookie', base=base, origin=origin)['cookie']
        assert cookie.startswith('codex_mobile_session_')
        name, root = cookie.split('=')
        assert name in json.loads(state)['lan_anchors']
        # Keep the local port reserved but not listening. Only a saved home
        # should ask the native reader to recover a failed main document.
        with socket.socket() as offline:
            offline.bind((addr, 0))
            down = 'https://%s:%d' % offline.getsockname()
            saved = action('directOpen', origin=down, cookie=cookie)['base']
            document(saved, expect=503)
            document(saved, '/?login=password')
            action('directClose', base=saved)
            for credentials in ({}, {'secret': secrets.token_urlsafe(32)}):
                fresh = action('directOpen', origin=down, **credentials)['base']
                document(fresh)
                action('directClose', base=fresh)
        print('Offline saved home, initial entry and explicit login')
        send(base, view=False, expect=403)
        # The session credential is never accepted as a replacement server CA.
        identity, context = server.lan_identity, server.lan_tls
        server.lan_identity = LanIdentity(None)
        server.lan_tls = server.lan_identity.listener(addr)
        changed = action('directOpen', origin=origin, cookie=cookie)['base']
        document(changed)
        send(changed, expect=502)
        action('directClose', base=changed)
        server.lan_identity, server.lan_tls = identity, context
        print('Unexpected server certificate rejected')
        route = action('directRoute', origin=origin, cookie=cookie)['base']
        assert send(route, view=False, cookie=cookie)['authenticated']
        assert send(base, urlsplit(base).path + '/api/auth')['authenticated']
        send(base, '/d/' + '0' * 32 + '/api/auth', expect=404)
        print('Native background and scoped document requests')
        scoped = (
            name
            + '=cmbroute1_'
            + hmac.new(root.encode(), ('gateway-route-v1\n' + origin2).encode(), 'sha256').hexdigest()
        )
        nonce = secrets.token_hex(16)
        action('directStage', base=base, origin=origin2, cookie=scoped, nonce=nonce)
        staged = send(base, nonce=nonce)
        assert (
            staged['authenticated']
            and auth['draftIdentity'] == staged['draftIdentity']
            and staged['csrf'] == csrf
        )
        send(base, nonce='1' * 32, expect=403)
        print('Roam to second TLS listener with same identity')
        action('directClose', base=base)
        reopened = action('directOpen', origin=origin2, cookie=scoped)['base']
        document(reopened)
        assert send(reopened, '/cmb-cloud-state') == {}
        send(reopened, '/cmb-cloud-state', draft, expect=403)
        assert send(reopened)['authenticated']
        assert send(reopened, '/cmb-cloud-state') == {draft['key']: draft['value']}
        action('directClose', base=reopened)
        separate, alternate = launch()
        pair = separate.pairing.control({'action': 'create', 'url': alternate})['url'].split('#pair=')[1]
        isolated = action('directOpen', origin=alternate, secret=pair)['base']
        send(isolated, '/api/pair', {'token': pair})
        others = send(isolated)
        assert others['authenticated'] and auth['draftIdentity'] != others['draftIdentity']
        assert send(isolated, '/cmb-cloud-state') == {}
        action('directClose', base=isolated)
        print('Draft restored across addresses and isolated from a second gateway')
        old = action('directOpen', origin='http' + origin[5:], cookie=cookie)['base']
        assert send(old)['authenticated']
        print('Legacy address restored over HTTPS')
        stable = state
        state = b''
        wrong = action('directOpen', origin=origin, cookie=cookie)['base']
        assert not send(wrong)['authenticated']
        assert send(wrong, '/cmb-cloud-state') == {}
        action('directClose', base=wrong)
        print('Cloned cookie rejected')
        legacy_token, prior = server.auth.new_session('192.0.2.8', 'BridgeMobile/1-Android')
        state = b''
        legacy = action('directOpen', origin='http' + origin[5:], cookie=name + '=' + legacy_token)['base']
        pending = send(legacy)
        assert not pending['authenticated'] and pending['deviceConfirmation'].isdigit()
        server.auth.manage(
            {'action': 'approve-device', 'id': Auth.key(legacy_token), 'code': pending['deviceConfirmation']}
        )
        assert send(legacy)['csrf'] == prior['csrf']
        assert action('directCookie', base=legacy, origin=origin)['cookie'] == name + '=' + legacy_token
        action('directClose', base=legacy)
        print('Legacy phone approved once without re-pairing')
        state = stable
        restored = action('directOpen', origin=origin, cookie=cookie)['base']
        assert send(restored)['authenticated']
        server.proofs = DeviceProofs('b' * 32)
        server.instance_id = 'b' * 32
        assert send(restored)['authenticated']
        print('App and gateway restart')
        server.proofs.started += 3600
        assert send(restored)['authenticated']
        server.proofs.started -= 1800
        send(restored, '/api/logout', {}, csrf=csrf, expect=401)
        assert send(restored)['authenticated']
        print('Clock recovery without replaying logout')
        server.auth.manage({'action': 'revoke', 'id': Auth.key(root)})
        assert not send(restored)['authenticated']
        print('Revoked')
        for base in (old, restored, route):
            action('directClose', base=base)


if __name__ == "__main__":
    main()
