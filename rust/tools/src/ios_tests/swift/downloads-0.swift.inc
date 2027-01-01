import Foundation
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
