"""Run the real desktop Connector with synthetic local services and account state."""
import asyncio
import base64
import json
import os
from pathlib import Path
import socket
import ssl
import sys
import threading
from types import SimpleNamespace
from unittest.mock import Mock, patch
from urllib.parse import urlsplit

from aiohttp import web

ROOT = Path(__file__).resolve().parents[2]
sys.path.insert(0, str(ROOT))
from bridge.api.httpd import GatewayServer, Handler
from bridge.features.network.cloud_connector import Connector
from bridge.features.network.cloud_crypto import new_key
from bridge.features.notifications.channels import write_json

THREAD = '11111111-1111-4111-8111-111111111111'
UPLOAD = '22222222-2222-4222-8222-222222222222'


class FixtureHandler(Handler):
    reads = {}
    mutex = threading.Lock()

    def _handle_method(self, write):
        path = urlsplit(self.path).path
        if path == '/api/clients' or path.startswith('/api/sessions/' + THREAD + '/'):
            self.check_request(write=write)
            if not self.login_session():
                return self.output(401, {'error': 'unauthorized'})
            key = f'{self.command} {path}'
            with self.mutex:
                self.reads[key] = self.reads.get(key, 0) + 1
            if path.endswith('/send') and write:
                self.rfile.read(int(self.headers['Content-Length']))
                self.close_connection = True
                self.connection.shutdown(socket.SHUT_RDWR)
                return
            if path.endswith(f'/uploads/{UPLOAD}/preview') and not write:
                self.send_response(200)
                self.send_header('Content-Type', 'application/octet-stream')
                self.send_header('Content-Length', str(20 * 1024 * 1024))
                self.end_headers()
                for _ in range(320):
                    self.wfile.write(b'P' * 65536)
                return
            return self.output(200, {'clients': []})
        return super()._handle_method(write)


async def main():
    start, output = (Path(arg).resolve() for arg in sys.argv[1:])
    data = json.loads(start.read_text())
    assert urlsplit(data['origin']).hostname == '127.0.0.1'
    profile = start.parent / 'mobile-desktop'
    profile.mkdir(mode=0o700, exist_ok=False)
    tls = ssl.create_default_context(cafile=data['ca'])
    helper = Path(os.environ['BRIDGE_VNT_FIXTURE_HELPER']).resolve(strict=True)
    connector = Connector(profile, SimpleNamespace(notifications=None))
    gateway = data['gateway']
    config = {'origin': data['origin'], 'account_id': data['account_id'], 'gateway_id': gateway['id'],
              'enabled': True, 'login': 'relogin-user'}
    write_json(connector.accounts.path, config)
    vault = {**config, 'device_token': gateway['device_token'], 'control_private': data['control_private'],
             'preview_private': base64.b64encode(new_key()).decode('ascii')}
    connector.accounts.secret = lambda _: vault

    def server():
        http = GatewayServer(('127.0.0.1', 0), Mock(),
            {'auth': {'mode': 'password', 'sessionHours': 0}, 'origins': [], 'localAccess': True}, ROOT / 'web')
        http.RequestHandlerClass = FixtureHandler
        private = f'127.0.0.1:{http.server_port}'
        http.origins.add('http://' + private)
        http.hosts.add(private)
        return http

    async def challenge(request):
        value = await request.json()
        pending = await asyncio.to_thread(connector.control, {'action': 'devices'})
        for record in pending['devices']:
            if (record['binding_id'] == value['binding'] and record['safety_code'] == value['code']
                    and record['pairing_code'] and not record['scan_verified']):
                return web.json_response({'payload': record['pairing_code']})
        raise web.HTTPForbidden()

    async def status(request):
        with FixtureHandler.mutex:
            return web.json_response({'http_reads': dict(FixtureHandler.reads)})

    control = web.Application(client_max_size=4096)
    control.router.add_post('/challenge', challenge)
    control.router.add_get('/status', status)
    with (patch('bridge.features.network.cloud_account.client_context', return_value=tls),
          patch('bridge.features.network.cloud_connector.client_context', return_value=tls),
          patch('bridge.features.network.cloud_transport.helper_path', return_value=helper)):
        connector.start(server)
        runner = web.AppRunner(control, access_log=None)
        await runner.setup()
        site = web.TCPSite(runner, '127.0.0.1', 0)
        await site.start()
        try:
            async with asyncio.timeout(20):
                while not connector.ws or connector.ws.closed:
                    await asyncio.sleep(.1)
            sanitized = {key: data[key] for key in ('origin', 'certificate', 'ca')}
            sanitized['gateway'] = {key: gateway[key] for key in ('id', 'control_public_key')}
            sanitized['control'] = f'http://127.0.0.1:{site._server.sockets[0].getsockname()[1]}'
            write_json(output, sanitized)
            print('Synthetic mobile desktop ready', flush=True)
            await asyncio.Event().wait()
        finally:
            await runner.cleanup()
            await asyncio.to_thread(connector.close)


if __name__ == '__main__':
    os.umask(0o077)
    asyncio.run(main())
