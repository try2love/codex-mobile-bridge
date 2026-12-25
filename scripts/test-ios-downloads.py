#!/usr/bin/env python3
"""Run the production Foundation downloader against local bounded HTTP fixtures."""
import re
import json
import os
import subprocess
import threading
import time
from http.server import BaseHTTPRequestHandler, ThreadingHTTPServer
from pathlib import Path
from urllib.parse import parse_qs, urlsplit

ROOT = Path(__file__).resolve().parents[1]
WORK = Path(os.environ.get('BRIDGE_MOBILE_TEST_WORK', ROOT/'.tmp/download-tests'))
WORK.mkdir(parents=True, exist_ok=True)
scratch = WORK/'files'
scratch.mkdir(exist_ok=True)
content = bytes(range(251)) * ((3 * 1024 * 1024 + 301)//251 + 1)
content = content[:3 * 1024 * 1024 + 301]
# Include one full cycle beyond a write so any Range offset preserves its bytes.
chunk_pattern = bytes(range(251)) * ((16384 + 250)//251 + 1)
requests, redirected, cloud_requests = [], [], []
transfer_timings = []


class Handler(BaseHTTPRequestHandler):
    protocol_version = 'HTTP/1.1'

    def log_message(self, *_): pass

    def handle(self):
        try: super().handle()
        except (BrokenPipeError, ConnectionResetError): pass

    def do_GET(self):
        if self.path == '/capture':
            redirected.append(True)
            self.send_response(200); self.send_header('Content-Length', '0'); self.end_headers(); return
        if urlsplit(self.path).path == '/api/sessions/diagnostics':
            slow = parse_qs(urlsplit(self.path).query).get('thread') == ['aaaaaaaa-bbbb-cccc-dddd-eeeeeeeeeeee']
            body = b'x' * (2 * 1024 * 1024) if slow else b'{"hosts":[],"phase":"discovery"}'
            requests.append(('diagnostic', 0, self.headers.get('If-Range'), self.headers.get('Cookie'), self.headers.get('User-Agent')))
            if self.headers.get('Cookie') != 'codex_mobile_session=fixture':
                self.send_response(401); self.send_header('Content-Length', '0'); self.end_headers(); return
            self.send_response(200)
            self.send_header('Content-Length', str(len(body)))
            self.send_header('Content-Disposition', 'attachment; filename="codex-session-diagnostics.json"')
            if slow: self.send_header('ETag', '"changing-report"')
            self.end_headers()
            try:
                if slow:
                    for offset in range(0, len(body), 16384):
                        self.wfile.write(body[offset:offset + 16384]); self.wfile.flush(); time.sleep(.014)
                else: self.wfile.write(body)
            except (BrokenPipeError, ConnectionResetError): pass
            return
        scenario = parse_qs(urlsplit(self.path).query)['case'][0]
        start, end = map(int, re.fullmatch(r'bytes=(\d+)-(\d+)', self.headers['Range']).groups())
        cloud = urlsplit(self.path).path.startswith('/d/')
        record = (scenario, start, self.headers.get('If-Range'), self.headers.get('Cookie'), self.headers.get('User-Agent'))
        (cloud_requests if cloud else requests).append(record)
        if cloud:
            expected_path = '/d/01234567-89ab-cdef-0123-456789abcdef/api/desktop-sessions/claude/workspace/download'
            expected_cookie = 'bridge_dev_web_client=' + ('renewed' if start else 'fixture')
            if (urlsplit(self.path).path != expected_path or self.headers.get('Cookie') != expected_cookie
                    or self.headers.get('Origin') != f'http://127.0.0.1:{self.server.server_port}'):
                print('Cloud fixture rejected request:', {
                    'pathMatches': urlsplit(self.path).path == expected_path,
                    'cookieMatches': self.headers.get('Cookie') == expected_cookie,
                    'originMatches': self.headers.get('Origin') == f'http://127.0.0.1:{self.server.server_port}',
                }, flush=True)
                self.send_response(403); self.send_header('Content-Length', '0'); self.end_headers(); return
        if scenario == 'unauthorized':
            self.send_response(401); self.send_header('Content-Length', '0'); self.end_headers(); return
        if scenario in ('changed-409', 'offline-409') and start:
            body = json.dumps({'code': 'download_changed' if scenario == 'changed-409' else 'desktop_unavailable'}).encode()
            self.send_response(409); self.send_header('Content-Length', str(len(body))); self.end_headers(); self.wfile.write(body); return
        if scenario == 'redirect':
            self.send_response(302); self.send_header('Location', '/capture'); self.send_header('Content-Length', '0'); self.end_headers(); return
        if scenario == 'empty' or scenario == 'unknown-range' and start == len(content):
            self.send_response(416); self.send_header('Content-Range', f'bytes */{start}'); self.send_header('Content-Length', '0'); self.send_header('ETag', '"fixture"'); self.end_headers(); return
        if scenario == 'unknown':
            self.send_response(200); self.send_header('Connection', 'close'); self.end_headers()
            self.wfile.write(content[:30000]); self.close_connection = True; return
        payload_size = 55 * 1024 * 1024 if scenario == "large" else len(content)
        timing = {'scenario': scenario, 'cloud': cloud, 'started': time.monotonic(), 'offset': start,
                  'bytes': 0, 'generationSeconds': 0.0, 'writeSeconds': 0.0, 'sleepSeconds': 0.0}
        transfer_timings.append(timing)
        end = min(end, payload_size - 1)
        changed = scenario in ('changed', 'etag') and start > 0
        self.send_response(200 if scenario in ('changed', 'ignored-range') and start else 206)
        if scenario != 'no-etag': self.send_header('ETag', '"new"' if changed else '"fixture"')
        if scenario == 'oversize': total = 9_007_199_254_740_992
        else: total = '*' if scenario == 'unknown-range' else payload_size
        self.send_header('Content-Range', f'bytes {start + (scenario == "wrong-range")}-{end}/{total}')
        self.send_header('Content-Length', str(end - start + 1))
        self.send_header('Content-Disposition', 'attachment; filename="fixture.bin"')
        self.end_headers()
        next_chunk = time.monotonic()
        try:
            for offset in range(start, end + 1, 16384):
                generated_at = time.monotonic()
                count = min(16384, end + 1 - offset)
                chunk = chunk_pattern[offset % 251:offset % 251 + count] if scenario == "large" else content[offset:offset + count]
                written_at = time.monotonic()
                self.wfile.write(chunk); self.wfile.flush()
                timing['bytes'] += len(chunk)
                timing['generationSeconds'] += written_at - generated_at
                timing['writeSeconds'] += time.monotonic() - written_at
                timing['finished'] = time.monotonic()
                if scenario != "large":
                    # Pace the stream, without accumulating hosted-runner wakeup delays.
                    next_chunk += .014
                    sleeping_at = time.monotonic()
                    delay = next_chunk - sleeping_at
                    if delay > 0: time.sleep(delay)
                    timing['sleepSeconds'] += time.monotonic() - sleeping_at
        except (BrokenPipeError, ConnectionResetError): pass


# Exercise the App's actual credential adapter without UIKit or an installed app.
app_source = (ROOT/'mobile/ios/BridgePreview/App.swift').read_text()
start = app_source.index('        manager.authorizationHeaders = { [weak self] address,')
end = app_source.index('        return manager', start)
credential_adapter = app_source[start:end]
start = app_source.index('    private func cookieName(')
end = app_source.index('    private let page =', start)
cookie_policy = app_source[start:end]
account_source = (ROOT/'mobile/ios/BridgePreview/CloudAccount.swift').read_text()
cloud_type = account_source[account_source.index('struct CloudConnection {'):account_source.index('final class CloudLoginForm:')]
start = app_source.index('            WKWebsiteDataStore.default().httpCookieStore.getAllCookies { cookies in', app_source.index('    private func finishRemoveConnection('))
end = app_source.index('            if self.origin == target', start)
cookie_cleanup = app_source[start:end]
fixture = r'''import Foundation
enum MobileClientIdentity { static let userAgent = "BridgeMobile/2.2.3-preview.4-iOS" }
CLOUD_TYPE
final class Document { var url: URL? }
final class WKWebsiteDataStore {
    static let store = WKWebsiteDataStore()
    static func `default`() -> WKWebsiteDataStore { store }
    let httpCookieStore = FixtureCookieStore()
}
final class FixtureCookieStore {
    var cookies: [HTTPCookie] = []
    var pending: (([HTTPCookie]) -> Void)?
    var delay = false
    func delete(_ cookie: HTTPCookie) { cookies.removeAll { $0 === cookie } }
    func getAllCookies(_ done: @escaping ([HTTPCookie]) -> Void) {
        if delay { pending = done } else { done(cookies) }
    }
}
final class CloudCredentialController {
    var generation = 0
    var saved: [String] = []
    var cloudConnection: CloudConnection?
    var web: Document?
    var connectionError: String?
    func removeLocalCookies(_ target: String, webLogins: [HTTPCookie]) {
COOKIE_CLEANUP
    }
    let defaults = UserDefaults(suiteName: "cloud-download-fixture-" + UUID().uuidString)!
COOKIE_POLICY
    func manager() -> DownloadManager {
        let manager = DownloadManager()
CREDENTIAL_ADAPTER
        return manager
    }
    static func test() {
        let controller = CloudCredentialController(), manager = controller.manager()
        let origin = "https://cloud.example", scope = origin + "/d/01234567-89ab-cdef-0123-456789abcdef"
        let url = URL(string: scope + "/api/desktop-sessions/claude/workspace/download")!
        let store = WKWebsiteDataStore.default().httpCookieStore
        func cookie(_ name: String, _ value: String = "fixture", domain: String = "cloud.example", path: String = "/") -> HTTPCookie {
            HTTPCookie(properties: [.name: name, .value: value, .domain: domain, .path: path, .secure: "TRUE"])!
        }
        controller.saved = [origin]
        store.cookies = [cookie("__Host-bridge_web_client"), cookie("__Host-bridge_web_client_guest"), cookie("codex_mobile_session")]
        var result: [String: String]?
        manager.authorizationHeaders!(origin, scope, url) { result = $0 }
        precondition(result == ["Cookie": "__Host-bridge_web_client=fixture"], "App must select only the authenticated cloud cookie")
        manager.authorizationHeaders!(origin, origin, URL(string: origin + "/api/sessions/diagnostics")!) { result = $0 }
        precondition(result == ["Cookie": "codex_mobile_session=fixture"], "Direct downloads keep the gateway cookie policy")
        manager.authorizationHeaders!(origin, scope, URL(string: origin + "/d/ffffffff-ffff-ffff-ffff-ffffffffffff/api/sessions/diagnostics")!) { result = $0 }
        precondition(result == nil, "App credential adapter rejects another computer")
        store.cookies = [cookie("__Host-bridge_web_client_guest"), cookie("codex_mobile_session")]
        manager.authorizationHeaders!(origin, scope, url) { result = $0 }
        precondition(result == nil, "Guest and gateway cookies cannot authenticate account Web")
        store.cookies = [cookie("__Host-bridge_web_client")]; store.delay = true
        manager.authorizationHeaders!(origin, scope, url) { result = $0 }
        controller.saved = []
        store.pending?(store.cookies)
        precondition(result == nil, "Removing the saved connection invalidates an outstanding cookie callback")
        store.pending = nil; store.delay = false; store.cookies = []
        let nativeOrigin = "http://127.0.0.1:12345", grant = String(repeating: "c", count: 32)
        let native = CloudConnection(value: ["entry": nativeOrigin + "/#cmb-cloud=" + grant,
            "archiveOrigin": "https://" + String(repeating: "a", count: 64) + ".cloud.codexbridge.invalid"],
            profile: "one", binding: "first", name: "fixture")!
        let nativeURL = URL(string: nativeOrigin + "/api/sessions/diagnostics")!
        controller.cloudConnection = native; controller.web = Document(); controller.web?.url = native.entry
        manager.authorizationHeaders!(nativeOrigin, nativeOrigin, nativeURL) { result = $0 }
        precondition(result == ["X-CMB-Cloud-View": grant])
        controller.web?.url = URL(string: "http://127.0.0.1:22345/")
        manager.authorizationHeaders!(nativeOrigin, nativeOrigin, nativeURL) { result = $0 }
        precondition(result == nil, "Another listener cannot use the old grant")

        let webLogin = cookie("__Host-bridge_web_client"), guest = cookie("__Host-bridge_web_client_guest")
        let otherHost = cookie("__Host-bridge_web_client", domain: "other.example")
        let direct = cookie("codex_mobile_session_other"), legacy = cookie("codex_mobile_session", path: "/d/legacy/")
        store.cookies = [webLogin, guest, otherHost, direct, legacy]
        controller.removeLocalCookies(origin, webLogins: [webLogin])
        precondition(store.cookies.count == 4 && !store.cookies.contains { $0 === webLogin })
        let renewed = cookie("__Host-bridge_web_client", "new-login")
        store.cookies = [renewed]
        controller.removeLocalCookies(origin, webLogins: [webLogin])
        precondition(store.cookies.first === renewed, "Late removal cannot log out a new account")
        controller.removeLocalCookies(origin + "/d/aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa", webLogins: [renewed])
        precondition(store.cookies.first === renewed, "Removing a legacy binding preserves the host cloud login")
        store.cookies = []
        print("Production App authorization and scoped cookie removal passed")
    }
}
'''.replace('CLOUD_TYPE', cloud_type).replace('COOKIE_POLICY', cookie_policy).replace('COOKIE_CLEANUP', cookie_cleanup).replace('CREDENTIAL_ADAPTER', credential_adapter)
(WORK/'CloudCredentialController.swift').write_text(fixture)


server = ThreadingHTTPServer(('127.0.0.1', 0), Handler)
threading.Thread(target=server.serve_forever, daemon=True).start()
try:
    subprocess.run(['xcrun', 'swiftc', '-module-cache-path', str(WORK/'module-cache'),
                    str(ROOT / 'mobile/tests/DirectGatewayFixture.swift'), str(ROOT/'mobile/ios/BridgePreview/GatewayURL.swift'),
                    str(ROOT/'mobile/ios/BridgePreview/DownloadManager.swift'),
                    str(ROOT/'mobile/tests/DownloadManagerTests.swift'), str(WORK/'CloudCredentialController.swift'), '-o', str(WORK/'download-tests')], check=True)
    subprocess.run([str(WORK/'download-tests'), f'http://127.0.0.1:{server.server_port}', str(scratch)], check=True, timeout=60)
    assert not redirected, 'Downloader leaked a request to the redirect target'
    assert all(agent == 'BridgeMobile/2.2.3-preview.4-iOS' for _, _, _, _, agent in requests)
    resumed = [row for row in requests if row[0] == 'pause' and row[1] > 0]
    assert resumed and all(row[2] == '"fixture"' and row[3] == 'codex_mobile_session=renewed' for row in resumed)
    assert sum(row[0] == 'revoked' for row in requests) == 1, 'Resume sent a request without current credentials'
    assert not any(row[0] == 'cancel-before-auth' for row in requests), 'Delayed credentials started a cancelled task'
    assert all(row[4] == 'BridgeMobile/2.2.3-preview.4-iOS' for row in cloud_requests)
    cloud_resumed = [row for row in cloud_requests if row[0] == 'pause' and row[1] > 0]
    assert cloud_resumed and all(row[2] == '"fixture"' and row[3] == 'bridge_dev_web_client=renewed' for row in cloud_resumed)
    assert sum(row[0] == 'revoked' for row in cloud_requests) == 1
    assert not any(row[0] == 'cancel-before-auth' for row in cloud_requests)
    print('HTTP request range, refreshed credentials, UA and redirect assertions passed')
finally:
    for scenario, cloud in sorted({(row['scenario'], row['cloud']) for row in transfer_timings}):
        rows = [row for row in transfer_timings if row['scenario'] == scenario and row['cloud'] == cloud]
        print('Download fixture timing:', json.dumps({
            'scenario': scenario, 'cloud': cloud, 'requests': len(rows), 'lastOffset': rows[-1]['offset'],
            **{field: round(sum(row[field] for row in rows), 3)
               for field in ('bytes', 'generationSeconds', 'writeSeconds', 'sleepSeconds')},
            'elapsedSeconds': round(rows[-1].get('finished', time.monotonic()) - rows[0]['started'], 3),
        }), flush=True)
    server.shutdown(); server.server_close()
