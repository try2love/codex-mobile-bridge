
import Foundation
enum MobileClientIdentity { static let userAgent = "BridgeMobile/2.2.3-preview.4-iOS" }
enum CloudDiagnostics { static func record(_ stage: String, _ state: String, started: Date? = nil) {} }
final class UIApplication { enum State { case active, background }; static let shared = UIApplication(); var applicationState = State.active }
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
final class UNUserNotificationCenter { static let instance = UNUserNotificationCenter(); static func current() -> UNUserNotificationCenter { instance }; var delivered: [String] = []; var titles: [String] = []; func add(_ request: UNNotificationRequest, withCompletionHandler completion: ((Error?) -> Void)? = nil) { titles.append(request.content.title); delivered.append(request.identifier); completion?(nil) } }
struct Downloads { func pause() {} }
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
final class LiveActivityController { static let shared = LiveActivityController(); func pause() async {} }
enum MobileCloud {
    static var sources: [[String: Any]] = []
    static var offline = false, calls = 0
    static func run(_ command: [String: Any], _ done: @escaping (Result<[String: Any], Error>) -> Void) {
        calls += 1
        DispatchQueue.main.async { if offline && command["active"] as? Bool != false { done(.failure(URLError(.notConnectedToInternet))) } else { done(.success(["sources": command["active"] as? Bool == false ? [] : sources])) } }
    }
}
