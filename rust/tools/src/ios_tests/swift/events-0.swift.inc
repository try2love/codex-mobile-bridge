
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
