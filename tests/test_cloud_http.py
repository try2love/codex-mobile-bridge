import asyncio
import tempfile
import unittest
from urllib.request import Request
from aiohttp import ClientSession, ClientTimeout, DummyCookieJar, web

from bridge.features.network.cloud_account import CloudError, Controller
from bridge.features.network.cloud_http import CloudHTTP


class CloudHTTPTests(unittest.IsolatedAsyncioTestCase):
    async def asyncSetUp(self):
        self.peers, self.writes = [], 0
        async def handle(request):
            self.peers.append(request.transport.get_extra_info('peername'))
            if request.path.endswith('/redirect'):
                return web.Response(status=307, headers={'Location': '/v1/ok'})
            if request.path.endswith('/large'):
                return web.Response(body=b' ' * 65537)
            if request.path.endswith('/denied'):
                return web.json_response({'code': 'access_denied'}, status=403)
            if request.path.endswith('/write'):
                self.writes += 1
                request.transport.close()
                return web.Response()
            return web.json_response({'ok': True}, headers={'Set-Cookie': 'unused=secret'})
        app = web.Application()
        app.router.add_route('*', '/v1/{path:.*}', handle)
        self.runner = web.AppRunner(app)
        await self.runner.setup()
        site = web.TCPSite(self.runner, '127.0.0.1', 0)
        await site.start()
        self.origin = 'http://127.0.0.1:' + str(site._server.sockets[0].getsockname()[1])
        self.session = ClientSession(cookie_jar=DummyCookieJar(), timeout=ClientTimeout(total=2))
        self.http = CloudHTTP(self.session)

    async def asyncTearDown(self):
        await self.session.close()
        await self.runner.cleanup()

    async def call(self, path, method='GET'):
        return await asyncio.to_thread(self.http, Request(self.origin + '/v1/' + path,
            method=method, data=b'{}' if method == 'POST' else None))

    async def test_pool_reuses_tcp_and_never_saves_cookies(self):
        self.assertEqual(await self.call('ok'), {'ok': True})
        self.assertEqual(await self.call('ok'), {'ok': True})
        self.assertEqual(self.peers[0], self.peers[1])
        self.assertEqual(len(self.session.cookie_jar), 0)

    async def test_redirect_size_denial_and_unknown_write_are_not_replayed(self):
        for path, code in [('redirect', 'redirect_forbidden'), ('large', 'response_too_large'),
                           ('denied', 'access_denied'), ('write', 'network_or_certificate_error')]:
            with self.assertRaises(CloudError) as raised:
                await self.call(path, 'POST' if path == 'write' else 'GET')
            self.assertEqual(raised.exception.code, code)
        self.assertEqual(self.writes, 1)
        self.assertEqual(len(self.peers), 4)

    async def test_controller_keeps_origin_and_path_checks_before_pool(self):
        with tempfile.TemporaryDirectory() as root:
            c = Controller(root)
            calls = []
            c.http_request = lambda request: calls.append(request.full_url) or {'ok': True}
            self.assertEqual(c.request('https://cloud.example.test', '/v1/capabilities'), {'ok': True})
            for origin, path in [('http://cloud.example.test', '/v1/capabilities'),
                                 ('https://cloud.example.test', '/v1/../secret'),
                                 ('https://cloud.example.test', '/v1/a?token=x')]:
                with self.assertRaises(ValueError):
                    c.request(origin, path)
            self.assertEqual(calls, ['https://cloud.example.test/v1/capabilities'])
