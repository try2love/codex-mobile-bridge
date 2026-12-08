"""Three real isolated gateway listeners; receipts contain synthetic sessions only."""
import argparse
import json
import os
from pathlib import Path
import signal
import sys
import tempfile
import threading

ROOT = Path(__file__).resolve().parents[2]
sys.path.insert(0, str(ROOT))
from bridge.api.httpd import GatewayServer
from bridge.app.cloud import create_cloud_server
from bridge.features.sessions.display_preferences import DisplayPreferences


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument('--receipt', required=True, type=Path)
    args = parser.parse_args()
    receipt = args.receipt.resolve()
    receipt.relative_to(ROOT / '.tmp')
    receipt.parent.mkdir(parents=True, exist_ok=True)
    stopped = threading.Event()
    for name in (signal.SIGINT, signal.SIGTERM):
        signal.signal(name, lambda *_: stopped.set())
    servers = []
    with tempfile.TemporaryDirectory(prefix='display-preferences-http-', dir=receipt.parent) as temporary:
        def root(name):
            return GatewayServer(('127.0.0.1', 0), None,
                {'auth': {'mode': 'password', 'sessionHours': 0}, 'origins': []}, ROOT / 'web',
                display_preferences=DisplayPreferences(Path(temporary) / name))
        def start(server):
            origin = 'http://127.0.0.1:' + str(server.server_port)
            server.origins.add(origin)
            server.hosts.add(origin.removeprefix('http://'))
            token, session = server.auth.new_session('127.0.0.1', 'display-browser-fixture')
            thread = threading.Thread(target=server.serve_forever, daemon=True)
            thread.start()
            servers.append((server, thread))
            return {'origin': origin, 'gatewayId': server.display_gateway_id,
                    'cookie': {'name': server.auth.cookie_name, 'value': token}, 'csrf': session['csrf']}
        try:
            direct = root('direct')
            entries = {'direct': start(direct), 'cloud': start(create_cloud_server(direct)), 'other': start(root('other'))}
            fd = os.open(receipt, os.O_WRONLY | os.O_CREAT | os.O_TRUNC, 0o600)
            with os.fdopen(fd, 'w', encoding='utf-8') as stream:
                json.dump(entries, stream)
            print('Display preferences fixture ready', flush=True)
            stopped.wait()
        finally:
            for server, thread in reversed(servers):
                server.shutdown()
                server.server_close()
                thread.join(2)
            receipt.unlink(missing_ok=True)


if __name__ == '__main__':
    main()
