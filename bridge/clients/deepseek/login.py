"""Interactive Harness authorization, with a one-use IPv4 loopback callback."""
import base64
import hashlib
import json
import math
import platform
import secrets
import sys
import time
import uuid
from datetime import datetime
from http.server import BaseHTTPRequestHandler, HTTPServer
from urllib import parse, request

from bridge.features.auth.tls import client_context
from .accounts import ORIGIN, _NoRedirect


def _post(method, fields, headers):
    if method not in ('auth_init', 'auth_exchange', 'auth_cancel'):
        raise ValueError()
    req = request.Request(ORIGIN+'/auth-api/v0/dsh/'+method, data=json.dumps(fields).encode(),
                          headers={**headers, 'Content-Type': 'application/json', 'Accept': 'application/json'})
    opener = request.build_opener(_NoRedirect(), request.HTTPSHandler(context=client_context()))
    with opener.open(req, timeout=4 if method == 'auth_cancel' else 15) as response:
        raw = response.read(65537)
    if len(raw) > 65536:
        raise ValueError()
    envelope = json.loads(raw)
    data = envelope.get('data')
    if envelope.get('code') != 0 or not isinstance(data, dict) or data.get('biz_code') != 0 or not isinstance(data.get('biz_data'), dict):
        raise ValueError()
    return data['biz_data']


def _page(url, path):
    parsed = parse.urlsplit(url)
    if (not isinstance(url, str) or len(url) > 8192 or not url.isascii()
            or any(c.isspace() or c == '\\' or not c.isprintable() for c in url)
            or parsed.scheme != 'https' or parsed.netloc != 'platform.deepseek.com'
            or parsed.path != path or '#' in url):
        raise ValueError()
    return url


class _Callback(BaseHTTPRequestHandler):
    timeout = 1

    def log_message(self, *args):
        pass  # The query includes a one-time authorization code.

    def do_GET(self):
        valid = False
        try:
            url = parse.urlsplit(self.path)
            params = parse.parse_qs(url.query, keep_blank_values=True, max_num_fields=12, errors='strict')
            states, codes = params.get('state', []), params.get('code', [])
            valid = (self.headers.get_all('Host') == [self.server.authority]
                     and self.path.startswith('/oauth/callback?') and not url.fragment
                     and len(states) == len(codes) == 1 and states[0].isascii()
                     and secrets.compare_digest(states[0], self.server.state)
                     and 0 < len(codes[0]) <= 4096 and codes[0].isprintable()
                     and not self.server.code and self.server.accepting())
            if valid:
                self.server.code = codes[0]
        except (UnicodeError, ValueError):
            pass
        self.send_response(200 if valid else 400)
        self.send_header('Content-Type', 'text/plain; charset=utf-8')
        self.send_header('Cache-Control', 'no-store')
        self.send_header('Referrer-Policy', 'no-referrer')
        self.send_header('Content-Security-Policy', "default-src 'none'")
        self.end_headers()
        self.wfile.write(('已收到授权，请返回网关查看结果。\nReturn to the gateway to check sign-in.'
                          if valid else '授权无效，请返回网关。\nInvalid authorization.').encode())


class _Loopback(HTTPServer):
    allow_reuse_address = False

    def handle_error(self, *args):
        pass  # The browser can close the socket before receiving the acknowledgement.


def authorize(attempt, version, locale):
    verifier = secrets.token_urlsafe(32)
    challenge = base64.urlsafe_b64encode(hashlib.sha256(verifier.encode()).digest()).decode().rstrip('=')
    offset = datetime.now().astimezone().utcoffset()
    headers = {'x-client-platform': 'web', 'x-client-bundle-id': '', 'x-client-version': version,
               'x-client-locale': locale, 'x-client-timezone-offset': str(int(offset.total_seconds()))}
    with _Loopback(('127.0.0.1', 0), _Callback) as listener:
        listener.timeout = .25
        listener.state = secrets.token_urlsafe(32)
        listener.authority = '127.0.0.1:'+str(listener.server_port)
        listener.code = None
        listener.accepting = attempt.active
        uri = 'http://'+listener.authority+'/oauth/callback'
        attempt.check()
        started = time.monotonic()
        data = _post('auth_init', {'state': listener.state, 'redirect_uri': uri, 'login_source': 'web',
                                   'code_challenge': challenge, 'code_challenge_method': 'S256', 'locale': locale}, headers)
        identifier = data.get('authorize_id')
        lifetime = data.get('expires_in')
        if (not isinstance(identifier, str) or not identifier or type(lifetime) not in (int, float)
                or not math.isfinite(lifetime) or lifetime <= 0):
            raise ValueError()
        try:
            attempt.deadline = min(attempt.deadline, started+lifetime)
            attempt.waiting(_page(data['authorize_url'], '/dsh/authorize'))
            while not listener.code:
                attempt.check()
                listener.handle_request()
            attempt.checking()
        except Exception:
            try:
                _post('auth_cancel', {'authorize_id': identifier, 'code_verifier': verifier}, headers)
            except Exception:
                pass
            raise
    attempt.check()
    result = _post('auth_exchange', {'code': listener.code, 'code_verifier': verifier, 'redirect_uri': uri,
                                    'device_id': str(uuid.uuid4()), 'device_model': sys.platform+'-'+platform.machine(),
                                    'os_version': sys.platform+' '+platform.release()}, headers)
    _page(result['authorized_url'], '/dsh/authorized')
    return result
