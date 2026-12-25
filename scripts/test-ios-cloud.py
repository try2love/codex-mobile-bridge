#!/usr/bin/env python3
"""Exercise production iOS cloud authorization against isolated loopback HTTP."""
import json
import os
from pathlib import Path
import subprocess
import threading
import time
from http.server import BaseHTTPRequestHandler, ThreadingHTTPServer

ROOT = Path(__file__).resolve().parents[1]
WORK = Path(os.environ.get('BRIDGE_MOBILE_TEST_WORK', ROOT / '.tmp/ios-cloud-tests'))
WORK.mkdir(parents=True, exist_ok=True)
AUTHORITY = 'a' * 32
PAYLOAD = bytes(range(251)) * 9000
requests = []


class Handler(BaseHTTPRequestHandler):
    def log_message(self, *_):
        pass

    def do_GET(self):
        requests.append({'path': self.path, 'cookie': self.headers.get('Cookie'),
                         'grant': self.headers.get('X-CMB-Cloud-View'), 'origin': self.headers.get('Origin')})
        if self.headers.get('X-CMB-Cloud-View') != AUTHORITY:
            self.send_response(403); self.send_header('Content-Length', '0'); self.end_headers(); return
        if self.path == '/api/redirect':
            self.send_response(302); self.send_header('Location', '/capture'); self.send_header('Content-Length', '0'); self.end_headers(); return
        if self.path == '/api/late':
            time.sleep(.35)
        if self.path.startswith('/api/sessions/'):
            start, end = map(int, self.headers['Range'].removeprefix('bytes=').split('-'))
            end = min(end, len(PAYLOAD) - 1)
            body = PAYLOAD[start:end + 1]
            self.send_response(206)
            self.send_header('Content-Range', f'bytes {start}-{end}/{len(PAYLOAD)}')
            self.send_header('ETag', '"cloud-fixture"')
        else:
            body = json.dumps({'authenticated': True, 'fixture': True}).encode()
            self.send_response(200)
        self.send_header('Content-Type', 'application/json')
        self.send_header('Content-Length', str(len(body)))
        self.end_headers()
        try:
            self.wfile.write(body)
        except (BrokenPipeError, ConnectionResetError):
            pass


server = ThreadingHTTPServer(('127.0.0.1', 0), Handler)
threading.Thread(target=server.serve_forever, daemon=True).start()
source = (ROOT / 'mobile/ios/BridgePreview/App.swift').read_text()
account = (ROOT / 'mobile/ios/BridgePreview/CloudAccount.swift').read_text()


def section(start, end):
    offset = source.index(start)
    return source[offset:source.index(end, offset)]


cloud = account[account.index('struct CloudConnection {'):account.index('final class CloudLoginForm:')]
redirect = section('final class NoRedirect:', '// Foreground-only')
methods = section('    private func fetchCloud(', '    private func sheet(')
methods += section('    private func retireCloud()', '    private func restoreCloud()')
methods += section('    private func offlineGateway(', '    private func cloudAction(')
methods = methods.replace('private func', 'func')
fixture = '''import Foundation
enum MobileStrings { static func text(_ value: String) -> String { value } }
enum MobileCloud {
    static var calls: [[String: Any]] = []
    static func run(_ input: [String: Any], _ done: @escaping (Result<[String: Any], Error>) -> Void) { calls.append(input); done(.success([:])) }
}
''' + section('enum MobileClientIdentity {', 'enum DeviceBinding {') + cloud + redirect + '''
final class Controller {
    struct UpdatePreferences { var enabled = true }
    var appUpdates = UpdatePreferences()
    var cloudConnection: CloudConnection?
    var cloudNotificationConnections: [String: CloudConnection] = [:]
    var cloudOpening = false
    var cloudView: Bool { cloudConnection != nil }
    func notificationCloud(_ address: String) -> CloudConnection? { cloudNotificationConnections[address] ?? (cloudConnection?.archiveOrigin == address ? cloudConnection : nil) }
    var origin = "", generation = 0, pollGeneration = 0
    var computerSnapshots: [String: [String: Any]] = [:]
    var cloudArchives: [String: [String: String]] = [:]
    var pollTasks: [String: URLSessionDataTask] = [:]
    let downloads: DownloadManager
    let session: URLSession
    var inboxSession: URLSession { session }
    init(work: URL) {
        downloads = DownloadManager(scratch: work)
        let configuration = URLSessionConfiguration.ephemeral
        configuration.httpCookieStorage = nil; configuration.httpShouldSetCookies = false; configuration.urlCredentialStorage = nil
        session = URLSession(configuration: configuration, delegate: NoRedirect(), delegateQueue: nil)
    }
    func canFinishInbox(_ value: Int) -> Bool { value == pollGeneration }
''' + methods + '}\n'
(WORK / 'CloudFixture.swift').write_text(fixture)
try:
    subprocess.run(['xcrun', 'swiftc', '-module-cache-path', str(WORK / 'module-cache'),
                    str(ROOT / 'mobile/tests/DirectGatewayFixture.swift'),
                    str(ROOT / 'mobile/ios/BridgePreview/GatewayURL.swift'),
                    str(ROOT / 'mobile/ios/BridgePreview/ConnectionDiscovery.swift'),
                    str(ROOT / 'mobile/ios/BridgePreview/DownloadManager.swift'),
                    str(ROOT / 'mobile/ios/BridgePreview/OfflineArchive.swift'),
                    str(WORK / 'CloudFixture.swift'), str(ROOT / 'mobile/tests/CloudConnectionTests.swift'),
                    '-o', str(WORK / 'cloud-tests')], check=True)
    subprocess.run([str(WORK / 'cloud-tests'), f'http://127.0.0.1:{server.server_port}', str(WORK)], check=True, timeout=30)
    assert requests and all(item['cookie'] is None and item['grant'] == AUTHORITY and
                            item['origin'] == f'http://127.0.0.1:{server.server_port}' for item in requests)
    assert not any(item['path'] == '/capture' for item in requests)
    assert [item['path'] for item in requests if item['path'].startswith('/api/mobile/events')] == [
        '/api/mobile/events?after=42&appUpdates=1', '/api/mobile/events?after=43']
    downloads = [item for item in requests if item['path'].startswith('/api/sessions/')]
    assert len(downloads) == 3, downloads
    print('PASS cloud native requests and three streamed chunks use only the current loopback grant; redirects carry no authority')
finally:
    server.shutdown(); server.server_close()
