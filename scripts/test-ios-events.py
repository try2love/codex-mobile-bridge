#!/usr/bin/env python3
"""Exercise production iOS subscriptions and inbox reads over real URLSession HTTP."""
import json
import os
from pathlib import Path
import subprocess
import threading
from http.server import BaseHTTPRequestHandler, ThreadingHTTPServer
from urllib.parse import parse_qs, urlsplit

ROOT = Path(__file__).resolve().parents[1]
WORK = Path(os.environ.get('BRIDGE_MOBILE_TEST_WORK', ROOT / '.tmp/ios-events-tests'))
WORK.mkdir(parents=True, exist_ok=True)
class Handler(BaseHTTPRequestHandler):
    def log_message(self, *_): pass
    def parse_request(self):
        # Capture real request-line + header bytes before the HTTP parser.
        original = self.rfile
        class Capture:
            def __init__(self): self.count = 0
            def readline(self, *a):
                data = original.readline(*a); self.count += len(data); return data
        captured = Capture(); self.rfile = captured
        try: result = super().parse_request()
        finally: self.rfile = original
        self.request_bytes = len(self.raw_requestline) + captured.count
        return result
    def do_GET(self):
        state = self.server.state
        query = parse_qs(urlsplit(self.path).query)
        if self.path.startswith('/control'):
            with state['changed']:
                for key in ('cursor', 'status', 'unread', 'streamStatus', 'appUpdate', 'age', 'seen', 'longPoll'):
                    if key in query: state[key] = int(query[key][0])
                if 'stream' in query: state['stream'] = query['stream'][0]
                if 'hold' in query: state['hold'] = True; state['release'].clear()
                if 'release' in query: state['release'].set()
                if {'cursor', 'stream', 'status', 'unread', 'change', 'appUpdate'} & query.keys():
                    state['revision'] += 1
                    state['changed'].notify_all()
            body = json.dumps({'requests': state['requests']}).encode()
            self.send_response(200); self.send_header('Content-Length', str(len(body))); self.end_headers(); self.wfile.write(body); return
        row = {'target': self.path, 'requestBytes': self.request_bytes, 'cloudGrant': self.headers.get('X-CMB-Cloud-View'),
               'cookie': self.headers.get('Cookie'), 'origin': self.headers.get('Origin'), 'agent': self.headers.get('User-Agent')}
        state['requests'].append(row)
        if self.path == '/api/auth':
            body = json.dumps({'authenticated': True, 'trustedDevice': True, 'cookieName': 'codex_mobile_session', 'csrf': 'fixture'}).encode()
            self.send_response(200); self.send_header('Content-Length', str(len(body)))
            self.send_header('Content-Type', 'application/json'); self.end_headers(); self.wfile.write(body); return
        if self.path == '/api/updates':
            if state['streamStatus'] != 200:
                self.send_response(state['streamStatus']); self.send_header('Content-Length', '0'); self.end_headers(); return
            self.send_response(200)
            self.send_header('Content-Type', 'text/event-stream')
            self.send_header('Connection', 'close')
            self.end_headers()
            revision = -1
            try:
                while not state['stopped']:
                    with state['changed']:
                        state['changed'].wait_for(lambda: state['revision'] != revision or state['stopped'], timeout=.2)
                        current = state['revision']
                    self.wfile.write(b'data: changed\n\n' if current != revision else b': heartbeat\n\n')
                    self.wfile.flush()
                    revision = current
            except OSError:
                pass
            return
        if state['hold']:
            state['hold'] = False
            state['release'].wait(5)
        after = int(query.get('after', ['0'])[0])
        if state.get('longPoll') == 2 and 'wait' in query:
            with state['changed']:
                revision = state['revision']
                if query.get('revision') == [f'{revision:032x}'] and after == state['cursor']:
                    state['changed'].wait_for(lambda: state['revision'] != revision or state['stopped'], timeout=4)
        events = [{'id': f'event-{i}', 'sequence': i, 'threadId': 'thread', 'host': 'local',
                   'kind': 'attention' if i == 201 else 'request' if i % 2 == 0 else 'completion',
                   'title': 'Codex 需要你处理' if i == 201 else '任务提醒', 'body': '消息内容' * 30}
                  for i in range(max(1, state['cursor'] - 199), state['cursor'] + 1) if i > after]
        if state['stream'] == 'handoff':
            for event in events:
                n = event['sequence']
                chat = {502: 'a', 503: 'a', 504: 'b', 505: 'c', 506: 'c'}.get(n, str(n))
                kind = 'completion' if n in (501, 506) else 'attention' if n == 504 else 'request'
                event.update(threadId=chat, kind=kind, unread=True, title='Codex', body='Private answer')
                if n != 504: event['sessionTitle'] = 'Chat ' + chat
        if state.get('age') or state.get('seen'):
            for event in events:
                event.update(ageMs=state.get('age', 0), unread=not state.get('seen'))
        summary = [{'provider': 'claude', 'kind': 'request' if state['cursor'] % 2 == 0 else 'completion', 'sequence': state['cursor']}]
        value = {'clients': [{'id': 'claude', 'enabled': True, 'unread': state.get('unread', state['cursor'])}], 'summary': summary, 'streamId': state['stream'], 'cursor': state['cursor'], 'events': events, 'enabled': True}
        if self.headers.get('X-Bridge-Inbox-Receipt') == 'request':
            value['inboxReceipt'] = ('c' if state['cursor'] == 301 else 'a') * 64
            if self.headers.get('X-Bridge-Inbox-Followup') == '1':
                value['inboxFollowupReceipt'] = 'b' * 64
        if state.get('longPoll'):
            value.update(longPoll=60, revision=f"{state['revision']:032x}" if state['longPoll'] == 2 else 'f' * 32)
        if state.get('appUpdate') and query.get('appUpdates') == ['1']:
            value['appUpdate'] = {'schema': 1, 'platform': 'iOS', 'releases': []}
        body = json.dumps(value, ensure_ascii=False).encode()
        row['responseBodyBytes'] = len(body)
        self.send_response(state['status']); self.send_header('Content-Length', str(len(body)))
        self.send_header('Content-Type', 'application/json')
        self.send_header('Set-Cookie', 'codex_mobile_session=fixture; Path=/; HttpOnly; SameSite=Strict; Max-Age=34560000')
        self.end_headers()
        try: self.wfile.write(body)
        except (BrokenPipeError, ConnectionResetError): pass
    def do_POST(self):
        raw = self.rfile.read(int(self.headers['Content-Length']))
        value = json.loads(raw)
        if self.path == '/api/mobile/push':
            assert self.headers.get('X-CSRF-Token') == 'fixture'
            assert self.headers.get('Cookie') == 'codex_mobile_session=fixture'
            assert self.headers.get('Origin') == f'http://127.0.0.1:{self.server.server_port}'
            assert value['kind'] == 'apns'
            enabling = value.get('enabled', True)
            if enabling:
                assert value['token'] == 'ab' * 32
                assert 'pushDevice' not in self.server.state
                self.server.state['pushDevice'] = value['deviceId']
            else:
                assert 'token' not in value and value['deviceId'] == self.server.state.pop('pushDevice')
            body = json.dumps({'registered': enabling}).encode()
            self.send_response(200); self.send_header('Content-Length', str(len(body)))
            self.end_headers(); self.wfile.write(body); return
        assert self.path == '/api/mobile/events/read'
        assert value['streamId'] == self.server.state['stream']
        with self.server.state['changed']:
            self.server.state['unread'] = 0
            self.server.state['revision'] += 1
            self.server.state['changed'].notify_all()
        self.path += '?after=' + str(value['through'])
        self.do_GET()

servers = []
for _ in range(3):
    server = ThreadingHTTPServer(('127.0.0.1', 0), Handler)
    server.state = {'cursor': 200, 'status': 200, 'streamStatus': 200, 'stream': 'fixture-stream', 'requests': [], 'hold': False,
                    'release': threading.Event(), 'changed': threading.Condition(), 'revision': 0, 'stopped': False}
    threading.Thread(target=server.serve_forever, daemon=True).start(); servers.append(server)

source = (ROOT / 'mobile/ios/BridgePreview/App.swift').read_text()
def section(start, end):
    return source[source.index(start):source.index(end, source.index(start))]
fetch = section('    private static func offlineHTTPRejection(', '    private func sheet(')
sync = section('    @objc private func active()', '    private func sourceSwitch(').replace('computerNotifications[address]?.arrangedSubviews.forEach { $0.removeFromSuperview() }', 'computerNotifications[address]?.isHidden = true')
redirect = section('final class NoRedirect:', '// Foreground-only')
# OS/platform substitutes only. The production fetch, sync, foreground/background
# lifecycle and shared URLSession setup remain intact.
platform = r'''
import Foundation
enum MobileClientIdentity { static let userAgent = "BridgeMobile/2.2.3-preview.4-iOS" }
enum CloudDiagnostics { static func record(_ stage: String, _ state: String, started: Date? = nil) {} }
final class UIApplication { enum State { case active, background }; static let shared = UIApplication(); var applicationState = State.active
    struct ID: Equatable { let raw: Int; static let invalid = ID(raw: -1) }
    var registrationRequests = 0
    func registerForRemoteNotifications() { registrationRequests += 1 }
    var granted = 0, ended = 0
    var expire: (() -> Void)?
    func beginBackgroundTask(withName: String, expirationHandler: @escaping () -> Void) -> ID {
        granted += 1; expire = expirationHandler; return ID(raw: granted)
    }
    func endBackgroundTask(_ id: ID) { precondition(id.raw == granted && ended < granted); ended += 1 }
}
final class CookieStore {
    var cookies: [HTTPCookie] = [HTTPCookie(properties: [.name: "codex_mobile_session", .value: "fixture", .domain: "127.0.0.1", .path: "/"])!]
    var afterSet: (() -> Void)?
    var delay = false
    var pending: [() -> Void] = []
    func getAllCookies(_ done: @escaping ([HTTPCookie]) -> Void) { if delay { pending.append { done(self.cookies) } } else { done(cookies) } }
    func setCookie(_ cookie: HTTPCookie, completionHandler: @escaping () -> Void) { cookies = [cookie]; let hook = afterSet; afterSet = nil; hook?(); completionHandler() }
    func flush() { delay = false; let callbacks = pending; pending = []; callbacks.forEach { $0() } }
}
final class WKWebsiteDataStore { static let instance = WKWebsiteDataStore(); let httpCookieStore = CookieStore(); static func `default`() -> WKWebsiteDataStore { instance } }
final class InboxTransfer {
    var started = [String]()
    var receipts = [String]()
    func start(_ address: String, receipts: [String]) { started.append(address); self.receipts = receipts }
    func cancelAll() { started = [] }
    func cancel(_ address: String) { started.removeAll { $0 == address } }
}
final class MemoryDefaults {
    private var values: [String: Any] = [:]
    func set(_ value: Any?, forKey key: String) { values[key] = value }
    func object(forKey key: String) -> Any? { values[key] }
    func dictionary(forKey key: String) -> [String: Any]? { values[key] as? [String: Any] }
    func string(forKey key: String) -> String? { values[key] as? String }
    func integer(forKey key: String) -> Int { values[key] as? Int ?? 0 }
    func bool(forKey key: String) -> Bool { values[key] as? Bool ?? false }
    func stringArray(forKey key: String) -> [String]? { values[key] as? [String] }
    func removeObject(forKey key: String) { values.removeValue(forKey: key) }
}
enum MobileStrings { static func text(_ value: String) -> String { value } }
enum NotificationSource { static func apply(_ content: UNMutableNotificationContent, provider: String?, host: String?) {} }
final class UNMutableNotificationContent { var title = "", body = ""; struct Sound { static let `default` = Sound() }; var sound: Sound?; var userInfo: [String: Any] = [:] }
struct UNNotificationRequest { let identifier: String; let content: UNMutableNotificationContent; let trigger: String? }
final class UNUserNotificationCenter {
    static let instance = UNUserNotificationCenter()
    static func current() -> UNUserNotificationCenter { instance }
    var delivered = [String](), titles = [String](), bodies = [String]()
    var rejectNext = false, rejectSequence = -1
    enum Option { case alert, sound, badge }
    func requestAuthorization(options: [Option], completion: (Bool, Error?) -> Void) { completion(true, nil) }
    var onSubmit: (() -> Void)?
    func add(_ request: UNNotificationRequest, withCompletionHandler completion: ((Error?) -> Void)? = nil) {
        if rejectNext || request.content.userInfo["sequence"] as? Int == rejectSequence {
            rejectNext = false; rejectSequence = -1; completion?(URLError(.unknown)); return
        }
        titles.append(request.content.title); bodies.append(request.content.body); delivered.append(request.identifier)
        onSubmit?()
        completion?(nil)
    }
}
struct Downloads { func pause() {} }
final class FixtureReplyReader {
    private(set) var stops = 0
    func stop() { stops += 1 }
}
struct ConnectionDiscovery { func cancel() {}; static func descriptor(_ auth: [String: Any], secret: String) -> [String: Any] { auth } }
final class FixtureWeb: NSObject { var url: URL?; func evaluateJavaScript(_ source: String, completionHandler: ((Any?, Error?) -> Void)?) {} }
enum DisplayStorage { static func gateway(_ auth: [String: Any]) -> String? { nil } }
final class UURemote { var scope = ""; static func device(_ name: String) -> String { name } }
enum DeviceBinding {
    struct Credential { let name: String; let token: String }
    static var values: [String: Credential] = [:]
    static func load(_ address: String) -> Credential? { values[address] }
    @discardableResult static func save(_ address: String, _ credential: Credential) -> Bool { values[address] = credential; return true }
    static func clear(_ address: String) { values.removeValue(forKey: address) }
}
struct ActivitySource { let origin: String, host: String, thread: String }
final class LiveActivityController {
    static let shared = LiveActivityController()
    var pushAvailable = false
    var onPushToken: ((ActivitySource, String) -> Void)?
    func recoverPushTokens() {}
    func disconnect(_ address: String) {}
    func allowTitles(_ allowed: Bool, origin: String) -> Bool { false }
    func receive(origin: String, events: [[String: Any]]) {}
}
enum MobileCloud {
    static var sources: [[String: Any]] = []
    static var offline = false, calls = 0
    static func run(_ command: [String: Any], _ done: @escaping (Result<[String: Any], Error>) -> Void) {
        calls += 1
        DispatchQueue.main.async { if offline && command["active"] as? Bool != false { done(.failure(URLError(.notConnectedToInternet))) } else { done(.success(["sources": command["active"] as? Bool == false ? [] : sources])) } }
    }
}
'''
platform += "\nfinal class UILabel { var text: String?; var isHidden = false; var alpha = 1.0 }\n"
platform += section("enum ComputerNotificationSummary {", "enum MobileStrings {")
cloud_source = (ROOT / 'mobile/ios/BridgePreview/CloudAccount.swift').read_text()
platform += cloud_source[cloud_source.index('struct CloudConnection {'):cloud_source.index('final class CloudLoginForm:')]
fields = '''
var routeDiscovery: ConnectionDiscovery?
var routeAttempted = false

@MainActor final class BridgeController: NSObject {
    var cloudConnection: CloudConnection?
    var cloudNetworkRecovery: DispatchWorkItem?
    var cloudView: Bool { cloudConnection != nil }
    var cloudLastDirectory: [String: Any]?
    var cloudArchives: [String: [String: String]] { defaults.dictionary(forKey: "cloud-archives-v1") as? [String: [String: String]] ?? [:] }
    func renderCloud(_ data: [String: Any]) {}
    var pendingEntry: (address: String, url: URL, interrupted: Bool)?
    var web: FixtureWeb?
    var directBase: String?
    var directPushDocument: Int?
    var offlineDocument = 0
    var documentAddress: String { directBase ?? cloudConnection?.archiveOrigin ?? origin }
    var testedPushAddress: String? { pushAddress }
    var pageReady = false
    var connectionError: String?
    var recentAuthenticated = false
    func rememberRecentConnection() {}
    func openComputer(_ address: String, _ url: URL, userInitiated: Bool = true) { pendingEntry = nil }
    func rollbackPeer() {}

    var channelMonitor: ConnectionDiscovery?
    var channelCatalogTimer: Timer?
    var lastChannelProbe: (key: String, time: TimeInterval)?
    var channelSignature = "", channelTicket = 0
    func watchChannels() {}
    func cancelChannelJobs() {}
    var origin = ""
    var computerNotifications: [String: UILabel] = [:]
    var computerSnapshots: [String: [String: Any]] = [:]
    var generation = 0
    var bindingRevision = 0
    var arrivingVia: String?
    let uu = UURemote()
    var uuAvailability = ""
    let defaults = MemoryDefaults()
    let appUpdates = (enabled: true, placeholder: false)
    var appUpdateSnapshots = 0
    func receiveAppUpdate(_ snapshot: [String: Any]) { appUpdateSnapshots += 1 }
    func showPendingAppUpdate() {}
    var foregroundBaselines = Set<String>()
    var loading: Bool { !polling.isEmpty }
    var polling = Set<String>()
    var inboxStreams: [String: Task<Void, Never>] = [:]

    let downloads = Downloads()
    let replyReader = FixtureReplyReader()
    var offlineWiFi = false
    func resumeOfflineReader() {}
    func pushOfflineState(foreground: Bool? = nil) {}
'''
if 'private var pollGeneration' in source:
    fields += '    var pollGeneration = 0\n    var pollTasks: [String: URLSessionDataTask] = [:]\n'
fields += section('    private var retryEntryWhenActive', '    private func recoverFailedEntry(')
fields += section('    private var cloudNotificationConnections:', '    private var cloudArchives:').replace('private func knownConnection(', 'func knownConnection(')
fields += section('    private func channelRecord(', '    private var lastChannelProbe')
channels = (ROOT / 'mobile/ios/BridgePreview/ConnectionDiscovery.swift').read_text()
platform += '\n' + channels[channels.index('enum GatewayChannels {'):channels.index('    static func vault(')] + '}\n'
fields += section('    private func preferenceKey(', '    private func addresses(')
fields += section('    private let redirect = NoRedirect()', '    override func viewDidLoad()')
fields += section('    private func cookieName(', '    private let page = UIStackView()').replace('private func', 'func')
fields += section('    private func binding(', '    private func openDirect(')
methods = '''
    private var recoveryRequests = 0
    private func recoverFailedEntry() {
        precondition(UIApplication.shared.applicationState == .active)
        retryEntryWhenActive = false
        recoveryRequests += 1
    }
    func checkInterruptedEntry() {
        let pending = DispatchWorkItem { preconditionFailure("Retired recovery ran") }
        entryRecovery = pending
        background()
        precondition(pending.isCancelled && entryRecovery == nil && retryEntryWhenActive)
        foreground()
        precondition(recoveryRequests == 1 && !retryEntryWhenActive)
    }
    func checkComputers() {}
    func stopComputerChecks() {}
    var pushSupported = false
    func optIntoPush(_ enabled: Bool, _ done: @escaping (Bool) -> Void) {
        changePush(origin, enabled: enabled, completion: done)
    }
    nonisolated func syncLiveActivity() {}
    func follow() { sync() }
    func reloadCloudSources() { cancelSync(); sync() }
    func retryCloudSources() { retryCloudNotificationSources() }
    func clearCloud(_ data: [String: Any], address: String, done: @escaping () -> Void) { clearInbox(data, address: address, done: done) }
    func info(_ message: String) { preconditionFailure(message) }
    func foreground() { UIApplication.shared.applicationState = .active; active() }
    func background() {
        let previousStops = replyReader.stops
        UIApplication.shared.applicationState = .background
        inactive()
        precondition(replyReader.stops == previousStops + 1, "Leaving the foreground must stop reply playback")
    }
    func full(_ done: @escaping (Result<[String: Any], Error>) -> Void) { fetch(done) }
    func remember() { rememberConnection() }
    func rejected(_ address: String) -> Bool { inboxRejected.contains(address) }
    func state(_ address: String) -> InboxState? { inboxStates[address] }
    func retryNotifications() { refreshNotificationSources() }
    func retireLogin(_ address: String) { retireInboxBaseline(address) }
    func markOfflineStatus(_ address: String, _ status: String) {}
    func rejectedOfflineStatus(_ auth: [String: Any]) -> String { "unknownRejected" }
    func routeNotice(_ message: String) {}
    func enrollChannels(_ auth: [String: Any], address: String, cookie: HTTPCookie, ticket: Int) { precondition(auth["mobileRoutes"] == nil, "Legacy fixture does not enroll mobile routes") }
}
'''
methods = section('    private var pushAddress:', '    private func testNotification()') + methods
runner = (ROOT / 'mobile/tests/MobileEventTests.swift').read_text()
if os.environ.get('BRIDGE_IOS_CLOUD_ONLY') == '1':
    runner = runner[:runner.index('controller.origin = first')] + runner[runner.index('// Cloud-only foreground reception'):]
(WORK / 'main.swift').write_text(platform + redirect + fields + fetch + sync + section('    private func clearInbox(', '    @objc private func inbox()') + """
    private func updateComputerNotifications(_ data: [String: Any]?, address: String) {
        guard let data else { computerNotifications[address]?.isHidden = true; return }
        computerSnapshots[address] = data
        let rows = ComputerNotificationSummary.clients(data)
        computerNotifications[address]?.text = rows.map { String(describing: $0["unread"] ?? 0) }.joined(separator: ",")
        computerNotifications[address]?.isHidden = rows.isEmpty
    }
""" + methods + '\n@MainActor func runFixtures() {\nBridgeController().checkInterruptedEntry()\n' + runner + '\n}\nMainActor.assumeIsolated { runFixtures() }\n')
try:
    subprocess.run(['xcrun', 'swiftc', '-module-cache-path', str(WORK / 'cache'),
                    str(ROOT / 'mobile/tests/DirectGatewayFixture.swift'), str(ROOT / 'mobile/ios/BridgePreview/GatewayURL.swift'), str(ROOT / 'mobile/ios/BridgePreview/TaskActivity.swift'),
                    str(WORK / 'main.swift'), '-o', str(WORK / 'events-tests')], check=True)
    subprocess.run([str(WORK / 'events-tests'), *[f'http://127.0.0.1:{s.server_port}' for s in servers]], check=True, timeout=60)
    for server in servers:
        assert all(row['agent'] == 'BridgeMobile/2.2.3-preview.4-iOS' and row['origin'] == f'http://127.0.0.1:{server.server_port}' for row in server.state['requests'])
    (WORK / 'requests.json').write_text(json.dumps([s.state['requests'] for s in servers], indent=2))
finally:
    (WORK / 'requests.json').write_text(json.dumps([s.state['requests'] for s in servers], indent=2))
    for server in servers:
        with server.state['changed']:
            server.state['stopped'] = True
            server.state['changed'].notify_all()
        server.state['release'].set(); server.shutdown(); server.server_close()
