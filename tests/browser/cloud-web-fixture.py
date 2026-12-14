"""Synthetic desktops for the Go account-Web fixture; never touches real clients."""
import asyncio
import argparse
import json
import os
import ssl
import sys
import threading
import time
import urllib.request
from pathlib import Path
from types import SimpleNamespace
from urllib.parse import urlsplit
from unittest.mock import Mock
from unittest.mock import patch

import aiohttp

ROOT = Path(__file__).resolve().parents[2]
sys.path.insert(0, str(ROOT))
from bridge.api.httpd import GatewayServer, Handler
from bridge.features.network.cloud_web import CloudWeb


def accounts_for(config, token, tls):
    def request(path, method='GET', value=None):
        data = json.dumps(value).encode() if value is not None else None
        req = urllib.request.Request(config['origin'] + path, data=data, method=method,
            headers={'Authorization': 'Bearer ' + token, 'Content-Type': 'application/json'})
        with urllib.request.urlopen(req, timeout=10, context=tls) as response:
            return json.load(response)
    return SimpleNamespace(config=lambda: config, secret=lambda _: {'device_token': token},
        device_request=request, web_access_state=lambda _: {'allowed': True, 'revision': 1, 'error': ''})


async def serve_control(owner, remote, token):
    web = CloudWeb(owner)
    watcher = asyncio.create_task(web.run(remote))
    try:
        async with remote.ws_connect(owner.accounts.config()['origin'] + '/v1/ws/gateway',
            protocols=('bridge-control-v1',), heartbeat=10,
            headers={'Authorization': 'Bearer ' + token, 'X-Bridge-Web': 'enabled'}) as control:
            async for message in control:
                if message.type is aiohttp.WSMsgType.TEXT:
                    value = json.loads(message.data)
                    if value.get('kind') == 'transport_ready' and value.get('service') == 'bridge.web.v1':
                        await web.prepare(value['scope_id'])
    finally:
        watcher.cancel()
        await asyncio.gather(watcher, return_exceptions=True)


class FixtureHandler(Handler):
    delay = 0

    def _handle_method(self, write):
        if self.delay:
            time.sleep(self.delay)
        path = urlsplit(self.path).path
        if path in ('/api/clients', '/api/sessions', '/api/projects', '/api/activity', '/api/file-transfer'):
            self.check_request(write=write)
            if not self.login_session():
                return self.output(401, {'error': 'fixture unauthorized'})
            value = {'sessions': [], 'connected': True, 'complete': True, 'remoteHosts': [], 'availableSources': ['desktop']}
            if path == '/api/clients':
                value = {'clients': [{'id': 'codex', 'name': 'Codex', 'enabled': True, 'connected': True,
                                     'installed': True, 'running': True, 'configured': True, 'selectable': True}], 'computer': 'Web fixture'}
            elif path == '/api/projects':
                value = {'projects': []}
            elif path == '/api/file-transfer':
                value = {'uploadMiB': 20, 'clickDownloadMiB': 20}
            if write:
                self.rfile.read(int(self.headers.get('Content-Length', '0')))
            return self.output(200, value)
        return super()._handle_method(write)


async def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument('settings', type=Path)
    parser.add_argument('--request-delay-ms', type=int, default=0)
    args = parser.parse_args()
    if not 0 <= args.request_delay_ms <= 2000:
        parser.error('request delay must be between 0 and 2000 ms')
    FixtureHandler.delay = args.request_delay_ms / 1000
    settings = json.loads(args.settings.read_text())
    ca_path = os.environ.get('BRIDGE_WEB_FIXTURE_CA', os.environ.get('BRIDGE_VNT_FIXTURE_CA', os.environ['BRIDGE_VNT_FIXTURE_CERT']))
    tls = ssl.create_default_context(cafile=ca_path)
    if 'BRIDGE_WEB_FIXTURE_CA' in os.environ:
        from bridge.features.auth import tls as verified_tls
        def fixture_client_context():
            context = verified_tls.client_context()
            context.load_verify_locations(cafile=ca_path)
            return context
        patch('bridge.features.network.cloud_connector.client_context', side_effect=fixture_client_context).start()
        patch('bridge.features.network.shared_relay.client_context', side_effect=fixture_client_context).start()
    executable = Path(os.environ['BRIDGE_VNT_FIXTURE_HELPER']).resolve(strict=True)
    servers, tasks = [], []
    with patch('bridge.features.network.cloud_transport.helper_path', return_value=executable):
      async with aiohttp.ClientSession(timeout=aiohttp.ClientTimeout(total=None), cookie_jar=aiohttp.DummyCookieJar()) as local, aiohttp.ClientSession(connector=aiohttp.TCPConnector(ssl=tls)) as remote:
        for device in settings['devices']:
            bridge = Mock()
            bridge.accounts.public.return_value = {
                'accounts': [{
                    'id': 'fixture-account', 'kind': 'chatgpt', 'name': 'Fixture Codex account',
                    'details': {'usage': {'status': 'ready', 'checkedAt': time.time(), 'limits': []}},
                }],
                'activeId': 'fixture-account', 'current': {'status': 'ready'}, 'switch': {'phase': 'idle'},
            }
            bridge.accounts.info.request.return_value = bridge.accounts.public.return_value
            bridge.cli_access.public.return_value = {}
            server = GatewayServer(('127.0.0.1', 0), bridge,
                {'auth': {'mode': 'password', 'sessionHours': 0}, 'origins': [], 'localAccess': True}, ROOT/'web')
            server.RequestHandlerClass = FixtureHandler
            server.notifications = SimpleNamespace(lock=threading.Lock(), data_dir=args.settings.parent / device['id'])
            origin = 'http://127.0.0.1:' + str(server.server_port)
            server.origins.add(origin);server.hosts.add(origin.removeprefix('http://'))
            threading.Thread(target=server.serve_forever, daemon=True).start();servers.append(server)
            config = {'origin': settings['origin'], 'account_id': device['account_id'], 'gateway_id': device['id']}
            accounts = accounts_for(config, device['device_token'], tls)
            owner = SimpleNamespace(accounts=accounts, closed=threading.Event(), server=server, local=local,
                                    local_origin=origin, relay_current=lambda _: True)
            tasks.append(asyncio.create_task(serve_control(owner, remote, device['device_token'])))
        print('Synthetic live desktop connectors running', flush=True)
        try:
            await asyncio.gather(*tasks)
        finally:
            for server in servers:
                server.shutdown();server.server_close()


if __name__ == '__main__':
    asyncio.run(main())
