#!/usr/bin/env python3
"""Compile production iOS home migration, cloud routing and recent-connection gates."""
import os
from pathlib import Path
import subprocess

ROOT = Path(__file__).resolve().parents[1]
WORK = Path(os.environ.get('BRIDGE_MOBILE_TEST_WORK', ROOT / '.tmp/ios-cloud-home-tests'))
WORK.mkdir(parents=True, exist_ok=True)
app = (ROOT / 'mobile/ios/BridgePreview/App.swift').read_text()
account = (ROOT / 'mobile/ios/BridgePreview/CloudAccount.swift').read_text()
dsh = (ROOT / 'mobile/ios/BridgePreview/DshMobile.swift').read_text()


def section(source, start, end):
    offset = source.index(start)
    return source[offset:source.index(end, offset)]


cloud = section(account, 'struct CloudConnection {', 'final class CloudLoginForm:')
migration = section(app, '    private var saved: [String]', '    override func viewDidLoad()')
recent = section(app, '    private var pendingRecentConnection:', '    private func renderHomeComputers()')
routing = section(app, '    func openNotification(', '    private func binding(')
retry = section(app, '    private func enterCloud(', '    private var web: WKWebView?').replace('private func', 'func')
gate = section(app, '        if webView === web, response.isForMainFrame {\n            recentDocumentFailed', '        let recover = webView')
dsh_navigation = section(dsh, '    func webView(_ webView: WKWebView, decidePolicyFor response:', '    func webView(_ webView: WKWebView, decidePolicyFor action:')
document_start = section(app, '    func webView(_ webView: WKWebView, didStartProvisionalNavigation', '    func webView(_ webView: WKWebView, didCommit')
document_start = document_start.split('{', 1)[1].rsplit('}', 1)[0]
recent_migration = section(app, '                for prefix in ["last-opened:", "recent-connected:"]', '                self.connect(target, address: next);')
card_action = section(app, '        let open: () -> Void = { [weak self] in self?.cloudTask', '        let title = homeTextButton(name, action: open)')
fixture = '''import Foundation

enum MobileStrings { static func text(_ value: String) -> String { value } }
enum DshMobileStore { static var ids: [String] = [] }
final class Defaults {
    var values: [String: Any] = [:]
    func object(forKey key: String) -> Any? { values[key] }
    func set(_ value: Any?, forKey key: String) { values[key] = value }
    func removeObject(forKey key: String) { values.removeValue(forKey: key) }
    func stringArray(forKey key: String) -> [String]? { values[key] as? [String] }
    func string(forKey key: String) -> String? { values[key] as? String }
    func dictionary(forKey key: String) -> [String: Any]? { values[key] as? [String: Any] }
    func double(forKey key: String) -> Double { values[key] as? Double ?? 0 }
    func integer(forKey key: String) -> Int { values[key] as? Int ?? 0 }
}
struct DocumentResponse { let isForMainFrame: Bool }
final class Page {}
final class Controller {
    let defaults = Defaults()
    var cloudLastDirectory: [String: Any]?
    var cloudArchives: [String: [String: String]] { defaults.dictionary(forKey: "cloud-archives-v1") as? [String: [String: String]] ?? [:] }
    var hideUnpairedCloudDevices: Bool { defaults.object(forKey: "cloud-hide-unpaired-devices") as? Bool ?? true }
    var channels: [String: [String: Any]] = [:]
    var pageReady = true
    var web: Page? = Page()
    var opened: [(String, String?, Bool)] = []
    var cloudEntrySelection: (thread: String?, host: String, provider: String?)?
    var cloudPendingFragment: String?
    var retried: (thread: String?, host: String, offlineFragment: String?)?
    var notices: [String] = []
    var pairingRequests = 0
    func channelRecord(_ address: String) -> [String: Any]? { channels[address] }
    func channelEnabled(_ address: String) -> Bool { true }
    func resetOfflineDocument() {}
    func begin(_ webView: Page) {
DOCUMENT_START
    }
    func info(_ message: String) { notices.append(message) }
    func openComputer(_ address: String, _ url: URL, userInitiated: Bool = true) { opened.append((address, nil, userInitiated)) }
    func openCloud(_ profile: String, _ binding: String, _ name: String, thread: String? = nil, host: String = "local", provider: String? = nil, userInitiated: Bool = true, offlineFragment: String? = nil) {
        opened.append((profile + ":" + binding, provider, userInitiated))
        retried = (thread, host, offlineFragment)
    }
    func connect(_ url: URL, address: String, cloud: CloudConnection? = nil, userInitiated: Bool = false) { opened.append((address, nil, userInitiated)) }
RETRY
    func cloudTask(_ action: @escaping () -> Void) { action() }
    func pairCloud(_ profile: String, gateway: String, binding: String, name: String) { pairingRequests += 1 }
    func migrateTimes(_ address: String, to next: String) {
RECENT_MIGRATION
    }
    func cardAction(active: Bool, paired: Bool, online: Bool?) -> () -> Void {
        let profile = "profile-a", binding = "binding-a", gatewayId = "gateway-a", name = "Computer"
CARD_ACTION
        return open
    }
    func response(_ webView: Page, status: Int, isForMainFrame: Bool = true) {
        let response = DocumentResponse(isForMainFrame: isForMainFrame)
GATE
    }
MIGRATION
RECENT
ROUTING
    func migrate() { migrateCloudComputerEntries() }
    var order: [String] { recentComputers }
    func last(_ address: String) -> Double { lastComputerConnection(address) }
    var paired: [[String: Any]] { homeCloudDevices }
    func intent(_ identity: String) { pendingRecentConnection = identity }
    func authenticated(_ value: Bool) { recentAuthenticated = value }
    func record() { rememberRecentConnection() }
    var hasIntent: Bool { pendingRecentConnection != nil }
}
CLOUD
let address = "https://" + String(repeating: "a", count: 64) + ".cloud.codexbridge.invalid"
let orphan = "https://" + String(repeating: "e", count: 64) + ".cloud.codexbridge.invalid"
let direct = "https://gateway.example"
let controller = Controller()
let route = ["profile": "profile-a", "binding": "binding-a", "name": "Cloud computer"]
controller.defaults.set([direct, address, orphan], forKey: "origins")
controller.defaults.set(address, forKey: "active")
controller.defaults.set([address: route], forKey: "cloud-archives-v1")
controller.defaults.set("keep", forKey: "draft:" + address)
controller.defaults.set(31, forKey: "cursor:" + address)
controller.migrate()
precondition(controller.defaults.stringArray(forKey: "origins") == [direct])
precondition(controller.defaults.object(forKey: "active") == nil)
precondition(controller.cloudArchives[address] == route)
precondition(controller.defaults.string(forKey: "draft:" + address) == "keep")
precondition(controller.defaults.integer(forKey: "cursor:" + address) == 31)
controller.openSaved(address, provider: "claude")
precondition(controller.opened.last?.0 == "profile-a:binding-a")
precondition(controller.opened.last?.1 == "claude")
controller.openNotification(address, thread: "thread-fixture", host: "local")
precondition(controller.opened.last?.0 == "profile-a:binding-a")
controller.openSaved(direct, userInitiated: false)
precondition(controller.opened.last?.0 == direct && controller.opened.last?.2 == false)
let count = controller.opened.count
controller.openSaved(orphan)
precondition(controller.opened.count == count)
precondition(controller.defaults.stringArray(forKey: "origins") == [direct])
print("PASS production cloud notification/provider routing retains archive, draft and cursor without ordinary origins")
let entry = "http://127.0.0.1:8888/#cmb-cloud=" + String(repeating: "b", count: 32)
let cloud = CloudConnection(value: ["entry": entry, "archiveOrigin": address], profile: "profile-a", binding: "binding-a", name: "Cloud fixture")!
try controller.enterCloud(cloud, thread: "thread+one", host: "desktop:claude", provider: nil)
controller.retryCloudEntry(cloud)
precondition(controller.opened.last?.0 == "profile-a:binding-a" && controller.retried?.thread == "thread+one" && controller.retried?.host == "desktop:claude")
try controller.enterCloud(cloud, thread: nil, host: "local", provider: "deepseek")
controller.retryCloudEntry(cloud)
precondition(controller.opened.last?.1 == "deepseek" && controller.retried?.thread == nil)
controller.cloudEntrySelection = nil
controller.cloudPendingFragment = "thread%2Bone~desktop%3Aclaude"
controller.retryCloudEntry(cloud)
precondition(controller.retried?.offlineFragment == controller.cloudPendingFragment && controller.opened.last?.1 == nil)
print("PASS retry retains cloud thread, host, provider or verified offline route without reusing the loopback grant")
controller.defaults.set(800.0, forKey: "recent-connected:" + direct)
controller.defaults.set(500.0, forKey: "recent-connected:https://next.example")
controller.defaults.set(8.0, forKey: "last-opened:" + direct)
controller.defaults.set(15.0, forKey: "last-opened:https://next.example")
controller.migrateTimes(direct, to: "https://next.example")
precondition(controller.defaults.double(forKey: "recent-connected:https://next.example") == 800)
precondition(controller.defaults.double(forKey: "last-opened:https://next.example") == 15)
controller.defaults.set(400.0, forKey: "recent-connected:" + direct)
controller.defaults.set(20.0, forKey: "last-opened:" + direct)
controller.migrateTimes(direct, to: "https://next.example")
precondition(controller.defaults.double(forKey: "recent-connected:https://next.example") == 800)
precondition(controller.defaults.double(forKey: "last-opened:https://next.example") == 20)
precondition(controller.defaults.object(forKey: "recent-connected:" + direct) == nil)
print("PASS fallback relocation preserves the newest successful and legacy timestamp across source and destination")
controller.cardAction(active: false, paired: false, online: false)()
controller.cardAction(active: false, paired: false, online: nil)()
precondition(controller.pairingRequests == 0 && controller.notices.suffix(2) == ["这台电脑当前离线，请上线后配对", "电脑状态未知，请刷新状态"])
controller.cardAction(active: false, paired: false, online: true)()
precondition(controller.pairingRequests == 1)
let beforeActive = controller.opened.count
controller.cardAction(active: true, paired: true, online: false)()
precondition(controller.opened.count == beforeActive + 1)
print("PASS unpaired offline and unknown cards offer recovery without creating a pairing; paired active cards retain explicit connection attempts")
controller.channels[direct] = ["deviceId": "stable-device"]
controller.defaults.set(400.0, forKey: "recent-connected:stable-device")
controller.defaults.set(600.0, forKey: "recent-connected:" + direct)
precondition(controller.last(direct) == 600)

let page = controller.web!
controller.intent(address)
controller.authenticated(true)
controller.begin(page)
controller.authenticated(true)
controller.record()
precondition(controller.defaults.object(forKey: "recent-connected:" + address) == nil && controller.hasIntent)
controller.pageReady = true
controller.response(page, status: 503)
// A separately successful /api/auth cannot make the failed document successful.
controller.authenticated(true)
controller.record()
precondition(controller.defaults.object(forKey: "recent-connected:" + address) == nil && controller.hasIntent)
controller.response(page, status: 404)
controller.record()
precondition(controller.defaults.object(forKey: "recent-connected:" + address) == nil)
controller.response(Page(), status: 200)
controller.record()
precondition(controller.defaults.object(forKey: "recent-connected:" + address) == nil)
controller.response(page, status: 200, isForMainFrame: false)
controller.record()
precondition(controller.defaults.object(forKey: "recent-connected:" + address) == nil)
controller.response(page, status: 200)
controller.authenticated(false)
controller.record()
precondition(controller.defaults.object(forKey: "recent-connected:" + address) == nil)
controller.authenticated(true)
controller.pageReady = false
controller.record()
precondition(controller.defaults.object(forKey: "recent-connected:" + address) == nil)
controller.pageReady = true
controller.record()
let committed = controller.defaults.double(forKey: "recent-connected:" + address)
precondition(committed > 0 && !controller.hasIntent)
controller.record()
precondition(controller.defaults.double(forKey: "recent-connected:" + address) == committed)
print("PASS main HTTP 503/404, child frames, stale views and unfinished authentication cannot advance recency; successful user intent is consumed once")

enum WKNavigationResponsePolicy { case allow }
final class WKNavigation {}
final class WKWebView { var url: URL? }
struct WKNavigationResponse { let isForMainFrame: Bool; let response: URLResponse }
final class DshController {
    let entry = URL(string: "https://dsh.example/?auth=fixture")!
    let web = WKWebView()
    var documentFailed = false
    var onConnected: (() -> Void)?
DSH_NAVIGATION
}
let dshController = DshController()
dshController.web.url = dshController.entry
var dshConnections = 0
dshController.onConnected = { dshConnections += 1 }
func dshResponse(_ status: Int) {
    let response = HTTPURLResponse(url: dshController.entry, statusCode: status, httpVersion: "HTTP/1.1", headerFields: nil)!
    dshController.webView(dshController.web, decidePolicyFor: WKNavigationResponse(isForMainFrame: true, response: response)) { _ in }
    dshController.webView(dshController.web, didFinish: nil)
}
dshResponse(503)
precondition(dshConnections == 0)
dshResponse(404)
precondition(dshConnections == 0)
dshController.webView(dshController.web, didStartProvisionalNavigation: nil)
dshResponse(200)
dshResponse(200)
precondition(dshConnections == 1)
print("PASS DSH production main-document success callback rejects HTTP failures and records only the first successful connection")
'''
fixture = fixture.replace('GATE', gate).replace('RECENT_MIGRATION', recent_migration).replace('MIGRATION', migration).replace('RECENT', recent).replace('ROUTING', routing).replace('CLOUD', cloud).replace('DSH_NAVIGATION', dsh_navigation).replace('DOCUMENT_START', document_start).replace('CARD_ACTION', card_action)
(WORK / 'main.swift').write_text(fixture.replace('RETRY', retry))
subprocess.run(['xcrun', 'swiftc', '-module-cache-path', str(WORK / 'module-cache'),
                str(ROOT / 'mobile/ios/BridgePreview/GatewayURL.swift'),
                str(ROOT / 'mobile/ios/BridgePreview/DshMobileURL.swift'), str(WORK / 'main.swift'),
                '-o', str(WORK / 'cloud-home-tests')], check=True)
subprocess.run([str(WORK / 'cloud-home-tests')], check=True, timeout=10)
