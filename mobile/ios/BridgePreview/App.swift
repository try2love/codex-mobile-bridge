import Network
import BackgroundTasks
import UIKit
import LocalAuthentication
import PhotosUI
@preconcurrency import WebKit
import AVFoundation
import UserNotifications
import UniformTypeIdentifiers
import Security
import Darwin

enum MobileClientIdentity {
    static let model: String = {
        var hardware = utsname()
        let identified = uname(&hardware) == 0
        let size = MemoryLayout.size(ofValue: hardware.machine)
        let model = identified ? withUnsafePointer(to: &hardware.machine) {
            $0.withMemoryRebound(to: CChar.self, capacity: size) { String(cString: $0) }
        } : "iPhone"
        return model
    }()
    static let userAgent: String = {
        let version = Bundle.main.object(forInfoDictionaryKey: "BridgeReleaseVersion") as? String ??
            Bundle.main.object(forInfoDictionaryKey: "CFBundleShortVersionString") as? String ?? ""
        let build = Bundle.main.object(forInfoDictionaryKey: "CFBundleVersion") as? String ?? ""
        let os = ProcessInfo.processInfo.operatingSystemVersion
        let encoded = model.addingPercentEncoding(withAllowedCharacters: .alphanumerics) ?? ""
        return "BridgeMobile/\(version)-iOS BridgeModel/\(encoded) BridgeOS/\(os.majorVersion).\(os.minorVersion).\(os.patchVersion) BridgeBuild/\(build)"
    }()
}

enum DeviceBinding {
    struct Credential: Codable { let name: String; let token: String; var cookie: String { name + "=" + token } }
    static func valid(_ name: String) -> Bool { name == "codex_mobile_session" || name.range(of: #"^codex_mobile_session_[a-f0-9]{24}$"#, options: .regularExpression) != nil }
    static func query(_ address: String) -> [String: Any] { [kSecClass as String: kSecClassGenericPassword, kSecAttrService as String: "codex-bridge-device-binding-v1", kSecAttrAccount as String: address] }
    static func load(_ address: String) -> Credential? {
        var request = query(address); request[kSecReturnData as String] = true; request[kSecMatchLimit as String] = kSecMatchLimitOne
        var item: CFTypeRef?; guard SecItemCopyMatching(request as CFDictionary, &item) == errSecSuccess,
            let data = item as? Data, let value = try? JSONDecoder().decode(Credential.self, from: data), valid(value.name),
            value.token.range(of: #"^[A-Za-z0-9_-]{32,128}$"#, options: .regularExpression) != nil else { return nil }
        return value
    }
    @discardableResult static func save(_ address: String, _ credential: Credential) -> Bool {
        guard valid(credential.name), credential.token.range(of: #"^[A-Za-z0-9_-]{32,128}$"#, options: .regularExpression) != nil,
              let data = try? JSONEncoder().encode(credential) else { return false }
        var request = query(address); request[kSecValueData as String] = data
        request[kSecAttrAccessible as String] = kSecAttrAccessibleWhenUnlockedThisDeviceOnly
        let status = SecItemAdd(request as CFDictionary, nil)
        if status == errSecDuplicateItem { return SecItemUpdate(query(address) as CFDictionary, [kSecValueData as String: data] as CFDictionary) == errSecSuccess }
        return status == errSecSuccess
    }
    static func clear(_ address: String) { SecItemDelete(query(address) as CFDictionary) }
    /// nil is a transport error; false is a server-confirmed rejected binding.
    static func verify(_ address: String, _ credential: Credential) async -> Bool? {
        guard let url = URL(string: address + "/api/auth") else { return false }
        let config = DirectGatewayProtocol.configuration; config.httpShouldSetCookies = false; config.httpCookieStorage = nil; config.urlCredentialStorage = nil
        config.timeoutIntervalForRequest = 4; config.timeoutIntervalForResource = 5
        let session = URLSession(configuration: config, delegate: NoRedirect(), delegateQueue: nil)
        defer { session.invalidateAndCancel() }
        var request = URLRequest(url: url); request.setValue(credential.cookie, forHTTPHeaderField: "Cookie")
        request.setValue(GatewayURL.httpOrigin(address), forHTTPHeaderField: "Origin"); request.setValue(MobileClientIdentity.userAgent, forHTTPHeaderField: "User-Agent")
        do {
            let (bytes, response) = try await session.bytes(for: request)
            guard let http = response as? HTTPURLResponse, http.statusCode == 200, http.url.map({ GatewayURL.same($0, address) }) == true, response.expectedContentLength <= 65536 else { return nil }
            var body = Data(); for try await byte in bytes { guard body.count < 65536 else { return nil }; body.append(byte) }
            guard let auth = try JSONSerialization.jsonObject(with: body) as? [String: Any] else { return nil }
            if auth["deviceConfirmation"] != nil { return nil }
            guard auth["authenticated"] as? Bool == true else { return false }
            if let name = auth["cookieName"] as? String { return name == credential.name }
            return credential.name == "codex_mobile_session"
        } catch { return nil }
    }
}

final class BridgeNavigationController: UINavigationController {
    override var childForStatusBarStyle: UIViewController? { topViewController }
}

// iOS owns these bounded transfers while the app is suspended. Redirects on a
// background session cannot be vetoed, so never give it a web login or a route
// token. Even a successful download only asks the authenticated reader to sync.
@MainActor final class InboxTransfer {
    private static let identifier = (Bundle.main.bundleIdentifier ?? "bridge") + ".inbox-transfer"
    // iOS may wait for every download in a session before waking the app.
    // Keep the first signal independent of the optional later one.
    private let signals = [InboxSignal(identifier), InboxSignal(identifier + ".followup")]
    var received: ((String, @escaping () -> Void) -> Void)? {
        didSet { signals.forEach { $0.received = received } }
    }
    func resumeEvents(_ identifier: String, _ completion: @escaping () -> Void) {
        guard let signal = signals.first(where: { $0.identifier == identifier }) else { completion(); return }
        signal.resumeEvents(completion)
    }
    func start(_ address: String, receipts: [String]) {
        cancel(address)
        for (signal, receipt) in zip(signals, receipts) { signal.start(address, receipt: receipt) }
    }
    func cancel(_ address: String) { signals.forEach { $0.cancel(address) } }
    func cancelAll() { signals.forEach { $0.cancelAll() } }
}

@MainActor private final class InboxSignal: NSObject, @preconcurrency URLSessionDownloadDelegate {
    let identifier: String
    init(_ identifier: String) { self.identifier = identifier }
    private lazy var session: URLSession = {
        let config = URLSessionConfiguration.background(withIdentifier: identifier)
        config.sessionSendsLaunchEvents = true
        config.isDiscretionary = false
        config.httpCookieStorage = nil
        config.httpShouldSetCookies = false
        config.urlCredentialStorage = nil
        config.urlCache = nil
        config.timeoutIntervalForRequest = 320
        config.timeoutIntervalForResource = 360
        return URLSession(configuration: config, delegate: self, delegateQueue: .main)
    }()
    private var tasks: [String: URLSessionDownloadTask] = [:]
    private var finished: (() -> Void)?
    private var drained = false
    private var pending = 0
    var received: ((String, @escaping () -> Void) -> Void)?

    func resumeEvents(_ completion: @escaping () -> Void) {
        finished = completion
        _ = session
        finishIfIdle()
    }
    func start(_ address: String, receipt: String) {
        guard (try? GatewayURL.origin(address)) == address, let url = URL(string: DirectGatewayProtocol.secure(address) + "/api/mobile/inbox-receipt"),
              receipt.range(of: #"\A[a-f0-9]{64}\z"#, options: .regularExpression) != nil else { return }
        var request = URLRequest(url: url, timeoutInterval: 320)
        request.httpShouldHandleCookies = false
        request.setValue(receipt, forHTTPHeaderField: "X-Bridge-Inbox-Receipt")
        let task = session.downloadTask(with: request)
        task.taskDescription = address
        tasks[address] = task
        task.resume()
    }
    func cancel(_ address: String) {
        tasks.removeValue(forKey: address)?.cancel()
    }
    func cancelAll() {
        for task in tasks.values { task.cancel() }
        tasks.removeAll()
    }
    // System-owned background downloads outlive the process-local transport.
    // Receipts are one-use and carry no cookies. Pin only this saved gateway.
    func urlSession(_ session: URLSession, task: URLSessionTask, didReceive challenge: URLAuthenticationChallenge,
                    completionHandler: @escaping (URLSession.AuthChallengeDisposition, URLCredential?) -> Void) {
        guard let address = task.taskDescription, DirectGatewayProtocol.lan(address),
              challenge.protectionSpace.authenticationMethod == NSURLAuthenticationMethodServerTrust else {
            completionHandler(.performDefaultHandling,nil)
            return
        }
        let origin = DirectGatewayProtocol.secure(address)
        guard let url = task.originalRequest?.url, url.absoluteString == origin + "/api/mobile/inbox-receipt",
              challenge.protectionSpace.host == url.host, challenge.protectionSpace.port == (url.port ?? 443),
              let trust = challenge.protectionSpace.serverTrust,
              let record = UserDefaults.standard.dictionary(forKey:"channels:" + address),
              GatewayChannels.endpoints(record).contains(origin),
              let encoded = record["lanCertificate"] as? String, let data = Data(base64Encoded:encoded),
              let anchor = SecCertificateCreateWithData(nil,data as CFData),
              SecTrustSetAnchorCertificates(trust,[anchor] as CFArray) == errSecSuccess,
              SecTrustSetAnchorCertificatesOnly(trust,true) == errSecSuccess,
              SecTrustEvaluateWithError(trust,nil) else {
            completionHandler(.cancelAuthenticationChallenge,nil)
            return
        }
        completionHandler(.useCredential,URLCredential(trust:trust))
    }
    func urlSession(_ session: URLSession, task: URLSessionTask, willPerformHTTPRedirection response: HTTPURLResponse,
                    newRequest request: URLRequest, completionHandler: @escaping (URLRequest?) -> Void) {
        completionHandler(nil)
    }
    func urlSession(_ session: URLSession, downloadTask task: URLSessionDownloadTask, didFinishDownloadingTo location: URL) {
        guard let address = task.taskDescription, let response = task.response as? HTTPURLResponse,
              response.statusCode == 200, response.mimeType == "application/json",
              response.url == URL(string: DirectGatewayProtocol.secure(address) + "/api/mobile/inbox-receipt"),
              task.countOfBytesReceived <= 128, let data = try? Data(contentsOf: location),
              let receipt = try? JSONDecoder().decode([String: Bool].self, from: data), receipt == ["ok": true],
              let received else { return }
        pending += 1
        received(address) { self.pending -= 1; self.finishIfIdle() }
    }
    func urlSession(_ session: URLSession, task: URLSessionTask, didCompleteWithError error: Error?) {
        if let address = task.taskDescription, tasks[address] === task { tasks.removeValue(forKey: address) }
    }
    func urlSessionDidFinishEvents(forBackgroundURLSession session: URLSession) {
        drained = true
        finishIfIdle()
    }
    private func finishIfIdle() {
        guard drained, pending == 0, let done = finished else { return }
        drained = false
        finished = nil
        done()
    }
}

@main
final class AppDelegate: UIResponder, UIApplicationDelegate, UNUserNotificationCenterDelegate {
    let controller = BridgeController()
    private var pendingNotification: UNNotificationResponse?
    private var lastNotificationRoute: (response: UNNotificationResponse, fromScene: Bool)?
    func application(_ application: UIApplication, didFinishLaunchingWithOptions options: [UIApplication.LaunchOptionsKey: Any]?) -> Bool {
        UNUserNotificationCenter.current().delegate = self
        VoiceDownload.register()
        controller.inboxTransfer.received = { [weak self] address, done in
            guard let self else { done(); return }
            self.controller.finishInboxTransfer(address, done)
        }
        BGTaskScheduler.shared.register(forTaskWithIdentifier: BridgeController.inboxTaskID, using: .main) { [weak self] task in
            guard let controller = self?.controller, let refresh = task as? BGAppRefreshTask else {
                task.setTaskCompleted(success: false); return
            }
            controller.scheduleInboxRefresh()
            let ticket = controller.runInboxRefresh { success in
                refresh.expirationHandler = nil
                refresh.setTaskCompleted(success: success)
            }
            if let ticket {
                refresh.expirationHandler = { [weak controller] in
                    DispatchQueue.main.async { controller?.expireInboxRefresh(ticket) }
                }
            }
        }
        return true
    }
    func application(_ application: UIApplication, handleEventsForBackgroundURLSession identifier: String,
                     completionHandler: @escaping () -> Void) {
        controller.inboxTransfer.resumeEvents(identifier, completionHandler)
    }
    func application(_ application: UIApplication, didRegisterForRemoteNotificationsWithDeviceToken deviceToken: Data) {
        controller.receivedPushToken(deviceToken)
    }
    func application(_ application: UIApplication, didFailToRegisterForRemoteNotificationsWithError error: Error) { controller.pushFailed() }
    func userNotificationCenter(_ center: UNUserNotificationCenter, didReceive response: UNNotificationResponse, withCompletionHandler completion: @escaping () -> Void) {
        DispatchQueue.main.async { self.receiveNotification(response, fromScene: false) }
        completion()
    }
    func receiveNotification(_ response: UNNotificationResponse, fromScene: Bool) {
        if let last = lastNotificationRoute,
           last.response === response, last.fromScene != fromScene {
            lastNotificationRoute = nil
            return
        }
        lastNotificationRoute = (response, fromScene)
        CloudDiagnostics.record("notification.tap", "open")
        pendingNotification = response
        openPendingNotification()
    }
    func openPendingNotification() {
        guard controller.viewIfLoaded?.window != nil, let response = pendingNotification else { return }
        pendingNotification = nil
        let data = response.notification.request.content.userInfo
        if data["appUpdate"] as? Bool == true { controller.openAppUpdateNotification(); return }
        if let origin = data["origin"] as? String { controller.openNotification(origin, thread: data["thread"] as? String, host: data["host"] as? String ?? "local") }
    }
    func userNotificationCenter(_ center: UNUserNotificationCenter, willPresent notification: UNNotification, withCompletionHandler completion: @escaping (UNNotificationPresentationOptions) -> Void) {
        if let address = notification.request.content.userInfo["origin"] as? String, !controller.notificationSourceEnabled(address) { completion([]); return }
        completion([.banner, .sound])
    }
}

final class SceneDelegate: UIResponder, UIWindowSceneDelegate {
    var window: UIWindow?
    func scene(_ scene: UIScene, willConnectTo session: UISceneSession, options connectionOptions: UIScene.ConnectionOptions) {
        guard let windowScene = scene as? UIWindowScene,
              let app = UIApplication.shared.delegate as? AppDelegate else { return }
        let window = UIWindow(windowScene: windowScene)
        window.rootViewController = BridgeNavigationController(rootViewController: app.controller)
        self.window = window
        window.overrideUserInterfaceStyle = app.controller.themeStyle
        window.makeKeyAndVisible()
        DispatchQueue.main.async {
            if let response = connectionOptions.notificationResponse { app.receiveNotification(response, fromScene: true) }
            app.openPendingNotification()
            if let url = connectionOptions.urlContexts.first?.url { app.controller.openLink(url) }
        }
    }
    // A cold-launch tap can arrive before the first layout attaches the
    // controller; activation is the next point where its window is ready.
    func sceneDidBecomeActive(_ scene: UIScene) {
        (UIApplication.shared.delegate as? AppDelegate)?.openPendingNotification()
    }
    func sceneDidEnterBackground(_ scene: UIScene) {
        (UIApplication.shared.delegate as? AppDelegate)?.controller.scheduleInboxRefresh()
    }
    func scene(_ scene: UIScene, openURLContexts URLContexts: Set<UIOpenURLContext>) {
        guard let url = URLContexts.first?.url,
              let app = UIApplication.shared.delegate as? AppDelegate else { return }
        app.controller.openLink(url)
    }
}

private final class ComputerCard: UIStackView, UIGestureRecognizerDelegate {
    private let open: () -> Void
    init(open: @escaping () -> Void) {
        self.open = open; super.init(frame: .zero)
        let tap = UITapGestureRecognizer(target: self, action: #selector(activate))
        tap.delegate = self; addGestureRecognizer(tap)
    }
    required init(coder: NSCoder) { fatalError("init(coder:) has not been implemented") }
    @objc private func activate() { open() }
    func gestureRecognizer(_ gestureRecognizer: UIGestureRecognizer, shouldReceive touch: UITouch) -> Bool {
        var target = touch.view
        while let current = target, current !== self {
            if current is UIControl || current is UIScrollView { return false }
            target = current.superview
        }
        return true
    }
}

final class NoRedirect: NSObject, URLSessionTaskDelegate {
    func urlSession(_ session: URLSession, task: URLSessionTask, willPerformHTTPRedirection response: HTTPURLResponse, newRequest request: URLRequest, completionHandler: @escaping (URLRequest?) -> Void) { completionHandler(nil) }
}

// Foreground-only, cookie-free reachability check with a bounded response.
final class GatewayReachability: NSObject, URLSessionDataDelegate {
    private var session: URLSession?
    private var data = Data()
    private var completion: ((Bool) -> Void)?
    private var address = ""
    private var deadline: TimeInterval = 0
    private var slowConfirmation = false
    func start(_ origin: String, completion: @escaping (Bool) -> Void) {
        cancel()
        address = origin; deadline = ProcessInfo.processInfo.systemUptime + 12; slowConfirmation = false
        self.completion = completion
        attempt(timeout: 4)
    }
    private func attempt(timeout: TimeInterval) {
        let budget = min(timeout, deadline - ProcessInfo.processInfo.systemUptime)
        guard budget > 0 else { completion?(false); completion = nil; return }
        let origin = address
        guard let url = URL(string: origin + "/api/auth") else { completion?(false); completion = nil; return }
        data.removeAll(keepingCapacity: true)
        let config = DirectGatewayProtocol.configuration
        config.timeoutIntervalForRequest = budget; config.timeoutIntervalForResource = budget
        config.httpShouldSetCookies = false; config.httpCookieStorage = nil; config.urlCredentialStorage = nil; config.urlCache = nil
        let session = URLSession(configuration: config, delegate: self, delegateQueue: nil); self.session = session
        var request = URLRequest(url: url); request.cachePolicy = .reloadIgnoringLocalCacheData
        request.setValue("application/json", forHTTPHeaderField: "Accept")
        session.dataTask(with: request).resume()
    }
    func cancel() { completion = nil; session?.invalidateAndCancel(); session = nil }
    func urlSession(_ session: URLSession, task: URLSessionTask, willPerformHTTPRedirection response: HTTPURLResponse, newRequest request: URLRequest, completionHandler: @escaping (URLRequest?) -> Void) { completionHandler(nil) }
    func urlSession(_ session: URLSession, dataTask: URLSessionDataTask, didReceive response: URLResponse, completionHandler: @escaping (URLSession.ResponseDisposition) -> Void) {
        guard self.session === session else { completionHandler(.cancel); return }
        completionHandler((response as? HTTPURLResponse)?.statusCode == 200 && response.expectedContentLength <= 16384 ? .allow : .cancel)
    }
    func urlSession(_ session: URLSession, dataTask: URLSessionDataTask, didReceive bytes: Data) {
        guard self.session === session else { return }
        guard data.count + bytes.count <= 16384 else { dataTask.cancel(); return }; data.append(bytes)
    }
    func urlSession(_ session: URLSession, task: URLSessionTask, didCompleteWithError error: Error?) {
        guard self.session === session else { return }
        let value = (try? JSONSerialization.jsonObject(with: data)) as? [String: Any]
        let online = (value?["relay"] as? Bool != true || value?["online"] as? Bool == true) && error == nil && (task.response as? HTTPURLResponse)?.statusCode == 200 && value?["authenticated"] is Bool && value?["passwordless"] is Bool && !(value?["instanceId"] as? String ?? "").isEmpty
        session.finishTasksAndInvalidate()
        DispatchQueue.main.async { [weak self] in
            guard let self, self.session === session, self.completion != nil else { return }
            let failure = error as NSError?
            if !self.slowConfirmation && failure?.domain == NSURLErrorDomain && failure?.code == NSURLErrorTimedOut {
                self.slowConfirmation = true; self.attempt(timeout: 8); return
            }
            self.completion?(online); self.completion = nil; self.session = nil
        }
    }
}

private final class OfflineReaderResources: NSObject, WKURLSchemeHandler {
    static let scheme = "bridge-offline"
    static let document = URL(string: scheme + "://reader/offline-reader.html")!
    private let directory: URL
    private let resources: [String: String]

    init(bundle: Bundle) throws {
        guard let root = bundle.resourceURL?.appendingPathComponent("offline-shell", isDirectory: true) else {
            throw CocoaError(.fileNoSuchFile)
        }
        directory = root.resolvingSymlinksInPath().standardizedFileURL
        resources = try JSONDecoder().decode([String: String].self,
                    from: Data(contentsOf: directory.appendingPathComponent("manifest.json")))
        guard resources["/"] == "index.html", resources["/offline-reader.html"] == "index.html" else { throw CocoaError(.fileReadCorruptFile) }
        super.init()
    }

    static func isDocument(_ url: URL?) -> Bool {
        guard let url else { return false }
        return url.scheme == scheme && url.host == "reader" && ["/", "/index.html", "/offline-reader.html"].contains(url.path) &&
            url.port == nil && url.user == nil && url.password == nil
    }

    func webView(_ webView: WKWebView, start task: WKURLSchemeTask) {
        guard task.request.httpMethod == "GET", let url = task.request.url,
              url.scheme == Self.scheme, url.host == "reader",
              url.user == nil, url.password == nil, url.port == nil,
              let relative = resources[url.path], !relative.hasPrefix("/") else {
            task.didFailWithError(URLError(.unsupportedURL)); return
        }
        let file = directory.appendingPathComponent(relative).resolvingSymlinksInPath().standardizedFileURL
        guard file.path.hasPrefix(directory.path + "/"), let data = try? Data(contentsOf: file, options: .mappedIfSafe) else {
            task.didFailWithError(URLError(.fileDoesNotExist)); return
        }
        let types = ["html": "text/html", "css": "text/css", "js": "text/javascript", "mjs": "text/javascript",
                     "json": "application/json", "webmanifest": "application/manifest+json", "svg": "image/svg+xml",
                     "png": "image/png", "jpg": "image/jpeg", "jpeg": "image/jpeg", "webp": "image/webp",
                     "ico": "image/x-icon", "gif": "image/gif", "woff": "font/woff", "woff2": "font/woff2",
                     "ttf": "font/ttf", "otf": "font/otf", "wasm": "application/wasm"]
        let mime = types[file.pathExtension.lowercased()] ?? "application/octet-stream"
        let csp = "default-src 'none'; script-src bridge-offline:; style-src bridge-offline: 'unsafe-inline'; img-src bridge-offline: data: blob:; font-src bridge-offline: data:; connect-src bridge-offline:; manifest-src bridge-offline:; base-uri 'none'; form-action 'none'; frame-src 'none'; object-src 'none'"
        guard let response = HTTPURLResponse(url: url, statusCode: 200, httpVersion: "HTTP/1.1", headerFields: [
            "Content-Type": mime, "Content-Length": String(data.count), "Content-Security-Policy": csp
        ]) else { task.didFailWithError(URLError(.cannotParseResponse)); return }
        task.didReceive(response)
        task.didReceive(data)
        task.didFinish()
    }

    func webView(_ webView: WKWebView, stop task: WKURLSchemeTask) {}
}

final class BridgeController: UIViewController, WKNavigationDelegate, WKUIDelegate, UIDocumentPickerDelegate, UIDocumentInteractionControllerDelegate, PHPickerViewControllerDelegate, UIAdaptivePresentationControllerDelegate, WKScriptMessageHandler, UIGestureRecognizerDelegate {
    private var cloudConnection: CloudConnection?
    private weak var cloudRows: UIStackView?
    private weak var cloudHomeRows: UIStackView?
    private weak var cloudPage: UINavigationController?
    private var cloudProfiles: [[String: Any]] = []
    private var cloudLastDirectory: [String: Any]?
    private var cloudNotice: String?
    private var cloudRefreshing = false, cloudOpening = false
    private var cloudDirectoryUnavailable = false
    private var cloudRevision = 0
    private var cloudPendingFragment: String?
    private var cloudEntrySelection: (thread: String?, host: String, provider: String?)?
    private let lastCloudKey = "last-cloud-view"
    private var hideUnpairedCloudDevices: Bool { defaults.object(forKey: "cloud-hide-unpaired-devices") as? Bool ?? true }
    private var cloudView: Bool { cloudConnection != nil }
    private var cloudNotificationConnections: [String: CloudConnection] = [:]
    private var cloudNotificationGeneration = -1
    private var notificationOrigins: [String] { saved + Array(Set(cloudNotificationConnections.keys).union(cloudConnection.map { [$0.archiveOrigin] } ?? [])).sorted() }
    private func notificationCloud(_ address: String) -> CloudConnection? { cloudNotificationConnections[address] ?? (cloudConnection?.archiveOrigin == address ? cloudConnection : nil) }
    private func refreshCloudNotificationSources() {
        guard UIApplication.shared.applicationState == .active, cloudNotificationGeneration != pollGeneration else { return }
        let ticket = pollGeneration; cloudNotificationGeneration = ticket
        MobileCloud.run(["op": "notificationSources"]) { [weak self] result in
            guard let self, self.pollCurrent(ticket), case .success(let value) = result else { return }
            var next: [String: CloudConnection] = [:], archives = self.cloudArchives
            for row in value["sources"] as? [[String: Any]] ?? [] {
                guard let profile = row["profile"] as? String, let binding = row["binding"] as? String,
                      let source = CloudConnection(value: row, profile: profile, binding: binding, name: row["name"] as? String ?? MobileStrings.text("云电脑")) else { continue }
                next[source.archiveOrigin] = source
                archives[source.archiveOrigin] = ["profile": profile, "binding": binding, "name": source.name]
                let key = "cloud-notification-binding:" + source.archiveOrigin
                if self.defaults.string(forKey: key) != binding {
                    if #available(iOS 16.2, *), self.defaults.string(forKey: key) != nil { LiveActivityController.shared.disconnect(source.archiveOrigin) }
                    self.retireInboxBaseline(source.archiveOrigin)
                    self.defaults.set(binding, forKey: key)
                }
            }
            for address in self.cloudNotificationConnections.keys where next[address] == nil {
                if #available(iOS 16.2, *) { LiveActivityController.shared.disconnect(address) }
                self.computerSnapshots.removeValue(forKey: address)
                self.updateComputerNotifications(nil, address: address)
                self.retireInboxBaseline(address)
            }
            self.cloudNotificationConnections = next
            self.defaults.set(archives, forKey: "cloud-archives-v1")
            if let directory = self.cloudLastDirectory { self.renderCloud(directory) }
            self.sync()
        }
    }
    private func retryCloudNotificationSources() {
        cloudNotificationGeneration = -1
        sync()
    }
    private func knownConnection(_ address: String) -> Bool { saved.contains(address) || notificationCloud(address) != nil }
    private var cloudArchives: [String: [String: String]] { defaults.dictionary(forKey: "cloud-archives-v1") as? [String: [String: String]] ?? [:] }
    private func cloudArchive(_ address: String) -> String {
        if directBase == address { return origin }
        return cloudConnection?.origin == address ? cloudConnection!.archiveOrigin : address
    }
    private func networkAddress(_ address: String) -> String { cloudConnection?.archiveOrigin == address ? cloudConnection!.origin : address }
    private func offlineGateway(_ gateway: String, address: String) -> String {
        cloudArchives[address] == nil ? gateway : "cloud:" + ConnectionDiscovery.hash(address + "\0" + gateway)
    }
    private func cloudAction(_ input: [String: Any], failed: ((String) -> Void)? = nil, done: @escaping ([String: Any]) -> Void) {
        let revision = cloudRevision
        MobileCloud.run(input) { [weak self] result in
            guard let self else { return }
            if case .success = result, ["login", "pair", "logout", "remove"].contains(input["op"] as? String ?? "") {
                self.cloudNotificationConnections.removeAll(); self.cancelSync(); self.cloudNotificationGeneration = -1; self.sync()
            }
            guard revision == self.cloudRevision else { return }
            switch result {
            case .success(let value): done(value)
            case .failure(let error):
                let reason = MobileStrings.text(error.localizedDescription)
                if let failed { failed(reason) } else { self.info(reason) }
            }
        }
    }
    private func profileTitle(_ profile: [String: Any]) -> String {
        let server = profile["serverType"] as? String == "custom" ? profile["customOrigin"] as? String ?? "" : MobileStrings.text("官方云服务")
        return server + " · " + (profile["login"] as? String ?? "")
    }
    private func retireCloud() {
        guard cloudView || cloudOpening else { return }
        if let cloud = cloudConnection {
            downloads.cancel(origin: cloud.origin)
            if cloudNotificationConnections[cloud.archiveOrigin] == nil { computerSnapshots.removeValue(forKey: cloud.archiveOrigin) }
            if origin == cloud.archiveOrigin { origin = "" }
        }
        cloudConnection = nil
        MobileCloud.run(["op": "close"]) { _ in }
    }
    private func restoreCloud() -> Bool {
        guard let route = defaults.dictionary(forKey: lastCloudKey), route["home"] as? Bool != true,
              let profile = route["profile"] as? String, let binding = route["binding"] as? String,
              let name = route["name"] as? String else { return false }
        openCloud(profile, binding, name, userInitiated: false); return true
    }
    private func cloudDirectory() {
        let (page, content) = sheet(MobileStrings.text("云服务"))
        cloudPage = page
        page.presentationController?.delegate = self
        page.topViewController?.navigationItem.rightBarButtonItem = UIBarButtonItem(systemItem: .done, primaryAction: UIAction { [weak self, weak page] _ in page?.dismiss(animated: true) { self?.cloudDirectoryClosed() } })
        content.addArrangedSubview(label(MobileStrings.text("国内直连最佳"), size: 14, secondary: true))
        if let cloudNotice { content.addArrangedSubview(label(MobileStrings.text(cloudNotice), size: 14, secondary: true)); self.cloudNotice = nil }
        let actions = UIStackView(arrangedSubviews: [button(MobileStrings.text("添加云服务"), symbol: "plus", primary: true) { [weak self, weak page] in page?.dismiss(animated: true) { self?.addCloud() } }, homeTextButton(MobileStrings.text("刷新状态"), symbol: "arrow.clockwise") { [weak self] in self?.refreshCloud() }])
        actions.axis = .horizontal; actions.spacing = 8; actions.distribution = .fillEqually; content.addArrangedSubview(actions)
        content.addArrangedSubview(sourceSwitch(label(MobileStrings.text("隐藏未配对设备")), name: MobileStrings.text("隐藏未配对设备"), on: hideUnpairedCloudDevices) { [weak self] enabled in
            guard let self else { return }
            self.defaults.set(enabled, forKey: "cloud-hide-unpaired-devices")
            self.renderHomeComputers()
        })
        content.addArrangedSubview(label(MobileStrings.text("仅影响“我的电脑”列表，可在下方查看并配对全部设备。"), size: 13, secondary: true))
        let rows = column(spacing: 14); content.addArrangedSubview(rows); cloudRows = rows
        rows.addArrangedSubview(label(MobileStrings.text("正在读取…"), secondary: true))
        cloudAction(["op": "profiles"], failed: { [weak self, weak page, weak rows] reason in
            guard let self, let rows, page?.presentingViewController != nil else { return }
            rows.arrangedSubviews.forEach { $0.removeFromSuperview() }; rows.addArrangedSubview(self.label(reason, secondary: true))
        }) { [weak self, weak page] value in
            guard let self, page?.presentingViewController != nil else { return }
            self.cloudProfiles = value["profiles"] as? [[String: Any]] ?? []
            self.renderCloud(self.cloudLastDirectory ?? ["profiles": self.cloudProfiles])
            self.refreshCloud()
        }
    }
    private func addCloud(_ profile: [String: Any]? = nil) {
        let form = CloudLoginForm(); form.profile = profile
        form.submit = { [weak self] input in
            self?.cloudAction(input) { [weak self] value in
                guard let self else { return }
                if let old = profile?["id"] as? String, self.cloudConnection?.profile == old { self.retireCloud(); self.home() }
                self.cloudLastDirectory = nil
                if value["remoteConfirmed"] as? Bool == false { self.cloudNotice = "本机配置已更新，远端退出暂未确认。" }
                self.cloudDirectory()
            }
        }
        let navigation = UINavigationController(rootViewController: form); navigation.modalPresentationStyle = .formSheet
        present(navigation, animated: true)
    }
    private func manageCloud(_ profile: [String: Any]) {
        guard profile["id"] as? String != nil else { return }
        let (page, body) = sheet(MobileStrings.text("管理云服务"))
        let signedOut = profile["signedOut"] as? Bool == true
        body.addArrangedSubview(label(profileTitle(profile), size: 17, weight: .semibold))
        body.addArrangedSubview(button(MobileStrings.text(signedOut ? "重新登录" : "编辑登录配置")) { [weak self, weak page] in page?.dismiss(animated: true) { self?.addCloud(profile) } })
        if !signedOut {
            body.addArrangedSubview(button(MobileStrings.text("退出云账号")) { [weak self, weak page] in page?.dismiss(animated: true) { self?.confirmCloud(profile, remove: false) } })
        }
        body.addArrangedSubview(button(MobileStrings.text("删除云服务配置")) { [weak self, weak page] in page?.dismiss(animated: true) { self?.confirmCloud(profile, remove: true) } })
        body.addArrangedSubview(button(MobileStrings.text("返回云电脑列表")) { [weak self, weak page] in page?.dismiss(animated: true) { self?.cloudDirectory() } })
    }
    private func confirmCloud(_ profile: [String: Any], remove: Bool) {
        guard let id = profile["id"] as? String else { return }
        let title = MobileStrings.text(remove ? "删除云服务配置" : "退出云账号")
        let dialog = UIAlertController(title: title,
            message: profileTitle(profile) + "\n" + MobileStrings.text(remove ? "从本机清除此配置、设备别名、配对密钥和云页面草稿。" : "退出此账号下所有电脑，保留配置和设备别名。"), preferredStyle: .alert)
        dialog.addAction(UIAlertAction(title: MobileStrings.text("取消"), style: .cancel))
        dialog.addAction(UIAlertAction(title: title, style: .destructive) { [weak self] _ in
            self?.cloudAction(["op": remove ? "remove" : "logout", "profile": id]) { value in
                guard let self else { return }
                if self.defaults.dictionary(forKey: self.lastCloudKey)?["profile"] as? String == id { self.defaults.set(["home": true], forKey: self.lastCloudKey) }
                if self.cloudConnection?.profile == id { self.retireCloud(); self.home() }
                let archives = self.cloudArchives.filter { $0.value["profile"] == id }.map(\.key)
                for address in archives {
                    self.retireInboxBaseline(address)
                    if #available(iOS 16.2, *) { LiveActivityController.shared.disconnect(address) }
                }
                OfflineArchive.queue.async { [offlineArchive = self.offlineArchive] in
                    for address in archives { if let account = try? offlineArchive.account(address: address) { try? offlineArchive.status(account, "loggedOut") } }
                }
                self.cloudLastDirectory = nil; self.cloudProfiles = value["profiles"] as? [[String: Any]] ?? []
                if value["remoteConfirmed"] as? Bool == false { self.cloudNotice = "本机配置已更新，远端退出暂未确认。" }
                self.cloudDirectory()
            }
        })
        present(dialog, animated: true)
    }
    private func refreshCloud() {
        retryCloudNotificationSources()
        guard cloudRows != nil, !cloudRefreshing else { return }
        if cloudProfiles.isEmpty { renderCloud(["profiles": []]); return }
        cloudRefreshing = true
        if let directory = cloudLastDirectory { renderCloud(directory) }
        cloudAction(["op": "devices"], failed: { [weak self] reason in
            guard let self else { return }; self.cloudRefreshing = false; self.cloudDirectoryUnavailable = true
            if let directory = self.cloudLastDirectory { self.renderCloud(directory) }
            self.cloudRows?.addArrangedSubview(self.label(reason, size: 14, secondary: true))
        }) { [weak self] value in self?.cloudRefreshing = false; self?.cloudDirectoryUnavailable = false; self?.renderCloud(value) }
    }
    private func renderCloud(_ value: [String: Any]) {
        cloudLastDirectory = value
        if let profiles = value["profiles"] as? [[String: Any]] { cloudProfiles = profiles }
        guard let rows = cloudRows else { return }
        guard cloudPage?.presentingViewController != nil else { renderHomeComputers(); return }
        rows.arrangedSubviews.forEach { $0.removeFromSuperview() }
        if cloudPage?.presentingViewController != nil {
            for profile in cloudProfiles {
                let text = profileTitle(profile) + (profile["signedOut"] as? Bool == true ? " · " + MobileStrings.text("已退出") : "")
                rows.addArrangedSubview(button(text, symbol: "person.crop.circle") { [weak self] in self?.cloudTask { [weak self] in self?.manageCloud(profile) } })
            }
        }
        if cloudProfiles.isEmpty && cloudPage?.presentingViewController != nil { rows.addArrangedSubview(label(MobileStrings.text("添加云服务后，登录并选择要连接的电脑。"), secondary: true)) }
        for row in value["devices"] as? [[String: Any]] ?? [] { if let item = cloudComputer(row) { rows.addArrangedSubview(item) } }
        for error in value["errors"] as? [String] ?? [] { rows.addArrangedSubview(label(MobileStrings.text(error), size: 14, secondary: true)) }
    }
    private func cloudComputer(_ row: [String: Any], home: Bool = false) -> UIView? {
        guard let binding = row["binding_id"] as? String, let profile = row["profile"] as? String,
              let gateway = row["gateway"] as? [String: Any], let gatewayId = gateway["id"] as? String,
              let name = row["name"] as? String else { return nil }
        let statusName = row["status"] as? String ?? ""
        let paired = cloudDevicePaired(row)
        let active = paired && statusName == "active" && row["access_allowed"] as? Bool != false
        let online = cloudRefreshing || cloudDirectoryUnavailable ? nil : gateway["online"] as? Bool
        let open: () -> Void = { [weak self] in self?.cloudTask { [weak self] in
            if active { self?.openCloud(profile, binding, name) }
            else if paired { self?.info(MobileStrings.text("连接已关闭，请在电脑端允许此设备连接。")) }
            else if online != true { self?.info(MobileStrings.text(online == false ? "这台电脑当前离线，请上线后配对" : "电脑状态未知，请刷新状态")) }
            else { self?.pairCloud(profile, gateway: gatewayId, binding: binding, name: name) }
        } }
        let title = homeTextButton(name, action: open)
        title.contentHorizontalAlignment = .leading; title.configuration?.titleLineBreakMode = .byWordWrapping
        title.configuration?.contentInsets = NSDirectionalEdgeInsets(top: 8, leading: 0, bottom: 8, trailing: 0)
        let rename = button(MobileStrings.text("重命名"), symbol: "pencil") { [weak self] in self?.cloudTask { [weak self] in self?.renameCloud(profile, gateway: gatewayId, name: name) } }
        var actions: [UIAction] = []
        if home { actions.append(
            UIAction(title: MobileStrings.text("管理云服务"), image: UIImage(systemName: "cloud.fill")) { [weak self] _ in self?.cloudTask { [weak self] in
                guard let self else { return }; if let profile = self.cloudProfiles.first(where: { $0["id"] as? String == profile }) { self.manageCloud(profile) } else { self.cloudDirectory() }
            } }) }
        actions.append(
            UIAction(title: MobileStrings.text(paired ? "重新配对" : "扫码配对"), image: UIImage(systemName: "qrcode.viewfinder")) { [weak self] _ in self?.cloudTask { [weak self] in self?.pairCloud(profile, gateway: gatewayId, binding: binding, name: name) } }
        )
        if paired { actions.append(UIAction(title: MobileStrings.text("移除这台电脑"), image: UIImage(systemName: "trash"), attributes: .destructive) { [weak self] _ in
            self?.confirmForgetCloud(profile, gateway: gatewayId, binding: binding, name: name)
        }) }
        let manage = computerManagement(name, actions: actions)
        let apps = UIStackView(); apps.axis = .horizontal; apps.spacing = 0
        let heading = computerHeading(title, apps: apps)
        let status = label("", size: 13); paintComputerState(status, online: online)
        let pairingText = active ? "已允许连接" : paired ? "已配对 · 连接已关闭" : statusName == "pending" ? "等待配对确认" : statusName == "revoked" ? "配对已撤销" : "需要扫码配对"
        let pairing = homeDetailLabel(MobileStrings.text(pairingText))
        let state = UIStackView(arrangedSubviews: [status, pairing]); state.axis = .horizontal; state.spacing = 10; state.alignment = .firstBaseline
        let source = cloudProfiles.first { $0["id"] as? String == profile }.map(profileTitle) ?? row["source"] as? String ?? ""
        let item = card([heading, state, homeDetailLabel(source), computerActions([rename, manage])], open: open)
        item.accessibilityIdentifier = "computer:" + cloudComputerKey(row)
        if let address = row["archiveOrigin"] as? String, CloudConnection.isArchiveOrigin(address) {
            let route = ["profile": profile, "binding": binding, "name": name]
            if cloudArchives[address] != route {
                var archives = cloudArchives; archives[address] = route; defaults.set(archives, forKey: "cloud-archives-v1")
            }
            computerNotifications[address] = apps; updateComputerNotifications(computerSnapshots[address], address: address)
        }
        return item
    }
    private func confirmForgetCloud(_ profile: String, gateway: String, binding: String, name: String) {
        let dialog = UIAlertController(title: MobileStrings.text("移除这台电脑？"),
            message: name + "\n\n" + MobileStrings.text("仅移除此手机上的配对和电脑条目，保留缓存与草稿。云账号和电脑端不受影响。"), preferredStyle: .alert)
        dialog.addAction(UIAlertAction(title: MobileStrings.text("取消"), style: .cancel))
        dialog.addAction(UIAlertAction(title: MobileStrings.text("移除"), style: .destructive) { [weak self] _ in
            self?.cloudAction(["op": "forgetBinding", "profile": profile, "gateway": gateway, "binding": binding], failed: { [weak self] message in
                guard let self else { return }
                let error = UIAlertController(title: nil, message: MobileStrings.text(message), preferredStyle: .alert)
                error.addAction(UIAlertAction(title: MobileStrings.text("好"), style: .default))
                (self.cloudPage?.presentingViewController != nil ? self.cloudPage?.topViewController : self)?.present(error, animated: true)
            }) { [weak self] value in
                guard let self else { return }
                if let route = self.defaults.dictionary(forKey: self.lastCloudKey), route["profile"] as? String == profile, route["binding"] as? String == binding {
                    self.defaults.set(["home": true], forKey: self.lastCloudKey)
                }
                if let address = value["archiveOrigin"] as? String, CloudConnection.isArchiveOrigin(address) {
                    if #available(iOS 16.2, *) { LiveActivityController.shared.disconnect(address) }
                    self.retireInboxBaseline(address)
                    var archives = self.cloudArchives; archives.removeValue(forKey: address); self.defaults.set(archives, forKey: "cloud-archives-v1")
                    self.defaults.removeObject(forKey: "last-opened:" + address); self.defaults.removeObject(forKey: "recent-connected:" + address)
                    self.cloudNotificationConnections.removeValue(forKey: address); self.computerSnapshots.removeValue(forKey: address)
                    self.pollTasks.removeValue(forKey: address)?.cancel()
                    OfflineArchive.queue.async { [offlineArchive = self.offlineArchive] in
                        if let account = try? offlineArchive.account(address: address) { try? offlineArchive.status(account, "loggedOut") }
                    }
                }
                if var directory = self.cloudLastDirectory, let devices = directory["devices"] as? [[String: Any]] {
                    directory["devices"] = devices.map { row in
                        var row = row
                        if row["profile"] as? String == profile && row["binding_id"] as? String == binding { row.removeValue(forKey: "archiveOrigin") }
                        return row
                    }
                    self.renderCloud(directory)
                }
                if self.cloudConnection?.profile == profile && self.cloudConnection?.binding == binding { self.retireCloud(); self.home() }
                self.retryCloudNotificationSources()
            }
        })
        (cloudPage?.presentingViewController != nil ? cloudPage?.topViewController : self)?.present(dialog, animated: true)
    }
    private func cloudTask(_ action: @escaping () -> Void) {
        if let cloudPage, cloudPage.presentingViewController != nil { cloudPage.dismiss(animated: true) { [weak self] in self?.cloudDirectoryClosed(); action() } } else { action() }
    }
    private func cloudDirectoryClosed() { cloudPage = nil; cloudRows = cloudHomeRows; if let directory = cloudLastDirectory { renderCloud(directory) } }
    private func renameCloud(_ profile: String, gateway: String, name: String) {
        let alert = UIAlertController(title: MobileStrings.text("重命名"), message: nil, preferredStyle: .alert)
        alert.addTextField { $0.text = name }
        alert.addAction(UIAlertAction(title: MobileStrings.text("取消"), style: .cancel))
        alert.addAction(UIAlertAction(title: MobileStrings.text("保存"), style: .default) { [weak self, weak alert] _ in
            guard let self else { return }
            self.cloudAction(["op": "rename", "profile": profile, "gateway": gateway, "name": alert?.textFields?.first?.text ?? ""]) { value in
                guard var directory = self.cloudLastDirectory, var devices = directory["devices"] as? [[String: Any]], let name = value["name"] as? String else { return }
                for index in devices.indices where devices[index]["profile"] as? String == profile && (devices[index]["gateway"] as? [String: Any])?["id"] as? String == gateway { devices[index]["name"] = name }
                directory["devices"] = devices; self.renderCloud(directory)
            }
        })
        present(alert, animated: true)
    }
    private func pairCloud(_ profile: String, gateway: String, binding: String, name: String) {
        var request: [String: Any] = ["op": "requestPairing", "profile": profile, "gateway": gateway]
        if !binding.isEmpty { request["replacesBinding"] = binding }
        guard presentedViewController == nil else { return }
        let progress = UIAlertController(title: MobileStrings.text("正在请求配对"), message: name, preferredStyle: .alert)
        progress.addAction(UIAlertAction(title: MobileStrings.text("取消"), style: .cancel))
        present(progress, animated: true) { [weak self, weak progress] in
            guard let self, let progress, self.presentedViewController === progress else { return }
            func finish(_ pending: String?, _ reason: String) {
                guard self.presentedViewController === progress, !progress.isBeingDismissed else { return }
                progress.dismiss(animated: true) {
                    if let pending, !pending.isEmpty {
                        self.pairCloudCode(profile, binding: pending, name: name)
                    } else {
                        let error = UIAlertController(title: name, message: reason, preferredStyle: .alert)
                        error.addAction(UIAlertAction(title: MobileStrings.text("取消"), style: .cancel))
                        error.addAction(UIAlertAction(title: MobileStrings.text("重试"), style: .default) { [weak self] _ in
                            self?.pairCloud(profile, gateway: gateway, binding: binding, name: name)
                        })
                        self.present(error, animated: true)
                    }
                }
            }
            self.cloudAction(request, failed: { finish(nil, $0) }) { value in
                finish(value["binding"] as? String, MobileStrings.text("配对请求未完成"))
            }
        }
    }
    private func pairCloudCode(_ profile: String, binding: String, name: String) {
        let choice = UIAlertController(title: MobileStrings.text("扫码配对"), message: MobileStrings.text("在电脑云服务页面生成配对二维码。"), preferredStyle: .alert)
        func pair(_ code: String) {
            self.cloudAction(["op": "pair", "profile": profile, "binding": binding, "code": code]) { value in
                self.cloudLastDirectory = nil
                if value["status"] as? String == "pending" { self.cloudNotice = "配对已提交，请刷新云电脑状态。" }
                self.cloudDirectory()
            }
        }
        choice.addAction(UIAlertAction(title: MobileStrings.text("扫码配对"), style: .default) { [weak self] _ in self?.scan(result: pair) })
        choice.addAction(UIAlertAction(title: MobileStrings.text("粘贴配对码"), style: .default) { [weak self] _ in
            let input = UIAlertController(title: name, message: MobileStrings.text("粘贴电脑上的完整配对码"), preferredStyle: .alert)
            input.addTextField { $0.placeholder = MobileStrings.text("配对码"); $0.autocorrectionType = .no; $0.autocapitalizationType = .none }
            input.addAction(UIAlertAction(title: MobileStrings.text("取消"), style: .cancel))
            input.addAction(UIAlertAction(title: MobileStrings.text("配对"), style: .default) { [weak input] _ in if let code = input?.textFields?.first?.text { pair(code) } })
            self?.present(input, animated: true)
        })
        choice.addAction(UIAlertAction(title: MobileStrings.text("取消"), style: .cancel)); present(choice, animated: true)
    }
    private func openCloud(_ profile: String, _ binding: String, _ name: String, thread: String? = nil, host: String = "local", provider: String? = nil, userInitiated: Bool = true, offlineFragment: String? = nil) {
        guard !cloudOpening else { return }
        if let connection = cloudConnection, connection.profile == profile, connection.binding == binding,
           let web, connectionError == nil, web.url.map({ GatewayURL.same($0, connection.origin) && GatewayURL.apiPath($0, connection.origin) == "/" }) == true {
            do {
                let target = try connection.target(thread: thread, host: host, provider: provider)
                let fragment = thread == nil ? "" : URLComponents(url: try GatewayURL.chat(connection.origin, thread: thread!, host: host), resolvingAgainstBaseURL: false)!.percentEncodedFragment!
                let fields = [target.query ?? "", fragment]
                let json = String(decoding: try JSONSerialization.data(withJSONObject: fields), as: UTF8.self)
                web.evaluateJavaScript("(()=>{const [query,fragment]=" + json + ";if(location.search.slice(1)!==query)location.href='/?'+query+(fragment?'#'+fragment:'');else location.hash=fragment;})()")
                return
            } catch { info(error.localizedDescription); return }
        }
        retireCloud(); cloudRevision += 1; cloudRefreshing = false; cloudOpening = true; cloudRows = nil
        clear(); navigation(home: false)
        subtitle.isHidden = true
        let container = UIView(), panel = column()
        panel.addArrangedSubview(label(MobileStrings.text("正在连接 · ") + name, size: 20, weight: .semibold))
        entryProgress = container; page.addArrangedSubview(container); container.addSubview(panel); panel.translatesAutoresizingMaskIntoConstraints = false
        NSLayoutConstraint.activate([panel.centerYAnchor.constraint(equalTo: container.centerYAnchor),
            panel.leadingAnchor.constraint(equalTo: container.leadingAnchor, constant: 24), panel.trailingAnchor.constraint(equalTo: container.trailingAnchor, constant: -24)])
        panel.addArrangedSubview(button(MobileStrings.text("取消")) { [weak self] in self?.home() })
        cloudAction(["op": "open", "profile": profile, "binding": binding], failed: { [weak self] reason in
            self?.home(); self?.info(reason)
        }) { [weak self] value in
            guard let self else { return }
            guard let connection = CloudConnection(value: value, profile: profile, binding: binding, name: name) else {
                self.home(); self.info(MobileStrings.text("需要扫码配对")); return
            }
            self.cloudOpening = false
            self.defaults.set(["profile": profile, "binding": binding, "name": connection.name], forKey: self.lastCloudKey)
            var archives = self.cloudArchives
            archives[connection.archiveOrigin] = ["profile": profile, "binding": binding, "name": connection.name]
            self.defaults.set(archives, forKey: "cloud-archives-v1")
            do {
                try self.enterCloud(connection, thread: thread, host: host, provider: provider)
                self.cloudPendingFragment = offlineFragment
                if userInitiated { self.pendingRecentConnection = connection.archiveOrigin }
            } catch { self.home(); self.info(error.localizedDescription) }
        }
    }
    private func enterCloud(_ connection: CloudConnection, thread: String?, host: String, provider: String?) throws {
        let target = try connection.target(thread: thread, host: host, provider: provider)
        self.connect(target, address: connection.archiveOrigin, cloud: connection)
        cloudEntrySelection = (thread, host, provider)
    }
    private func retryCloudEntry(_ cloud: CloudConnection) {
        // Recreate the loopback grant. Retain the destination, never the failed listener URL.
        openCloud(cloud.profile, cloud.binding, cloud.name, thread: cloudEntrySelection?.thread,
                  host: cloudEntrySelection?.host ?? "local", provider: cloudEntrySelection?.provider,
                  offlineFragment: cloudPendingFragment)
    }
    private var web: WKWebView?
    private var nativeMainNavigation: (web: WKWebView, generation: Int, url: String, navigationType: WKNavigationType)?
    private var origin = ""
    private let offlineArchive = OfflineArchive()
    private var offlineDocument = 0
    private var offlineWiFi = false
    private var cloudNetworkRecovery: DispatchWorkItem?
    private var transferPath: CloudNetworkPath?
    private var networkEpoch = UUID().uuidString
    private var offlineBinding: (document: Int, cookie: String, legacyLogin: String, account: OfflineArchive.Account)?
    private var offlineAuthorization: (account: Int64, context: LAContext)?
    private var pendingOfflineReader: (() -> Void)?
    private weak var offlineReader: WKWebView?
    private var readerAccount: OfflineArchive.Account?
    private var readerAddress: String?
    private var readerAuthenticated = false
    private var readerSawUnavailable = false
    private var readerReconnecting = false
    private var webNetworkHint: Bool?
    private var removingOfflineRoutes = Set<String>()
    private var offlineForeground: Bool { UIApplication.shared.applicationState == .active }
    private var offlinePrefetch: Bool { offlineForeground && offlineWiFi && webNetworkHint != false }
    private var allowHistoryTransfer: Bool { offlineWiFi && webNetworkHint != false }
    private var historyTransferActive = false
    private static let transferCommands: Set<String> = [
        "transferStats", "transferTaskLoad", "transferTaskSave", "transferCached", "transferChunkHas",
        "transferChunkGet", "transferChunkPut", "transferChunkFetch", "transferRecordCommit",
        "transferAttachmentCommit", "transferSessionComplete", "transferAttachment", "transferAttachmentOpen"
    ]
    private func resetOfflineDocument() {
        voiceLibrary?.cancel()
        voiceLibrary = nil
        lastVoiceTouch = nil
        offlineDocument += 1
        offlineBinding = nil
    }
    private func pushOfflineState(foreground: Bool? = nil) {
        guard let web, connectionError == nil, let url = web.url, GatewayURL.same(url, documentAddress) else { return }
        let visible = foreground ?? offlineForeground
        var state: [String: Any] = ["foreground": visible, "allowPrefetch": visible && offlineWiFi && webNetworkHint != false,
                                    "allowTransfer": allowHistoryTransfer, "networkEpoch": networkEpoch]
        if let webNetworkHint { state["networkAvailable"] = webNetworkHint }
        sendOffline(web, ["state": state])
    }
    private func notifyWebNetwork(_ online: Bool, repeatHint: Bool = false) {
        guard repeatHint || webNetworkHint != online else { return }
        webNetworkHint = online
        guard let web, pageReady, web.url.map({ GatewayURL.same($0, documentAddress) }) == true else { return }
        pushOfflineState()
    }
    private func sendOffline(_ web: WKWebView, _ response: [String: Any]) {
        guard let data = try? JSONSerialization.data(withJSONObject: response), let json = String(data: data, encoding: .utf8) else { return }
        web.evaluateJavaScript("window.CodexBridgeNativeOffline?.receive('" + clipboardToken + "'," + json + ")")
    }
    private func rejectedOfflineStatus(_ auth: [String: Any]) -> String {
        let status = auth["authStatus"] as? String ?? ""
        return ["expired", "revoked", "unknownRejected"].contains(status) ? status : "unknownRejected"
    }
    private func markOfflineStatus(_ address: String, _ status: String) {
        let address = cloudArchive(address)
        if address == cloudArchive(documentAddress) { offlineBinding = nil }
        OfflineArchive.queue.async { [weak self, offlineArchive] in
            guard let account = try? offlineArchive.account(address: address) else { return }
            try? offlineArchive.status(account, status)
            if status == "revoked" || status == "unknownRejected" {
                DispatchQueue.main.async { self?.closeOfflineReader(account.id) }
            }
        }
    }
    private func cancelOfflineAuthorization() {
        offlineAuthorization?.context.invalidate()
        offlineAuthorization = nil
        pendingOfflineReader = nil
    }
    private func resumeOfflineReader() {
        guard offlineForeground, let pendingOfflineReader else { return }
        self.pendingOfflineReader = nil
        pendingOfflineReader()
    }
    override func didReceiveMemoryWarning() {
        super.didReceiveMemoryWarning()
        replyReader.trim()
    }
    @objc private func offlineBackground() {
        replyReader.trim()
        cancelOfflineAuthorization()
        if readerAuthenticated, let id = readerAccount?.id { closeOfflineReader(id) }
    }
    private func closeOfflineReader(_ id: Int64) {
        if offlineAuthorization?.account == id { cancelOfflineAuthorization() }
        guard readerAccount?.id == id else { return }
        offlineReader?.isHidden = true
        if offlineForeground { home() }
        else {
            dropOfflineReader()
            pendingOfflineReader = { [weak self] in self?.home() }
        }
    }
    private func offlineCommand(_ event: [String: Any], id: String, web: WKWebView) {
        let document = offlineDocument, address = cloudArchive(documentAddress), sourceAddress = documentAddress, name = computerName(origin)
        let type = event["type"] as? String ?? "", status = event["status"] as? String ?? ""
        let sourceGateway = event["gatewayId"] as? String ?? "", identity = event["identity"] as? String ?? ""
        let gateway = sourceGateway.isEmpty ? "" : offlineGateway(sourceGateway, address: address)
        func current() -> Bool {
            self.web === web && document == self.offlineDocument && self.connectionError == nil &&
            self.offlineForeground && !self.removingOfflineRoutes.contains(address) && web.url.map { GatewayURL.same($0, sourceAddress) && GatewayURL.apiPath($0, sourceAddress) == "/" } == true
        }
        func respond(_ value: [String: Any]?) {
            guard current() else { return }
            self.sendOffline(web, ["id": id, "ok": value != nil, "value": value as Any? ?? NSNull()])
        }
        func finish(_ account: OfflineArchive.Account, legacyLogin: String, cookie: HTTPCookie?) {
            var legacyScope = ""
            if !legacyLogin.isEmpty, let scope = event["legacyScope"] as? String, scope.utf8.count <= 8192,
               let legacy = try? JSONSerialization.jsonObject(with: Data(scope.utf8)) as? [String],
               let session = event["sessionId"] as? String,
               let parts = try? JSONSerialization.jsonObject(with: Data(session.utf8)) as? [String],
               parts.count == 3, legacy.first == legacyLogin, legacy.last == parts.last {
                let codex = parts[0] == "codex" || parts[0] == "wsl"
                if codex ? legacy.count == 3 && legacy[1] == parts[1] : legacy.count == 4 && legacy[2] == parts[0] {
                    legacyScope = scope
                }
            }
            let authorizedLegacyScope = legacyScope
            guard current() else { return }
            let prefetch = self.offlinePrefetch
            let allowedNetwork = self.allowHistoryTransfer
            let networkAvailable = self.webNetworkHint
            let networkEpoch = self.networkEpoch
            let archive = self.offlineArchive
            OfflineArchive.queue.async {
                do {
                    guard let entry = try archive.account(id: account.id), entry.status == "valid" else { DispatchQueue.main.async { respond(nil) }; return }
                    if OfflineArchive.composerActions.contains(type) {
                        let result = try archive.composer(entry, action: type, input: event)
                        DispatchQueue.main.async { respond(result) }
                        return
                    }
                    if Self.transferCommands.contains(type) {
                        if type == "transferChunkFetch" {
                            if let reason = try archive.transferAdmission(entry, event) {
                                DispatchQueue.main.async { respond(["saved": false, "reason": reason]) }
                            } else if try archive.freeBytes() < 2_097_152 {
                                DispatchQueue.main.async { respond(["saved": false, "reason": "space"]) }
                            } else {
                                DispatchQueue.main.async {
                                    guard current(), let cookie else { respond(nil); return }
                                    self.fetchHistoryChunk(event, address: address, cookie: cookie, account: entry, respond: respond)
                                }
                            }
                        } else if type == "transferAttachmentOpen" {
                            let file = try archive.exportTransferAttachment(entry, event, name: Self.offlineAttachmentName(event))
                            DispatchQueue.main.async {
                                respond(["opened": file.map { self.openOfflineAttachment($0, current: current) } ?? false])
                            }
                        } else {
                            let result = try Self.historyTransferResult(archive, entry, type, event,
                                allowedNetwork: allowedNetwork, networkAvailable: networkAvailable, networkEpoch: networkEpoch)
                            DispatchQueue.main.async { respond(result) }
                        }
                        return
                    }
                    archive.scheduleMigration(entry, session: event["sessionId"] as? String)
                    if (type == "auth" || type == "appearance"), let appearance = event["appearance"] as? [String: Any] {
                        try archive.saveAppearance(entry, appearance)
                    }
                    if type == "appearance" { DispatchQueue.main.async { respond(["saved": true]) }; return }
                    if type == "catalog" {
                        try archive.catalog(entry, event: event)
                        DispatchQueue.main.async { respond(["saved": true]) }
                        return
                    }
                    let retained: [String:Int64]
                    if type == "merge" {
                        let source = event["source"] as? String
                        guard source == "manual" || source == "live" || (source == "prefetch" && prefetch) else { DispatchQueue.main.async { respond(nil) }; return }
                        retained = try archive.merge(entry, event: event, manual: source == "manual", legacyScope: authorizedLegacyScope)
                    } else { retained = [:] }
                    if type == "list" || type == "session" {
                        let payload = try self.offlinePayload(archive, account: entry, action: type, input: event)
                        DispatchQueue.main.async { respond(payload) }
                        return
                    }
                    if type == "read" {
                        if event["page"] as? Bool == true, let session = event["sessionId"] as? String {
                            let page = try archive.recordPage(entry, session: session, event: event)
                            DispatchQueue.main.async { respond(["page": page as Any? ?? NSNull()]) }
                            return
                        }
                        if event["body"] != nil {
                            let part = try archive.body(entry, event: event)
                            DispatchQueue.main.async { respond(["body": part as Any? ?? NSNull()]) }
                            return
                        }
                        let turns = try archive.seed(entry, event: event)
                        DispatchQueue.main.async { respond(["turns": turns]) }
                        return
                    }
                    let session = event["sessionId"] as? String ?? ""
                    let tombstones = try archive.tombstones(entry, session: session)
                    let hasCache = session.isEmpty ? nil : try archive.hasCachedSession(entry, session: session)
                    DispatchQueue.main.async {
                        var state: [String: Any] = ["recordPages": 1, "sessionCatalog": 1, "filePatches": 1, "foreground": self.offlineForeground, "allowPrefetch": self.offlinePrefetch,
                                                    "allowTransfer": self.allowHistoryTransfer, "networkEpoch": self.networkEpoch,
                                                    "clearRevision": entry.clearRevision, "tombstones": tombstones]
                        if let hasCache { state["hasCachedSession"] = hasCache }
                        if !retained.isEmpty { state["retained"] = retained }
                        if let network = self.webNetworkHint { state["networkAvailable"] = network }
                        respond(state)
                    }
                } catch { DispatchQueue.main.async { respond(nil) } }
            }
        }
        if type == "ready", current(), cloudConnection?.origin == sourceAddress {
            pushOfflineState()
            respond([:])
            return
        }
        if type == "preview" {
            let action = event["action"] as? String ?? ""
            guard current(), ["list", "session", "transferAttachment"].contains(action),
                  let cloud = cloudConnection, cloud.archiveOrigin == address, cloud.origin == sourceAddress,
                  (1...256).contains(gateway.utf8.count), (1...256).contains(identity.utf8.count) else { respond(nil); return }
            // No network auth and no offlineBinding: this grants cached reads only.
            OfflineArchive.queue.async {
                do {
                    guard let account = try self.offlineArchive.previewAccount(address: address, gateway: gateway, identity: identity) else {
                        DispatchQueue.main.async { respond(nil) }; return
                    }
                    var payload: [String: Any]?
                    if action == "list", event["snapshotOnly"] as? Bool == true {
                        // The scoped list is already in the cloud host. Do not enumerate history for its first paint.
                        payload = ["sessions": [] as [Any], "composerWritable": false]
                    } else if action == "transferAttachment" {
                        payload = try Self.historyTransferResult(self.offlineArchive, account, action, event,
                            allowedNetwork: false, networkAvailable: false, networkEpoch: "")
                    } else {
                        payload = try self.offlinePayload(self.offlineArchive, account: account, action: action, input: event)
                        if action == "list" { payload?["composerWritable"] = false }
                    }
                    let result = payload
                    DispatchQueue.main.async {
                        guard self.cloudConnection?.authority == cloud.authority else { return }
                        respond(result)
                    }
                } catch { DispatchQueue.main.async { respond(nil) } }
            }
            return
        }
        if type == "auth", status != "valid" {
            guard ["expired", "loggedOut", "revoked", "unknownRejected"].contains(status) else { respond(nil); return }
            offlineBinding = nil
            let archive = offlineArchive
            OfflineArchive.queue.async {
                if let account = try? archive.account(address: address), account.matches(gateway, identity) || (gateway.isEmpty && identity.isEmpty) {
                    try? archive.status(account, status)
                    if status == "revoked" || status == "unknownRejected" {
                        DispatchQueue.main.async { self.closeOfflineReader(account.id) }
                    }
                }
                DispatchQueue.main.async { respond(["foreground": self.offlineForeground, "allowPrefetch": false]) }
            }
            return
        }
        guard Self.transferCommands.contains(type) || OfflineArchive.composerActions.contains(type) || ["state", "auth", "merge", "catalog", "read", "list", "session", "appearance"].contains(type), (1...256).contains(gateway.utf8.count), (1...256).contains(identity.utf8.count) else { respond(nil); return }
        binding(address) { cookie in
            guard current() else { respond(nil); return }
            if type != "auth", let binding = self.offlineBinding, document == binding.document, cookie?.value == binding.cookie,
               binding.account.matches(gateway, identity) {
                finish(binding.account, legacyLogin: binding.legacyLogin, cookie: cookie)
                return
            }
            if type == "list" || type == "session" { respond(nil); return }
            self.fetch(address: address, route: "/api/auth") { result in
                guard current(), case .success(let auth) = result else { respond(nil); return }
                guard auth["authenticated"] as? Bool == true else {
                    self.markOfflineStatus(address, self.rejectedOfflineStatus(auth))
                    respond(nil); return
                }
                guard let scope = auth["sessionSync"] as? [String: Any], scope["version"] as? Int == 1,
                      scope["gatewayId"] as? String == sourceGateway, scope["identity"] as? String == identity else { respond(nil); return }
                self.binding(address) { after in
                    guard current(), let after, cookie == nil || after.value == cookie?.value else { respond(nil); return }
                    let activeAddress = self.origin
                    OfflineArchive.queue.async {
                        do {
                            let account = try self.offlineArchive.bind(address: address, name: name, gateway: gateway, identity: identity, activeAddress: activeAddress)
                            DispatchQueue.main.async {
                                guard current() else { return }
                                let legacyLogin = auth["listCacheIdentity"] as? String ?? ""
                                self.offlineBinding = (document, after.value, legacyLogin, account)
                                finish(account, legacyLogin: legacyLogin, cookie: after)
                            }
                        } catch { DispatchQueue.main.async { respond(nil) } }
                    }
                }
            }
        }
    }

    private var channelCatalogTimer:Timer?
    private var channelMonitor: NWPathMonitor?
    private var channelTicket = 0
    private var channelCookieOwners=[String:UUID]()
    private var channelSignature = ""
    private var channelWiFi = false
    private static func historyTransferResult(_ archive: OfflineArchive, _ account: OfflineArchive.Account,
                                               _ type: String, _ event: [String: Any],
                                               allowedNetwork: Bool, networkAvailable: Bool?, networkEpoch: String) throws -> [String: Any] {
        switch type {
        case "transferStats":
            return ["recordBatch": 1, "freeBytes": try archive.freeBytes(), "clearRevision": account.clearRevision,
                    "allowTransfer": allowedNetwork, "networkAvailable": networkAvailable ?? false, "networkEpoch": networkEpoch]
        case "transferTaskLoad": return try archive.transferTask(account)
        case "transferTaskSave": return try archive.saveTransferTask(account, event)
        case "transferCached": return try archive.transferCached(account, event)
        case "transferChunkHas":
            return ["present": try archive.transferChunkHas(account, version: OfflineArchive.transferVersion(event),
                                                            index: OfflineArchive.transferIndex(event))]
        case "transferChunkGet":
            let data = try archive.transferChunk(account, version: OfflineArchive.transferVersion(event), index: OfflineArchive.transferIndex(event))
            return ["data": data?.base64EncodedString() as Any? ?? NSNull()]
        case "transferChunkPut":
            guard let encoded = event["data"] as? String, encoded.utf8.count <= 700_000,
                  let data = Data(base64Encoded: encoded), let hash = event["sha256"] as? String
            else { throw OfflineArchive.Failure.invalidContent }
            return try archive.putTransferChunk(account, event, data: data, hash: hash)
        case "transferRecordCommit": return try archive.commitTransfer(account, event, attachment: false)
        case "transferAttachmentCommit": return try archive.commitTransfer(account, event, attachment: true)
        case "transferSessionComplete": return try archive.completeTransferSession(account, event)
        case "transferAttachment": return try archive.transferAttachment(account, event) ?? [:]
        default: throw OfflineArchive.Failure.invalidContent
        }
    }

    private func fetchHistoryChunk(_ event: [String: Any], address: String, cookie: HTTPCookie,
                                   account: OfflineArchive.Account, respond: @escaping ([String: Any]?) -> Void) {
        func reject(_ reason: String) { respond(["saved": false, "reason": reason]) }
        guard !historyTransferActive else { reject("busy"); return }
        let sameOverride = event["allowMetered"] as? Bool == true && event["networkEpoch"] as? String == networkEpoch
        guard webNetworkHint != false, allowHistoryTransfer || sameOverride else {
            reject("network"); return
        }
        guard let route = event["url"] as? String, route.utf8.count <= 512,
              let components = URLComponents(string: route), components.scheme == nil, components.host == nil, components.fragment == nil,
              components.percentEncodedPath == "/api/history-transfer/content",
              let fields = components.queryItems, fields.count == 4,
              Set(fields.map(\.name)) == Set(["id", "item", "offset", "length"]),
              fields.first(where: { $0.name == "id" })?.value?.range(of: "^[a-f0-9]{32}$", options: .regularExpression) != nil,
              fields.first(where: { $0.name == "item" })?.value?.range(of: "^[a-f0-9]{64}$", options: .regularExpression) != nil,
              let index = try? OfflineArchive.transferIndex(event),
              let version = try? OfflineArchive.transferVersion(event),
              let total = event["bytes"] as? Int64, let offset = event["offset"] as? Int64,
              offset >= 0, offset < total, offset == index * Int64(OfflineArchive.transferChunkBytes),
              fields.first(where: { $0.name == "offset" })?.value == String(offset),
              let length = fields.first(where: { $0.name == "length" })?.value.flatMap(Int64.init),
              length == min(Int64(OfflineArchive.transferChunkBytes), total - offset) || length == Int64(OfflineArchive.transferChunkBytes),
              let url = URL(string: networkAddress(address) + route), GatewayURL.same(url, networkAddress(address)) else { reject("integrity"); return }
        let cloudHeaders = cloudConnection?.archiveOrigin == address ? cloudConnection?.headers(for: url) : nil
        historyTransferActive = true
        let expected = Int(min(Int64(OfflineArchive.transferChunkBytes), total - offset))
        let range = "bytes \(offset)-\(offset + Int64(expected) - 1)/\(total)"
        let archive = offlineArchive
        var background = UIBackgroundTaskIdentifier.invalid
        var requestTask: Task<Void, Never>?
        func finishBackground() {
            if background != .invalid {
                UIApplication.shared.endBackgroundTask(background)
                background = .invalid
            }
        }
        background = UIApplication.shared.beginBackgroundTask(withName: "Finish history chunk") {
            requestTask?.cancel()
            finishBackground()
        }
        requestTask = Task {
            defer { self.historyTransferActive = false; finishBackground() }
            let config = DirectGatewayProtocol.configuration
            config.httpShouldSetCookies = false
            config.httpCookieStorage = nil
            config.urlCredentialStorage = nil
            config.urlCache = nil
            config.timeoutIntervalForRequest = 20
            config.timeoutIntervalForResource = 30
            let client = URLSession(configuration: config, delegate: NoRedirect(), delegateQueue: nil)
            defer { client.invalidateAndCancel() }
            var request = URLRequest(url: url)
            if let cloudHeaders { for (field, value) in cloudHeaders { request.setValue(value, forHTTPHeaderField: field) } }
            else { request.setValue(cookie.name + "=" + cookie.value, forHTTPHeaderField: "Cookie") }
            request.setValue(GatewayURL.httpOrigin(url.absoluteString), forHTTPHeaderField: "Origin")
            request.setValue(MobileClientIdentity.userAgent, forHTTPHeaderField: "User-Agent")
            request.setValue("identity", forHTTPHeaderField: "Accept-Encoding")
            do {
                let (incoming, response) = try await client.bytes(for: request)
                guard let http = response as? HTTPURLResponse, http.url == url else { reject("network"); return }
                if http.statusCode == 401 || http.statusCode == 403 { reject("permission"); return }
                if http.statusCode == 404 || http.statusCode == 409 || http.statusCode == 410 { reject("manifest"); return }
                if (500...599).contains(http.statusCode) { reject("network"); return }
                guard http.statusCode == 206, http.value(forHTTPHeaderField: "Content-Range") == range,
                      http.value(forHTTPHeaderField: "ETag") == "\"sha256-" + version + "\"",
                      let hash = http.value(forHTTPHeaderField: "X-Chunk-SHA256"),
                      hash.range(of: "^[0-9a-f]{64}$", options: .regularExpression) != nil,
                      (event["sha256"] as? String).map({ $0 == hash }) ?? true else { reject("integrity"); return }
                var data = Data(capacity: expected)
                for try await byte in incoming {
                    guard data.count < expected else { reject("integrity"); return }
                    data.append(byte)
                }
                guard data.count == expected else { reject("integrity"); return }
                let completed = data
                let result: [String: Any]? = await withCheckedContinuation { continuation in
                    OfflineArchive.queue.async {
                        let linked = try? archive.account(address: address)
                        guard linked?.id == account.id else {
                            continuation.resume(returning: ["saved": false, "reason": "permission"])
                            return
                        }
                        continuation.resume(returning: try? archive.putTransferChunk(account, event, data: completed, hash: hash))
                    }
                }
                respond(result)
            } catch { reject("network") }
        }
    }

    private func watchChannels() {
        guard channelMonitor == nil else { return }
        channelCatalogTimer=Timer.scheduledTimer(withTimeInterval:30,repeats:true){[weak self] _ in
            guard let self,self.web != nil else{return};self.checkChannels(failure:false,reason:"tick")
        }
        let monitor = NWPathMonitor()
        channelMonitor = monitor
        var firstPath = true
        monitor.pathUpdateHandler = { [weak self, weak monitor] path in
            guard let self, let monitor, self.channelMonitor === monitor else { return }
            self.receiveNetworkPath(path, monitor: monitor, first: firstPath)
            firstPath = false
        }
        monitor.start(queue: .main)
    }
    private func receiveNetworkPath(_ path: NWPath, monitor: NWPathMonitor, first: Bool) {
        guard channelMonitor === monitor else { return }
        let network = CloudNetworkPath(path)
        let changed = transferPath != nil && transferPath != network
        if first || changed { CloudDiagnostics.record("network.path", network.available ? "available" : "unavailable") }
        if transferPath != network {
            transferPath = network
            networkEpoch = UUID().uuidString
        }
        if changed {
            cloudNetworkRecovery?.cancel()
            cloudNetworkRecovery = nil
            cancelSync()
            if network.available {
                let epoch = networkEpoch
                let recovery = DispatchWorkItem { [weak self, weak monitor] in
                    guard let self, let monitor, self.channelMonitor === monitor, self.offlineForeground,
                          self.networkEpoch == epoch else { return }
                    self.cloudNetworkRecovery = nil
                    MobileCloud.networkChanged()
                    self.retryCloudNotificationSources()
                    self.notifyWebNetwork(true, repeatHint: true)
                }
                cloudNetworkRecovery = recovery
                DispatchQueue.main.asyncAfter(deadline: .now() + 0.2, execute: recovery)
            }
        }
        let previousWiFi = offlineWiFi
        offlineWiFi = network.available && path.usesInterfaceType(.wifi) && !path.isExpensive && !path.isConstrained
        notifyWebNetwork(network.available, repeatHint: first || changed || previousWiFi != offlineWiFi)
        if first && !changed && network.available { retryCloudNotificationSources() }
        if let reader = offlineReader, readerAddress != nil {
            if !network.available { readerSawUnavailable = true }
            else if readerSawUnavailable && offlineForeground {
                readerSawUnavailable = false
                reader.evaluateJavaScript("window.OfflineChatReader?.recover()")
            }
        }
        // Rejoining Wi-Fi can reuse the same interface after its gateway
        // or reachability changed. Ignore metadata-only path callbacks.
        guard networkEpoch != channelSignature else { return }
        channelSignature = networkEpoch
        channelWiFi = network.available && (path.usesInterfaceType(.wifi) || path.usesInterfaceType(.wiredEthernet))
        if entryRecovery != nil {
            entryRecovery?.cancel(); entryRecovery = nil; channelTicket += 1
            if network.available { recoverFailedEntry() } else { offlineList(origin, automatic: true) }
        } else if web == nil { checkComputers() } else { checkChannels(failure: false, reason: network.available ? "network" : "offline") }
    }
    private func channelRecord(_ address: String) -> [String: Any]? {
        defaults.dictionary(forKey: "channels:" + address)
    }
    private var lastChannelProbe: (key: [String], time: TimeInterval)?
    private func clearChannels(_ address: String) {
        uu.remove(channelRecord(address)?["deviceId"] as? String ?? UURemote.device(cookieName(address)))
        defaults.removeObject(forKey:preferenceKey("disabled-channels",address));defaults.removeObject(forKey:preferenceKey("channel-mode",address))
        guard let id=channelRecord(address)?["deviceId"] as? String else { return }
        channelTicket += 1; lastChannelProbe=nil
        DeviceBinding.clear(GatewayChannels.vault(id));defaults.removeObject(forKey:"name:"+id)
        defaults.removeObject(forKey:"channel-anchor:"+id)
        let store=WKWebsiteDataStore.default().httpCookieStore
        for key in defaults.dictionaryRepresentation().keys where key.hasPrefix("channels:") {
            let alias=String(key.dropFirst(9))
            guard channelRecord(alias)?["deviceId"] as? String == id else { continue }
            let name=defaults.string(forKey:"cookieName:"+alias), host=URL(string:alias)?.host
            DeviceBinding.clear(alias); defaults.removeObject(forKey:key); defaults.removeObject(forKey:"connection:"+alias)
            store.getAllCookies { cookies in
                for cookie in cookies where cookie.domain == host && cookie.name == name { store.delete(cookie) }
            }
        }
    }
    private func activeChannel(_ address: String) -> String {
        guard let id = channelRecord(address)?["deviceId"] as? String else { return address }
        return saved.first { channelRecord($0)?["deviceId"] as? String == id } ?? address
    }
    private func gatewayIdentity(_ address:String)->String? {
        if let id=channelRecord(address)?["deviceId"] as? String{return id}
        guard let binding=DeviceBinding.load(address),binding.name.range(of:"^codex_mobile_session_[a-f0-9]{24}$",options:.regularExpression) != nil else{return nil}
        return String(ConnectionDiscovery.hash(binding.name).prefix(32))
    }
    private func enrollChannels(_ auth: [String: Any], address: String, cookie: HTTPCookie, ticket: Int) {
        guard auth["authenticated"] as? Bool == true,auth["trustedDevice"] as? Bool == true,var d=auth["mobileRoutes"] as? [String:Any],
              let id=d["deviceId"] as? String,id.range(of:"^[a-f0-9]{32}$",options:.regularExpression) != nil,
              GatewayChannels.endpoints(d).contains(DirectGatewayProtocol.secure(address)) else{return}
        let vault=GatewayChannels.vault(id),previous=DeviceBinding.load(vault),revision=bindingRevision
        var anchor=defaults.string(forKey:"channel-anchor:"+id) ?? address
        Task { @MainActor in
            var root=previous
            if root == nil || root?.name != cookie.name || GatewayChannels.token(root!.token,anchor:anchor,target:address) != cookie.value {
                // Reauthentication may rotate an existing route, never let a new origin claim an old identity.
                if previous != nil && DirectGatewayProtocol.secure(address) != DirectGatewayProtocol.secure(anchor) {
                    let known=defaults.dictionaryRepresentation().contains{key,value in
                        guard key.hasPrefix("channels:"),let prior=value as? [String:Any],prior["deviceId"] as? String==id else{return false}
                        return GatewayChannels.recognizes(address, in: prior)
                    }
                    guard known else{return}
                }
                guard !cookie.value.hasPrefix("cmbroute1_"),await GatewayChannels.proves(id,target:address,token:cookie.value) else{return}
                root = .init(name:cookie.name,token:cookie.value);anchor=address
            }
            let current:HTTPCookie?=await withCheckedContinuation{continuation in self.binding(address){continuation.resume(returning:$0)}}
            guard ticket==generation,revision==bindingRevision,origin==address,saved.contains(address),current?.name==cookie.name,current?.value==cookie.value,
                  DeviceBinding.load(vault)?.token==previous?.token,let root else{return}
            let replaced=root.token != previous?.token || root.name != previous?.name
            if replaced && !DeviceBinding.save(vault,root){return}
            for other in saved.filter({$0 != address})+[address] where other==address || gatewayIdentity(other)==id {
                for key in ["name:","channel-mode:","disabled-channels:"] where defaults.object(forKey:key+id)==nil {
                    if let value=defaults.object(forKey:key+other){defaults.set(value,forKey:key+id)}
                }
            }
            let recent = max(defaults.double(forKey: "recent-connected:" + id), lastComputerConnection(address))
            if recent > 0 { defaults.set(recent, forKey: "recent-connected:" + id) }
            d["anchor"]=anchor;defaults.set(anchor,forKey:"channel-anchor:"+id)
            defaults.set(d,forKey:"channels:"+address)
            defaults.set(saved.filter{$0==address || gatewayIdentity($0) != id},forKey:"origins")
            if replaced{manifestReads.removeValue(forKey:id);cancelSync()}
            if let missing = d["unbound"] as? [String], !missing.isEmpty {
                refreshRoutes(address, d, via: address, root: root)
            }
            web?.evaluateJavaScript("window.BridgeMobileChannels?.bound()",completionHandler:nil)
        }
    }
    private var routeTimes=[String:[String:Int]]()
    private var routeTraffic=[String:TimeInterval]()
    private var addressLists=[String:UIStackView]()
    private var computerTitles=[String:UIButton]()
    private var manifestReads=[String:TimeInterval]()
    private var arrivingVia:String?
    private var deferredRoute:(()->Void)?
    private func preferenceKey(_ key:String,_ address:String)->String {key+":"+((channelRecord(address)?["deviceId"] as? String) ?? address)}
    private func disabledChannels(_ address: String) -> Set<String> {
        let saved = defaults.stringArray(forKey: preferenceKey("disabled-channels",address)) ?? []
        return Set(saved.map(GatewayChannels.selectionId))
    }
    private func channelEnabled(_ address:String)->Bool {!disabledChannels(address).contains(GatewayChannels.selectionId(address))}
    private func addresses(_ address:String)->[String] {
        let disabled=disabledChannels(address)
        return catalog(address).filter{!disabled.contains(GatewayChannels.selectionId($0))}
    }
    private func manageComputer(_ address:String){
        let key=preferenceKey("disabled-channels",address), (sheet,content)=sheet(MobileStrings.text("管理这台电脑"))
        var disabled=disabledChannels(address)
        for url in catalog(address){
            let id=GatewayChannels.selectionId(url)
            content.addArrangedSubview(sourceSwitch(label(url),name:url,on:!disabled.contains(id)){enabled in
                if enabled {disabled.remove(id)}else{disabled.insert(id)}
            })
        }
        guard let controller=sheet.topViewController else{return}
        controller.navigationItem.rightBarButtonItem=UIBarButtonItem(systemItem:.cancel,primaryAction:UIAction{[weak sheet] _ in sheet?.dismiss(animated:true)})
        let remove=button(MobileStrings.text("移除此电脑")){[weak self,weak sheet] in sheet?.dismiss(animated:true){self?.confirmRemove(address)}}
        remove.configuration?.baseForegroundColor = .systemRed
        let save=button(MobileStrings.text("保存"),primary:true){[weak self,weak sheet] in
            guard let self else { return }
            self.cancelSync(); self.defaults.set(Array(disabled), forKey: key)
            if !self.channelEnabled(address) { self.retireInboxBaseline(address) }
            self.paintAddresses(address); self.checkComputers(); self.sync(); sheet?.dismiss(animated:true)
        }
        for control in [remove,save]{control.configuration?.contentInsets=NSDirectionalEdgeInsets(top:6,leading:14,bottom:6,trailing:14)}
        controller.toolbarItems=[UIBarButtonItem(customView:remove),UIBarButtonItem.flexibleSpace(),UIBarButtonItem(customView:save)];sheet.setToolbarHidden(false,animated:false)
    }
    private func catalog(_ address:String)->[String] {
        channelRecord(address).map(GatewayChannels.endpoints) ?? [address]
    }
    private func paintAddresses(_ address:String) {
        guard let list=addressLists[address] else{return}
        let id=channelRecord(address)?["deviceId"] as? String ?? "", urls=addresses(address)
        if list.arrangedSubviews.map({$0.accessibilityIdentifier ?? ""})==urls {
            for line in list.arrangedSubviews {
                guard let url=line.accessibilityIdentifier,let dot=(line as? UIStackView)?.arrangedSubviews.first as? UILabel else{continue}
                paintComputerState(dot, online: routeTimes[id]?[url].map { $0 >= 0 })
            }
            return
        }
        list.arrangedSubviews.forEach{$0.removeFromSuperview()}
        for url in urls {
            let dot=label("",size:13); paintComputerState(dot, online: routeTimes[id]?[url].map { $0 >= 0 })
            dot.setContentHuggingPriority(.required,for:.horizontal)
            let line=UIStackView(arrangedSubviews:[dot,label(url,size:13,secondary:true)]);line.accessibilityIdentifier=url;line.axis = .horizontal;line.spacing=7;list.addArrangedSubview(line)
            if id.isEmpty {computerStates[address]=dot}
        }
    }
    private var inspectionGeneration:Int?
    private func channelMenu()->String {
        guard let id=channelRecord(origin)?["deviceId"] as? String else{return "{}"}
        let rows:[[String:Any]]=addresses(origin).map{["url":$0,"ms":routeTimes[id]?[$0] ?? -1]}
        let value:[String:Any]=["localNetwork":channelWiFi,"probing":inspectionGeneration==generation,"current":origin,"rows":rows,"mode":defaults.string(forKey:preferenceKey("channel-mode",origin)) ?? "auto"]
        return (try? JSONSerialization.data(withJSONObject:value)).flatMap{String(data:$0,encoding:.utf8)} ?? "{}"
    }
    private func routeNotice(_ text:String){
        let note=label(text,size:14);note.textColor = .white;note.backgroundColor=UIColor.black.withAlphaComponent(0.83)
        note.textAlignment = .center;note.numberOfLines=2;note.layer.cornerRadius=10;note.clipsToBounds=true
        view.addSubview(note);note.translatesAutoresizingMaskIntoConstraints=false
        NSLayoutConstraint.activate([note.centerXAnchor.constraint(equalTo:view.centerXAnchor),note.widthAnchor.constraint(lessThanOrEqualTo:view.widthAnchor,multiplier:0.94),note.bottomAnchor.constraint(equalTo:view.safeAreaLayoutGuide.bottomAnchor,constant:-18),note.heightAnchor.constraint(greaterThanOrEqualToConstant:40)])
        DispatchQueue.main.asyncAfter(deadline:.now()+2.5){note.removeFromSuperview()}
    }
    private func refreshRoutes(_ address:String,_ d:[String:Any],via:String,root:DeviceBinding.Credential){
        guard let id=d["deviceId"] as? String else{return}
        let now=ProcessInfo.processInfo.systemUptime
        guard now-(manifestReads[id] ?? -90)>=90 else{return}
        manifestReads[id]=now
        Task { @MainActor in
            guard let updated=try? await GatewayChannels.refresh(d,reached:via,name:root.name,root:root.token) else{return}
            let active=activeChannel(address)
            guard saved.contains(active),channelRecord(active)?["deviceId"] as? String==id,
                  channelRecord(active)?["anchor"] as? String == d["anchor"] as? String,
                  DeviceBinding.load(GatewayChannels.vault(id))?.token==root.token else{return}
            guard !(NSDictionary(dictionary:updated).isEqual(to:channelRecord(active) ?? [:])) else{return}
            defaults.set(updated,forKey:"channels:"+active);paintAddresses(active)
            computerTitles[active]?.setTitle(computerName(active),for:.normal)
            if active==origin {web?.evaluateJavaScript("window.BridgeMobileChannels?.bound();window.dispatchEvent(new Event('bridge-channel-sample'))",completionHandler:nil)}
        }
    }
    private var channelJobs=[UUID:Task<Void,Never>]()
    private func cancelChannelJobs(){inspectionGeneration=nil;channelJobs.values.forEach{$0.cancel()};channelJobs.removeAll()}
    private func sweep(_ address:String,_ d:[String:Any],targets:[String],compare:Bool=false,current:@escaping ()->Bool,
                       sample:@escaping (String,Int?,Bool)->Void,exhausted:@escaping ()->Void,finished:@escaping ()->Void={}){
        guard let id=d["deviceId"] as? String,let root=DeviceBinding.load(GatewayChannels.vault(id)) else{exhausted();finished();return}
        let job=UUID()
        channelJobs[job]=Task { @MainActor in
            defer{channelJobs.removeValue(forKey:job);finished()}
            var any=false
            await GatewayChannels.probe(d,root:root.token,targets:targets){ url,ms in
                guard current(),DeviceBinding.load(GatewayChannels.vault(id))?.cookie==root.cookie,
                      self.channelRecord(address)?["anchor"] as? String==d["anchor"] as? String else{return}
                let result=ms ?? (self.pageReady && url==self.origin && ProcessInfo.processInfo.systemUptime-(self.routeTraffic[url] ?? -30)<30 ? self.routeTimes[id]?[url]:nil)
                self.routeTimes[id,default:[:]][url]=result ?? -1
                let first=ms != nil && !any
                if first {any=true;self.refreshRoutes(address,d,via:url,root:root)}
                let rule=(d["race"] as? [String:Any])?["select"] as? String ?? "firstVerified"
                sample(url,ms,(first || (compare && ms != nil)) && rule=="firstVerified")
            }
            if current() && !any {exhausted()}
        }
    }
    @discardableResult private func checkChannels(failure:Bool,forced:String?=nil,inspect:Bool=false,reason:String="signal")->Bool{
        guard !cloudView,channelRecord(origin) != nil,let web else{return false}
        if reason=="network" || reason=="offline" {
            channelTicket+=1;lastChannelProbe=nil;rollbackPeer()
            if reason=="offline" {return true}
        }
        if forced != nil || inspect {return raceChannels(failure:failure,forced:forced,inspect:inspect)}
        if pageReady {web.evaluateJavaScript("window.BridgeChannelLink?.check('\(reason)')",completionHandler:nil)}
        else if failure,defaults.string(forKey:preferenceKey("channel-mode",origin)) != "manual" {
            let urls=addresses(origin).filter{$0 != origin && (DirectGatewayProtocol.lan(origin) || (channelWiFi && DirectGatewayProtocol.lan($0)))}
            if !urls.isEmpty{_ = raceChannels(failure:true,allowed:urls)}
        }
        return true
    }
    private func channelCommand(_ cmd:String)->String? {
        guard let d=channelRecord(origin),let page=web else{return nil}
        let address=origin,key=preferenceKey("channel-mode",address)
        if ["mode:auto","mode:manual"].contains(cmd){channelTicket+=1;lastChannelProbe=nil;rollbackPeer();defaults.set(String(cmd.dropFirst(5)),forKey:key);return channelMenu()}
        if cmd.hasPrefix("verify:"),let id=Int(cmd.dropFirst(7)),id>0 {
            let document=offlineDocument
            func valid()->Bool {web===page && document==offlineDocument && origin==address && UIApplication.shared.applicationState == .active}
            func result(_ ms:Int?){page.evaluateJavaScript("window.BridgeChannelLink?.result(\(id),\(ms != nil),\(ms ?? -1))",completionHandler:nil)}
            sweep(address,d,targets:[address],current:valid,sample:{_,ms,_ in if let ms{result(ms)}},exhausted:{result(nil)})
            return "started"
        }
        if cmd.hasPrefix("traffic:"),let ms=Int(cmd.dropFirst(8)),(0...120000).contains(ms),let id=d["deviceId"] as? String {
            routeTraffic[address]=ProcessInfo.processInfo.systemUptime;routeTimes[id,default:[:]][address]=ms;return "ok"
        }
        if cmd=="unreachable"{channelUnavailable();return "ok"}
        let prefer=cmd.hasPrefix("prefer:"),adaptive=cmd.hasPrefix("adaptive:")
        if prefer || adaptive || cmd.hasPrefix("outage:") || cmd.hasPrefix("retry:"){
            if defaults.string(forKey:key) != "manual",cmd.utf8.count<32768,let split=cmd.firstIndex(of:":"),
               let urls=(try? JSONSerialization.jsonObject(with:Data(cmd[cmd.index(after:split)...].utf8))) as? [String] {
                let fromLAN=DirectGatewayProtocol.lan(address)
                let targets=urls.filter{$0 != address && (DirectGatewayProtocol.lan($0) ? channelWiFi : fromLAN && !prefer)}
                if !adaptive || (fromLAN && channelWiFi){
                    _ = raceChannels(failure:!prefer && !adaptive,allowed:targets,notifyFailure:cmd.hasPrefix("outage:"))
                }
            }
            return "ok"
        }
        if let peer=pendingPeer {
            if cmd=="failed:"+peer.nonce {rollbackPeer();routeNotice(MobileStrings.text("信道暂不可达"));return "ok"}
        }
        return nil
    }
    private func channelUnavailable(){routeNotice(MobileStrings.text("当前信道不可达，请手动切换连接信道"))}
    @discardableResult private func raceChannels(failure:Bool,forced:String?=nil,inspect:Bool=false,allowed:[String]?=nil,notifyFailure:Bool=false)->Bool{
        let address=origin
        guard let view=web, UIApplication.shared.applicationState == .active,let d=channelRecord(address) else{return false}
        let targets=addresses(address).filter{allowed?.contains($0) ?? true}
        guard !targets.isEmpty else{if notifyFailure{channelUnavailable()};return false}
        if let forced,!targets.contains(forced){return false}
        if inspect,inspectionGeneration==generation{return true}
        if inspect{inspectionGeneration=generation}
        let now=ProcessInfo.processInfo.systemUptime
        let key=[address,String(channelWiFi),String(offlineDocument)] + targets
        if !inspect,!notifyFailure,forced==nil,let last=lastChannelProbe,last.key==key,now-last.time<3 {return true}
        if !inspect {lastChannelProbe=(key,now);channelTicket+=1}
        let ticket=channelTicket,screen=generation,document=offlineDocument
        let compare = !failure && allowed != nil
        var chosen=false
        func current()->Bool { channelTicket==ticket && generation==screen && document==offlineDocument && web===view && saved.contains(address) && UIApplication.shared.applicationState == .active }
        sweep(address,d,targets:forced.map{[$0]} ?? targets,compare:compare,current:current,sample:{url,ms,select in
            view.evaluateJavaScript("window.dispatchEvent(new Event('bridge-channel-sample'))",completionHandler:nil)
            if compare{
                guard let encoded=try? JSONEncoder().encode(url) else{return}
                let script="window.BridgeChannelLink?.sample(\(String(decoding:encoded,as:UTF8.self)),\(ms ?? -1))"
                view.evaluateJavaScript(script){value,_ in
                    guard !chosen,select,value as? Bool==true,current(),self.channelWiFi,
                          let requested=view.url ?? self.requestedRoute else{return}
                    chosen=true
                    self.moveChannel(address,d,to:url,requested:requested,view:view,failure:false,current:current)
                }
                return
            }
            guard !inspect,select else{return}
            if url==address,self.pageReady {view.evaluateJavaScript("window.BridgeChannelLink?.check()",completionHandler:nil)}
            if url != address,let requested=view.url ?? self.requestedRoute {self.moveChannel(address,d,to:url,requested:requested,view:view,failure:failure,current:current)}
        },exhausted:{if notifyFailure{self.channelUnavailable()}else if forced != nil {self.routeNotice(MobileStrings.text("信道暂不可达"))}},finished:{
            if inspect,self.inspectionGeneration==screen {self.inspectionGeneration=nil;view.evaluateJavaScript("window.dispatchEvent(new Event('bridge-channel-sample'))",completionHandler:nil)}
        })
        return true
    }
    private func openComputer(_ address:String,_ url:URL,userInitiated:Bool=true){
        if cloudView || cloudOpening { retireCloud(); cloudOpening = false; cloudRevision += 1 }
        guard !addresses(address).isEmpty else{manageComputer(address);return}
        guard let d=channelRecord(address) else{connect(url,address:address,userInitiated:userInitiated);return}
        clear();navigation(home:false);origin=address;documentAddress=address;requestedRoute=url;subtitle.isHidden=false
        if userInitiated { pendingRecentConnection = recentComputerIdentity(address) }
        pendingEntry=(address,url,UIApplication.shared.applicationState != .active)
        let screen = generation, enabled = addresses(address)
        let manual = defaults.string(forKey: preferenceKey("channel-mode", address)) == "manual"
        let targets = manual && enabled.contains(address) ? [address] : enabled
        var progress=[String:String]()
        subtitle.isHidden=true
        let container=UIView(),panel=column(),title=label(MobileStrings.text("正在连接 · ")+computerName(address),size:20,weight:.semibold)
        let rows=column(spacing:8);panel.addArrangedSubview(title);panel.addArrangedSubview(rows)
        entryProgress=container;page.addArrangedSubview(container);container.addSubview(panel);panel.translatesAutoresizingMaskIntoConstraints=false
        NSLayoutConstraint.activate([panel.centerYAnchor.constraint(equalTo:container.centerYAnchor),panel.leadingAnchor.constraint(equalTo:container.leadingAnchor,constant:24),panel.trailingAnchor.constraint(equalTo:container.trailingAnchor,constant:-24)])
        var labels=[String:UILabel]()
        for url in targets{
            let time=label("",size:14,secondary:true);time.setContentCompressionResistancePriority(.required,for:.horizontal)
            let row=UIStackView(arrangedSubviews:[label(url,size:14),time]);row.spacing=10;row.alignment = .center;rows.addArrangedSubview(row);labels[url]=time
        }
        func render(){for url in targets{labels[url]?.text=progress[url] ?? MobileStrings.text("连接中…")}}
        func current()->Bool{generation==screen && web==nil && connectionError==nil && UIApplication.shared.applicationState == .active}
        let deadline=DispatchWorkItem{[weak self] in
            guard let self,self.generation==screen,self.web==nil,self.connectionError==nil,
                  UIApplication.shared.applicationState == .active else{return}
            self.cancelChannelJobs();self.showConnectionError(status:nil)
        }
        connectionDeadline=deadline;DispatchQueue.main.asyncAfter(deadline:.now()+10,execute:deadline)
        if targets.contains(address), url.absoluteString == address + "/" {
            let revision = bindingRevision
            watchSavedArchive(address, deadline: deadline) { [weak self] in
                guard let self else { return false }
                return self.web == nil && self.bindingRevision == revision && self.requestedRoute == url &&
                    self.channelEnabled(address) && self.entryProgress === container
            }
        }
        render()
        sweep(address,d,targets:targets,current:current,sample:{next,ms,select in
            progress[next]=ms.map{"\($0) ms"} ?? "○";render()
            guard select else{return}
            if next==address{self.connect(url,address:address)}else{self.moveChannel(address,d,to:next,requested:url,view:nil,failure:false,current:current)}
        },exhausted:{if targets.contains(address){self.connect(url,address:address)}else{self.routeNotice(MobileStrings.text("信道暂不可达"))}})
    }
    @discardableResult
    private func moveChannel(_ address:String,_ d:[String:Any],to next:String,requested:URL,view:WKWebView?,failure:Bool,current:@escaping ()->Bool)->Task<Void,Never>?{
        let document=view == nil ? address:documentAddress
        guard current(),GatewayURL.same(requested,document),let url=URL(string:next+requested.absoluteString.dropFirst(document.count)),
              let id=d["deviceId"] as? String,let anchor=d["anchor"] as? String,let root=DeviceBinding.load(GatewayChannels.vault(id)),
              let host=URL(string:next)?.host,cookieName(address)==root.name else{return nil}
        let ticket=channelTicket,revision=bindingRevision
        func rooted()->Bool {
            let live=DeviceBinding.load(GatewayChannels.vault(id)),record=channelRecord(address)
            return bindingRevision==revision && live?.cookie==root.cookie && record?["deviceId"] as? String==id &&
                record?["anchor"] as? String==anchor && (defaults.string(forKey:"channel-anchor:"+id) ?? anchor)==anchor
        }
        func valid()->Bool {current() && channelTicket==ticket && rooted() && addresses(address).contains(next)}
        return Task { @MainActor in
            let token=GatewayChannels.token(root.token,anchor:anchor,target:next),store=WKWebsiteDataStore.default().httpCookieStore
            var properties:[HTTPCookiePropertyKey:Any]=[.name:root.name,.value:token,.domain:host,.path:"/",.expires:Date().addingTimeInterval(34560000),HTTPCookiePropertyKey("HttpOnly"):"TRUE",HTTPCookiePropertyKey("SameSite"):"Strict"]
            if DirectGatewayProtocol.secure(next).hasPrefix("https://"){properties[.secure]="TRUE"}
            guard let cookie=HTTPCookie(properties:properties) else{return}
            func slot(_ value:HTTPCookie)->Bool {
                value.name==cookie.name && value.path==cookie.path &&
                    value.domain.trimmingCharacters(in:CharacterSet(charactersIn:"."))==host
            }
            func same(_ first:HTTPCookie?,_ second:HTTPCookie?)->Bool {
                first?.name==second?.name && first?.value==second?.value && first?.path==second?.path &&
                    first?.domain.trimmingCharacters(in:CharacterSet(charactersIn:"."))==second?.domain.trimmingCharacters(in:CharacterSet(charactersIn:".")) && first?.isSecure==second?.isSecure
            }
            let cookies=await store.allCookies(),source=cookies.first(where:{cookieMatches($0,address:address)})
            guard valid(),view==nil || source != nil else{return}
            let before=cookies.filter(slot),retained=DeviceBinding.load(next),owner=UUID()
            let targetKey=root.name+"\n"+host+"\n/",sourceKey=root.name+"\n"+(URL(string:address)?.host ?? "")+"\n"+GatewayURL.cookiePath(address)
            @MainActor func release(){for key in [targetKey,sourceKey] where channelCookieOwners[key]==owner{channelCookieOwners.removeValue(forKey:key)}}
            @MainActor func owned()->Bool{channelCookieOwners[targetKey]==owner && channelCookieOwners[sourceKey]==owner}
            let aliases=Set(GatewayChannels.endpoints(d)+[address,next,anchor])
            let known=Set(aliases.map{GatewayChannels.token(root.token,anchor:anchor,target:$0)} +
                aliases.compactMap{alias -> String? in
                    guard gatewayIdentity(alias)==id,let saved=DeviceBinding.load(alias),saved.name==root.name else{return nil}
                    return saved.token
                })
            if (gatewayIdentity(next) != nil && gatewayIdentity(next) != id) ||
                (retained != nil && retained?.name != root.name) || before.count>1 ||
                before.contains(where:{!known.contains($0.value)}) || source.map({!known.contains($0.value)})==true {
                if view==nil,!failure,addresses(address).contains(address) {connect(requested,address:address)}
                routeNotice(MobileStrings.text("此地址的登录绑定已变化，请重新验证"));return
            }
            // Keep the previous login and lifetime on rollback, including when
            // the source was saved before LAN connections used HTTPS.
            let rollbackCookie:HTTPCookie?
            if let previous=before.first,cookie.isSecure,!previous.isSecure {
                guard var values=previous.properties else{return}
                values[.secure]="TRUE"
                guard let protected=HTTPCookie(properties:values),protected.isSecure else{return}
                rollbackCookie=protected
            } else {rollbackCookie=before.first}
            let shared=URL(string:address)?.host==host && GatewayURL.cookiePath(address)==cookie.path
            let expectedSource=shared ? (cookieMatches(cookie,address:address) ? cookie:nil):source
            @MainActor func written(_ values:[HTTPCookie])->Bool {
                let target=values.filter(slot)
                return target.count==1 && same(target.first,cookie) &&
                    same(values.first(where:{cookieMatches($0,address:address)}),expectedSource)
            }
            @MainActor func rollback() async {
                let latest=await store.allCookies()
                await withCheckedContinuation{continuation in
                    guard rooted(),channelCookieOwners[targetKey]==owner,written(latest),DeviceBinding.load(next)?.cookie==retained?.cookie else{
                        release();continuation.resume();return
                    }
                    // Enqueue synchronously on MainActor before releasing ownership; a newer write follows it.
                    if let rollbackCookie {store.setCookie(rollbackCookie){continuation.resume()}}
                    else{store.delete(cookie){continuation.resume()}}
                    release()
                }
            }
            var dispatched=false
            await withCheckedContinuation{continuation in
                guard valid() else{continuation.resume();return}
                channelCookieOwners[targetKey]=owner;channelCookieOwners[sourceKey]=owner;dispatched=true
                store.setCookie(cookie){continuation.resume()}
            }
            guard dispatched else{return}
            let fresh=await store.allCookies()
            guard valid(),owned(),written(fresh) else{await rollback();return}
            @MainActor func commit(_ eligible:@escaping ()->Bool) async -> Bool {
                let latest=await store.allCookies()
                guard eligible(),valid(),owned(),written(latest),DeviceBinding.load(next)?.cookie==retained?.cookie,
                      DeviceBinding.save(next,.init(name:root.name,token:token)) else{await rollback();return false}
                for prefix in ["notificationsMuted:","computer-name:","cursor:","stream:"] {
                    if let value=defaults.object(forKey:prefix+address){defaults.set(value,forKey:prefix+next)}
                }
                if foregroundBaselines.contains(address){foregroundBaselines.insert(next)}
                if var sources = defaults.object(forKey: "backgroundInboxSources") as? [String], let index = sources.firstIndex(of: address) {
                    sources[index] = next
                    defaults.set(Array(Set(sources)), forKey: "backgroundInboxSources")
                }
                defaults.set(channelRecord(address) ?? d,forKey:"channels:"+next);defaults.set(root.name,forKey:"cookieName:"+next)
                defaults.set(saved.filter{$0 != address && $0 != next}+[next],forKey:"origins")
                release()
                OfflineArchive.queue.async { [offlineArchive] in try? offlineArchive.linkRoute(from: address, to: next) }
                if view==nil || !pageReady {connect(url,address:next);arrivingVia=next}
                else{origin=next;defaults.set(next,forKey:"active");routeNotice(MobileStrings.text("已切换连接信道")+" · "+next)}
                return true
            }
            if view==nil || !pageReady {_ = await commit({true});return}
            let peer=RoutePeer(next,id,commit:commit,rollback:rollback)
            rollbackPeer();pendingPeer=peer
            if let base = directBase {
                do {
                    _ = try await DirectGatewayProtocol.command(["op":"directStage","base":base,"origin":next,
                                                                  "cookie":root.name+"="+token,"nonce":peer.nonce])
                } catch { if pendingPeer === peer { rollbackPeer() }; return }
                guard valid(), pendingPeer === peer, directBase == base, view === web else {
                    if pendingPeer === peer { rollbackPeer() }
                    return
                }
            }
            view?.evaluateJavaScript("window.BridgeChannelLink?.prepare("+peer.arguments([next,peer.nonce,id])+")",completionHandler:nil)
        }
    }
    private final class RoutePeer {
        let next:String,device:String,nonce=UUID().uuidString,commit:@MainActor (@escaping ()->Bool) async -> Bool,rollback:@MainActor () async -> Void
        var document:String {next+"/mobile-channel#"+nonce}
        init(_ next:String,_ device:String,commit:@escaping @MainActor (@escaping ()->Bool) async -> Bool,rollback:@escaping @MainActor () async -> Void){self.next=next;self.device=device;self.commit=commit;self.rollback=rollback}
        func arguments(_ values:[String])->String {values.map{String(decoding:(try? JSONEncoder().encode($0)) ?? Data("null".utf8),as:UTF8.self)}.joined(separator:",")}
    }
    private func rollbackPeer(){
        guard let peer=pendingPeer else{return};pendingPeer=nil
        Task { @MainActor in await peer.rollback() }
    }
    private func commitPeer(_ peer:RoutePeer,eligible:@escaping ()->Bool,reply:@escaping (String)->Void){
        pendingPeer=nil
        var answered=false
        func answer(_ accepted:Bool){guard !answered else{return};answered=true;reply(accepted ? "accepted":"expired")}
        let deadline=DispatchWorkItem{answer(false)}
        DispatchQueue.main.asyncAfter(deadline:.now()+4,execute:deadline)
        Task { @MainActor in
            let accepted=await peer.commit{!answered && eligible()}
            deadline.cancel();answer(accepted)
        }
    }
    private var routeScript=""
    private var entryProgress:UIView?
    private var pendingEntry:(address:String,url:URL,interrupted:Bool)?
    private func hideEntryProgress(){entryProgress?.removeFromSuperview();entryProgress=nil}
    private var directBase: String?
    private var directPushDocument: Int?
    private var documentAddress="",pageReady=false
    private var pendingPeer:RoutePeer?
    private var peerViews=[WKWebView:RoutePeer]()
    func webView(_ parent:WKWebView,createWebViewWith configuration:WKWebViewConfiguration,for action:WKNavigationAction,windowFeatures:WKWindowFeatures)->WKWebView? {
        guard parent===web,action.sourceFrame.isMainFrame,let source=parent.url,GatewayURL.same(source,documentAddress),
              let peer=pendingPeer,action.request.url?.absoluteString==peer.document,!peerViews.values.contains(where:{$0===peer}) else{return nil}
        configuration.userContentController=WKUserContentController()
        let child=WKWebView(frame:CGRect(x:0,y:0,width:1,height:1),configuration:configuration)
        child.navigationDelegate=self;child.uiDelegate=self;child.isUserInteractionEnabled=false;child.accessibilityElementsHidden=true;child.alpha=0.01
        view.insertSubview(child,at:0);peerViews[child]=peer;return child
    }
    func webViewDidClose(_ child:WKWebView) {
        guard peerViews.removeValue(forKey:child) != nil else{return};child.navigationDelegate=nil;child.uiDelegate=nil;child.removeFromSuperview()
    }
    private var routeDiscovery: ConnectionDiscovery?
    private var routeAttempted = false
    private var requestedRoute: URL?
    private var connectionError: UIView?
    private var connectionDeadline: DispatchWorkItem?
    private var retryEntryWhenActive = false
    private var entryRecovery: DispatchWorkItem?
    private func recoverFailedEntry() {
        guard connectionError != nil, !pageReady, knownConnection(origin), entryRecovery == nil else { return }
        retryEntryWhenActive = true
        guard UIApplication.shared.applicationState == .active else { return }
        retryEntryWhenActive = false
        let address = origin, screen = generation
        guard !cloudView, let view = web, let d = channelRecord(address),
              let requested = requestedRoute, GatewayURL.same(requested, address),
              requested.fragment?.hasPrefix("pair=") != true, arrivingVia == nil, webNetworkHint != false,
              requested.query?.contains("login=password") != true, addresses(address).contains(address),
              defaults.string(forKey: preferenceKey("channel-mode", address)) != "manual" else {
            offlineList(address, automatic: true)
            return
        }
        let targets = addresses(address).filter {
            $0 != address && (DirectGatewayProtocol.lan($0) ? channelWiFi : DirectGatewayProtocol.lan(address))
        }
        guard !targets.isEmpty else { offlineList(address, automatic: true); return }
        channelTicket += 1
        let ticket = channelTicket, document = offlineDocument
        func current() -> Bool {
            generation == screen && web === view && ticket == channelTicket && origin == address &&
                document == offlineDocument && connectionError != nil && !pageReady && offlineReader == nil &&
                defaults.string(forKey: preferenceKey("channel-mode", address)) != "manual" &&
                UIApplication.shared.applicationState == .active
        }
        func fallback() {
            guard current() else { return }
            entryRecovery?.cancel()
            entryRecovery = nil
            channelTicket += 1
            offlineList(address, automatic: true)
        }
        // A successful challenge can still fail cookie or binding validation.
        // Bound that stage too, including a host that never calls back.
        let deadline = DispatchWorkItem { [weak self] in
            guard let self, self.generation == screen, self.channelTicket == ticket else { return }
            self.entryRecovery = nil
            self.channelTicket += 1
            self.offlineList(address, automatic: true)
        }
        entryRecovery = deadline
        DispatchQueue.main.asyncAfter(deadline: .now() + 12, execute: deadline)
        sweep(address, d, targets: targets, current: current, sample: { next, _, selected in
            guard selected, current() else { return }
            guard let move = self.moveChannel(address, d, to: next, requested: requested,
                                              view: nil, failure: true, current: current) else { fallback(); return }
            Task { @MainActor in await move.value; fallback() }
        }, exhausted: fallback)
    }
    private var pendingStorage: String?
    private lazy var uu = UURemote(defaults)
    private var uuAvailability = "checking"
    private var clipboardToken = ""
    private let replyReader = SystemReader()
    private var voiceLibrary: VoiceLibrary?
    private var lastVoiceTouch: TimeInterval?
    private var readingSession: String?

    func gestureRecognizer(_ gestureRecognizer: UIGestureRecognizer, shouldReceive touch: UITouch) -> Bool {
        if gestureRecognizer.view === web { lastVoiceTouch = ProcessInfo.processInfo.systemUptime }
        return false
    }
    private var downloadState = DownloadManager.Snapshot()
    private let downloadPanel = DownloadPanel()
    private var exportPicker: UIDocumentPickerViewController?
    private var openDocument: UIDocumentInteractionController?
    private var offlineAttachmentDocument: UIDocumentInteractionController?
    private var downloadBottom: NSLayoutConstraint?
    private lazy var downloads: DownloadManager = {
        let manager = DownloadManager()
        manager.onChange = { [weak self] state in
            guard let self else { return }; self.downloadState = state; self.downloadPanel.render(state)
            self.view.bringSubviewToFront(self.downloadPanel)
        }
        manager.authorizationHeaders = { [weak self] address, scope, target, done in
            guard let self, DownloadManager.allows(target, origin: address, scope: scope) else { done(nil); return }
            if let cloud = self.cloudConnection, address == cloud.origin {
                guard scope == address, self.connectionError == nil, let current = self.web?.url, GatewayURL.same(current, cloud.origin) else { done(nil); return }
                done(cloud.headers(for: target)); return
            }
            guard self.saved.contains(address) else { done(nil); return }
            let ticket = self.generation
            WKWebsiteDataStore.default().httpCookieStore.getAllCookies { [weak self] cookies in
                guard let self, self.generation == ticket, self.saved.contains(address) else { done(nil); return }
                let matching = cookies.filter { cookie in
                    scope == address ? self.cookieMatches(cookie, address: address) : DownloadManager.cloudCookieMatches(cookie, origin: address, scope: scope)
                }
                done(matching.isEmpty ? nil : HTTPCookie.requestHeaderFields(with: matching))
            }
        }
        return manager
    }()
    private var uploadPicker: UIDocumentPickerViewController?
    private var uploadCompletion: (([URL]?) -> Void)?
    private var uploadGeneration = 0
    private var uploadSource: (name: String, at: Date)?
    private var mediaPicker: UIViewController?
    private var uploadTicket = UUID()
    private var mediaUploadDirectory: URL?
    private var inboxStreams: [String: Task<Void, Never>] = [:]
    private var foregroundBaselines = Set<String>()
    private var polling = Set<String>()
    private var pollGeneration = 0
    private var pollTasks: [String: URLSessionDataTask] = [:]
    private var generation = 0
    private var authLossAttempted = false
    private var bindingRevision = 0
    private let defaults = UserDefaults.standard
    private lazy var appUpdates = MobileUpdateNotice(defaults: defaults, current: Bundle.main.object(forInfoDictionaryKey: "BridgeReleaseVersion") as? String ?? "2.0.0")
    private var updateNotificationPending = false
    private weak var cachedUpdateButton: UIButton?
    private weak var notificationPermissionButton: UIButton?
    private func cookieName(_ address: String) -> String { defaults.string(forKey: "cookieName:" + address) ?? "codex_mobile_session" }
    private func cookieMatches(_ cookie: HTTPCookie, address: String, discover: Bool = false) -> Bool {
        guard let target = URL(string: address), cookie.path == GatewayURL.cookiePath(address),
              cookie.domain.trimmingCharacters(in: CharacterSet(charactersIn: ".")) == target.host,
              (!cookie.isSecure || target.scheme == "https" || DirectGatewayProtocol.lan(address)),
              cookie.expiresDate == nil || cookie.expiresDate! > Date() else { return false }
        return cookie.name == cookieName(address) || (discover && cookie.name.range(of: #"^codex_mobile_session_[a-f0-9]{24}$"#, options: .regularExpression) != nil)
    }
    private let page = UIStackView()
    private let topBackground = UIView()
    private var pageStatusBarStyle: UIStatusBarStyle = .default
    override var preferredStatusBarStyle: UIStatusBarStyle { pageStatusBarStyle }
    private let subtitle = UILabel()
    private let gatewayMenu = UIButton(type: .system)
    private var gatewayMenuTop: NSLayoutConstraint?
    private var pageBottom: NSLayoutConstraint?
    private var keyboardFrame: CGRect?
    private weak var keyboardScreen: UIScreen?
    private var computerStates: [String: UILabel] = [:]
    private var computerNotifications: [String: UIStackView] = [:]
    private var computerSnapshots: [String: [String: Any]] = [:]
    private var computerProbes: [GatewayReachability] = []
    private var computerTimer: Timer?
    private var computerRevision = 0
    private let redirect = NoRedirect()
    private lazy var session: URLSession = { let c = DirectGatewayProtocol.configuration; c.timeoutIntervalForRequest = 12; c.httpShouldSetCookies = false; return URLSession(configuration: c, delegate: redirect, delegateQueue: nil) }()
    private lazy var inboxSession: URLSession = { let c = DirectGatewayProtocol.configuration; c.timeoutIntervalForRequest = 45; c.httpShouldSetCookies = false; c.httpCookieStorage = nil; return URLSession(configuration: c, delegate: redirect, delegateQueue: nil) }()
    private var saved: [String] {
        (defaults.stringArray(forKey: "origins") ?? []).filter { !CloudConnection.isArchiveOrigin($0) && cloudArchives[$0] == nil }
    }
    private func migrateCloudComputerEntries() {
        let previous = defaults.stringArray(forKey: "origins") ?? []
        let direct = saved
        if previous != direct { defaults.set(direct, forKey: "origins") }
        if let active = defaults.string(forKey: "active"), CloudConnection.isArchiveOrigin(active) || cloudArchives[active] != nil {
            defaults.removeObject(forKey: "active")
        }
    }
    override func viewDidLoad() {
        super.viewDidLoad()
        migrateCloudComputerEntries()
        view.backgroundColor = .systemGroupedBackground
        view.tintColor = .label
        let appearance = UINavigationBarAppearance(); appearance.configureWithOpaqueBackground()
        appearance.backgroundColor = .systemGroupedBackground; appearance.shadowColor = .clear
        navigationController?.navigationBar.standardAppearance = appearance
        navigationController?.navigationBar.scrollEdgeAppearance = appearance
        navigationController?.navigationBar.prefersLargeTitles = true
        page.axis = .vertical; page.spacing = 0; page.translatesAutoresizingMaskIntoConstraints = false; view.addSubview(page)
        topBackground.translatesAutoresizingMaskIntoConstraints = false; topBackground.isUserInteractionEnabled = false
        topBackground.backgroundColor = .systemGroupedBackground; view.insertSubview(topBackground, belowSubview: page)
        NSLayoutConstraint.activate([topBackground.topAnchor.constraint(equalTo: view.topAnchor), topBackground.bottomAnchor.constraint(equalTo: page.topAnchor), topBackground.leadingAnchor.constraint(equalTo: view.leadingAnchor), topBackground.trailingAnchor.constraint(equalTo: view.trailingAnchor)])
        pageBottom = page.bottomAnchor.constraint(equalTo: view.bottomAnchor)
        NSLayoutConstraint.activate([page.topAnchor.constraint(equalTo: view.safeAreaLayoutGuide.topAnchor), pageBottom!, page.leadingAnchor.constraint(equalTo: view.leadingAnchor), page.trailingAnchor.constraint(equalTo: view.trailingAnchor)])
        subtitle.font = .preferredFont(forTextStyle: .caption1); subtitle.textColor = .secondaryLabel; subtitle.textAlignment = .center; subtitle.numberOfLines = 2; page.addArrangedSubview(subtitle)
        var menuStyle = UIButton.Configuration.plain(); menuStyle.image = UIImage(systemName: "ellipsis")
        menuStyle.baseForegroundColor = .label; menuStyle.baseBackgroundColor = .secondarySystemBackground; menuStyle.cornerStyle = .capsule
        gatewayMenu.configuration = menuStyle; gatewayMenu.accessibilityLabel = MobileStrings.text("电脑与通知"); gatewayMenu.showsMenuAsPrimaryAction = true
        updateGatewayMenu()
        gatewayMenu.translatesAutoresizingMaskIntoConstraints = false; view.addSubview(gatewayMenu)
        NSLayoutConstraint.activate([gatewayMenu.trailingAnchor.constraint(equalTo: view.safeAreaLayoutGuide.trailingAnchor, constant: -8), gatewayMenu.widthAnchor.constraint(equalToConstant: 48), gatewayMenu.heightAnchor.constraint(equalToConstant: 48)])
        let menuFallbackTop = gatewayMenu.topAnchor.constraint(equalTo: view.safeAreaLayoutGuide.topAnchor, constant: 4)
        menuFallbackTop.priority = .defaultLow; menuFallbackTop.isActive = true
        downloadPanel.translatesAutoresizingMaskIntoConstraints = false; view.addSubview(downloadPanel)
        downloadPanel.onToggle = { [weak self] in
            guard let self else { return }
            if [.connecting, .downloading].contains(self.downloadState.phase) { self.downloads.pause() }
            else if self.downloadState.canResume { self.downloads.resume() } else { self.downloads.restart() }
        }
        downloadPanel.onCancel = { [weak self] in self?.downloads.cancel() }
        downloadPanel.onSave = { [weak self] in self?.saveDownload() }
        downloadPanel.onOpen = { [weak self] in self?.openDownload() }
        downloadBottom = downloadPanel.bottomAnchor.constraint(equalTo: page.bottomAnchor, constant: -16)
        let downloadWidth = downloadPanel.widthAnchor.constraint(equalToConstant: 360); downloadWidth.priority = .defaultHigh
        NSLayoutConstraint.activate([downloadBottom!, downloadWidth,
            downloadPanel.trailingAnchor.constraint(equalTo: view.safeAreaLayoutGuide.trailingAnchor, constant: -12),
            downloadPanel.leadingAnchor.constraint(greaterThanOrEqualTo: view.safeAreaLayoutGuide.leadingAnchor, constant: 12)])
        downloadPanel.render(downloadState)
        if !restoreCloud() {
            if let active = defaults.string(forKey: "active"), saved.contains(active) { openSaved(active, userInitiated: false) } else { home() }
        }
        NotificationCenter.default.addObserver(self, selector: #selector(active), name: UIApplication.didBecomeActiveNotification, object: nil)
        NotificationCenter.default.addObserver(self, selector: #selector(refreshNotificationPermission), name: UIApplication.didBecomeActiveNotification, object: nil)
        NotificationCenter.default.addObserver(self, selector: #selector(offlineBackground), name: UIApplication.didEnterBackgroundNotification, object: nil)
        NotificationCenter.default.addObserver(self, selector: #selector(inactive), name: UIApplication.willResignActiveNotification, object: nil)
        NotificationCenter.default.addObserver(self, selector: #selector(keyboardChanged), name: UIResponder.keyboardWillChangeFrameNotification, object: nil)
        NotificationCenter.default.addObserver(self, selector: #selector(keyboardChanged), name: UIResponder.keyboardWillHideNotification, object: nil)
        active()
    }
    override func viewDidAppear(_ animated: Bool) {
        super.viewDidAppear(animated)
        applyTheme()
        requestStartupNotifications()
        showPendingAppUpdate()
    }
    private var theme: String {
        let value = defaults.string(forKey: "settingsTheme") ?? "system"
        return ["system", "light", "dark"].contains(value) ? value : "system"
    }
    var themeStyle: UIUserInterfaceStyle { theme == "dark" ? .dark : theme == "light" ? .light : .unspecified }
    private func applyTheme() {
        view.window?.overrideUserInterfaceStyle = themeStyle
        syncWebTheme()
    }
    private func syncWebTheme() {
        // UIKit propagates the window override through its children after the
        // trait callback. Read the settled style, including when returning to system.
        DispatchQueue.main.async { [weak self] in
            guard let self, let web = self.web, let url = web.url, GatewayURL.same(url, self.documentAddress) else { return }
            let dark = self.view.traitCollection.userInterfaceStyle == .dark
            web.evaluateJavaScript("window.BridgeNativeTheme={theme:'" + self.theme + "',dark:" + String(dark) + "};document.dispatchEvent(new Event('bridge-native-theme'));")
        }
    }
    override func traitCollectionDidChange(_ previousTraitCollection: UITraitCollection?) {
        super.traitCollectionDidChange(previousTraitCollection)
        if previousTraitCollection?.userInterfaceStyle != traitCollection.userInterfaceStyle { syncWebTheme() }
    }
    override func viewDidLayoutSubviews() {
        super.viewDidLayoutSubviews(); updatePageBottom()
    }
    override func viewSafeAreaInsetsDidChange() {
        super.viewSafeAreaInsetsDidChange(); updatePageBottom()
    }
    private func updatePageBottom() {
        guard let pageBottom else { return }
        var overlap: CGFloat = 0
        if let frame = keyboardFrame, let screen = keyboardScreen {
            let local = screen.coordinateSpace.convert(frame, to: view)
            let intersection = view.bounds.intersection(local)
            if !intersection.isNull, intersection.maxY >= view.bounds.maxY - 1 { overlap = intersection.height }
        }
        // Use actual occlusion, not keyboardLayoutGuide's stale post-dismissal height.
        pageBottom.constant = -overlap
        downloadBottom?.constant = -(overlap > 0 ? 12 : max(12, view.safeAreaInsets.bottom + 8))
        gatewayMenuTop?.constant = 4
    }
    @objc private func keyboardChanged(_ notification: Notification) {
        guard let screen = (notification.object as? UIScreen) ?? view.window?.screen,
              screen === view.window?.screen else { return }
        if notification.name == UIResponder.keyboardWillHideNotification { keyboardFrame = nil }
        else { keyboardFrame = notification.userInfo?[UIResponder.keyboardFrameEndUserInfoKey] as? CGRect }
        keyboardScreen = screen; updatePageBottom()
        let duration = notification.userInfo?[UIResponder.keyboardAnimationDurationUserInfoKey] as? Double ?? 0
        let curve = notification.userInfo?[UIResponder.keyboardAnimationCurveUserInfoKey] as? UInt ?? 0
        UIView.animate(withDuration: duration, delay: 0, options: [UIView.AnimationOptions(rawValue: curve << 16), .beginFromCurrentState]) { self.view.layoutIfNeeded() }
    }
    func info(_ text: String) { let a = UIAlertController(title: nil, message: MobileStrings.text(text), preferredStyle: .alert); a.addAction(UIAlertAction(title: MobileStrings.text("好"), style: .default)); present(a, animated: true) }
    private func label(_ text: String, size: CGFloat = 15, weight: UIFont.Weight = .regular, secondary: Bool = false) -> UILabel {
        let l = UILabel(); l.text = text; l.numberOfLines = 0
        l.font = UIFontMetrics.default.scaledFont(for: .systemFont(ofSize: size, weight: weight)); l.adjustsFontForContentSizeCategory = true
        l.textColor = secondary ? .secondaryLabel : .label; return l
    }
    private func button(_ title: String, symbol: String? = nil, primary: Bool = false, action: @escaping () -> Void) -> UIButton {
        let b = UIButton(type: .system); var c = primary ? UIButton.Configuration.filled() : .tinted()
        c.title = title; c.baseForegroundColor = primary ? .systemBackground : .label; c.baseBackgroundColor = primary ? .label : .secondarySystemFill
        c.cornerStyle = .fixed; c.background.cornerRadius = 16
        c.contentInsets = NSDirectionalEdgeInsets(top: 17, leading: 18, bottom: 17, trailing: 18)
        if let symbol { c.image = UIImage(systemName: symbol); c.imagePadding = 10 }
        b.configuration = c; b.addAction(UIAction { _ in action() }, for: .touchUpInside); return b
    }
    private func column(spacing: CGFloat = 12) -> UIStackView { let v = UIStackView(); v.axis = .vertical; v.spacing = spacing; return v }
    private func homeTextButton(_ title: String, symbol: String? = nil, action: @escaping () -> Void) -> UIButton {
        let value = button(title, symbol: symbol, action: action)
        value.configuration?.baseBackgroundColor = .clear; value.configuration?.contentInsets = NSDirectionalEdgeInsets(top: 8, leading: 8, bottom: 8, trailing: 8)
        value.heightAnchor.constraint(greaterThanOrEqualToConstant: 44).isActive = true; return value
    }
    private func homeDetailLabel(_ title: String) -> UILabel { let value = label(title, size: 13); value.textColor = UIColor.label.withAlphaComponent(0.72); return value }
    private func paintComputerState(_ label: UILabel, online: Bool?) {
        let state = MobileStrings.text(online.map { $0 ? "在线" : "离线" } ?? "状态未知")
        let color: UIColor = online == true ? .systemGreen : .secondaryLabel
        let symbol = online.map { $0 ? "circle.fill" : "circle" } ?? "questionmark.circle"
        let attachment = NSTextAttachment()
        attachment.image = UIImage(systemName: symbol, withConfiguration: UIImage.SymbolConfiguration(pointSize: 9, weight: .semibold))?.withTintColor(color, renderingMode: .alwaysOriginal)
        attachment.bounds = CGRect(x: 0, y: 0, width: 10, height: 10)
        let text = NSMutableAttributedString(attachment: attachment)
        text.append(NSAttributedString(string: " " + state))
        label.attributedText = text; label.textColor = UIColor.label.withAlphaComponent(0.72); label.accessibilityLabel = state
    }
    private func homeConnections() -> UIStackView {
        let cloud = button(MobileStrings.text("云服务"), symbol: "icloud", primary: true) { [weak self] in self?.cloudDirectory() }
        let scan = button(MobileStrings.text("扫码连接电脑"), symbol: "qrcode.viewfinder", primary: true) { [weak self] in self?.scan() }
        let address = button(MobileStrings.text("输入网关地址"), symbol: "link") { [weak self] in self?.manualAddress() }
        let dsh = button("DSH Mobile", symbol: "link") { [weak self] in self?.manualDsh() }
        for item in [cloud, scan, address, dsh] { item.configuration?.titleLineBreakMode = .byWordWrapping; item.heightAnchor.constraint(greaterThanOrEqualToConstant: 44).isActive = true }
        let secondary = UIStackView(arrangedSubviews: [address, dsh]); secondary.axis = .horizontal; secondary.spacing = 8; secondary.distribution = .fillEqually
        let connections = card([cloud, scan, secondary])
        cloud.heightAnchor.constraint(equalTo: scan.heightAnchor).isActive = true
        return connections
    }
    private func computerManagement(_ name: String, actions: [UIMenuElement]) -> UIButton {
        let value = UIButton(type: .system); var configuration = UIButton.Configuration.tinted()
        configuration.title = MobileStrings.text("管理"); configuration.image = UIImage(systemName: "slider.horizontal.3"); configuration.imagePadding = 10
        configuration.baseForegroundColor = .label; configuration.baseBackgroundColor = .secondarySystemFill; configuration.cornerStyle = .fixed; configuration.background.cornerRadius = 16; value.configuration = configuration
        value.accessibilityLabel = MobileStrings.text("管理云服务") + " · " + name; value.menu = UIMenu(children: actions); value.showsMenuAsPrimaryAction = true; return value
    }
    private func computerHeading(_ title: UIButton, apps: UIStackView) -> UIStackView {
        title.setContentCompressionResistancePriority(.defaultLow, for: .horizontal); title.configuration?.titleLineBreakMode = .byTruncatingTail; title.titleLabel?.numberOfLines = 1
        apps.setContentHuggingPriority(.required, for: .horizontal); apps.setContentCompressionResistancePriority(.required, for: .horizontal)
        let scroll = UIScrollView(); scroll.alwaysBounceHorizontal = false; scroll.isHidden = apps.arrangedSubviews.isEmpty; scroll.translatesAutoresizingMaskIntoConstraints = false
        apps.translatesAutoresizingMaskIntoConstraints = false; scroll.addSubview(apps)
        let heading = UIStackView(arrangedSubviews: [title, scroll]); heading.axis = .horizontal; heading.alignment = .center; heading.spacing = 8
        let contentWidth = scroll.widthAnchor.constraint(equalTo: apps.widthAnchor); contentWidth.priority = .defaultHigh
        NSLayoutConstraint.activate([apps.leadingAnchor.constraint(equalTo: scroll.contentLayoutGuide.leadingAnchor), apps.trailingAnchor.constraint(equalTo: scroll.contentLayoutGuide.trailingAnchor), apps.topAnchor.constraint(equalTo: scroll.contentLayoutGuide.topAnchor), apps.bottomAnchor.constraint(equalTo: scroll.contentLayoutGuide.bottomAnchor), apps.heightAnchor.constraint(equalTo: scroll.frameLayoutGuide.heightAnchor), scroll.heightAnchor.constraint(equalToConstant: 44), scroll.widthAnchor.constraint(lessThanOrEqualTo: heading.widthAnchor, multiplier: 0.55), contentWidth])
        return heading
    }
    private func computerActions(_ buttons: [UIButton]) -> UIStackView {
        for item in buttons {
            item.configuration?.contentInsets = NSDirectionalEdgeInsets(top: 14, leading: 8, bottom: 14, trailing: 8); item.configuration?.preferredSymbolConfigurationForImage = UIImage.SymbolConfiguration(pointSize: 17)
            item.configuration?.titleLineBreakMode = .byClipping; item.titleLabel?.numberOfLines = 1; item.titleLabel?.adjustsFontSizeToFitWidth = true; item.titleLabel?.minimumScaleFactor = 0.5
            item.heightAnchor.constraint(greaterThanOrEqualToConstant: 44).isActive = true
        }
        let actions = UIStackView(arrangedSubviews: buttons); actions.axis = .horizontal; actions.distribution = .fillEqually; actions.spacing = 8; return actions
    }
    private func card(_ items: [UIView], open: (() -> Void)? = nil) -> UIStackView {
        let v: UIStackView = open.map { ComputerCard(open: $0) } ?? UIStackView()
        v.axis = .vertical; v.spacing = 12; v.backgroundColor = .secondarySystemGroupedBackground; v.layer.cornerRadius = 22
        v.isLayoutMarginsRelativeArrangement = true; v.directionalLayoutMargins = NSDirectionalEdgeInsets(top: 22, leading: 22, bottom: 22, trailing: 22)
        items.forEach(v.addArrangedSubview); return v
    }
    private func scrollContent(in parent: UIView) -> UIStackView {
        let scroll = UIScrollView(); scroll.alwaysBounceVertical = true; scroll.keyboardDismissMode = .interactive; scroll.translatesAutoresizingMaskIntoConstraints = false
        parent.addSubview(scroll); NSLayoutConstraint.activate([scroll.topAnchor.constraint(equalTo: parent.topAnchor), scroll.bottomAnchor.constraint(equalTo: parent.bottomAnchor), scroll.leadingAnchor.constraint(equalTo: parent.leadingAnchor), scroll.trailingAnchor.constraint(equalTo: parent.trailingAnchor)])
        let content = column(spacing: 22); content.translatesAutoresizingMaskIntoConstraints = false; scroll.addSubview(content)
        NSLayoutConstraint.activate([content.topAnchor.constraint(equalTo: scroll.contentLayoutGuide.topAnchor, constant: 20), content.bottomAnchor.constraint(equalTo: scroll.contentLayoutGuide.bottomAnchor, constant: -28), content.leadingAnchor.constraint(equalTo: scroll.contentLayoutGuide.leadingAnchor, constant: 20), content.trailingAnchor.constraint(equalTo: scroll.contentLayoutGuide.trailingAnchor, constant: -20), content.widthAnchor.constraint(equalTo: scroll.frameLayoutGuide.widthAnchor, constant: -40)])
        return content
    }
    private func openAccounts() {
        guard let web, let current = web.url, GatewayURL.same(current, documentAddress) else { return }
        web.evaluateJavaScript("(()=>{if(typeof window.BridgeNavigation?.accounts==='function')return window.BridgeNavigation.accounts();document.getElementById('accounts-button')?.click();return true;})()")
    }
    private func appIconsMenu() -> UIDeferredMenuElement {
        UIDeferredMenuElement.uncached { [weak self] completion in
            guard let self, let web = self.web, let url = web.url, GatewayURL.same(url, self.documentAddress) else { completion([]); return }
            let ticket = self.generation, address = self.origin
            web.evaluateJavaScript("(()=>{const button=document.getElementById('client-switch-toggle');return document.getElementById('app')?.hidden===false&&button&&!button.hidden?button.getAttribute('aria-expanded')==='false':null;})()") { [weak self, weak web] value, _ in
                guard let self, let web, self.web === web, self.generation == ticket, let url = web.url, GatewayURL.same(url, documentAddress), let collapsed = value as? Bool else { completion([]); return }
                let action = UIAction(title: MobileStrings.text(collapsed ? "显示底部 APP 图标" : "隐藏底部 APP 图标"), image: UIImage(systemName: collapsed ? "eye" : "eye.slash")) { [weak self, weak web] _ in
                    guard let self, let web, self.web === web, self.generation == ticket, let url = web.url, GatewayURL.same(url, documentAddress) else { return }
                    web.evaluateJavaScript("document.getElementById('client-switch-toggle')?.click()")
                }
                completion([action])
            }
        }
    }
    private func uuContext() -> Bool {
        guard let current = web?.url, GatewayURL.same(current, documentAddress), saved.contains(origin),
              connectionError == nil, !uu.scope.isEmpty else { return false }
        return UURemote.device(cookieName(origin)) == uu.scope
    }
    private func uuMenu() -> UIDeferredMenuElement {
        UIDeferredMenuElement.uncached { [weak self] complete in
            guard let self, let web = self.web, self.uu.enabled, self.uuContext() else { complete([]); return }
            let ticket = self.generation, device = self.uu.scope
            web.evaluateJavaScript("window.BridgeUURemote?.menu(" + self.uu.settings("read") + ")||[]") { result, _ in
                guard self.generation == ticket, self.web === web, self.uu.scope == device, self.uuContext(),
                      let rows = result as? [[String:String]] else { complete([]); return }
                complete(rows.compactMap { row -> UIAction? in
                    guard let title = row["title"], let mode = row["mode"], ["pip","full"].contains(mode) else { return nil }
                    return UIAction(title:title,image:UIImage(systemName:mode == "pip" ? "pip" : "desktopcomputer")) { [weak self] _ in
                        guard let self, self.generation == ticket, self.web === web, self.uu.scope == device, self.uuContext() else { return }
                        self.uu.open(mode) { self.routeNotice(MobileStrings.text($0)) }
                    }
                })
            }
        }
    }
    private func updateGatewayMenu() {
        gatewayMenu.accessibilityLabel = MobileStrings.text("电脑与通知")
        gatewayMenu.menu = UIMenu(children: [
            UIAction(title: MobileStrings.text("返回电脑列表"), image: UIImage(systemName: "desktopcomputer")) { [weak self] _ in self?.home() },
            UIAction(title: MobileStrings.text("账号与接入"), image: UIImage(systemName: "person.crop.circle")) { [weak self] _ in self?.openAccounts() },
            UIAction(title: MobileStrings.text("在灵动岛显示此聊天"), image: UIImage(systemName: "capsule")) { [weak self] _ in self?.startLiveActivity() },
            UIAction(title: MobileStrings.text("结束灵动岛显示"), image: UIImage(systemName: "xmark.circle")) { _ in if #available(iOS 16.2, *) { Task { await LiveActivityController.shared.stop() } } },
            UIAction(title: MobileStrings.text("通知收件箱"), image: UIImage(systemName: "bell")) { [weak self] _ in self?.inbox() },
            UIAction(title: MobileStrings.text("刷新页面"), image: UIImage(systemName: "arrow.clockwise")) { [weak self] _ in self?.refresh() },
            UIAction(title: MobileStrings.text("外观与显示"), image: UIImage(systemName: "paintpalette")) { [weak self] _ in self?.web?.evaluateJavaScript("document.querySelector('[data-open-appearance]')?.click()") },
            uuMenu(),
            appIconsMenu(),
            UIAction(title: MobileStrings.text("手机设置"), image: UIImage(systemName: "gearshape")) { [weak self] _ in self?.settings() }
        ])
    }
    private func updateGatewayMenu(_ state: String) {
        let available = state == "closed"
        gatewayMenu.isHidden = state == "immersive"
        gatewayMenu.isEnabled = available
        gatewayMenu.isUserInteractionEnabled = available
        gatewayMenu.accessibilityElementsHidden = !available
        gatewayMenu.isAccessibilityElement = available
        gatewayMenu.alpha = available ? 1 : 0.35
    }
    private func navigation(home: Bool) {
        navigationController?.setNavigationBarHidden(!home, animated: false)
        updateGatewayMenu("closed")
        gatewayMenu.isHidden = home
        title = ""; navigationItem.largeTitleDisplayMode = .never
        let logo = UIImageView(image: UIImage(named: "AppIcon60x60@2x.png")); logo.contentMode = .scaleAspectFit
        logo.widthAnchor.constraint(equalToConstant: 30).isActive = true; logo.heightAnchor.constraint(equalToConstant: 30).isActive = true; logo.layer.cornerRadius = 7; logo.clipsToBounds = true
        let brand = UIStackView(arrangedSubviews: [logo, label("Codex Bridge", size: 18, weight: .semibold)]); brand.axis = .horizontal; brand.spacing = 8; brand.alignment = .center
        navigationItem.leftBarButtonItem = UIBarButtonItem(customView: brand)
        let settings = UIBarButtonItem(image: UIImage(systemName: "gearshape"), style: .plain, target: self, action: #selector(self.settings)); settings.accessibilityLabel = MobileStrings.text("设置")
        let inbox = UIBarButtonItem(image: UIImage(systemName: "bell"), style: .plain, target: self, action: #selector(self.inbox)); inbox.accessibilityLabel = MobileStrings.text("通知")
        navigationItem.rightBarButtonItems = [settings, inbox]
    }
    private func clear() { entryRecovery?.cancel(); entryRecovery = nil; retryEntryWhenActive = false; replyReader.stop(); DirectGatewayProtocol.close(directBase); directBase = nil; if cloudView { downloads.pause() };pendingRecentConnection=nil;recentDocumentFailed=false;recentAuthenticated=false;cloudPendingFragment=nil;webNetworkHint=nil;cancelOfflineAuthorization();dropOfflineReader();resetOfflineDocument();pendingEntry=nil;routeTraffic.removeAll();uu.scope = ""; uuAvailability = "checking"; hideEntryProgress();pageReady=false;rollbackPeer();for child in Array(peerViews.keys){child.stopLoading();webViewDidClose(child)};cancelChannelJobs();connectionDeadline?.cancel(); connectionDeadline = nil; updateSystemBars(reset: true); connectionError = nil; pendingStorage = nil; nativeMainNavigation = nil; routeDiscovery?.cancel(); routeDiscovery = nil; cancelSync(); finishUpload(nil); if let folder = mediaUploadDirectory { try? FileManager.default.removeItem(at: folder); mediaUploadDirectory = nil }; stopComputerChecks(); computerStates.removeAll();addressLists.removeAll();computerTitles.removeAll();arrivingVia=nil;deferredRoute=nil; computerNotifications.removeAll(); gatewayMenuTop?.isActive = false; gatewayMenuTop = nil; generation += 1; web?.configuration.userContentController.removeScriptMessageHandler(forName: "liveTask"); web?.stopLoading(); web?.navigationDelegate = nil; web?.uiDelegate = nil; web = nil; for v in page.arrangedSubviews where v !== subtitle { page.removeArrangedSubview(v); v.removeFromSuperview() } }
    @objc func home() {
        cloudRevision += 1; cloudRefreshing = false; cloudRows = nil; cloudPage = nil
        if cloudView || cloudOpening { defaults.set(["home": true], forKey: lastCloudKey); retireCloud(); origin = "" }
        cloudOpening = false
        clear(); navigation(home: true); subtitle.isHidden = true
        let container = UIView(); page.addArrangedSubview(container); let content = scrollContent(in: container)
        let hasComputers = !saved.isEmpty || !DshMobileStore.ids.isEmpty || !cloudProfiles.isEmpty || !cloudArchives.isEmpty
        let visual = UIImageView(image: UIImage(systemName: "desktopcomputer")); visual.tintColor = .label; visual.contentMode = .scaleAspectFit; visual.heightAnchor.constraint(equalToConstant: 44).isActive = true
        let hero = column(spacing: 10); hero.addArrangedSubview(visual)
        let heading = label(MobileStrings.text("电脑上的工作，\n带在身边。"), size: 26, weight: .semibold); heading.textAlignment = .center; hero.addArrangedSubview(heading)
        let hint = label(MobileStrings.text("继续聊天、查看结果，让电脑替你运行。"), size: 14, secondary: true); hint.textAlignment = .center; hero.addArrangedSubview(hint)
        hero.setCustomSpacing(16, after: visual); content.addArrangedSubview(hero)
        content.addArrangedSubview(homeConnections())
        let computersHeading = UIStackView(arrangedSubviews: [label(MobileStrings.text("我的电脑"), size: 19, weight: .semibold), homeTextButton(MobileStrings.text("刷新状态"), symbol: "arrow.clockwise") { [weak self] in self?.checkComputers(); self?.sync(); self?.refreshCloud() }])
        computersHeading.axis = .horizontal; computersHeading.alignment = .center; computersHeading.spacing = 8; content.addArrangedSubview(computersHeading)
        let computerList = column(spacing: 12); cloudRows = computerList; cloudHomeRows = computerList; content.addArrangedSubview(computerList)
        renderHomeComputers()
        let foot = label(MobileStrings.text("外出使用 HTTPS 地址；局域网地址需要连接同一网络。"), size: 13, secondary: true); foot.textAlignment = .center; content.addArrangedSubview(foot)
        cloudAction(["op": "profiles"], failed: { [weak self, weak computerList] reason in guard let self, let computerList, self.cloudRows === computerList else { return }; computerList.addArrangedSubview(self.label(reason, size: 14, secondary: true)) }) { [weak self, weak computerList] value in
            guard let self, let computerList, self.cloudRows === computerList else { return }; self.cloudProfiles = value["profiles"] as? [[String: Any]] ?? []
            if !hasComputers && !self.cloudProfiles.isEmpty { self.home(); return }
            self.renderCloud(self.cloudLastDirectory ?? ["profiles": self.cloudProfiles]); self.refreshCloud()
        }
        checkComputers(); sync(); showPendingAppUpdate()
    }
    private var pendingRecentConnection: String?
    private var recentDocumentFailed = false
    private var recentAuthenticated = false
    private func recentComputerIdentity(_ address: String) -> String {
        channelRecord(address)?["deviceId"] as? String ?? address
    }
    private func cloudComputerKey(_ row: [String: Any]) -> String {
        if let archive = row["archiveOrigin"] as? String, CloudConnection.isArchiveOrigin(archive) { return archive }
        return "cloud:" + (row["profile"] as? String ?? "") + ":" + ((row["gateway"] as? [String: Any])?["id"] as? String ?? "")
    }
    private func cloudDevicePaired(_ row: [String: Any]) -> Bool {
        guard let archive = row["archiveOrigin"] as? String, CloudConnection.isArchiveOrigin(archive) else { return false }
        return ["active", "disabled"].contains(row["status"] as? String ?? "")
    }
    private var homeCloudDevices: [[String: Any]] {
        (cloudLastDirectory?["devices"] as? [[String: Any]] ?? []).filter { !hideUnpairedCloudDevices || cloudDevicePaired($0) }
    }
    private func lastComputerConnection(_ address: String) -> Double {
        let identity = recentComputerIdentity(address)
        let recent = max(defaults.double(forKey: "recent-connected:" + identity), defaults.double(forKey: "recent-connected:" + address))
        if recent > 0 { return recent }
        return defaults.double(forKey: "last-opened:" + address) * 1000
    }
    private var recentComputers: [String] {
        let computers = saved + DshMobileStore.ids.map { "dsh:" + $0 } + homeCloudDevices.map(cloudComputerKey)
        return computers.enumerated().sorted { left, right in
            let a = lastComputerConnection(left.element), b = lastComputerConnection(right.element)
            return a == b ? left.offset < right.offset : a > b
        }.map(\.element)
    }
    private func rememberRecentConnection() {
        guard pageReady, !recentDocumentFailed, recentAuthenticated, let identity = pendingRecentConnection else { return }
        defaults.set(Date().timeIntervalSince1970 * 1000, forKey: "recent-connected:" + identity)
        pendingRecentConnection = nil
    }
    private func renderHomeComputers() {
        guard let rows = cloudHomeRows else { return }
        stopComputerChecks(); addressLists.removeAll(); computerStates.removeAll(); computerTitles.removeAll(); computerNotifications.removeAll()
        rows.arrangedSubviews.forEach { $0.removeFromSuperview() }
        let cloud = homeCloudDevices
        for address in recentComputers {
            if let device = cloud.first(where: { cloudComputerKey($0) == address }) {
                if let item = cloudComputer(device, home: true) { rows.addArrangedSubview(item) }; continue
            }
            if address.hasPrefix("dsh:") { rows.addArrangedSubview(dshComputer(String(address.dropFirst(4)))); continue }
            let open: () -> Void = { [weak self] in self?.openSaved(address) }
            let title = homeTextButton(computerName(address), action: open)
            title.contentHorizontalAlignment = .leading; title.configuration?.titleLineBreakMode = .byWordWrapping
            title.configuration?.contentInsets = NSDirectionalEdgeInsets(top: 8, leading: 0, bottom: 8, trailing: 0)
            title.setContentCompressionResistancePriority(.defaultLow, for: .horizontal); computerTitles[address] = title
            let list = column(spacing: 4); addressLists[address] = list; paintAddresses(address)
            let apps = UIStackView(); apps.axis = .horizontal; apps.spacing = 0; computerNotifications[address] = apps
            let rename = button(MobileStrings.text("重命名"), symbol: "pencil") { [weak self] in self?.renameComputer(address) }
            let manage = button(MobileStrings.text("管理"), symbol: "slider.horizontal.3") { [weak self] in self?.manageComputer(address) }
            manage.accessibilityLabel = MobileStrings.text("管理这台电脑") + " · " + computerName(address)
            let heading = computerHeading(title, apps: apps)
            let item = card([heading, list, computerActions([rename, manage])], open: open); item.accessibilityIdentifier = "computer:" + address
            rows.addArrangedSubview(item); updateComputerNotifications(computerSnapshots[address], address: address)
        }
        if rows.arrangedSubviews.isEmpty {
            rows.addArrangedSubview(card([label(MobileStrings.text("还没有连接的电脑"), size: 17, weight: .medium), label(MobileStrings.text("在电脑网关中展开“扫码登录”，然后用上方按钮扫描。"), secondary: true)]))
        }
        for error in cloudLastDirectory?["errors"] as? [String] ?? [] { rows.addArrangedSubview(label(MobileStrings.text(error), size: 14, secondary: true)) }
        checkComputers()
    }
    private func dshComputer(_ id: String) -> UIView {
        let url = DshMobileStore.load(id)
        let open = button(MobileStrings.text("连接"), symbol: "link") { [weak self] in
            guard let url else { self?.info(MobileStrings.text("连接凭据不可用，请移除后重新添加")); return }; self?.openDsh(url, id: id)
        }
        let remove = button(MobileStrings.text("移除这台电脑"), symbol: "trash") { [weak self] in
            let alert = UIAlertController(title: MobileStrings.text("移除这台电脑") + "？", message: nil, preferredStyle: .alert)
            alert.addAction(UIAlertAction(title: MobileStrings.text("取消"), style: .cancel))
            alert.addAction(UIAlertAction(title: MobileStrings.text("移除"), style: .destructive) { _ in DshMobileStore.remove(id); self?.defaults.removeObject(forKey: "last-opened:dsh:" + id); self?.defaults.removeObject(forKey: "recent-connected:dsh:" + id); self?.home() }); self?.present(alert, animated: true)
        }
        remove.configuration?.baseForegroundColor = .systemRed
        let actions = UIStackView(arrangedSubviews: [open, remove]); actions.axis = .horizontal; actions.distribution = .fillEqually; actions.spacing = 8
        return card([label("DSH Mobile", size: 17, weight: .semibold), label(url.map(DshMobileURL.display) ?? MobileStrings.text("连接凭据不可用"), size: 13, secondary: true), actions])
    }
    private func computerName(_ address: String) -> String {
        if let cloud = cloudConnection, address == cloud.archiveOrigin || address == cloud.origin { return cloud.name }
        if let name = cloudArchives[address]?["name"] { return name }
        let id=channelRecord(address)?["deviceId"] as? String ?? address
        return defaults.string(forKey:"name:"+id) ?? defaults.string(forKey:"name:"+address) ?? channelRecord(address)?["name"] as? String ?? URL(string:address)?.host ?? address
    }
    private func renameComputer(_ address: String) {
        let alert = UIAlertController(title: MobileStrings.text("重命名电脑"), message: address + "\n" + MobileStrings.text("留空恢复默认名称"), preferredStyle: .alert)
        alert.addTextField { field in field.text = self.computerName(address) }
        alert.addAction(UIAlertAction(title: MobileStrings.text("取消"), style: .cancel))
        alert.addAction(UIAlertAction(title: MobileStrings.text("保存"), style: .default) { [weak self, weak alert] _ in
            guard let self else { return }
            let name = (alert?.textFields?.first?.text ?? "").trimmingCharacters(in: .whitespacesAndNewlines)
            guard name.count <= 80 else { self.info(MobileStrings.text("名称最多 80 个字符")); return }
            let id=self.channelRecord(address)?["deviceId"] as? String ?? address;self.defaults.removeObject(forKey:"name:"+address);if name.isEmpty {self.defaults.removeObject(forKey:"name:"+id)} else {self.defaults.set(name,forKey:"name:"+id)}
            self.home()
        })
        present(alert, animated: true)
    }
    private func updateComputerNotifications(_ data: [String: Any]?, address: String) {
        if let data { computerSnapshots[address] = ["clients": data["clients"] ?? []] }
        guard let apps = computerNotifications[address] else { return }
        guard let data else { apps.alpha = 0.5; return }
        apps.alpha = 1; apps.isHidden = false
        apps.arrangedSubviews.forEach { apps.removeArrangedSubview($0); $0.removeFromSuperview() }
        for row in ComputerNotificationSummary.clients(data) {
            guard let provider = row["id"] as? String else { continue }
            let name = ["codex": "Codex", "claude": "Claude", "deepseek": "DeepSeek Harness", "zcode": "ZCode", "antigravity": "Antigravity"][provider] ?? provider
            let count = max(0, row["unread"] as? Int ?? 0)
            let button = UIButton(type: .custom); button.translatesAutoresizingMaskIntoConstraints = false
            button.alpha = row["connected"] as? Bool == false ? 0.5 : 1
            button.accessibilityLabel = name + (row["connected"] as? Bool == false ? " · " + MobileStrings.text("尚未连接") : "") + " · " + MobileStrings.text("未读通知") + " " + String(count)
            button.addAction(UIAction { [weak self] _ in self?.openSaved(address, provider: provider) }, for: .touchUpInside)
            let image = UIImageView(image: UIImage(named: provider)); image.contentMode = .scaleAspectFit; image.translatesAutoresizingMaskIntoConstraints = false; button.addSubview(image)
            NSLayoutConstraint.activate([button.widthAnchor.constraint(equalToConstant: 44), button.heightAnchor.constraint(equalToConstant: 44), image.widthAnchor.constraint(equalToConstant: 24), image.heightAnchor.constraint(equalToConstant: 24), image.centerXAnchor.constraint(equalTo: button.centerXAnchor), image.centerYAnchor.constraint(equalTo: button.centerYAnchor)])
            if count > 0 {
                let badge = UILabel(); badge.text = count > 99 ? "99+" : String(count); badge.textAlignment = .center; badge.font = .systemFont(ofSize: 10, weight: .semibold); badge.textColor = .white; badge.backgroundColor = .systemRed; badge.layer.cornerRadius = 9; badge.clipsToBounds = true; badge.translatesAutoresizingMaskIntoConstraints = false; badge.isAccessibilityElement = false; button.addSubview(badge)
                NSLayoutConstraint.activate([badge.leadingAnchor.constraint(equalTo: button.leadingAnchor), badge.topAnchor.constraint(equalTo: button.topAnchor), badge.widthAnchor.constraint(greaterThanOrEqualToConstant: count > 99 ? 26 : 18), badge.heightAnchor.constraint(equalToConstant: 18)])
            }
            apps.addArrangedSubview(button)
        }
        apps.superview?.isHidden = apps.arrangedSubviews.isEmpty
    }
    private func stopComputerChecks() {
        computerRevision += 1; computerTimer?.invalidate(); computerTimer = nil
        computerProbes.forEach { $0.cancel() }; computerProbes.removeAll()
    }
    private func checkComputers() {
        stopComputerChecks()
        guard web == nil, UIApplication.shared.applicationState == .active, !addressLists.isEmpty else { return }
        let revision = computerRevision
        for address in addressLists.keys {
            if let d=channelRecord(address){
                sweep(address,d,targets:addresses(address),current:{self.computerRevision==revision && self.web==nil},sample:{_,_,_ in self.paintAddresses(address)},exhausted:{})
            }
        }
        for (address, label) in computerStates {
            paintComputerState(label, online: nil)
            let probe = GatewayReachability(); computerProbes.append(probe)
            probe.start(address) { [weak self, weak label] online in
                guard let self, self.computerRevision == revision, self.web == nil else { return }
                if let label { self.paintComputerState(label, online: online) }
            }
        }
        computerTimer = Timer.scheduledTimer(withTimeInterval: 30, repeats: false) { [weak self] _ in self?.checkComputers() }
    }
    private func manualAddress() {
        let a = UIAlertController(title: MobileStrings.text("连接电脑"), message: MobileStrings.text("粘贴电脑网关提供的访问地址"), preferredStyle: .alert)
        a.addTextField { field in field.text = "https://"; field.keyboardType = .URL; field.autocapitalizationType = .none; field.autocorrectionType = .no; field.placeholder = "https://codex.try2love.com" }
        a.addAction(UIAlertAction(title: MobileStrings.text("取消"), style: .cancel)); a.addAction(UIAlertAction(title: MobileStrings.text("继续"), style: .default) { [weak self, weak a] _ in self?.choose(a?.textFields?.first?.text ?? "") }); present(a, animated: true)
    }
    private func manualDsh() {
        let alert = UIAlertController(title: "DSH Mobile", message: MobileStrings.text("粘贴 DSH 客户端 Mobile 功能提供的完整链接"), preferredStyle: .alert)
        alert.addTextField { $0.placeholder = "https://…/?auth=…"; $0.keyboardType = .URL; $0.autocapitalizationType = .none; $0.autocorrectionType = .no }
        alert.addAction(UIAlertAction(title: MobileStrings.text("取消"), style: .cancel))
        alert.addAction(UIAlertAction(title: MobileStrings.text("继续"), style: .default) { [weak self, weak alert] _ in self?.chooseDsh(alert?.textFields?.first?.text ?? "") }); present(alert, animated: true)
    }
    private func chooseDsh(_ value: String) {
        do {
            let url = try DshMobileURL.connection(value)
            let alert = UIAlertController(title: MobileStrings.text("连接 DSH Mobile？"), message: DshMobileURL.display(url) + MobileStrings.text("\n请确认这是你自己的 DSH 客户端。将打开它自带的手机界面。"), preferredStyle: .alert)
            alert.addAction(UIAlertAction(title: MobileStrings.text("取消"), style: .cancel))
            alert.addAction(UIAlertAction(title: MobileStrings.text("连接"), style: .default) { [weak self] _ in
                do { let id = try DshMobileStore.save(url); self?.openDsh(url, id: id) } catch { self?.info(MobileStrings.text("无法保存 DSH Mobile 连接")) }
            }); present(alert, animated: true)
        } catch { info(error.localizedDescription) }
    }
    private func openDsh(_ url: URL, id: String) {
        home()
        let page = DshMobileController(url)
        page.onConnected = { [weak self] in
            guard let self else { return }
            self.defaults.set(Date().timeIntervalSince1970 * 1000, forKey: "recent-connected:dsh:" + id); self.renderHomeComputers()
        }
        let controller = UINavigationController(rootViewController: page); controller.modalPresentationStyle = .fullScreen
        controller.overrideUserInterfaceStyle = overrideUserInterfaceStyle; present(controller, animated: true)
    }
    func choose(_ value: String) {
        do { let url = try GatewayURL.connection(value); let address = try GatewayURL.origin(value)
            let alert = UIAlertController(title: MobileStrings.text("连接到这台电脑？"), message: address + MobileStrings.text("\n请确认这是你自己的网关。"), preferredStyle: .alert)
            alert.addAction(UIAlertAction(title: MobileStrings.text("取消"), style: .cancel)); alert.addAction(UIAlertAction(title: MobileStrings.text("连接"), style: .default) { _ in self.connect(url, address: address, userInitiated: true) })
            alert.addAction(UIAlertAction(title: "DSH Mobile", style: .default) { [weak self] _ in self?.chooseDsh(value) }); present(alert, animated: true)
        } catch { chooseDsh(value) }
    }
    func openNotification(_ address: String, thread: String?, host: String) {
        if let route = cloudArchives[address], let profile = route["profile"], let binding = route["binding"], let name = route["name"] {
            openCloud(profile, binding, name, thread: thread, host: host); return
        }
        guard saved.contains(address) else { info(MobileStrings.text("请先连接通知对应的电脑。")); return }
        if let thread, let target = try? GatewayURL.chat(address, thread: thread, host: host) { connect(target, address: address, userInitiated: true) } else { openSaved(address) }
    }
    private func providerSuffix(_ provider: String?) -> String {
        provider.flatMap { ["codex", "claude", "deepseek", "zcode", "antigravity"].contains($0) ? "?client=" + $0 : nil } ?? ""
    }
    func openSaved(_ address: String, provider: String? = nil, userInitiated: Bool = true) {
        if let route = cloudArchives[address], let profile = route["profile"], let binding = route["binding"], let name = route["name"] {
            openCloud(profile, binding, name, provider: provider, userInitiated: userInitiated); return
        }
        guard !CloudConnection.isArchiveOrigin(address), saved.contains(address),
              let url = URL(string: address + "/" + providerSuffix(provider)) else { info(MobileStrings.text("请先扫码保存通知对应的电脑。")); return }
        openComputer(address, url, userInitiated: userInitiated)
    }
    private func binding(_ address: String, done: @escaping (HTTPCookie?) -> Void) {
        if let cloud = cloudConnection, address == cloud.archiveOrigin { done(cloud.credential); return }
        WKWebsiteDataStore.default().httpCookieStore.getAllCookies { cookies in
            done(cookies.first { self.cookieMatches($0, address: address) })
        }
    }
    private func rememberConnection() {
        if cloudView {
            guard let cloud = cloudConnection else { return }
            let ticket = generation, address = documentAddress
            fetchCloud(cloud, route: "/api/auth") { result in
                guard ticket == self.generation, self.cloudConnection?.authority == cloud.authority,
                      self.cloudConnection?.archiveOrigin == cloud.archiveOrigin, self.pageReady,
                      self.connectionError == nil, self.documentAddress == address,
                      let current = self.web?.url, GatewayURL.same(current, address),
                      case .success(let auth) = result, let identity = DisplayStorage.gateway(auth) else { return }
                let key = "display-gateway:" + cloud.archiveOrigin
                if self.defaults.string(forKey: key) != identity {
                    self.defaults.set(identity, forKey: key)
                    self.web?.evaluateJavaScript("document.dispatchEvent(new Event('bridge-display-identity'))", completionHandler: nil)
                }
            }
            return
        }
        let address = origin, ticket = generation, revision = bindingRevision
        WKWebsiteDataStore.default().httpCookieStore.getAllCookies { sentCookies in
            let sent = sentCookies.filter { self.cookieMatches($0, address: address, discover: true) }
            guard !sent.isEmpty else { return }
        self.fetch(address: address, route: "/api/auth") { result in
            guard ticket == self.generation else { return }
            guard case .success(let auth) = result else {
                self.uuAvailability = "unavailable"
                self.web?.evaluateJavaScript("window.BridgeUURemote?.refresh()",completionHandler:nil)
                return
            }
            self.binding(address) { cookie in
                guard let cookie, ticket == self.generation else { return }
                self.binding(address) { current in
                    let previous = sent.first { $0.name == cookie.name } ?? (cookie.name == "codex_mobile_session" ? nil : sent.first { $0.name == "codex_mobile_session" })
                    guard ticket == self.generation, revision == self.bindingRevision, self.saved.contains(address), current?.name == cookie.name,
                          current?.value == cookie.value, previous?.value == cookie.value else { return }
                    if auth["authenticated"] as? Bool == true, auth["trustedDevice"] as? Bool == true,
                       (auth["cookieName"] as? String ?? "codex_mobile_session") == cookie.name {
                        let previousBinding = DeviceBinding.load(address)
                        let bindingChanged = previousBinding?.name != cookie.name || previousBinding?.token != cookie.value
                        DeviceBinding.save(address, .init(name: cookie.name, token: cookie.value))
                        self.resumeInbox(address, bindingChanged: bindingChanged)
                    } else if auth["authenticated"] as? Bool == false, auth["deviceConfirmation"] == nil {
                        self.markOfflineStatus(address, self.rejectedOfflineStatus(auth))
                        DeviceBinding.clear(address)
                    }
                    if auth["authenticated"] as? Bool == true { self.recentAuthenticated = true; self.rememberRecentConnection() }
                    if auth["authenticated"] as? Bool==true && self.arrivingVia==address {self.arrivingVia=nil;self.routeNotice(MobileStrings.text("已切换连接信道")+" · "+address)}
                    let platform = (auth["computer"] as? [String:Any])?["platform"] as? String ?? ""
                    self.uu.scope = auth["authenticated"] as? Bool == true && ["Darwin","Windows"].contains(platform)
                        ? UURemote.device(cookie.name) : ""
                    self.uuAvailability = !self.uu.scope.isEmpty ? "ready"
                        : auth["authenticated"] as? Bool == true && !platform.isEmpty ? "unsupported" : "unavailable"
                    self.web?.evaluateJavaScript("window.BridgeUURemote?.refresh()",completionHandler:nil)
                    self.enrollChannels(auth,address:address,cookie:cookie,ticket:ticket)
                    self.defaults.set(ConnectionDiscovery.descriptor(auth, secret: cookie.value), forKey: "connection:" + address)
                }
            }
        }
        }
    }
    private func openDirect(_ web: WKWebView, url: URL, address: String, ticket: Int) {
        guard GatewayURL.same(url, address) else { return }
        binding(address) { [weak self, weak web] cookie in
            guard let self, let web, ticket == self.generation, web === self.web, address == self.origin else { return }
            var command: [String:Any] = ["op":"directOpen","origin":address]
            if let hash = url.fragment, hash.range(of:#"^pair=[a-zA-Z0-9_-]{43}(&transfer=local)?$"#,options:.regularExpression) != nil {
                command["secret"] = String(hash.dropFirst(5).prefix(43))
            } else if let cookie { command["cookie"] = cookie.name + "=" + cookie.value }
            else if let saved = DeviceBinding.load(address) { command["cookie"] = saved.cookie }
            MobileCloud.run(command) { [weak self, weak web] result in
                let base = (try? result.get())?["base"] as? String
                guard let self, let web, ticket == self.generation, web === self.web, address == self.origin else {
                    DirectGatewayProtocol.close(base)
                    return
                }
                guard let base, base.range(of:#"^http://127\.0\.0\.1:[0-9]+/d/[a-f0-9]{32}$"#,options:.regularExpression) != nil,
                      let target = URL(string:base + url.absoluteString.dropFirst(address.count)) else {
                    self.showConnectionError(status:nil)
                    return
                }
                self.directBase = base
                self.documentAddress = base
                self.loadNative(web, URLRequest(url:target))
            }
        }
    }

    private func rememberDirect(_ base: String, view: WKWebView) {
        let ticket = generation, address = origin, revision = bindingRevision, token = clipboardToken
        let document = offlineDocument
        func current() -> Bool {
            document == offlineDocument && ticket == generation && revision == bindingRevision && base == directBase && token == clipboardToken &&
                address == origin && web === view && saved.contains(address) && view.url.map { GatewayURL.same($0, base) } == true
        }
        MobileCloud.run(["op":"directCookie","base":base,"origin":address]) { result in
            guard current(), case .success(let data) = result, let raw = data["cookie"] as? String,
                  let host = URL(string:address)?.host else { return }
            let parts = raw.split(separator:"=",maxSplits:1).map(String.init)
            guard parts.count == 2, DeviceBinding.valid(parts[0]),
                  parts[1].range(of:#"^[a-zA-Z0-9_-]{32,128}$"#,options:.regularExpression) != nil,
                  let cookie = HTTPCookie(properties:[.name:parts[0],.value:parts[1],.domain:host,.path:"/",.secure:"TRUE",
                    .expires:Date().addingTimeInterval(34560000), HTTPCookiePropertyKey("HttpOnly"):"TRUE"]) else { return }
            WKWebsiteDataStore.default().httpCookieStore.setCookie(cookie) {
                guard current() else { return }
                self.defaults.set(parts[0],forKey:"cookieName:" + address)
                self.directPushDocument = document
                view.evaluateJavaScript("window.BridgeDirect?.saved()",completionHandler:nil)
                self.rememberConnection()
                self.registerNativePush()
                self.pushOfflineState()
            }
        }
    }

    private func loadWithRecovery(_ web: WKWebView, url: URL, address: String, ticket: Int) {
        if let directBase, GatewayURL.same(url,directBase) {
            if ticket == generation && self.web === web { loadNative(web, URLRequest(url:url)) }
            return
        }
        if !cloudView && DirectGatewayProtocol.handles(address) {
            openDirect(web, url:url, address:address, ticket:ticket)
            return
        }
        if cloudView { if ticket == generation && self.web === web { loadNative(web, URLRequest(url: url)) }; return }
        Task { @MainActor in
            guard let backup = DeviceBinding.load(address) else { if ticket == generation && self.web === web { loadNative(web, URLRequest(url: url)) }; return }
            let store = WKWebsiteDataStore.default().httpCookieStore
            let cookies = await withCheckedContinuation { continuation in store.getAllCookies { continuation.resume(returning: $0) } }
            let before = cookies.first { cookieMatches($0, address: address) }
            if before?.name == backup.name && before?.value == backup.token {
                if ticket == generation && self.web === web { loadNative(web, URLRequest(url: url)) }; return
            }
            if let before {
                let current = await DeviceBinding.verify(address, .init(name: before.name, token: before.value))
                if current == true || current == nil { if ticket == generation && self.web === web { loadNative(web, URLRequest(url: url)) }; return }
            }
            let valid = await DeviceBinding.verify(address, backup)
            if valid == false, DeviceBinding.load(address)?.cookie == backup.cookie { DeviceBinding.clear(address) }
            guard ticket == generation, self.web === web, saved.contains(address) else { return }
            guard valid == true, DeviceBinding.load(address)?.cookie == backup.cookie,
                  let host = URL(string: address)?.host else { loadNative(web, URLRequest(url: url)); return }
            var properties: [HTTPCookiePropertyKey: Any] = [.name: backup.name, .value: backup.token, .domain: host,
                .path: GatewayURL.cookiePath(address), .expires: Date().addingTimeInterval(400 * 86400),
                HTTPCookiePropertyKey("HttpOnly"): "TRUE", HTTPCookiePropertyKey("SameSite"): "Strict"]
            if address.hasPrefix("https://") { properties[.secure] = "TRUE" }
            guard let restored = HTTPCookie(properties: properties) else { loadNative(web, URLRequest(url: url)); return }
            let latest = await withCheckedContinuation { continuation in store.getAllCookies { continuation.resume(returning: $0) } }
            guard latest.first(where: { cookieMatches($0, address: address) })?.value == before?.value,
                  DeviceBinding.load(address)?.cookie == backup.cookie else { loadNative(web, URLRequest(url: url)); return }
            await withCheckedContinuation { continuation in store.setCookie(restored) { continuation.resume() } }
            guard ticket == generation, self.web === web, saved.contains(address),
                  DeviceBinding.load(address)?.cookie == backup.cookie else {
                let after = await withCheckedContinuation { continuation in store.getAllCookies { continuation.resume(returning: $0) } }
                if after.contains(where: { $0.name == restored.name && $0.value == restored.value && $0.domain == restored.domain && $0.path == restored.path }) { await store.deleteCookie(restored) }
                return
            }
            defaults.set(backup.name, forKey: "cookieName:" + address)
            loadNative(web, URLRequest(url: url))
        }
    }
    private func loadNative(_ web: WKWebView, _ request: URLRequest) {
        guard self.web === web, connectionError == nil else { return }
        nativeMainNavigation = request.url.map { (web, generation, $0.absoluteString, .other) }
        web.load(request)
    }
    private func recoverConnection() { if cloudView || connectionError != nil && channelRecord(origin) != nil { return }; if !checkChannels(failure: true) { recoverLegacy() } }
    private func recoverLegacy() {
        guard !routeAttempted, UIApplication.shared.applicationState == .active, let requested = requestedRoute,
              let descriptor = defaults.dictionary(forKey: "connection:" + origin) as? [String: String] else { return }
        routeAttempted = true
        let address = origin, ticket = generation
        binding(address) { cookie in
            guard ticket == self.generation, UIApplication.shared.applicationState == .active, let cookie else { return }
            let resolver = ConnectionDiscovery(); self.routeDiscovery = resolver
            Task { @MainActor in
                let next = await resolver.resolve(address, descriptor: descriptor, secret: cookie.value)
                guard ticket == self.generation, self.routeDiscovery === resolver, self.saved.contains(address), next != address, UIApplication.shared.applicationState == .active else { return }
                self.binding(address) { current in
                    guard ticket == self.generation, self.routeDiscovery === resolver, UIApplication.shared.applicationState == .active, current?.value == cookie.value else { return }
                    self.binding(next) { existing in
                        guard ticket == self.generation, self.routeDiscovery === resolver, UIApplication.shared.applicationState == .active, existing == nil || existing?.value == cookie.value else { return }
                        self.relocate(address, to: next, requested: requested, cookie: cookie, descriptor: descriptor, resolver: resolver, ticket: ticket)
                    }
                }
            }
        }
    }
    private func relocate(_ address: String, to next: String, requested: URL, cookie: HTTPCookie, descriptor: [String: String], resolver: ConnectionDiscovery, ticket: Int) {
        guard let host = URL(string: next)?.host, let target = URL(string: next + requested.absoluteString.dropFirst(address.count)),
              let renewed = HTTPCookie(properties: [.name: cookie.name, .value: cookie.value, .domain: host, .path: "/", .secure: "TRUE", .expires: cookie.expiresDate ?? Date().addingTimeInterval(400 * 86400), HTTPCookiePropertyKey("HttpOnly"): "TRUE", HTTPCookiePropertyKey("SameSite"): "Strict"]) else { return }
        var snapshot: String?
        func current() -> Bool { ticket == self.generation && self.routeDiscovery === resolver && self.saved.contains(address) && UIApplication.shared.applicationState == .active }
        func finish() {
            guard current() else { return }
            let store = WKWebsiteDataStore.default().httpCookieStore
            store.setCookie(renewed) {
                guard current() else { return }
                store.delete(cookie) {
                guard current() else { return }
                if !self.saved.contains(next) { self.defaults.set(!self.notificationSourceEnabled(address), forKey: "notificationsMuted:" + next) }; self.defaults.removeObject(forKey: "notificationsMuted:" + address)
                var all = self.saved.filter { $0 != address }; if !all.contains(next) { all.append(next) }; self.defaults.set(all, forKey: "origins")
                self.defaults.set(descriptor, forKey: "connection:" + next); self.defaults.removeObject(forKey: "connection:" + address)
                if let name = self.defaults.string(forKey: "cookieName:" + address) { self.defaults.set(name, forKey: "cookieName:" + next) }; self.defaults.removeObject(forKey: "cookieName:" + address)
                if let backup = DeviceBinding.load(address), backup.name == cookie.name, backup.token == cookie.value,
                   DeviceBinding.load(next) == nil, DeviceBinding.save(next, backup) { DeviceBinding.clear(address) }
                for prefix in ["name:", "computer-name:", "cursor:", "stream:"] {
                    if let value = self.defaults.object(forKey: prefix + address) { self.defaults.set(value, forKey: prefix + next) }; self.defaults.removeObject(forKey: prefix + address)
                }
                if self.backgroundSources.contains(address) { self.retireInboxBaseline(address); self.saveBackgroundBaseline(next) }
                for prefix in ["last-opened:", "recent-connected:"] {
                    let recent = max(self.defaults.double(forKey: prefix + address), self.defaults.double(forKey: prefix + next))
                    if recent > 0 { self.defaults.set(recent, forKey: prefix + next) }
                    self.defaults.removeObject(forKey: prefix + address)
                }
                self.connect(target, address: next); self.pendingStorage = snapshot; self.routeAttempted = true; self.arrivingVia=next
                }
            }
        }
        if let web, let url = web.url, GatewayURL.same(url, documentAddress) {
            web.evaluateJavaScript("(()=>{if(typeof saveDraft==='function')saveDraft();return JSON.stringify(Object.fromEntries(Object.entries(localStorage)));})()") { value, _ in
                guard ticket == self.generation else { return }
                if let text = value as? String, text.utf8.count < 524288, let data = text.data(using: .utf8), (try? JSONSerialization.jsonObject(with: data)) is [String: String] { snapshot = text }
                finish()
            }
        } else { finish() }
    }
    // Both route selection and a pending document can stall while the network stays up.
    private func watchSavedArchive(_ address: String, deadline: DispatchWorkItem, pending: @escaping () -> Bool) {
        let ticket = generation
        DispatchQueue.main.asyncAfter(deadline: .now() + 4) { [weak self] in
            guard let self, ticket == self.generation, self.connectionDeadline === deadline, self.offlineForeground,
                  self.connectionError == nil, self.saved.contains(address), self.origin == address, pending() else { return }
            self.loadOffline({ archive -> Bool in
                guard let account = try archive.account(address: address), account.status == "valid", !account.locked else { return false }
                return try archive.hasContent(account)
            }) { readable in
                guard readable, ticket == self.generation, self.connectionDeadline === deadline, self.connectionError == nil,
                      self.origin == address, self.saved.contains(address), self.presentedViewController == nil, pending() else { return }
                deadline.perform()
            }
        }
    }
    private func connect(_ url: URL, address: String, cloud: CloudConnection? = nil, userInitiated: Bool = false) {
        if cloud == nil, CloudConnection.isArchiveOrigin(address) || cloudArchives[address] != nil { openSaved(address, userInitiated: userInitiated); return }
        if cloud == nil,saved.contains(address),!channelEnabled(address){openComputer(address,url,userInitiated:userInitiated);return}
        let savedHome = cloud == nil && saved.contains(address) && url.absoluteString == address + "/"
        let pendingRecent = userInitiated ? recentComputerIdentity(address) : pendingRecentConnection
        routeAttempted = false; requestedRoute = url; cloudEntrySelection = nil
        let scripts: WebScripts
        do { scripts = try WebScripts() }
        catch { info(error.localizedDescription); return }
        if origin != address, #available(iOS 16.2, *) { Task { await LiveActivityController.shared.stop() } }
        if cloud == nil { retireCloud(); cloudOpening = false; cloudRefreshing = false; cloudRevision += 1; defaults.removeObject(forKey: lastCloudKey) }
        clear(); cloudConnection = cloud; navigation(home: false); subtitle.isHidden = false; origin = address; documentAddress=cloud?.origin ?? address
        pendingRecentConnection = pendingRecent
        if cloud == nil { var all = saved; if !all.contains(address) { all.append(address) }; defaults.set(all, forKey: "origins"); defaults.set(address, forKey: "active") }
        subtitle.text = MobileStrings.text("正在连接 · ") + computerName(address)
        let configuration = WKWebViewConfiguration(); configuration.websiteDataStore = cloudView ? .nonPersistent() : .default(); configuration.applicationNameForUserAgent = MobileClientIdentity.userAgent
        configuration.preferences.javaScriptCanOpenWindowsAutomatically=true
        configuration.ignoresViewportScaleLimits = false
        configuration.userContentController.addUserScript(WKUserScript(source: WebScripts.fixedViewport, injectionTime: .atDocumentEnd, forMainFrameOnly: true))
        configuration.userContentController.addUserScript(WKUserScript(source: "window.BridgeMobileCapabilities = Object.freeze({ diagnosticsExport: true, fileDownload: true });", injectionTime: .atDocumentEnd, forMainFrameOnly: true))
        clipboardToken = UUID().uuidString
        if #available(iOS 16.2, *) {
            configuration.userContentController.add(self, name: "liveTask")
            configuration.userContentController.addUserScript(WKUserScript(source: LiveActivityController.script(token: clipboardToken), injectionTime: .atDocumentEnd, forMainFrameOnly: true))
        }
        let connectionName = String(decoding: (try? JSONEncoder().encode(computerName(address))) ?? Data("null".utf8), as: UTF8.self)
        let nativeLanguage = MobileStrings.language
        routeScript=scripts.route
        let appearanceScript = (scripts.route+"\n"+scripts.appearance).replacingOccurrences(of: "__BRIDGE_CLIPBOARD_TOKEN__", with: clipboardToken).replacingOccurrences(of:"__BRIDGE_ROUTE_BOUND__",with:channelRecord(address)==nil ? "no":"yes").replacingOccurrences(of: "'__BRIDGE_CONNECTION_NAME__'", with: connectionName) + "\ndocument.addEventListener('bridge-direct-binding', () => window.prompt('codexbridge-session:" + clipboardToken + "', ''));document.addEventListener('bridge-authenticated', () => { if(!window.BridgeDirect?.bound) window.prompt('codexbridge-session:" + clipboardToken + "', ''); });document.addEventListener('bridge-logged-out', () => window.prompt('codexbridge-logout:" + clipboardToken + "', ''));document.addEventListener('bridge-auth-lost', () => window.prompt('codexbridge-auth-lost:" + clipboardToken + "', ''));"
        configuration.userContentController.addUserScript(WKUserScript(source: appearanceScript, injectionTime: .atDocumentEnd, forMainFrameOnly: true))
        #if compiler(>=6.1)
        if #available(iOS 18.4, *) {
            let uploadScript = "window.BridgeUploadSource = (source, accept) => navigator.userActivation?.isActive && window.prompt('codexbridge-upload-source:" + clipboardToken + "', source + (source !== 'files' && accept && !accept.includes('video') ? '-images' : '')) === 'selected';"
            configuration.userContentController.addUserScript(WKUserScript(source: uploadScript, injectionTime: .atDocumentEnd, forMainFrameOnly: true))
        }
        #endif
        let clipboardScript = scripts.clipboard.replacingOccurrences(of: "__BRIDGE_CLIPBOARD_TOKEN__", with: clipboardToken).replacingOccurrences(of: "'__BRIDGE_NATIVE_LANGUAGE__'", with: "\"" + nativeLanguage + "\"")
        configuration.userContentController.addUserScript(WKUserScript(source: clipboardScript, injectionTime: .atDocumentEnd, forMainFrameOnly: true))
        let offlineScript = scripts.offline.replacingOccurrences(of: "__BRIDGE_CLIPBOARD_TOKEN__", with: clipboardToken)
        configuration.userContentController.addUserScript(WKUserScript(source: offlineScript, injectionTime: .atDocumentEnd, forMainFrameOnly: true))
        let systemBarsScript = scripts.systemBars.replacingOccurrences(of: "__BRIDGE_CLIPBOARD_TOKEN__", with: clipboardToken)
        configuration.userContentController.addUserScript(WKUserScript(source: systemBarsScript, injectionTime: .atDocumentEnd, forMainFrameOnly: true))
        let web = WKWebView(frame: .zero, configuration: configuration); self.web = web; web.scrollView.contentInsetAdjustmentBehavior = .never; web.navigationDelegate = self; web.uiDelegate = self; web.allowsBackForwardNavigationGestures = true; web.customUserAgent = nil; page.addArrangedSubview(web); gatewayMenuTop = gatewayMenu.topAnchor.constraint(equalTo: web.topAnchor, constant: 4); gatewayMenuTop?.isActive = true; loadWithRecovery(web, url: url, address: address, ticket: generation)
        let observer = UITapGestureRecognizer()
        observer.delegate = self
        web.addGestureRecognizer(observer)
        let ticket = generation
        let deadline = DispatchWorkItem { [weak self, weak web] in
            guard let self, let web, ticket == self.generation, self.web === web, self.connectionError == nil else { return }
            self.connectionDeadline = nil; web.stopLoading(); self.showConnectionError(status: nil); self.recoverConnection()
        }
        connectionDeadline = deadline; DispatchQueue.main.asyncAfter(deadline: .now() + 30, execute: deadline)
        if savedHome {
            watchSavedArchive(address, deadline: deadline) { [weak self, weak web] in
                guard let self, let web else { return false }
                return self.web === web && !self.pageReady && self.requestedRoute == url
            }
        }
        web.scrollView.pinchGestureRecognizer?.isEnabled = false
    }
    @objc private func refresh() { routeAttempted = false; if !cloudView,documentAddress != origin,let uri=web?.url,GatewayURL.same(uri,documentAddress),let next=URL(string:origin+uri.absoluteString.dropFirst(documentAddress.count)){connect(next,address:origin);return};if let web { nativeMainNavigation = web.url.map { (web, generation, $0.absoluteString, .reload) }; web.reload() } }
    func webView(_ webView: WKWebView, decidePolicyFor response: WKNavigationResponse, decisionHandler: @escaping (WKNavigationResponsePolicy) -> Void) {
        if webView === offlineReader {
            decisionHandler(response.isForMainFrame && OfflineReaderResources.isDocument(response.response.url) ? .allow : .cancel)
            return
        }
        let status = (response.response as? HTTPURLResponse)?.statusCode ?? 0
        if let peer=peerViews[webView] {decisionHandler((response.response.url?.absoluteString.components(separatedBy:"#").first==peer.next+"/mobile-channel" && status==200) ? .allow:.cancel);return}
        if webView === web, response.isForMainFrame {
            recentDocumentFailed = status < 200 || status >= 400
            if recentDocumentFailed { recentAuthenticated = false }
        }
        let recover = webView === web && response.isForMainFrame && response.response.url.map { GatewayURL.same($0, documentAddress) } == true && ConnectionDiscovery.retryableStatus(status)
        // Tunnel and proxy error pages (e.g. Cloudflare 1033/530) carry no gateway navigation; keep the way back native.
        decisionHandler(recover ? .cancel : .allow)
        if recover { showConnectionError(status: status); recoverConnection() }
    }
    func webView(_ webView: WKWebView, decidePolicyFor action: WKNavigationAction, decisionHandler: @escaping (WKNavigationActionPolicy) -> Void) {
        guard let url = action.request.url else { decisionHandler(.cancel); return }
        if webView === offlineReader {
            decisionHandler(action.targetFrame?.isMainFrame == true && OfflineReaderResources.isDocument(url) ? .allow : .cancel)
            return
        }
        if let peer=peerViews[webView]{decisionHandler(action.request.url?.absoluteString==peer.document ? .allow:.cancel);return}
        if webView===web,action.sourceFrame.isMainFrame,action.targetFrame==nil,let peer=pendingPeer,url.absoluteString==peer.document{decisionHandler(.allow);return}
        if action.targetFrame?.isMainFrame == false {
            decisionHandler(isIsolatedShell(url) ? .allow : .cancel); return
        }
        if action.targetFrame?.isMainFrame == true, nativeMainNavigation?.web === webView {
            let expected = nativeMainNavigation
            nativeMainNavigation = nil
            if !action.sourceFrame.isMainFrame {
                guard action.navigationType == expected?.navigationType, expected?.generation == generation,
                      expected?.url == url.absoluteString, GatewayURL.same(url, documentAddress) else { decisionHandler(.cancel); return }
            }
        } else if !action.sourceFrame.isMainFrame { decisionHandler(.cancel); return }
        if isIsolatedShell(url) { decisionHandler(.cancel); return }
        if url.absoluteString == "codexbridge://home", action.sourceFrame.isMainFrame, action.navigationType == .linkActivated, let source = webView.url, GatewayURL.same(source, documentAddress) { decisionHandler(.cancel); home(); return }
        if webView === web, action.navigationType == .linkActivated, action.sourceFrame.isMainFrame,
           let source = webView.url, GatewayURL.same(source, documentAddress), isArtifact(url) {
            decisionHandler(.cancel); downloadArtifact(action.request); return
        }
        if GatewayURL.same(url, documentAddress) {
            if action.targetFrame == nil { decisionHandler(.cancel); loadNative(webView, action.request) }
            else { decisionHandler(.allow) }
            return
        }
        decisionHandler(.cancel)
        if action.navigationType == .linkActivated, ["http", "https"].contains(url.scheme ?? "") {
            let a = UIAlertController(title: MobileStrings.text("在浏览器打开外部链接？"), message: url.host, preferredStyle: .alert); a.addAction(UIAlertAction(title: MobileStrings.text("取消"), style: .cancel)); a.addAction(UIAlertAction(title: MobileStrings.text("打开"), style: .default) { _ in UIApplication.shared.open(url) }); present(a, animated: true)
        }
    }
    func webView(_ webView: WKWebView, didStartProvisionalNavigation navigation: WKNavigation!) {
        if webView === web { replyReader.stop(); pageReady = false; recentDocumentFailed = false; recentAuthenticated = false; resetOfflineDocument() }
    }
    func webView(_ webView: WKWebView, didCommit navigation: WKNavigation!) {
        guard webView === web, connectionError == nil, let url = webView.url, GatewayURL.same(url, documentAddress) else { return }
        updateGatewayMenu("closed")
        channelTicket+=1;rollbackPeer()
        connectionDeadline?.cancel(); connectionDeadline = nil; hideEntryProgress();subtitle.isHidden = true
        syncWebTheme()
    }
    func webView(_ webView: WKWebView, didFinish navigation: WKNavigation!) {
        if let peer=peerViews[webView]{
            if pendingPeer===peer,webView.url?.absoluteString==peer.document{
                webView.evaluateJavaScript(routeScript+";window.BridgeChannelLink.worker("+peer.arguments([documentAddress,peer.nonce,peer.device])+")",completionHandler:nil)
            }
            return
        }
        if nativeMainNavigation?.web === webView { nativeMainNavigation = nil }; guard webView === web, connectionError == nil, let url = webView.url, GatewayURL.same(url, documentAddress) else { return }; hideEntryProgress();pageReady=true;subtitle.isHidden = true; registerNativePush(); rememberConnection(); rememberRecentConnection()
        cloudEntrySelection = nil
        if let fragment = cloudPendingFragment, let target = URL(string: documentAddress + "/#" + fragment) {
            cloudPendingFragment = nil; loadNative(webView, URLRequest(url: target)); return
        }
        if cloudView { CloudDiagnostics.record("web.document", "loaded"); sync() }
        syncWebTheme(); pushOfflineState()
        if let snapshot = pendingStorage, let encoded = try? JSONEncoder().encode(snapshot) { pendingStorage = nil; webView.evaluateJavaScript("(()=>{const data=JSON.parse(" + String(decoding:encoded,as:UTF8.self) + ");if(data.version===2){window.BridgeMobileHandoff?.restore(data);return;}for(const [k,v] of Object.entries(data))if(typeof v==='string')localStorage.setItem(k,v);location.reload();})()", completionHandler: nil) }
    }
    func webView(_ webView: WKWebView, didFailProvisionalNavigation navigation: WKNavigation!, withError error: Error) {
        if webView === offlineReader { offlineLoadFailed(); return }
        if nativeMainNavigation?.web === webView { nativeMainNavigation = nil }
        guard webView === web, connectionError == nil else { return }
        let failure = error as NSError
        guard failure.domain != NSURLErrorDomain || failure.code != NSURLErrorCancelled else { return }
        if !pageReady {
            subtitle.isHidden = false
            subtitle.text = MobileStrings.text("连接失败，请检查电脑和地址后刷新")
        }
        let retryable = failure.domain == NSURLErrorDomain && [
            NSURLErrorTimedOut, NSURLErrorCannotFindHost, NSURLErrorCannotConnectToHost,
            NSURLErrorNetworkConnectionLost, NSURLErrorDNSLookupFailed, NSURLErrorNotConnectedToInternet
        ].contains(failure.code)
        showConnectionError(status: nil, retryable: retryable)
        if retryable { recoverConnection() }
    }
    private func showConnectionError(status: Int?, retryable: Bool = true) {
        guard connectionError == nil, let route = requestedRoute else { return }
        if pageReady, web != nil {
            notifyWebNetwork(false)
            return
        }
        pendingEntry=nil;connectionDeadline?.cancel(); connectionDeadline = nil
        hideEntryProgress();let address = origin, ticket = generation
        updateSystemBars(reset: true); web?.isHidden = true; subtitle.isHidden = true; gatewayMenu.isHidden = true
        let container = UIView(); page.addArrangedSubview(container); connectionError = container; let content = scrollContent(in: container)
        let visual = UIImageView(image: UIImage(systemName: "wifi.exclamationmark")); visual.tintColor = .secondaryLabel; visual.contentMode = .scaleAspectFit; visual.heightAnchor.constraint(equalToConstant: 48).isActive = true
        let heading = label(MobileStrings.text("暂时无法连接电脑"), size: 22, weight: .semibold); heading.textAlignment = .center
        let hint = label(MobileStrings.text("网关暂时无法访问。请检查电脑和网络后重试，或返回电脑列表。"), secondary: true); hint.textAlignment = .center
        let detail = label(computerName(address) + (status.map { " · HTTP \($0)" } ?? ""), size: 13, secondary: true); detail.textAlignment = .center
        let hero = column(spacing: 12); [visual, heading, hint, detail].forEach(hero.addArrangedSubview); hero.setCustomSpacing(20, after: visual)
        content.addArrangedSubview(hero)
        content.addArrangedSubview(card([button(MobileStrings.text("重试"), symbol: "arrow.clockwise", primary: true) { [weak self] in
            guard let self, ticket == self.generation else { return }
            if let cloud = self.cloudConnection { self.retryCloudEntry(cloud) }
            else if self.saved.contains(address) { self.openComputer(address,route) }
        }, button(MobileStrings.text("离线聊天"), symbol: "tray.full") { [weak self] in self?.offlineList(address)
        }, button(MobileStrings.text("管理这台电脑"),symbol:"slider.horizontal.3"){[weak self] in
            if self?.cloudView == true { self?.cloudDirectory() } else { self?.manageComputer(address) }
        }, button(MobileStrings.text("返回电脑列表"), symbol: "desktopcomputer") { [weak self] in self?.home() }]))
        if retryable { recoverFailedEntry() }
    }
    func webViewWebContentProcessDidTerminate(_ webView: WKWebView) {
        if webView === offlineReader, let id = readerAccount?.id { closeOfflineReader(id) }
    }
    func webView(_ webView: WKWebView, didFail navigation: WKNavigation!, withError error: Error) {
        if webView === offlineReader { offlineLoadFailed(); return }
        if nativeMainNavigation?.web === webView { nativeMainNavigation = nil }
        guard webView === web else { return }
        recoverConnection()
    }
    func webView(_ webView: WKWebView, runJavaScriptAlertPanelWithMessage message: String, initiatedByFrame frame: WKFrameInfo, completionHandler: @escaping () -> Void) { guard frame.isMainFrame else { completionHandler(); return }; let a = UIAlertController(title: nil, message: message, preferredStyle: .alert); a.addAction(UIAlertAction(title: MobileStrings.text("好"), style: .default) { _ in completionHandler() }); present(a, animated: true) }
    func webView(_ webView: WKWebView, runJavaScriptConfirmPanelWithMessage message: String, initiatedByFrame frame: WKFrameInfo, completionHandler: @escaping (Bool) -> Void) { guard frame.isMainFrame else { completionHandler(false); return }; let a = UIAlertController(title: nil, message: message, preferredStyle: .alert); a.addAction(UIAlertAction(title: MobileStrings.text("取消"), style: .cancel) { _ in completionHandler(false) }); a.addAction(UIAlertAction(title: MobileStrings.text("确认"), style: .default) { _ in completionHandler(true) }); present(a, animated: true) }
    func webView(_ webView: WKWebView, runJavaScriptTextInputPanelWithPrompt prompt: String, defaultText: String?, initiatedByFrame frame: WKFrameInfo, completionHandler: @escaping (String?) -> Void) {
        guard webView===web else{completionHandler(nil);return}
        let library = prompt == "codexbridge-voice:" + clipboardToken
        if library || prompt == "codexbridge-read-aloud:" + clipboardToken {
            guard pageReady, connectionError == nil, offlineForeground, frame.isMainFrame,
                  let source = frame.request.url, GatewayURL.same(source, documentAddress), GatewayURL.apiPath(source, documentAddress) == "/",
                  let current = webView.url, GatewayURL.same(current, documentAddress), GatewayURL.apiPath(current, documentAddress) == "/",
                  let value = defaultText else { completionHandler(nil); return }
            let token = clipboardToken, document = offlineDocument
            if library {
                if voiceLibrary == nil {
                    let valid = { [weak self, weak webView] in
                        guard let self, let webView, self.web === webView, self.offlineForeground,
                              self.connectionError == nil, self.pageReady, self.clipboardToken == token,
                              self.offlineDocument == document, let url = webView.url else { return false }
                        return GatewayURL.same(url, self.documentAddress) && GatewayURL.apiPath(url, self.documentAddress) == "/"
                    }
                    voiceLibrary = VoiceLibrary(present: { [weak self] picker in
                        guard let self, valid(), self.presentedViewController == nil else { return false }
                        self.present(picker, animated: true)
                        return true
                    }, current: valid, emit: { [weak webView] id, kind, data in
                        guard valid() else { return }
                        webView?.callAsyncJavaScript("window.BridgeVoiceDevice?.receive(id,kind,data)",
                            arguments: ["id":id,"kind":kind,"data":data], in: nil, in: .page) { _ in }
                    })
                }
                let tapped = lastVoiceTouch.map { ProcessInfo.processInfo.systemUptime - $0 < 1.6 } ?? false
                lastVoiceTouch = nil
                completionHandler(voiceLibrary?.command(value, tapped: tapped) == true ? "queued" : nil)
                return
            }
            let accepted = replyReader.command(value) { [weak self, weak webView] id, status, position, duration in
                guard let self, let webView, self.web === webView, self.offlineForeground, self.pageReady,
                      self.clipboardToken == token, self.offlineDocument == document,
                      let page = webView.url, GatewayURL.same(page, self.documentAddress),
                      GatewayURL.apiPath(page, self.documentAddress) == "/" else { return }
                // Token is a UUID, id is decimal and status comes from the native delegate.
                webView.evaluateJavaScript("window.BridgeDeviceReading?.receive('\(token)','\(id)','\(status)',\(position),\(duration))")
            }
            completionHandler(accepted)
            return
        }
        if prompt == "codexbridge-download:" + clipboardToken {
            guard pageReady, connectionError == nil, UIApplication.shared.applicationState == .active, frame.isMainFrame,
                  cloudConnection?.origin == documentAddress || directBase == documentAddress,
                  let source = frame.request.url, GatewayURL.same(source, documentAddress), GatewayURL.apiPath(source, documentAddress) == "/",
                  let current = webView.url, GatewayURL.same(current, documentAddress), GatewayURL.apiPath(current, documentAddress) == "/",
                  let value = defaultText, value.utf8.count <= 16384, let target = URL(string: value), isArtifact(target)
            else { completionHandler(nil); return }
            downloadArtifact(URLRequest(url: target))
            completionHandler("queued"); return
        }
        if prompt == "codexbridge-offline:" + clipboardToken {
            guard connectionError == nil, offlineForeground, frame.isMainFrame,
                  let source = frame.request.url, GatewayURL.same(source, documentAddress), GatewayURL.apiPath(source, documentAddress) == "/",
                  let current = webView.url, GatewayURL.same(current, documentAddress), GatewayURL.apiPath(current, documentAddress) == "/",
                  let value = defaultText, value.utf8.count <= 2_000_000,
                  let event = try? JSONSerialization.jsonObject(with: Data(value.utf8)) as? [String: Any],
                  let id = event["requestId"] as? String, id.range(of: "^[0-9]{1,16}$", options: .regularExpression) != nil
            else { completionHandler(nil); return }
            completionHandler("queued")
            offlineCommand(event, id: id, web: webView)
            return
        }
        if prompt == "codexbridge-display:" + clipboardToken {
            guard connectionError == nil, UIApplication.shared.applicationState == .active, frame.isMainFrame,
                  let source = frame.request.url, GatewayURL.same(source, documentAddress),
                  let current = webView.url, GatewayURL.same(current, documentAddress),
                  let value = defaultText, let data = value.data(using: .utf8),
                  let command = try? JSONSerialization.jsonObject(with: data) as? [String:Any],
                  let requestID = command["id"] as? String, requestID.range(of: "^[0-9]+$", options: .regularExpression) != nil,
                  let identity = cloudConnection?.archiveOrigin ?? gatewayIdentity(origin) else { completionHandler(nil); return }
            let address = documentAddress, screen = generation, token = clipboardToken
            // The old global `cloud` prefix cannot identify which computer last
            // saved a preference. Keep it untouched; new fallback is per device.
            let cloudDisplay = cloudConnection.map { $0.archiveOrigin + "\0cloud" }
            let displayGateway = cloudConnection.flatMap { defaults.string(forKey: "display-gateway:" + $0.archiveOrigin) }
            completionHandler("queued")
            DisplayStorage.queue.async {
                var result: Any = NSNull(); var ok = false
                if let cloudDisplay {
                    do { result = try DisplayStorage.execute(binding: cloudDisplay, gateway: displayGateway, command: command); ok = true } catch {}
                } else if let credential = DeviceBinding.load(GatewayChannels.vault(identity)) {
                    do { result = try DisplayStorage.execute(binding: identity + "\0" + credential.token, command: command); ok = true } catch {}
                }
                let response: [String:Any] = ["id":requestID,"ok":ok,"value":result]
                guard let encoded = try? JSONSerialization.data(withJSONObject: response), let json = String(data: encoded, encoding: .utf8) else { return }
                DispatchQueue.main.async { [weak self, weak webView] in
                    guard let self, let webView, webView === self.web, screen == self.generation, token == self.clipboardToken,
                          UIApplication.shared.applicationState == .active, let current = webView.url, GatewayURL.same(current,address) else { return }
                    webView.evaluateJavaScript("window.BridgeMobileStorage?.receive('" + token + "'," + json + ")")
                }
            }; return
        }
        if prompt == "codexbridge-upload-source:" + clipboardToken {
            guard webView === web, connectionError == nil, UIApplication.shared.applicationState == .active,
                  frame.isMainFrame, let source = frame.request.url, GatewayURL.same(source, documentAddress),
                  let current = webView.url, GatewayURL.same(current, documentAddress), presentedViewController == nil,
                  let value = defaultText, ["photos", "files", "photos-images"].contains(value) else { completionHandler(nil); return }
            uploadSource = (value, Date()); completionHandler("selected"); return
        }
        if prompt == "codexbridge-uu:" + clipboardToken {
            if connectionError == nil, UIApplication.shared.applicationState == .active, frame.isMainFrame,
               let source = frame.request.url, GatewayURL.same(source, documentAddress),
               let current = webView.url, GatewayURL.same(current, documentAddress),
               let command = defaultText, ["read","retry"].contains(command) {
                if command == "retry", saved.contains(origin) { uuAvailability = "checking"; rememberConnection() }
                completionHandler(uuContext() ? uu.settings("read") : "{\"supported\":false,\"availability\":\"" + uuAvailability + "\"}")
                return
            }
            guard uuContext(), UIApplication.shared.applicationState == .active, frame.isMainFrame,
                  let source = frame.request.url, GatewayURL.same(source, documentAddress),
                  let command = defaultText, ["enable","disable","forget"].contains(command) else { completionHandler(nil); return }
            completionHandler(uu.settings(command)); return
        }
        if prompt == "codexbridge-theme:" + clipboardToken {
            guard webView === web, connectionError == nil, UIApplication.shared.applicationState == .active,
                  frame.isMainFrame, let source = frame.request.url, GatewayURL.same(source, documentAddress),
                  let current = webView.url, GatewayURL.same(current, documentAddress),
                  let value = defaultText, ["system", "light", "dark"].contains(value) else { completionHandler(nil); return }
            defaults.set(value, forKey: "settingsTheme"); completionHandler("saved"); applyTheme(); return
        }
        if prompt == "codexbridge-system-bars:" + clipboardToken {
            guard webView === web, UIApplication.shared.applicationState == .active, frame.isMainFrame,
                  let source = frame.request.url, GatewayURL.same(source, documentAddress),
                  let current = webView.url, GatewayURL.same(current, documentAddress),
                  let text = defaultText, text.utf16.count < 100, let data = text.data(using: .utf8),
                  let colors = try? JSONSerialization.jsonObject(with: data) as? [String: String],
                  let top = Self.barColor(colors["top"]), let bottom = Self.barColor(colors["bottom"]) else { completionHandler(nil); return }
            updateSystemBars(top: top, bottom: bottom); completionHandler("saved"); return
        }
        if prompt == "codexbridge-modal:" + clipboardToken {
            guard webView === web, connectionError == nil, UIApplication.shared.applicationState == .active,
                  frame.isMainFrame, let source = frame.request.url, GatewayURL.same(source, documentAddress),
                  let current = webView.url, GatewayURL.same(current, documentAddress),
                  let state = defaultText, ["open", "closed", "immersive"].contains(state) else { completionHandler(nil); return }
            updateGatewayMenu(state)
            completionHandler("saved"); return
        }
        if prompt == "codexbridge-channels:" + clipboardToken {
            guard web === webView,frame.isMainFrame,UIApplication.shared.applicationState == .active,
                  let src=frame.request.url,GatewayURL.same(src, documentAddress),let page=webView.url,GatewayURL.same(page, documentAddress) else{completionHandler(nil);return}
            if let peer=pendingPeer,defaultText=="ready:"+peer.nonce {
                let token=clipboardToken,screen=generation,address=documentAddress
                commitPeer(peer,eligible:{self.web===webView && self.generation==screen && self.clipboardToken==token &&
                    self.documentAddress==address && UIApplication.shared.applicationState == .active &&
                    webView.url==page && !webView.isLoading && webView.url.map{GatewayURL.same($0,address)}==true},reply:completionHandler)
                return
            }
            if let cmd=defaultText,let answer=channelCommand(cmd){completionHandler(answer);return}
            if defaultText=="settled"{let retry=deferredRoute;deferredRoute=nil;retry?()}
            else if defaultText=="probe"{checkChannels(failure:false,inspect:true)}
            else if let choice=defaultText,choice.hasPrefix("pick:"){checkChannels(failure:false,forced:String(choice.dropFirst(5)))}
            completionHandler(channelMenu());return
        }
        if prompt == "codexbridge-channel-failure:" + clipboardToken {
            if webView === web, frame.isMainFrame, let source = frame.request.url, GatewayURL.same(source, documentAddress) { checkChannels(failure:true) }
            completionHandler(""); return
        }
        if prompt == "codexbridge-logout:" + clipboardToken {
            guard webView === web, UIApplication.shared.applicationState == .active, frame.isMainFrame,
                  let source = frame.request.url, GatewayURL.same(source, documentAddress),
                  let current = webView.url, GatewayURL.same(current, documentAddress) else { completionHandler(nil); return }
            if #available(iOS 16.2, *) { LiveActivityController.shared.disconnect(origin) }
            retireInboxBaseline(cloudArchive(documentAddress))
            markOfflineStatus(cloudArchive(documentAddress), "loggedOut")
            if cloudView { completionHandler("cleared"); home(); return }
            bindingRevision += 1
            directPushDocument = nil
            clearChannels(origin);DeviceBinding.clear(origin)
            binding(origin) { cookie in if let cookie { WKWebsiteDataStore.default().httpCookieStore.delete(cookie) } }
            completionHandler("cleared"); return
        }
        if prompt == "codexbridge-auth-lost:" + clipboardToken {
            guard webView === web, UIApplication.shared.applicationState == .active, frame.isMainFrame,
                  let source = frame.request.url, GatewayURL.same(source, documentAddress),
                  let current = webView.url, GatewayURL.same(current, documentAddress), !authLossAttempted,
                  let target = URL(string: documentAddress + "/") else { completionHandler(nil); return }
            if #available(iOS 16.2, *) { LiveActivityController.shared.disconnect(origin) }
            if cloudView { markOfflineStatus(origin, "unknownRejected"); completionHandler("closed"); home(); return }
            authLossAttempted = true; loadWithRecovery(webView, url: target, address: origin, ticket: generation)
            completionHandler("recovering"); return
        }
        if prompt == "codexbridge-session:" + clipboardToken {
            guard webView === web, UIApplication.shared.applicationState == .active, frame.isMainFrame,
                  let source = frame.request.url, GatewayURL.same(source, documentAddress),
                  let current = webView.url, GatewayURL.same(current, documentAddress) else { completionHandler(nil); return }
            authLossAttempted = false; recentAuthenticated = true; rememberRecentConnection()
            if let directBase { rememberDirect(directBase,view:webView) }
            else { rememberConnection() }
            completionHandler("saved"); return
        }
        if prompt == "codexbridge-language:" + clipboardToken {
            guard webView === web, frame.isMainFrame, let source = frame.request.url, GatewayURL.same(source, documentAddress),
                  let current = webView.url, GatewayURL.same(current, documentAddress), let language = defaultText else { completionHandler(nil); return }
            if language.isEmpty { completionHandler(MobileStrings.language); return }
            guard ["zh", "en"].contains(language) else { completionHandler(nil); return }
            defaults.set(language, forKey: "bridge-language")
            updateGatewayMenu(); completionHandler("saved"); return
        }
        guard prompt == "codexbridge-copy:" + clipboardToken, webView === web,
              UIApplication.shared.applicationState == .active, frame.isMainFrame,
              let source = frame.request.url, GatewayURL.same(source, documentAddress),
              let current = webView.url, GatewayURL.same(current, documentAddress),
              let text = defaultText, text.utf16.count <= 262144 else { completionHandler(nil); return }
        UIPasteboard.general.string = text
        completionHandler("copied")
    }
    private static func barColor(_ value: String?) -> UIColor? {
        guard let value, value.range(of: "^#[0-9a-fA-F]{6}$", options: .regularExpression) != nil,
              let rgb = UInt32(value.dropFirst(), radix: 16) else { return nil }
        return UIColor(red: CGFloat((rgb >> 16) & 255) / 255, green: CGFloat((rgb >> 8) & 255) / 255, blue: CGFloat(rgb & 255) / 255, alpha: 1)
    }
    private func updateSystemBars(top: UIColor = .systemGroupedBackground, bottom: UIColor = .systemGroupedBackground, reset: Bool = false) {
        view.backgroundColor = bottom; topBackground.backgroundColor = top
        let appearance = UINavigationBarAppearance(); appearance.configureWithOpaqueBackground()
        appearance.backgroundColor = top; appearance.shadowColor = .clear
        navigationController?.navigationBar.standardAppearance = appearance
        navigationController?.navigationBar.scrollEdgeAppearance = appearance
        var red: CGFloat = 0, green: CGFloat = 0, blue: CGFloat = 0, alpha: CGFloat = 0
        top.resolvedColor(with: traitCollection).getRed(&red, green: &green, blue: &blue, alpha: &alpha)
        pageStatusBarStyle = reset ? .default : (red * 0.299 + green * 0.587 + blue * 0.114 >= 0.5 ? .darkContent : .lightContent)
        setNeedsStatusBarAppearanceUpdate(); navigationController?.setNeedsStatusBarAppearanceUpdate()
    }
    private func isArtifact(_ url: URL) -> Bool {
        guard let document = web?.url, let scope = DownloadManager.documentScope(document, origin: documentAddress) else { return false }
        return DownloadManager.allows(url, origin: documentAddress, scope: scope)
    }
    private func isIsolatedShell(_ url: URL) -> Bool {
        url.absoluteString == documentAddress + "/html-preview-shell" || url.absoluteString == documentAddress + "/mermaid-render-shell" || url.absoluteString == documentAddress + "/visualize-shell"
    }
    private func downloadArtifact(_ request: URLRequest) {
        guard !downloadState.busy else { downloadPanel.expand(); info(MobileStrings.text("已有下载进行中，请稍候")); return }
        guard let url = request.url, let document = web?.url,
              let scope = DownloadManager.documentScope(document, origin: documentAddress),
              DownloadManager.allows(url, origin: documentAddress, scope: scope) else { return }
        let address = cloudConnection?.origin ?? origin
        guard let physical=URL(string:address+url.absoluteString.dropFirst(documentAddress.count)) else{return}
        downloadPanel.expand(); downloads.start(physical, origin: address, scope: address + scope.dropFirst(documentAddress.count))
    }
    private func openDownload() {
        guard downloadState.phase == .complete, let file = downloadState.file, presentedViewController == nil else { return }
        let document = UIDocumentInteractionController(url: file)
        document.delegate = self; openDocument = document
        // The menu transfers the document to the receiving app; the active task retains its source.
        if !document.presentOpenInMenu(from: downloadPanel.bounds, in: downloadPanel, animated: true),
           !document.presentPreview(animated: true) {
            openDocument = nil; info(MobileStrings.text("暂无可打开此文件的应用"))
        }
    }
    private static func offlineAttachmentName(_ event: [String: Any]) -> String {
        DownloadManager.filename(String((event["name"] as? String ?? "").prefix(256)))
    }
    private func openOfflineAttachment(_ file: URL, current: () -> Bool) -> Bool {
        guard current(), presentedViewController == nil else {
            try? FileManager.default.removeItem(at: file.deletingLastPathComponent())
            return false
        }
        let document = UIDocumentInteractionController(url: file)
        document.delegate = self
        offlineAttachmentDocument = document
        if document.presentPreview(animated: true) || document.presentOpenInMenu(from: view.bounds, in: view, animated: true) { return true }
        closeOfflineAttachment(document)
        return false
    }
    private func closeOfflineAttachment(_ document: UIDocumentInteractionController) {
        guard document === offlineAttachmentDocument else { return }
        if let file = document.url { try? FileManager.default.removeItem(at: file.deletingLastPathComponent()) }
        offlineAttachmentDocument = nil
    }
    func documentInteractionControllerDidEndPreview(_ controller: UIDocumentInteractionController) { closeOfflineAttachment(controller) }
    func documentInteractionControllerDidDismissOpenInMenu(_ controller: UIDocumentInteractionController) { closeOfflineAttachment(controller) }
    func documentInteractionControllerViewControllerForPreview(_ controller: UIDocumentInteractionController) -> UIViewController { self }
    private func saveDownload() {
        guard downloadState.phase == .complete, let file = downloadState.file, presentedViewController == nil else { return }
        let picker = UIDocumentPickerViewController(forExporting: [file], asCopy: true); picker.delegate = self
        exportPicker = picker
        present(picker, animated: true)
    }
    // Older iOS versions keep WebKit's built-in uploader. iOS 18.4+ supports
    // an explicit document picker with readable, imported copies and multi-selection.
    // Xcode 16.3 (Swift 6.1) is the first SDK that declares this iOS API.
    #if compiler(>=6.1)
    @available(iOS 18.4, *)
    func webView(_ webView: WKWebView, runOpenPanelWith parameters: WKOpenPanelParameters, initiatedByFrame frame: WKFrameInfo, completionHandler: @escaping @MainActor @Sendable ([URL]?) -> Void) {
        guard webView === web, frame.isMainFrame, let source = frame.request.url, GatewayURL.same(source, documentAddress),
              let current = webView.url, GatewayURL.same(current, documentAddress), presentedViewController == nil else { completionHandler(nil); return }
        let uploadKind = uploadSource.flatMap { Date().timeIntervalSince($0.at) < 2 ? $0.name : nil }
        finishUpload(nil)
        uploadCompletion = completionHandler; uploadGeneration = generation
        if uploadKind == "photos" || uploadKind == "photos-images" {
            var config = PHPickerConfiguration(); config.preferredAssetRepresentationMode = .compatible; if uploadKind == "photos-images" { config.filter = .images }; config.selectionLimit = parameters.allowsMultipleSelection ? 10 : 1
            let picker = PHPickerViewController(configuration: config); picker.delegate = self
            mediaPicker = picker; present(picker, animated: true); picker.presentationController?.delegate = self; return
        }
        let picker = UIDocumentPickerViewController(forOpeningContentTypes: [.item], asCopy: true)
        picker.allowsMultipleSelection = parameters.allowsMultipleSelection; picker.delegate = self
        uploadPicker = picker; uploadCompletion = completionHandler; uploadGeneration = generation
        present(picker, animated: true); picker.presentationController?.delegate = self
    }
    #endif
    private func finishUpload(_ urls: [URL]?) {
        let completion = uploadCompletion; uploadCompletion = nil; uploadPicker = nil; mediaPicker = nil; uploadSource = nil; uploadTicket = UUID()
        completion?(urls)
    }
    func presentationControllerDidDismiss(_ presentationController: UIPresentationController) {
        let picker = presentationController.presentedViewController
        if picker === cloudPage { cloudDirectoryClosed() }
        if picker === uploadPicker || picker === mediaPicker { finishUpload(nil) }
    }
    private func mediaUploadFolder() throws -> URL {
        if let folder = mediaUploadDirectory { return folder }
        let folder = FileManager.default.temporaryDirectory.appendingPathComponent("BridgeUpload-" + UUID().uuidString, isDirectory: true)
        try FileManager.default.createDirectory(at: folder, withIntermediateDirectories: true)
        mediaUploadDirectory = folder; return folder
    }
    func picker(_ picker: PHPickerViewController, didFinishPicking results: [PHPickerResult]) {
        guard picker === mediaPicker else { picker.dismiss(animated: true); return }
        let ticket = uploadTicket
        guard !results.isEmpty, let folder = try? mediaUploadFolder() else {
            picker.dismiss(animated: true) { if ticket == self.uploadTicket { self.finishUpload(nil) } }; return
        }
        picker.dismiss(animated: true)
        Task { @MainActor in
            var urls = [URL]()
            for result in results {
                let provider = result.itemProvider
                guard let type = provider.registeredTypeIdentifiers.first(where: { UTType($0)?.conforms(to: .image) == true || UTType($0)?.conforms(to: .movie) == true }) else { continue }
                let saved: URL? = await withCheckedContinuation { continuation in
                    provider.loadFileRepresentation(forTypeIdentifier: type) { url, _ in
                        guard let url else { continuation.resume(returning: nil); return }
                        let destination = folder.appendingPathComponent(UUID().uuidString).appendingPathExtension(url.pathExtension)
                        do { try FileManager.default.copyItem(at: url, to: destination); continuation.resume(returning: destination) }
                        catch { continuation.resume(returning: nil) }
                    }
                }
                if let saved { urls.append(saved) }
            }
            guard ticket == uploadTicket, uploadGeneration == generation, let current = web?.url, GatewayURL.same(current, documentAddress) else {
                for url in urls { try? FileManager.default.removeItem(at: url) }; return
            }
            if urls.count == results.count { finishUpload(urls) }
            else { for url in urls { try? FileManager.default.removeItem(at: url) }; finishUpload(nil); info(MobileStrings.text("无法读取所选文件，请从系统文件选择器重新选择。")) }
        }
    }
    func documentPicker(_ controller: UIDocumentPickerViewController, didPickDocumentsAt urls: [URL]) {
        if controller === exportPicker { exportPicker = nil; if !urls.isEmpty { downloads.markSaved() }; return }
        guard controller === uploadPicker else { return }
        guard uploadGeneration == generation, let current = web?.url, GatewayURL.same(current, documentAddress) else { finishUpload(nil); return }
        guard !urls.isEmpty, urls.allSatisfy({ $0.isFileURL && FileManager.default.isReadableFile(atPath: $0.path) }) else {
            finishUpload(nil)
            controller.dismiss(animated: true) { self.info(MobileStrings.text("无法读取所选文件，请从系统文件选择器重新选择。")) }
            return
        }
        finishUpload(urls)
    }
    func documentPickerWasCancelled(_ controller: UIDocumentPickerViewController) {
        if controller === uploadPicker { finishUpload(nil) }
        if controller === exportPicker { exportPicker = nil }
    }
    func openLink(_ url: URL) {
        if let result = uu.callback(url) { if !result.isEmpty { routeNotice(MobileStrings.text(result)) }; return }
        guard let c = URLComponents(url: url, resolvingAgainstBaseURL: false), c.scheme == "codexbridge", c.host == "open" else { return }
        let q = c.queryItems ?? []; func get(_ key: String) -> String? { q.first(where: { $0.name == key })?.value }
        guard let original = get("origin"), let thread = get("thread") else { return }
        if cloudArchives[original] != nil { openNotification(original, thread: thread, host: get("host") ?? "local"); return }
        guard saved.contains(activeChannel(original)), let target = try? GatewayURL.chat(activeChannel(original), thread: thread, host: get("host") ?? "local") else { info(MobileStrings.text("请先扫码保存通知对应的电脑，再打开聊天。")); return }
        let address = activeChannel(original)
        connect(target, address: address)
    }
    private static func offlineHTTPRejection(_ value: [String: Any], code: Int) -> String? {
        if let status = value["authStatus"] as? String,
           ["revoked", "expired", "unknownRejected"].contains(status) { return status }
        if code == 401 && (value["code"] as? String == "unauthenticated" || value["authenticated"] as? Bool == false) {
            return "unknownRejected"
        }
        return nil
    }
    private func fetch(address requestedAddress: String? = nil, after: Int? = nil, poll: Int? = nil, route: String = "/api/mobile/events", body: [String: Any]? = nil, csrf: String? = nil, offlineReconnect: Bool = false, _ done: @escaping (Result<[String: Any], Error>) -> Void) {
        let address = requestedAddress ?? origin, ticket = generation
        if let cloud = notificationCloud(address) {
            fetchCloud(cloud, after: after, poll: poll, route: route, body: body, csrf: csrf, done); return
        }
        func valid() -> Bool { ticket == self.generation && (poll.map { self.canFinishInbox($0) } ?? true) }
        var query = after.map { "?after=\(max(0, $0))" } ?? ""
        let seconds = inboxWaitSeconds
        let wait = poll != nil && seconds > 0 ? inboxWaits[address] : nil
        if let wait { query += "&wait=\(seconds)&streamId=\(wait.stream)&revision=\(wait.revision)" }
        if route == "/api/mobile/events", appUpdates.enabled { query += (query.isEmpty ? "?" : "&") + "appUpdates=1" }
        guard let target = URL(string: address + route + query), !address.isEmpty else { done(.failure(GatewayURL.InvalidURL())); return }
        WKWebsiteDataStore.default().httpCookieStore.getAllCookies { cookies in
            guard valid() else { return }
            guard poll == nil || self.saved.contains(address) else { done(.failure(NSError(domain: "Bridge", code: 401))); return }
            let matching = cookies.filter { cookie in self.cookieMatches(cookie, address: address, discover: route == "/api/auth") }
            guard !matching.isEmpty else { done(.failure(NSError(domain: "Bridge", code: 401, userInfo: [NSLocalizedDescriptionKey: MobileStrings.text("请先连接并登录电脑网关")]))); return }
            var request = URLRequest(url: target); request.setValue(GatewayURL.httpOrigin(address), forHTTPHeaderField: "Origin"); request.setValue(HTTPCookie.requestHeaderFields(with: matching)["Cookie"], forHTTPHeaderField: "Cookie"); request.setValue(MobileClientIdentity.userAgent, forHTTPHeaderField: "User-Agent")
            if wait != nil { request.timeoutInterval = TimeInterval(seconds + 4) }
            if offlineReconnect { request.timeoutInterval = 4 }
            if let poll, self.pollCurrent(poll), route == "/api/mobile/events",
               self.backgroundAlerts, self.notificationSourceEnabled(address),
               self.registeredPush?.address != address {
                request.setValue("request", forHTTPHeaderField: "X-Bridge-Inbox-Receipt")
                request.setValue("1", forHTTPHeaderField: "X-Bridge-Inbox-Followup")
            }
            if let body { request.httpMethod = "POST"; request.httpBody = try? JSONSerialization.data(withJSONObject: body); request.setValue("application/json", forHTTPHeaderField: "Content-Type"); request.setValue(csrf, forHTTPHeaderField: "X-CSRF-Token") }
            let task = self.session.dataTask(with: request) { data, response, error in
                let code = (response as? HTTPURLResponse)?.statusCode
                let result: Result<[String: Any], Error>
                if let error { result = .failure(error) }
                else if code == 200, let data, data.count <= 512000, let value = try? JSONSerialization.jsonObject(with: data) as? [String: Any] { result = .success(value) }
                else if offlineReconnect, code == 401 || code == 403,
                        let response = response as? HTTPURLResponse, response.url == target,
                        response.mimeType == "application/json",
                        let data, data.count <= 8192,
                        let value = (try? JSONSerialization.jsonObject(with: data)) as? [String: Any],
                        let status = Self.offlineHTTPRejection(value, code: code ?? 0) {
                    result = .success(["authenticated": false, "authStatus": status])
                }
                else { result = .failure(NSError(domain: "Bridge", code: code ?? 0, userInfo: [NSLocalizedDescriptionKey: code == 401 || code == 403 ? MobileStrings.text("登录已失效，请重新连接电脑") : MobileStrings.text("请使用配套电脑 Preview，并检查连接")])) }
                DispatchQueue.main.async {
                    guard valid() else { return }
                    if route == "/api/auth", case .success(let auth) = result, auth["authenticated"] as? Bool == true,
                       let name = auth["cookieName"] as? String,
                       name.range(of: #"^codex_mobile_session_[a-f0-9]{24}$"#, options: .regularExpression) != nil {
                        self.defaults.set(name, forKey: "cookieName:" + address)
                    }
                    if poll != nil { self.pollTasks.removeValue(forKey: address) }
                    let response = response as? HTTPURLResponse
                    let headers = response?.allHeaderFields as? [String: String] ?? [:]
                    let renewed = code == 200 && response?.url.map({ GatewayURL.same($0, address) }) == true ? HTTPCookie.cookies(withResponseHeaderFields: headers, for: target).first(where: { cookie in
                        self.cookieMatches(cookie, address: address, discover: route == "/api/auth") && matching.contains(where: { $0.value == cookie.value })
                    }) : nil
                    let store = WKWebsiteDataStore.default().httpCookieStore
                    store.getAllCookies { current in
                        guard valid() else { return }
                        // A response from a removed/replaced login cannot renew its
                        // cookie or commit that account's notification cursor.
                        let selectedName = (try? result.get())?["cookieName"] as? String ?? self.cookieName(address)
                        let bindingCurrent = self.saved.contains(address) && matching.contains(where: { sent in
                            let migrates = sent.name == "codex_mobile_session" && renewed.map { $0.value == sent.value && $0.name == selectedName } == true
                            return (sent.name == selectedName || migrates) && current.contains(where: { $0.name == sent.name && $0.value == sent.value && $0.domain == sent.domain && $0.path == sent.path })
                        })
                        if !bindingCurrent { done(.failure(URLError(.cancelled))); return }
                        guard bindingCurrent, let renewed else { done(result); return }
                        store.setCookie(renewed) {
                            guard valid() else { return }
                            guard poll != nil else { done(result); return }
                            store.getAllCookies { latest in
                                guard valid() else { return }
                                guard self.saved.contains(address), latest.contains(where: { $0.name == renewed.name && $0.value == renewed.value && $0.domain == renewed.domain && $0.path == renewed.path }) else { done(.failure(URLError(.cancelled))); return }
                                done(result)
                            }
                        }
                    }
                }
            }
            if poll != nil { self.pollTasks[address] = task }
            task.resume()
        }
    }
    private func fetchCloud(_ cloud: CloudConnection, after: Int? = nil, poll: Int? = nil, route: String,
                            body: [String: Any]? = nil, csrf: String? = nil,
                            _ done: @escaping (Result<[String: Any], Error>) -> Void) {
        let ticket = generation
        var query = after.map { "?after=\(max(0, $0))" } ?? ""
        if route == "/api/mobile/events", appUpdates.enabled { query += (query.isEmpty ? "?" : "&") + "appUpdates=1" }
        guard let target = URL(string: cloud.origin + route + query), let headers = cloud.headers(for: target) else {
            done(.failure(GatewayURL.InvalidURL())); return
        }
        var request = URLRequest(url: target)
        request.httpShouldHandleCookies = false
        for (field, value) in headers { request.setValue(value, forHTTPHeaderField: field) }
        request.setValue(cloud.origin, forHTTPHeaderField: "Origin")
        request.setValue(MobileClientIdentity.userAgent, forHTTPHeaderField: "User-Agent")
        if let body {
            request.httpMethod = "POST"; request.httpBody = try? JSONSerialization.data(withJSONObject: body)
            request.setValue("application/json", forHTTPHeaderField: "Content-Type"); request.setValue(csrf, forHTTPHeaderField: "X-CSRF-Token")
        }
        let task = inboxSession.dataTask(with: request) { [weak self] data, response, error in
            let code = (response as? HTTPURLResponse)?.statusCode
            let result: Result<[String: Any], Error>
            if let error { result = .failure(error) }
            else if (response as? HTTPURLResponse)?.url == target, code == 200, let data, data.count <= 512000,
                    let value = try? JSONSerialization.jsonObject(with: data) as? [String: Any] { result = .success(value) }
            else { result = .failure(NSError(domain: "Bridge", code: code ?? 0, userInfo: [NSLocalizedDescriptionKey: MobileStrings.text("云连接暂不可用，请重新连接电脑")])) }
            DispatchQueue.main.async {
                guard let self, self.generation == ticket, self.notificationCloud(cloud.archiveOrigin)?.authority == cloud.authority,
                      poll.map({ self.canFinishInbox($0) }) ?? true else { return }
                if poll != nil { self.pollTasks.removeValue(forKey: cloud.archiveOrigin) }
                done(result)
            }
        }
        if poll != nil { pollTasks[cloud.archiveOrigin] = task }
        task.resume()
    }
    private func sheet(_ title: String) -> (UINavigationController, UIStackView) {
        let controller = UIViewController(); controller.title = title; controller.view.backgroundColor = .systemGroupedBackground
        let content = scrollContent(in: controller.view)
        let navigation = UINavigationController(rootViewController: controller)
        navigation.modalPresentationStyle = .pageSheet
        navigation.sheetPresentationController?.detents = [.large()]
        navigation.sheetPresentationController?.prefersGrabberVisible = true
        controller.navigationItem.rightBarButtonItem = UIBarButtonItem(systemItem: .done, primaryAction: UIAction { [weak navigation] _ in navigation?.dismiss(animated: true) })
        present(navigation, animated: true); return (navigation, content)
    }
    private func clearInbox(_ data: [String: Any], address: String, done: @escaping () -> Void) {
        fetch(address: address, route: "/api/auth") { result in
            guard case .success(let auth) = result, let csrf = auth["csrf"] as? String else { self.info(MobileStrings.text("登录已失效，请重新连接电脑")); return }
            self.fetch(address: address, route: "/api/mobile/events/read", body: ["provider": "all", "streamId": data["streamId"] ?? "", "through": data["cursor"] ?? 0], csrf: csrf) { result in
                switch result {
                case .success(let snapshot): self.updateComputerNotifications(snapshot, address: address); done()
                case .failure(let error): self.info(error.localizedDescription)
                }
            }
        }
    }
    @objc private func inbox() {
        let (sheet, content) = sheet(MobileStrings.text("通知"))
        sheet.topViewController?.navigationItem.backButtonTitle = MobileStrings.text("选择电脑")
        let refresh = UIBarButtonItem(systemItem: .refresh, primaryAction: UIAction { [weak self, weak sheet, weak content] _ in
            guard let self, let sheet, let content else { return }
            self.retryCloudNotificationSources()
            self.showInboxComputers(sheet, content: content)
        })
        refresh.accessibilityLabel = MobileStrings.text("刷新状态")
        sheet.topViewController?.navigationItem.leftBarButtonItem = refresh
        showInboxComputers(sheet, content: content, initial: true)
    }
    private func notificationChannel(_ address: String) -> String {
        guard CloudConnection.isArchiveOrigin(address) else { return address }
        let profile = cloudArchives[address]?["profile"]
        return cloudProfiles.first { $0["id"] as? String == profile }.map(profileTitle) ?? MobileStrings.text("云服务")
    }
    private func showInboxComputers(_ sheet: UINavigationController, content: UIStackView, initial: Bool = false) {
        content.arrangedSubviews.forEach { $0.removeFromSuperview() }
        let paired = homeCloudDevices.filter(cloudDevicePaired).compactMap { $0["archiveOrigin"] as? String }
        let choices = ComputerNotificationSummary.sources(notificationOrigins + paired, recent: recentComputers)
        if choices.isEmpty {
            content.addArrangedSubview(label(MobileStrings.text("请先连接并登录电脑"), secondary: true))
            return
        }
        for address in choices {
            let symbol = CloudConnection.isArchiveOrigin(address) ? "icloud" : "desktopcomputer"
            let row = button(computerName(address), symbol: symbol) { [weak self, weak sheet] in
                guard let self, let sheet else { return }
                self.showInbox(address, in: sheet)
            }
            row.contentHorizontalAlignment = .leading
            row.configuration?.subtitle = notificationChannel(address)
            row.configuration?.subtitleLineBreakMode = .byWordWrapping
            row.configuration?.titlePadding = 4
            content.addArrangedSubview(row)
        }
        if initial && choices.count == 1 { showInbox(choices[0], in: sheet, animated: false) }
    }
    private func showInbox(_ address: String, in sheet: UINavigationController, animated: Bool = true) {
        let page = UIViewController()
        page.title = computerName(address)
        page.view.backgroundColor = .systemGroupedBackground
        let content = scrollContent(in: page.view)
        let refresh = UIBarButtonItem(systemItem: .refresh, primaryAction: UIAction { [weak self, weak sheet, weak content] _ in
            guard let self, let sheet, let content else { return }
            self.loadInbox(address, in: sheet, content: content)
        })
        refresh.accessibilityLabel = MobileStrings.text("刷新状态")
        page.navigationItem.rightBarButtonItem = refresh
        sheet.pushViewController(page, animated: animated)
        loadInbox(address, in: sheet, content: content)
    }
    private func loadInbox(_ address: String, in sheet: UINavigationController, content: UIStackView) {
        content.arrangedSubviews.forEach { $0.removeFromSuperview() }
        content.addArrangedSubview(label(notificationChannel(address), size: 14, secondary: true))
        let status = label(MobileStrings.text("正在读取通知…"), secondary: true)
        content.addArrangedSubview(status)
        guard knownConnection(address), channelEnabled(address) else {
            status.text = MobileStrings.text(channelEnabled(address) ? "电脑暂未连接，请连接后重试" : "连接已关闭")
            if CloudConnection.isArchiveOrigin(address) { retryCloudNotificationSources() }
            return
        }
        let revision = bindingRevision, cloudBinding = notificationCloud(address)?.binding
        fetch(address: address) { [weak self, weak sheet, weak content, weak status] result in
            guard let self, let sheet, let content, let status, status.superview === content else { return }
            guard self.knownConnection(address), self.bindingRevision == revision, self.notificationCloud(address)?.binding == cloudBinding else {
                status.text = MobileStrings.text("电脑暂未连接，请连接后重试"); return
            }
            switch result {
            case .failure(let error): status.text = error.localizedDescription
            case .success(let data):
                guard data["enabled"] as? Bool == true else { status.text = MobileStrings.text("请在电脑 Preview 的手机通知中开启“手机 App 通知收件箱”并保存。"); return }
                status.removeFromSuperview()
                self.renderInbox(data, address: address, in: sheet, content: content)
            }
        }
    }
    private func renderInbox(_ data: [String: Any], address: String, in sheet: UINavigationController, content: UIStackView) {
        let stream = data["streamId"] as? String ?? ""
        let clearKey = "cleared:" + address + ":" + stream
        let events = (data["events"] as? [[String: Any]] ?? []).filter { ($0["sequence"] as? Int ?? 0) > self.defaults.integer(forKey: clearKey) }
        if !events.isEmpty {
            let clear = self.homeTextButton(MobileStrings.text("清空通知"), symbol: "trash") { [weak self, weak sheet, weak content] in
                guard let self, self.knownConnection(address) else { return }
                self.clearInbox(data, address: address) { [weak self, weak sheet, weak content] in
                    guard let self else { return }
                    let cursor = data["cursor"] as? Int ?? 0
                    self.defaults.set(cursor, forKey: clearKey)
                    UNUserNotificationCenter.current().getDeliveredNotifications { notices in
                        let ids = notices.filter { ($0.request.content.userInfo["origin"] as? String) == address && (Int(String(describing: $0.request.content.userInfo["sequence"] ?? 0)) ?? 0) <= cursor }.map { $0.request.identifier }
                        UNUserNotificationCenter.current().removeDeliveredNotifications(withIdentifiers: ids)
                    }
                    if let sheet, let content { self.loadInbox(address, in: sheet, content: content) }
                }
            }
            clear.configuration?.baseForegroundColor = .systemRed
            content.addArrangedSubview(clear)
        }
        if events.isEmpty {
            content.addArrangedSubview(self.card([self.label(MobileStrings.text("暂无通知"), size: 18, weight: .medium), self.label(MobileStrings.text("在聊天中开启“提醒”，任务完成或需要你处理时，会记录在这里。"), secondary: true)]))
        }
        let date = DateFormatter(); date.dateStyle = .short; date.timeStyle = .short
        for event in events.reversed() {
            var items: [UIView] = [self.label(event["title"] as? String ?? MobileStrings.text("任务提醒"), size: 17, weight: .semibold)]
            if let body = (event["quotaDetail"] ?? event["body"]) as? String, !body.isEmpty { items.append(self.label(body, secondary: true)) }
            if let timestamp = event["createdAt"] as? Double { items.append(self.label(date.string(from: Date(timeIntervalSince1970: timestamp)), size: 12, secondary: true)) }
            if let thread = (event["quotaRoute"] ?? event["threadId"]) as? String, !thread.isEmpty, let host = event["host"] as? String {
                items.append(self.button(MobileStrings.text(event["quotaRoute"] == nil ? "查看聊天" : "查看额度"), symbol: "arrow.up.right") { [weak self, weak sheet] in
                    sheet?.dismiss(animated: true) { self?.openNotification(address, thread: thread, host: host) }
                })
            }
            content.addArrangedSubview(self.card(items))
        }
    }
    static let inboxTaskID = (Bundle.main.bundleIdentifier ?? "CodexBridge") + ".inbox"
    private weak var backgroundAlertStatus: UILabel?
    private var refreshUnavailable = false
    func scheduleInboxRefresh() {
        let scheduler = BGTaskScheduler.shared
        guard backgroundAlerts, !backgroundSources.isEmpty else {
            scheduler.cancel(taskRequestWithIdentifier: Self.inboxTaskID)
            refreshUnavailable = false
            return
        }
        let request = BGAppRefreshTaskRequest(identifier: Self.inboxTaskID)
        request.earliestBeginDate = Date(timeIntervalSinceNow: 15 * 60)
        do { try scheduler.submit(request); refreshUnavailable = false }
        catch { refreshUnavailable = true }
    }
    private func updateBackgroundAlertStatus() {
        let unavailable = backgroundAlerts && (refreshUnavailable || UIApplication.shared.backgroundRefreshStatus != .available)
        backgroundAlertStatus?.text = MobileStrings.text(unavailable
            ? "系统后台刷新不可用，打开 App 可查看通知。"
            : "由 iOS 决定刷新时间，提醒可能延迟。强制退出后请重新打开 App。")
    }
    private func requestBackgroundAlerts(_ enabled: Bool, completion: @escaping (Bool) -> Void) {
        func apply(_ allowed: Bool) {
            self.defaults.set(allowed, forKey: "backgroundAlerts")
            self.inboxTransfer.cancelAll()
            self.inboxReceipts.removeAll()
            self.defaults.removeObject(forKey: "backgroundInboxSources")
            if allowed {
                for address in self.foregroundBaselines where self.knownConnection(address) && self.channelEnabled(address) && self.notificationSourceEnabled(address) && !self.inboxRejected.contains(address) {
                    self.saveBackgroundBaseline(address)
                    if self.saved.contains(address) { self.refreshInbox(address, ticket: self.pollGeneration) }
                }
            }
            self.scheduleInboxRefresh()
            self.updateBackgroundAlertStatus()
            completion(allowed)
        }
        guard enabled else { apply(false); return }
        UNUserNotificationCenter.current().requestAuthorization(options: [.alert, .sound, .badge]) { allowed, _ in
            DispatchQueue.main.async { apply(allowed) }
        }
    }
    @objc private func active() {
        voiceLibrary?.resume()
        if retryEntryWhenActive { recoverFailedEntry() }
        resumeOfflineReader(); pushOfflineState(foreground: true); if let entry=pendingEntry,entry.interrupted,web==nil,UIApplication.shared.applicationState == .active {openComputer(entry.address,entry.url,userInitiated:false)};watchChannels(); computerNotifications.values.forEach { $0.alpha = 0.5 }; cancelSync(); checkComputers(); foregroundBaselines.removeAll();sync(); showPendingAppUpdate() }
    @objc private func inactive() {
        if entryRecovery != nil { retryEntryWhenActive = true; entryRecovery?.cancel(); entryRecovery = nil }
        replyReader.stop(); cloudNetworkRecovery?.cancel(); cloudNetworkRecovery = nil; offlineWiFi = false;pushOfflineState(foreground: false);pendingEntry?.interrupted=true;rollbackPeer();cancelChannelJobs();lastChannelProbe=nil;channelSignature="";channelTicket += 1; channelMonitor?.cancel(); channelMonitor = nil;channelCatalogTimer?.invalidate();channelCatalogTimer=nil; routeDiscovery?.cancel(); routeDiscovery = nil; routeAttempted = false; computerNotifications.values.forEach { $0.alpha = 0.5 }; pauseInbox(); downloads.pause(); stopComputerChecks() }
    private func pauseInbox() {
        // A cloud grant has a snapshot endpoint and a change stream, but no
        // long poll. Keep only a verified, already open stream while finishing.
        let eligible = backgroundSources.filter {
            backgroundAlerts && knownConnection($0) && channelEnabled($0) && notificationSourceEnabled($0) && !inboxRejected.contains($0)
        }
        let cloud = eligible.filter { notificationCloud($0) != nil }
        for address in eligible where saved.contains(address) && !cloud.contains(address) && registeredPush?.address != address {
            if let receipts = inboxReceipts.removeValue(forKey: address) {
                inboxTransfer.start(address, receipts: receipts)
            }
        }
        let idle = eligible.filter { !polling.contains($0) && (cloud.contains($0) || inboxWaits[$0] != nil) }
        for address in Array(inboxStreams.keys) where !cloud.contains(address) || !openCloudStreams.contains(address) {
            inboxStreams.removeValue(forKey: address)?.cancel()
        }
        inboxDirty.formIntersection(cloud)
        if backgroundAlerts, backgroundInboxDone == nil, !polling.isEmpty || !idle.isEmpty || !inboxStreams.isEmpty {
            let ticket = pollGeneration
            let id = UIApplication.shared.beginBackgroundTask(withName: "Finish inbox reads") { [weak self] in
                self?.expireInboxRefresh(ticket)
            }
            if id != .invalid {
                backgroundInboxDone = { _ in UIApplication.shared.endBackgroundTask(id) }
                inboxDeadline = ProcessInfo.processInfo.systemUptime + 20
                if !inboxStreams.isEmpty {
                    cloudHandoff = Task { @MainActor [weak self] in
                        do { try await Task.sleep(nanoseconds: 20_000_000_000) } catch { return }
                        guard let self, self.pollGeneration == ticket else { return }
                        self.inboxStreams.values.forEach { $0.cancel() }
                        self.inboxStreams.removeAll()
                        self.finishInboxIfIdle()
                    }
                }
                loadingBackgroundSources = true
                for address in idle { refreshInbox(address, ticket: ticket, once: true) }
                loadingBackgroundSources = false
                finishInboxIfIdle()
                return
            }
        }
        cancelSync()
        stopCloudInbox()
    }
    private func stopCloudInbox() {
        cloudNotificationConnections.removeAll()
        cloudNotificationGeneration = -1
        MobileCloud.run(["op": "notificationSources", "active": false]) { _ in }
    }
    func expireInboxRefresh(_ ticket: Int) {
        guard ticket == pollGeneration, backgroundInboxDone != nil else { return }
        cancelSync()
    }
    func finishInboxTransfer(_ address: String, _ done: @escaping () -> Void) {
        guard UIApplication.shared.applicationState == .background, backgroundAlerts,
              saved.contains(address), channelEnabled(address), notificationSourceEnabled(address),
              backgroundSources.contains(address), !inboxRejected.contains(address) else { done(); return }
        if let previous = backgroundInboxDone {
            backgroundInboxDone = { success in previous(success); done() }
            // A second wake can arrive while the first snapshot is being read
            // or posted. refreshInbox records a pending read in that case.
            refreshInbox(address, ticket: pollGeneration, once: true)
            finishInboxIfIdle()
        } else {
            runInboxRefresh(only: address) { _ in done() }
        }
    }
    @discardableResult func runInboxRefresh(only: String? = nil, _ complete: @escaping (Bool) -> Void) -> Int? {
        guard backgroundAlerts, UIApplication.shared.applicationState == .background, backgroundInboxDone == nil else {
            complete(false); return nil
        }
        cancelSync()
        let ticket = pollGeneration
        backgroundInboxDone = complete
        let sources = backgroundSources.filter { (only == nil || only == $0) && channelEnabled($0) && notificationSourceEnabled($0) }
        loadingBackgroundSources = true
        for address in saved where sources.contains(address) { refreshInbox(address, ticket: ticket, once: true) }
        guard sources.contains(where: CloudConnection.isArchiveOrigin) else {
            loadingBackgroundSources = false; finishInboxIfIdle()
            return backgroundInboxDone == nil ? nil : ticket
        }
        MobileCloud.run(["op": "notificationSources"]) { [weak self] result in
            guard let self, ticket == self.pollGeneration, self.backgroundInboxDone != nil else { return }
            defer { self.loadingBackgroundSources = false; self.finishInboxIfIdle() }
            guard case .success(let value) = result else { self.backgroundFailed = true; return }
            for row in value["sources"] as? [[String: Any]] ?? [] {
                guard let profile = row["profile"] as? String, let binding = row["binding"] as? String,
                      let cloud = CloudConnection(value: row, profile: profile, binding: binding, name: "") else { continue }
                let address = cloud.archiveOrigin
                guard sources.contains(address), self.cloudArchives[address]?["profile"] == profile,
                      self.defaults.string(forKey: "cloud-notification-binding:" + address) == binding else { continue }
                self.cloudNotificationConnections[address] = cloud
                self.refreshInbox(address, ticket: ticket, once: true)
            }
        }
        return ticket
    }
    private func cancelSync() {
        let complete = backgroundInboxDone
        backgroundInboxDone = nil; loadingBackgroundSources = false; backgroundFailed = false
        cloudHandoff?.cancel(); cloudHandoff = nil; openCloudStreams.removeAll()
        inboxWaits.removeAll(); inboxDeadline = 0
        pollGeneration += 1; pollTasks.values.forEach { $0.cancel() }; pollTasks.removeAll(); polling.removeAll()
        inboxStreams.values.forEach { $0.cancel() }; inboxStreams.removeAll(); inboxDirty.removeAll(); inboxRejected.removeAll()
        inboxStates.removeAll()
        for update in inboxStateUpdates.values { update(.waiting) }
        if let complete { stopCloudInbox(); complete(false) }
    }
    private func pollCurrent(_ ticket: Int) -> Bool {
        ticket == pollGeneration && UIApplication.shared.applicationState == .active
    }
    private func sync() {
        guard UIApplication.shared.applicationState == .active else { return }
        registerNativePush()
        refreshCloudNotificationSources()
        let ticket = pollGeneration
        let enabled = Set(notificationOrigins.filter { channelEnabled($0) })
        for address in Array(inboxStreams.keys) where !enabled.contains(address) {
            inboxStreams.removeValue(forKey: address)?.cancel()
        }
        for address in enabled where inboxStreams[address] == nil && !inboxRejected.contains(address) {
            inboxStreams[address] = Task { @MainActor [weak self] in
                guard let self else { return }
                await self.watchInbox(address, ticket: ticket)
                if !Task.isCancelled && self.pollGeneration == ticket {
                    self.inboxStreams.removeValue(forKey: address)
                    self.finishInboxIfIdle()
                }
            }
        }
    }
    private func watchInbox(_ address: String, ticket: Int) async {
        if let cloud = notificationCloud(address) { await watchCloudInbox(cloud, ticket: ticket); return }
        guard let target = URL(string: address + "/api/updates") else { return }
        var backoff = 1
        var legacy = false
        while !Task.isCancelled && pollCurrent(ticket) && saved.contains(address) && channelEnabled(address) && !inboxRejected.contains(address) {
            let cookies: [HTTPCookie] = await withCheckedContinuation { continuation in
                WKWebsiteDataStore.default().httpCookieStore.getAllCookies { continuation.resume(returning: $0) }
            }
            let matching = cookies.filter { cookieMatches($0, address: address) }
            guard !Task.isCancelled, pollCurrent(ticket), saved.contains(address), channelEnabled(address) else { return }
            if matching.isEmpty { setInboxState(.signIn, address); return }
            if legacy {
                refreshInbox(address, ticket: ticket)
                try? await Task.sleep(nanoseconds: 3_000_000_000)
                continue
            }
            do {
                var request = URLRequest(url: target, timeoutInterval: 45)
                request.setValue(HTTPCookie.requestHeaderFields(with: matching)["Cookie"], forHTTPHeaderField: "Cookie")
                request.setValue(GatewayURL.httpOrigin(address), forHTTPHeaderField: "Origin")
                request.setValue(MobileClientIdentity.userAgent, forHTTPHeaderField: "User-Agent")
                let (bytes, value) = try await inboxSession.bytes(for: request)
                guard !Task.isCancelled, pollCurrent(ticket), saved.contains(address), channelEnabled(address) else { return }
                guard let response = value as? HTTPURLResponse, response.url == target else { return }
                if [401, 403].contains(response.statusCode) {
                    let current: [HTTPCookie] = await withCheckedContinuation { continuation in
                        WKWebsiteDataStore.default().httpCookieStore.getAllCookies { continuation.resume(returning: $0) }
                    }
                    guard !Task.isCancelled, pollCurrent(ticket), saved.contains(address), channelEnabled(address),
                          matching.contains(where: { sent in current.contains(where: { $0.name == sent.name && $0.value == sent.value && $0.domain == sent.domain && $0.path == sent.path }) }) else { return }
                    inboxRejected.insert(address)
                    setInboxState(.signIn, address)
                    computerSnapshots.removeValue(forKey: address)
                    computerNotifications[address]?.arrangedSubviews.forEach { $0.removeFromSuperview() }
                    updateComputerNotifications(nil, address: address)
                    return
                }
                if [404, 405, 501].contains(response.statusCode) { legacy = true; continue }
                guard response.statusCode == 200, response.mimeType == "text/event-stream" else { throw URLError(.badServerResponse) }
                var line = [UInt8]()
                for try await byte in bytes {
                    guard !Task.isCancelled, pollCurrent(ticket), saved.contains(address), channelEnabled(address) else { return }
                    if byte == 10 {
                        if line == Array("data: changed".utf8) { backoff = 1; refreshInbox(address, ticket: ticket) }
                        else if !line.isEmpty && line.first != 58 { throw URLError(.cannotParseResponse) }
                        line.removeAll(keepingCapacity: true)
                    } else {
                        guard line.count < 128 else { throw URLError(.cannotParseResponse) }
                        line.append(byte)
                    }
                }
            } catch { if Task.isCancelled { return } }
            guard pollCurrent(ticket), !Task.isCancelled, saved.contains(address), !inboxRejected.contains(address) else { return }
            setInboxState(.retrying, address)
            try? await Task.sleep(nanoseconds: UInt64(backoff) * 1_000_000_000)
            backoff = min(30, backoff * 2)
        }
    }
    private func watchCloudInbox(_ cloud: CloudConnection, ticket: Int) async {
        guard let target = URL(string: cloud.origin + "/api/updates"), let headers = cloud.headers(for: target) else { return }
        var backoff = 1, legacy = false
        func current() -> Bool { !Task.isCancelled && pollCurrent(ticket) && notificationCloud(cloud.archiveOrigin)?.authority == cloud.authority && !inboxRejected.contains(cloud.archiveOrigin) }
        func receiving() -> Bool {
            current() || (!Task.isCancelled && ticket == pollGeneration && backgroundInboxDone != nil
                && inboxWaitSeconds > 0 && backgroundAlerts && backgroundSources.contains(cloud.archiveOrigin)
                && notificationCloud(cloud.archiveOrigin)?.authority == cloud.authority
                && notificationSourceEnabled(cloud.archiveOrigin) && channelEnabled(cloud.archiveOrigin)
                && !inboxRejected.contains(cloud.archiveOrigin))
        }
        while current() {
            if legacy { refreshInbox(cloud.archiveOrigin, ticket: ticket); try? await Task.sleep(nanoseconds: 3_000_000_000); continue }
            do {
                var request = URLRequest(url: target, timeoutInterval: 45)
                for (field, value) in headers { request.setValue(value, forHTTPHeaderField: field) }
                request.setValue(cloud.origin, forHTTPHeaderField: "Origin")
                request.setValue(MobileClientIdentity.userAgent, forHTTPHeaderField: "User-Agent")
                let (bytes, value) = try await inboxSession.bytes(for: request)
                guard current(), let response = value as? HTTPURLResponse, response.url == target else { return }
                if [401, 403].contains(response.statusCode) {
                    inboxRejected.insert(cloud.archiveOrigin); setInboxState(.signIn, cloud.archiveOrigin)
                    computerSnapshots.removeValue(forKey: cloud.archiveOrigin); return
                }
                if [404, 405, 501].contains(response.statusCode) { legacy = true; continue }
                guard response.statusCode == 200, response.mimeType == "text/event-stream" else { throw URLError(.badServerResponse) }
                openCloudStreams.insert(cloud.archiveOrigin)
                defer {
                    if ticket == pollGeneration { openCloudStreams.remove(cloud.archiveOrigin) }
                }
                var line = [UInt8]()
                for try await byte in bytes {
                    guard receiving() else { return }
                    if byte == 10 {
                        if line == Array("data: changed".utf8) { backoff = 1; refreshInbox(cloud.archiveOrigin, ticket: ticket, once: backgroundInboxDone != nil) }
                        else if !line.isEmpty && line.first != 58 { throw URLError(.cannotParseResponse) }
                        line.removeAll(keepingCapacity: true)
                    } else { guard line.count < 128 else { throw URLError(.cannotParseResponse) }; line.append(byte) }
                }
            } catch { if Task.isCancelled { return } }
            guard current() else { return }
            setInboxState(.retrying, cloud.archiveOrigin)
            try? await Task.sleep(nanoseconds: UInt64(backoff) * 1_000_000_000); backoff = min(30, backoff * 2)
        }
    }
    private var inboxDirty: Set<String> = []
    private var openCloudStreams: Set<String> = []
    private var cloudHandoff: Task<Void, Never>?
    private var inboxDeadline: TimeInterval = 0
    private var inboxWaitSeconds: Int {
        max(0, Int((inboxDeadline - ProcessInfo.processInfo.systemUptime).rounded(.up)))
    }
    private var inboxWaits: [String: (stream: String, revision: String)] = [:]
    let inboxTransfer = InboxTransfer()
    private var inboxReceipts: [String: [String]] = [:]
    private var backgroundInboxDone: ((Bool) -> Void)?
    private var loadingBackgroundSources = false, backgroundFailed = false
    private var backgroundAlerts: Bool { defaults.bool(forKey: "backgroundAlerts") }
    private var backgroundSources: Set<String> {
        Set(defaults.stringArray(forKey: "backgroundInboxSources") ?? [])
    }
    private func saveBackgroundBaseline(_ address: String) {
        guard backgroundAlerts, channelEnabled(address), notificationSourceEnabled(address), !inboxRejected.contains(address) else { return }
        var sources = backgroundSources
        if sources.insert(address).inserted { defaults.set(Array(sources), forKey: "backgroundInboxSources") }
    }
    private func retireInboxBaseline(_ address: String) {
        inboxTransfer.cancel(address)
        inboxReceipts.removeValue(forKey: address)
        foregroundBaselines.remove(address)
        inboxWaits.removeValue(forKey: address)
        var sources = backgroundSources
        if sources.remove(address) != nil { defaults.set(Array(sources), forKey: "backgroundInboxSources") }
    }
    private func canFinishInbox(_ ticket: Int) -> Bool {
        pollCurrent(ticket) || (ticket == pollGeneration && backgroundInboxDone != nil && backgroundAlerts)
    }
    private func finishInboxIfIdle() {
        guard let complete = backgroundInboxDone, !loadingBackgroundSources, inboxStreams.isEmpty, polling.isEmpty else { return }
        let success = !backgroundFailed
        backgroundInboxDone = nil
        cancelSync()
        stopCloudInbox()
        complete(success)
    }
    private var inboxRejected: Set<String> = []
    enum InboxState: String {
        case waiting = "等待同步", receiving = "已连接", retrying = "正在重试", signIn = "请重新登录", disabled = "连接已关闭"
    }
    private var inboxStates: [String: InboxState] = [:]
    private var inboxStateUpdates: [String: (InboxState) -> Void] = [:]
    private func setInboxState(_ state: InboxState, _ address: String) {
        if state == .signIn {
            retireInboxBaseline(address)
            if #available(iOS 16.2, *) { LiveActivityController.shared.disconnect(address) }
        }
        guard inboxStates[address] != state else { return }
        inboxStates[address] = state
        inboxStateUpdates[address]?(state)
    }
    private func refreshNotificationSources() {
        foregroundBaselines.subtract(inboxRejected)
        cancelSync(); sync()
    }
    private func resumeInbox(_ address: String, bindingChanged: Bool) {
        let rejected = inboxRejected.remove(address) != nil
        if bindingChanged || rejected {
            retireInboxBaseline(address)
            setInboxState(.waiting, address)
            inboxStreams.removeValue(forKey: address)?.cancel()
            pollTasks[address]?.cancel()
        }
        if inboxStreams[address] == nil { sync() }
    }
    private func commitInboxCursor(_ address: String, stream: String, cursor: Int) {
        defaults.set(cursor, forKey: "cursor:" + address)
        defaults.set(stream, forKey: "stream:" + address)
        foregroundBaselines.insert(address)
        saveBackgroundBaseline(address)
    }
    // Only the newest event in a chat can represent a pending action. A later completion
    // in another chat must not hide it. Bound simultaneous banners after a long absence.
    private func catchUpEvents(_ events: [[String: Any]], returning: Bool) -> (events: [[String: Any]], extra: Int) {
        var seen = Set<[String]>()
        let latest = events.reversed().filter { event in
            let key = [event["provider"] as? String ?? "", event["host"] as? String ?? "local", (event["quotaRoute"] ?? event["threadId"]) as? String ?? ""]
            return seen.insert(key).inserted && event["unread"] as? Bool != false && (event["ageMs"] as? Int ?? 0) < 3_600_000
        }
        func needsAction(_ event: [String: Any]) -> Bool {
            event["quotaRoute"] == nil && !["completion", "lowQuota", "quotaReset"].contains(event["kind"] as? String ?? "")
        }
        let waiting = latest.filter(needsAction)
        if returning {
            // The foreground snapshot already refreshed the inbox. Surface one
            // outstanding action, or a single recent completion, without replaying history.
            if let action = waiting.first { return ([action], waiting.count - 1) }
            guard let event = latest.first, (event["ageMs"] as? Int ?? 0) < 30_000 else { return ([], 0) }
            return ([event], 0)
        }
        // Fill spare slots without displacing requests. Submit in cursor order so a
        // failed system post never commits a later sequence ahead of an earlier one.
        let spare = max(0, 3 - waiting.count)
        let selected = waiting.prefix(3) + latest.filter { !needsAction($0) }.prefix(spare)
        return (selected.sorted { ($0["sequence"] as? Int ?? 0) < ($1["sequence"] as? Int ?? 0) },
                max(0, waiting.count - 3))
    }
    private func inboxNotice(_ event: [String: Any], address: String, stream: String, catchingUp: Bool, extra: Int = 0) -> UNNotificationRequest {
        let content = UNMutableNotificationContent()
        if let title = event["alertTitle"] as? String, let body = event["alertBody"] as? String, event["quotaRoute"] != nil {
            content.title = title
            content.body = body
        } else if catchingUp {
            // Only the separate, opted-in title is safe here. The body can contain an answer.
            let title = (event["sessionTitle"] as? String ?? "").prefix(120).split(whereSeparator: { $0.isWhitespace }).joined(separator: " ")
            content.title = title.isEmpty ? MobileStrings.text("任务提醒") : title
            switch event["kind"] as? String {
            case "lowQuota": content.body = MobileStrings.text("额度不足")
            case "quotaReset": content.body = MobileStrings.text("额度已恢复")
            case "completion": content.body = MobileStrings.text("本轮已结束")
            case "request": content.body = MobileStrings.text("有任务等待你确认")
            default: content.body = MobileStrings.text("有任务需要处理")
            }
            if extra > 0 { content.body += String(format: MobileStrings.text("，另有 %d 个会话需要处理"), extra) }
        } else {
            content.title = event["title"] as? String ?? MobileStrings.text("任务提醒")
            content.body = event["body"] as? String ?? ""
        }
        content.sound = .default
        NotificationSource.apply(content, provider: event["provider"] as? String, host: event["host"] as? String)
        content.userInfo = ["origin": address, "thread": (event["quotaRoute"] ?? event["threadId"]) as? String ?? "", "host": event["host"] as? String ?? "local", "sequence": event["sequence"] as? Int ?? 0]
        let identifier = (channelRecord(address)?["deviceId"] as? String ?? address) + ":" + stream + ":" + (event["id"] as? String ?? String(event["sequence"] as? Int ?? 0))
        return UNNotificationRequest(identifier: identifier, content: content, trigger: nil)
    }
    private func postInboxBatch(_ events: ArraySlice<[String: Any]>, extra: Int, address: String, stream: String,
                                cursor: Int, ticket: Int, changed: Bool, catchingUp: Bool) {
        guard let event = events.first, let sequence = event["sequence"] as? Int else {
            commitInboxCursor(address, stream: stream, cursor: cursor)
            if changed, backgroundInboxDone != nil, inboxWaitSeconds > 0, inboxWaits[address] != nil {
                refreshInbox(address, ticket: ticket, once: true)
            } else if backgroundInboxDone != nil, notificationCloud(address) == nil || (inboxWaitSeconds > 0 && openCloudStreams.contains(address)),
                      inboxDirty.remove(address) != nil {
                refreshInbox(address, ticket: ticket, once: true)
            } else if pollCurrent(ticket), inboxDirty.remove(address) != nil {
                refreshInbox(address, ticket: ticket)
            }
            return
        }
        // Serialize submissions so a failure never consumes the failed or following events.
        polling.insert(address)
        let request = inboxNotice(event, address: address, stream: stream, catchingUp: catchingUp, extra: extra)
        let posted = Date()
        UNUserNotificationCenter.current().add(request) { error in
            DispatchQueue.main.async {
                guard self.pollGeneration == ticket else { return }
                self.polling.remove(address)
                defer { self.finishInboxIfIdle() }
                // An individual login can retire while another source keeps the poll generation alive.
                let background = catchingUp || self.backgroundInboxDone != nil
                let enabled = background ? self.backgroundAlerts && self.backgroundSources.contains(address)
                                         : self.defaults.bool(forKey: "foregroundAlerts") && self.foregroundBaselines.contains(address)
                guard error == nil, enabled, self.knownConnection(address), self.channelEnabled(address), self.notificationSourceEnabled(address),
                      self.defaults.string(forKey: "stream:" + address) == stream else {
                    if self.backgroundInboxDone != nil { self.backgroundFailed = true }
                    return
                }
                CloudDiagnostics.record("notice.post", "submitted", started: posted)
                if events.count > 1 { self.commitInboxCursor(address, stream: stream, cursor: sequence) }
                self.postInboxBatch(events.dropFirst(), extra: 0, address: address, stream: stream,
                                    cursor: cursor, ticket: ticket, changed: changed, catchingUp: background)
            }
        }
    }
    private func refreshInbox(_ address: String, ticket: Int, once: Bool = false) {
            guard (once ? canFinishInbox(ticket) : pollCurrent(ticket)), knownConnection(address), channelEnabled(address), !inboxRejected.contains(address) else { return }
            if polling.contains(address) { inboxDirty.insert(address); return }
            polling.insert(address)
            let after = self.defaults.integer(forKey: "cursor:" + address)
            let started = Date()
            if self.notificationCloud(address) != nil { CloudDiagnostics.record("notice.inbox", "start") }
            self.fetch(address: address, after: after, poll: ticket) { result in
                guard self.canFinishInbox(ticket) else { return }
                self.polling.remove(address)
                defer { self.finishInboxIfIdle() }
                let inBackground = self.backgroundInboxDone != nil
                let previousWait = self.inboxWaits.removeValue(forKey: address)
                if inBackground, case .failure = result { self.backgroundFailed = true }
                if self.notificationCloud(address) != nil { CloudDiagnostics.record("notice.inbox", "received", started: started) }
                defer { if !inBackground, self.inboxDirty.remove(address) != nil { self.refreshInbox(address, ticket: ticket) } }
                if case .failure(let error) = result, (error as NSError).domain == NSURLErrorDomain,
                   (error as NSError).code == URLError.cancelled.rawValue { return }
                if case .success(let data) = result, self.knownConnection(address) {
                    if #available(iOS 16.2, *) {
                        let updated = LiveActivityController.shared.allowTitles(data["includeTitle"] as? Bool == true, origin: address)
                        if updated && !inBackground && address == self.origin { self.syncLiveActivity() }
                    }
                    if !inBackground {
                        self.setInboxState(.receiving, address)
                        self.updateComputerNotifications(data, address: address)
                        if let snapshot = data["appUpdate"] as? [String: Any] { self.receiveAppUpdate(snapshot) }
                    }
                }
                else {
                    if case .failure(let error) = result, [401, 403].contains((error as NSError).code) {
                        self.inboxRejected.insert(address); self.computerSnapshots.removeValue(forKey: address)
                        self.computerNotifications[address]?.arrangedSubviews.forEach { $0.removeFromSuperview() }
                        self.setInboxState(.signIn, address)
                    } else if self.knownConnection(address) { self.setInboxState(.retrying, address) }
                    self.updateComputerNotifications(nil, address: address)
                }
                if case .success(let data) = result, data["enabled"] as? Bool == false { self.retireInboxBaseline(address) }
                if self.knownConnection(address), case .success(let data) = result, data["enabled"] as? Bool == true, let stream = data["streamId"] as? String, !stream.isEmpty,
                   let cursor = data["cursor"] as? Int, cursor >= 0 {
                    let key = "cursor:" + address, previous = self.defaults.integer(forKey: key)
                    if self.defaults.string(forKey: "stream:" + address) == stream, cursor < previous {
                        if inBackground { self.backgroundFailed = true }
                        return
                    }
                    if !inBackground || self.inboxWaitSeconds > 0, self.saved.contains(address), self.notificationCloud(address) == nil, data["longPoll"] as? Int == 60,
                       let revision = data["revision"] as? String,
                       revision.range(of: #"\A[a-f0-9]{32}\z"#, options: .regularExpression) != nil,
                       stream.range(of: #"\A[A-Za-z0-9_-]{1,128}\z"#, options: .regularExpression) != nil {
                        self.inboxWaits[address] = (stream, revision)
                    }
                    if self.backgroundAlerts, self.notificationSourceEnabled(address), self.saved.contains(address),
                       self.registeredPush?.address != address, self.notificationCloud(address) == nil,
                       let receipt = data["inboxReceipt"] as? String {
                        // Issuing a pair retires the previous one at the gateway. A
                        // foreground fetch may finish after the Home transition.
                        var receipts = [receipt]
                        if let next = data["inboxFollowupReceipt"] as? String, next != receipt { receipts.append(next) }
                        if inBackground {
                            self.inboxReceipts.removeValue(forKey: address)
                            self.inboxTransfer.start(address, receipts: receipts)
                        } else {
                            self.inboxTransfer.cancel(address)
                            self.inboxReceipts[address] = receipts
                        }
                    }
                    let continuing = self.backgroundAlerts && self.backgroundSources.contains(address)
                    let catchingUp = inBackground || !self.foregroundBaselines.contains(address)
                    let ready = (self.foregroundBaselines.contains(address) || continuing) && self.defaults.string(forKey: "stream:" + address) == stream
                    let cleared = self.defaults.integer(forKey: "cleared:" + address + ":" + stream)
                    if self.defaults.string(forKey: "stream:" + address) == stream, self.channelEnabled(address),
                       #available(iOS 16.2, *) {
                        let events = (data["events"] as? [[String: Any]] ?? []).filter {
                            let sequence = $0["sequence"] as? Int ?? 0
                            return sequence > previous && sequence <= cursor
                        }
                        LiveActivityController.shared.receive(origin: address, events: events)
                    }
                    if ready, self.channelEnabled(address), self.notificationSourceEnabled(address),
                       catchingUp ? continuing : self.defaults.bool(forKey: "foregroundAlerts") {
                        let fresh = (data["events"] as? [[String: Any]] ?? []).filter { event in
                            let sequence = event["sequence"] as? Int ?? 0
                            return sequence > max(previous, cleared) && sequence <= cursor
                        }
                        let batch = catchingUp ? self.catchUpEvents(fresh, returning: !inBackground) : (events: fresh.filter { $0["unread"] as? Bool != false }, extra: 0)
                        // State-only changes can wake a wait. Never reset the original budget.
                        let changed = !once || self.inboxWaits[address]?.revision != previousWait?.revision
                        self.postInboxBatch(batch.events[...], extra: batch.extra, address: address, stream: stream,
                                            cursor: cursor, ticket: ticket, changed: changed, catchingUp: catchingUp)
                        return
                    }
                    self.commitInboxCursor(address, stream: stream, cursor: cursor)
                }
            }
    }
    func notificationSourceEnabled(_ address: String) -> Bool {
        !defaults.bool(forKey: "notificationsMuted:" + address)
    }
    private func setNotificationSource(_ address: String, enabled: Bool) {
        guard knownConnection(address), notificationSourceEnabled(address) != enabled else { return }
        defaults.set(!enabled, forKey: "notificationsMuted:" + address)
        // Retire pending polls before baselining this source; other inbox cursors stay intact.
        cancelSync(); retireInboxBaseline(address); sync()
    }
    private func sourceSwitch(_ text:UIView,name:String,on:Bool,changed:@escaping (Bool)->Void)->UIView {
        card([switchRow(text, name: name, on: on) { changed($0.isOn) }])
    }
    private func switchRow(_ text:UIView,name:String,on:Bool,changed:@escaping (UISwitch)->Void)->UIView {
        let toggle=UISwitch();toggle.isOn=on;toggle.accessibilityLabel=name
        toggle.addAction(UIAction { [weak toggle] _ in if let toggle {changed(toggle)} },for:.valueChanged)
        toggle.setContentCompressionResistancePriority(.required,for:.horizontal)
        let row=UIStackView(arrangedSubviews:[text,toggle]);row.axis = .horizontal;row.spacing=12;row.alignment = .center
        return row
    }
    private func notificationSources() {
        let (navigation, content) = sheet(MobileStrings.text("通知来源"))
        let refresh = UIBarButtonItem(systemItem: .refresh, primaryAction: UIAction { [weak self] _ in self?.refreshNotificationSources() })
        refresh.accessibilityLabel = MobileStrings.text("刷新状态")
        navigation.topViewController?.navigationItem.leftBarButtonItem = refresh
        inboxStateUpdates.removeAll()
        content.addArrangedSubview(label(MobileStrings.text("仅控制这台手机的任务提醒，不影响聊天和通知收件箱。"), secondary: true))
        if notificationOrigins.isEmpty { content.addArrangedSubview(label(MobileStrings.text("尚未保存电脑连接"), secondary: true)) }
        for address in notificationOrigins {
            let detail = notificationChannel(address)
            let text = column(spacing: 4)
            text.addArrangedSubview(label(computerName(address), size: 17, weight: .semibold))
            text.addArrangedSubview(label(detail, size: 13, secondary: true))
            let status = label("", size: 13)
            text.addArrangedSubview(status)
            inboxStateUpdates[address] = { [weak status, weak self] value in
                let state = self?.channelEnabled(address) == false ? InboxState.disabled : value
                status?.text = MobileStrings.text(state.rawValue)
                status?.textColor = state == .signIn ? .systemRed : .secondaryLabel
            }
            inboxStateUpdates[address]?(inboxStates[address] ?? .waiting)
            let row = switchRow(text,name:computerName(address)+", "+detail,on:notificationSourceEnabled(address)) { [weak self] toggle in
                guard let self else { return }
                if !toggle.isOn, self.defaults.bool(forKey: "apnsEnabled:" + address) {
                    toggle.isEnabled = false
                    self.changePush(address, enabled: false) { [weak toggle] ok in
                        toggle?.isEnabled = true
                        toggle?.setOn(!ok, animated: true)
                        if ok { self.setNotificationSource(address, enabled: false) }
                    }
                } else { self.setNotificationSource(address, enabled: toggle.isOn) }
            }
            content.addArrangedSubview(card([row]))
        }
    }
    private func requestStartupNotifications() {
        // Preserve explicit choices and avoid prompting again after refusal.
        guard defaults.object(forKey: "foregroundAlerts") == nil else { return }
        defaults.set(false, forKey: "foregroundAlerts")
        requestForegroundAlerts(showDeniedMessage: false)
    }
    private func requestForegroundAlerts(showDeniedMessage: Bool, completion: ((Bool) -> Void)? = nil) {
        UNUserNotificationCenter.current().requestAuthorization(options: [.alert, .sound, .badge]) { allowed, _ in
            DispatchQueue.main.async {
                self.defaults.set(allowed, forKey: "foregroundAlerts"); self.foregroundBaselines.removeAll()
                // Muted inbox streams stay open. Re-baseline now so the next new task isn't swallowed.
                if allowed { self.cancelSync(); self.sync() }
                else if showDeniedMessage { self.info(MobileStrings.text("请在系统设置中允许通知。")) }
                completion?(allowed)
            }
        }
    }
    private func toggleForegroundAlerts(completion: ((Bool) -> Void)? = nil) {
        if defaults.bool(forKey: "foregroundAlerts") { defaults.set(false, forKey: "foregroundAlerts"); completion?(false); return }
        requestForegroundAlerts(showDeniedMessage: completion == nil, completion: completion)
    }
    private func startLiveActivity() {
        guard #available(iOS 16.2, *) else { info(MobileStrings.text("实时活动需要 iOS 16.2 或更新版本。")); return }
        syncLiveActivity(manual: true)
    }
    private func syncLiveActivity(manual: Bool = false) {
        guard #available(iOS 16.2, *), let web, let url = web.url,
              GatewayURL.same(url, documentAddress), GatewayURL.apiPath(url, documentAddress) == "/" else { return }
        let ticket = generation
        web.evaluateJavaScript(LiveActivityController.snapshot) { [weak self, weak web] value, _ in
            guard let self, let web, self.web === web, ticket == self.generation else { return }
            guard let task = value as? [String: String] else {
                if manual { self.info(MobileStrings.text("请先打开要跟踪的聊天，再选择灵动岛显示。")) }
                return
            }
            self.trackLiveTask(task, manual: manual)
        }
    }
    @available(iOS 16.2, *)
    private func trackLiveTask(_ task: [String: String], manual: Bool) {
        guard connectionError == nil, !inboxRejected.contains(origin), UIApplication.shared.applicationState == .active,
              let thread = task["thread"], let host = task["host"], !host.isEmpty,
              (try? GatewayURL.chat(documentAddress, thread: thread, host: host)) != nil else { return }
        let ticket = generation
        Task { [weak self] in
            guard let self, ticket == self.generation else { return }
            do { try await LiveActivityController.shared.observe(task, origin: self.origin, manual: manual) }
            catch { if manual && ticket == self.generation { self.info(error.localizedDescription) } }
        }
    }
    private func offlineList(_ address: String, automatic: Bool = false) {
        let ticket = generation
        loadOffline({ archive in
            guard let account = try archive.account(address: address), try archive.hasContent(account) else { return nil }
            return account
        }) { (account: OfflineArchive.Account?) in
            guard self.generation == ticket, self.connectionError != nil, self.knownConnection(address) else { return }
            if let account {
                if !automatic || (account.status == "valid" && !account.locked) { self.offlineBrowse(account, address: address) }
            } else if !automatic { self.info(MobileStrings.text("此电脑暂无离线缓存")) }
        }
    }
    private func loadOffline<Value>(_ operation: @escaping (OfflineArchive) throws -> Value,
                                    requireForeground: Bool = true, done: @escaping (Value) -> Void) {
        let archive = offlineArchive
        OfflineArchive.queue.async { [weak self] in
            do {
                let value = try operation(archive)
                DispatchQueue.main.async { guard !requireForeground || self?.offlineForeground == true else { return }; done(value) }
            } catch {
                DispatchQueue.main.async { if self?.offlineForeground == true { self?.info(MobileStrings.text("无法读取离线缓存")) } }
            }
        }
    }
    private func offlineRetained() {
        let saved = self.saved
        loadOffline({ archive in
            try archive.available(retained: false).filter { try archive.hasContent($0) }.map { ($0, try archive.summary($0, saved: saved)) }
        }) { accounts in
            let (page, content) = self.sheet(MobileStrings.text("保留的离线记录"))
            if accounts.isEmpty { content.addArrangedSubview(self.label(MobileStrings.text("暂无保留的离线记录"), secondary: true)) }
            for (account, summary) in accounts {
                let row = self.button(account.name, symbol: "desktopcomputer") { [weak self, weak page] in
                    page?.dismiss(animated: true) { self?.offlineBrowse(account) }
                }
                row.contentHorizontalAlignment = .leading
                let channel = account.gateway.hasPrefix("cloud:") ? MobileStrings.text("云服务") : summary.channel
                let removed = MobileStrings.text("已移除连接")
                let detail = account.status == "unlinked" ? channel.map { removed + "  " + $0 } : channel
                row.configuration?.subtitle = (detail ?? removed) + "\n" +
                    MobileStrings.archiveAmount(chats: summary.chats, turns: summary.turns, bytes: summary.bytes)
                row.configuration?.titlePadding = 5
                row.configuration?.subtitleLineBreakMode = .byWordWrapping
                content.addArrangedSubview(row)
            }
            content.addArrangedSubview(self.button(MobileStrings.text("清除离线缓存"), symbol: "trash") { [weak self, weak page] in
                page?.dismiss(animated: true) { self?.offlineClearSelection() }
            })
        }
    }
    private func offlineBrowse(_ account: OfflineArchive.Account, address: String? = nil) {
        if account.locked {
            let alert = UIAlertController(title: account.name,
                message: MobileStrings.text("登录状态需要验证。请使用原账号重新连接并打开要恢复的会话。"), preferredStyle: .alert)
            alert.addAction(UIAlertAction(title: MobileStrings.text("关闭"), style: .cancel))
            alert.addAction(UIAlertAction(title: MobileStrings.text("清除缓存"), style: .destructive) { [weak self] _ in self?.offlineClearSelection() })
            present(alert, animated: true)
        } else if account.status == "valid" { offlineSessions(account.id, address: address) }
        else {
            let context = LAContext()
            guard context.canEvaluatePolicy(.deviceOwnerAuthentication, error: nil) else {
                info(MobileStrings.text("请先设置系统屏幕锁")); return
            }
            cancelOfflineAuthorization()
            offlineAuthorization = (account.id, context)
            context.evaluatePolicy(.deviceOwnerAuthentication, localizedReason: MobileStrings.text("使用设备屏幕锁验证身份")) { [weak self, weak context] success, _ in
                DispatchQueue.main.async {
                    guard let self, let context, self.offlineAuthorization?.context === context else { return }
                    guard success else { self.cancelOfflineAuthorization(); return }
                    // LocalAuthentication can reply before its system sheet has released the foreground.
                    self.pendingOfflineReader = { [weak self, weak context] in
                        guard let context else { return }
                        self?.offlineSessions(account.id, address: address, authorization: context)
                    }
                    self.resumeOfflineReader()
                }
            }
        }
    }
    private func offlineSessions(_ id: Int64, address: String?, authorization: LAContext? = nil) {
        let authenticated = authorization != nil
        let ticket = generation
        loadOffline({ archive -> OfflineArchive.Account? in
            let linked = try address.flatMap { try archive.account(address: $0) }
            guard let account = try archive.account(id: id), !account.locked,
                  account.status == "valid" || authenticated,
                  address == nil || linked?.id == id else { return nil }
            return account
        }, requireForeground: !authenticated) { account in
            guard self.generation == ticket else { return }
            if let authorization {
                guard self.offlineAuthorization?.context === authorization else { return }
                guard self.offlineForeground else {
                    self.pendingOfflineReader = { [weak self, weak authorization] in
                        guard let authorization else { return }
                        self?.offlineSessions(id, address: address, authorization: authorization)
                    }
                    return
                }
                self.cancelOfflineAuthorization()
            }
            guard let account else { return }
            self.showOfflineReader(account, address: address, authenticated: authenticated)
        }
    }

    private func showOfflineReader(_ account: OfflineArchive.Account, address: String?, authenticated: Bool) {
        let resources: OfflineReaderResources
        do { resources = try OfflineReaderResources(bundle: .main) }
        catch { info(MobileStrings.text("无法读取离线缓存")); return }
        clear()
        navigation(home: false)
        gatewayMenu.isHidden = true
        subtitle.isHidden = true
        let configuration = WKWebViewConfiguration()
        configuration.websiteDataStore = .nonPersistent()
        configuration.applicationNameForUserAgent = MobileClientIdentity.userAgent
        configuration.userContentController.addUserScript(WKUserScript(source: WebScripts.fixedViewport, injectionTime: .atDocumentEnd, forMainFrameOnly: true))
        configuration.setURLSchemeHandler(resources, forURLScheme: OfflineReaderResources.scheme)
        configuration.userContentController.add(self, name: "offlineChat")
        let reader = WKWebView(frame: .zero, configuration: configuration)
        reader.navigationDelegate = self
        reader.allowsLinkPreview = false
        reader.scrollView.contentInsetAdjustmentBehavior = .never
        readerAccount = account
        readerAddress = address
        readerAuthenticated = authenticated
        readerSawUnavailable = channelMonitor?.currentPath.status == .unsatisfied
        offlineReader = reader
        page.addArrangedSubview(reader)
        if address != nil { watchChannels() }
        reader.load(URLRequest(url: OfflineReaderResources.document))
    }

    private func offlineLoadFailed() {
        guard let id = readerAccount?.id else { return }
        closeOfflineReader(id)
        if offlineForeground { info(MobileStrings.text("无法读取离线缓存")) }
    }
    private func exitOfflineHistory() {
        guard offlineReader != nil, readerAddress == nil else { return }
        home()
        offlineRetained()
    }

    private func dropOfflineReader() {
        if let reader = offlineReader {
            reader.configuration.userContentController.removeScriptMessageHandler(forName: "offlineChat")
            reader.stopLoading()
            reader.navigationDelegate = nil
        }
        if offlineReader != nil { replyReader.stop(); readingSession = nil }
        offlineReader = nil
        readerAccount = nil
        readerAddress = nil
        readerAuthenticated = false
        readerSawUnavailable = false
        readerReconnecting = false
    }

    private func offlinePayload(_ archive: OfflineArchive, account: OfflineArchive.Account,
                                action: String, input: [String: Any]) throws -> [String: Any]? {
        archive.scheduleMigration(account, session: input["sessionId"] as? String)
        if action == "list" {
            let language = MobileStrings.language
            let sessions = try archive.sessions(account).map {
                ["id": $0.id, "title": $0.title, "syncedAt": $0.syncedAt] as [String: Any]
            }
            return ["name": account.name, "lang": language, "sessions": sessions, "composerWritable": account.status == "valid"]
        }
        guard let id = input["sessionId"] as? String, id.utf8.count <= 4096 else { return nil }
        let page = try archive.recordPage(account, session: id, event: input)
        if page == nil, input["mode"] as? String == "body", input["fileIndex"] != nil { return [:] }
        return page
    }

    func userContentController(_ controller: WKUserContentController, didReceive message: WKScriptMessage) {
        if message.name == "liveTask" {
            guard #available(iOS 16.2, *), let web, message.webView === web,
                  controller === web.configuration.userContentController, message.frameInfo.isMainFrame,
                  let source = message.frameInfo.request.url, GatewayURL.same(source, documentAddress), GatewayURL.apiPath(source, documentAddress) == "/",
                  let current = web.url, GatewayURL.same(current, documentAddress), GatewayURL.apiPath(current, documentAddress) == "/",
                  let body = message.body as? [String: Any], body.count == 2, body["token"] as? String == clipboardToken,
                  let task = body["task"] as? [String: String], task.count == 7,
                  task.allSatisfy({ $0.key.utf8.count <= 8 && $0.value.utf8.count <= 2048 }) else { return }
            trackLiveTask(task, manual: false)
            return
        }
        guard message.name == "offlineChat", let reader = offlineReader, message.webView === reader,
              controller === reader.configuration.userContentController, message.frameInfo.isMainFrame,
              OfflineReaderResources.isDocument(message.frameInfo.request.url), OfflineReaderResources.isDocument(reader.url),
              offlineForeground, let visit = readerAccount, let input = message.body as? [String: Any],
              let id = input["id"] as? String, !id.isEmpty, id.utf8.count <= 64, let action = input["action"] as? String else { return }
        if action == "close" {
            if readerAddress == nil { exitOfflineHistory() } else { home() }
            return
        }
        if readerAddress == nil && (action == "reconnect" || OfflineArchive.composerActions.contains(action)) { return }
        guard OfflineArchive.composerActions.contains(action) || ["list", "session", "reconnect", "attachment", "attachmentOpen", "reading"].contains(action) else { return }
        let address = readerAddress, authenticated = readerAuthenticated
        let displayIdentity = address.flatMap { gatewayIdentity($0) }
        let displayCloud = address.flatMap { CloudConnection.isArchiveOrigin($0) ? $0 : nil }
        let displayGateway = displayCloud.flatMap { defaults.string(forKey: "display-gateway:" + $0) }
        let nativeTheme: [String: Any] = ["theme": theme, "dark": traitCollection.userInterfaceStyle == .dark]
        if let address, !knownConnection(address) || removingOfflineRoutes.contains(address) { home(); return }
        let sessionId = input["sessionId"] as? String, before = input["before"] as? String
        guard (sessionId?.utf8.count ?? 0) <= 4096, (before?.utf8.count ?? 0) <= 8192 else { return }
        OfflineArchive.queue.async { [weak self, offlineArchive] in
            var authorized = false
            var result: [String: Any] = ["error": "offline-unavailable"]
            var attachment: URL?
            do {
                let linked = try address.flatMap { try offlineArchive.account(address: $0) }
                if let account = try offlineArchive.account(id: visit.id),
                   account.matches(visit.gateway, visit.identity), account.epoch == visit.epoch,
                   !account.locked, account.status == "valid" || (authenticated && account.status == visit.status),
                   address == nil || linked?.id == visit.id {
                    authorized = true
                    switch action {
                    case "list", "session":
                        if let payload = try self?.offlinePayload(offlineArchive, account: account, action: action, input: input) {
                            result = payload
                            if action == "list" {
                                let bound: [String: Any]? = DisplayStorage.queue.sync {
                                    if let displayCloud {
                                        return (try? DisplayStorage.execute(binding: displayCloud + "\0cloud", gateway: displayGateway,
                                            command: ["op": "read", "key": "appearance"])) as? [String: Any]
                                    }
                                    return displayIdentity.flatMap { identity -> [String: Any]? in
                                        guard let credential = DeviceBinding.load(GatewayChannels.vault(identity)) else { return nil }
                                        return (try? DisplayStorage.execute(binding: identity + "\0" + credential.token,
                                            command: ["op": "read", "key": "appearance"])) as? [String: Any]
                                    }
                                }
                                result["historyOnly"] = address == nil
                                result["resumeOnline"] = address != nil && displayCloud == nil && account.status == "valid"
                                if address == nil { result["composerWritable"] = false }
                                let saved = try? offlineArchive.appearance(account)
                                result["appearance"] = bound ?? saved
                                result["reading"] = saved?["reader"]
                                result["nativeTheme"] = nativeTheme
                            }
                        }
                    case "reading":
                        if (input["command"] as? [String: Any])?["op"] as? String == "library" {
                            let system = (input["command"] as? [String:Any])?["system"] as? Bool == true
                            let data = OfflineVoice.library(["op":"library"], system: system)
                            result = try JSONSerialization.jsonObject(with: Data(data.utf8)) as? [String:Any] ?? [:]
                        }
                    case "attachment":
                        result = try offlineArchive.transferAttachment(account, input) ?? [:]
                    case "attachmentOpen":
                        attachment = try offlineArchive.exportTransferAttachment(account, input, name: Self.offlineAttachmentName(input))
                    case "reconnect":
                        if let sessionId, try offlineArchive.recordPage(account, session: sessionId, event: [:]) == nil {
                            authorized = false
                        }
                    case "composerRead", "composerWrite", "composerPending":
                        result = try offlineArchive.composer(account, action: action, input: input)
                    default: break
                    }
                }
            } catch {}
            DispatchQueue.main.async {
                guard let self else { return }
                let current = { self.offlineReader === reader && self.offlineForeground }
                if action == "attachmentOpen", let attachment {
                    let opened = self.openOfflineAttachment(attachment, current: current)
                    if current() { self.replyOfflineReader(reader, id: id, result: ["opened": opened]) }
                    return
                }
                guard current() else { return }
                guard authorized else { self.home(); return }
                if action == "list", address == nil, result["historyOnly"] as? Bool != true {
                    self.offlineLoadFailed()
                    return
                }
                if action == "list" || action == "session" && result["error"] == nil {
                    if self.readingSession != sessionId { self.replyReader.stop() }
                    self.readingSession = action == "list" ? nil : sessionId
                }
                if action == "reading" {
                    guard let sessionId, sessionId == self.readingSession,
                          let command = input["command"] as? [String:Any] else { return }
                    if command["op"] as? String != "library",
                       let data = try? JSONSerialization.data(withJSONObject: command) {
                        let ok = self.replyReader.command(String(decoding: data, as: UTF8.self)) { [weak self, weak reader] key, state, position, duration in
                            guard let self, let reader, self.offlineReader === reader, self.offlineForeground,
                                  self.readingSession == sessionId else { return }
                            reader.callAsyncJavaScript("window.BridgeOfflineReading?.receive(key,state,position,duration)",
                                arguments: ["key":key,"state":state,"position":position,"duration":duration], in: nil, in: .page) { _ in }
                        }
                        result = ["status":ok ?? "error"]
                    }
                }
                if action == "reconnect" {
                    self.reconnectOffline(reader, requestId: id, visit: visit, address: address, sessionId: sessionId,
                                          anchor: input["anchor"] as? [String: Any])
                } else {
                    self.replyOfflineReader(reader, id: id, result: result)
                }
            }
        }
    }

    private func replyOfflineReader(_ reader: WKWebView, id: String, result: [String: Any]) {
        guard reader === offlineReader, offlineForeground else { return }
        reader.callAsyncJavaScript("window.OfflineChatReader?.receive(id, reply)", arguments: ["id": id, "reply": result],
                                   in: nil, in: .page) { _ in }
    }

    private func reconnectOffline(_ reader: WKWebView, requestId: String, visit: OfflineArchive.Account, address: String?,
                                  sessionId: String?, anchor: [String: Any]?) {
        guard let address, knownConnection(address), let root = URL(string: networkAddress(address) + "/") else {
            replyOfflineReader(reader, id: requestId, result: ["error": "offline-unavailable"]); return
        }
        guard !readerReconnecting else {
            replyOfflineReader(reader, id: requestId, result: ["error": "offline-unavailable"]); return
        }
        let target: (URL, String)?
        if let sessionId {
            target = offlineReconnectTarget(address, sessionId: sessionId, anchor: anchor)
            guard target != nil else { replyOfflineReader(reader, id: requestId, result: ["error": "offline-unavailable"]); return }
        } else { target = nil }
        readerReconnecting = true
        let fail = { [weak self, weak reader] in
            guard let self, let reader, self.offlineReader === reader else { return }
            self.readerReconnecting = false
            self.replyOfflineReader(reader, id: requestId, result: ["error": "offline-unavailable"])
        }
        let resume = { [weak self, weak reader] (url: URL) in
            guard let self, let reader, self.offlineReader === reader else { fail(); return }
            reader.callAsyncJavaScript("return window.OfflineChatReader?.resumeAllowed(id)",
                arguments: ["id": requestId], in: nil, in: .page) { [weak self, weak reader] result in
                guard let self, let reader, self.offlineReader === reader, self.offlineForeground,
                      self.readerAddress == address, self.knownConnection(address), self.presentedViewController == nil,
                      (try? result.get()) as? Bool == true else { fail(); return }
                if let cloud = self.cloudConnection, cloud.archiveOrigin == address {
                    if target == nil { self.openCloud(cloud.profile, cloud.binding, cloud.name) }
                    else {
                        self.connect(cloud.entry, address: address, cloud: cloud)
                        self.cloudPendingFragment = URLComponents(url: url, resolvingAgainstBaseURL: false)?.percentEncodedFragment
                    }
                } else { self.openComputer(address, url) }
            }
        }
        let reject = { [weak self] (auth: [String: Any]) in
            guard let self else { return }
            self.markOfflineStatus(address, self.rejectedOfflineStatus(auth))
            DeviceBinding.clear(address)
            self.home()
        }
        fetch(address: address, route: "/api/auth", offlineReconnect: true) { [weak self, weak reader] response in
            guard let self, let reader, self.offlineReader === reader, self.offlineForeground else { fail(); return }
            guard case .success(let auth) = response else { fail(); return }
            guard auth["authenticated"] as? Bool == true,
                  let scope = auth["sessionSync"] as? [String: Any], scope["version"] as? Int == 1,
                  (scope["gatewayId"] as? String).map({ self.offlineGateway($0, address: address) }) == visit.gateway, scope["identity"] as? String == visit.identity else {
                if auth["authenticated"] as? Bool == false {
                    reject(auth)
                } else { fail() }
                return
            }
            guard let (url, proof) = target else { resume(root); return }
            self.fetch(address: address, route: proof, offlineReconnect: true) { [weak self, weak reader] result in
                guard let self, let reader, self.offlineReader === reader, self.offlineForeground,
                      case .success(let page) = result else { fail(); return }
                if page["authenticated"] as? Bool == false { reject(page); return }
                guard page["index"] is [[String: Any]] else { fail(); return }
                resume(url)
            }
        }
    }

    private func offlineReconnectTarget(_ address: String, sessionId: String, anchor: [String: Any]?) -> (URL, String)? {
        guard let tuple = (try? JSONSerialization.jsonObject(with: Data(sessionId.utf8))) as? [String], tuple.count == 3 else { return nil }
        let provider = tuple[0], host = tuple[1], identifier = tuple[2]
        let family = String(provider.split(separator: ":").first ?? "")
        var query = [URLQueryItem(name: "mode", value: "recent"), URLQueryItem(name: "indexOnly", value: "1"),
                     URLQueryItem(name: "limit", value: "1")]
        let routeHost: String, path: String
        if ["claude", "deepseek", "zcode", "antigravity"].contains(family) {
            guard provider == family || provider.range(of: #"^(claude|deepseek):[a-f0-9]{32}$"#, options: .regularExpression) != nil else { return nil }
            routeHost = "desktop:" + provider
            path = "/api/desktop-sessions/" + family + "/sync"
            query.append(URLQueryItem(name: "sessionId", value: identifier))
            if provider != family { query.append(URLQueryItem(name: "entry", value: provider)) }
        } else {
            guard UUID(uuidString: identifier) != nil, family == "codex" || family == "wsl" else { return nil }
            routeHost = host
            path = "/api/sessions/" + identifier + "/sync"
            query.append(URLQueryItem(name: "host", value: host))
        }
        // URLComponents leaves '+' literal in query values. Encode it to avoid
        // server-side form decoding changing an exact provider session ID.
        var proof = URLComponents()
        proof.path = path
        proof.queryItems = query
        guard let base = try? GatewayURL.chat(address, thread: identifier, host: routeHost),
              var route = URLComponents(url: base, resolvingAgainstBaseURL: false) else { return nil }
        if let key = anchor?["key"] as? String, key.range(of: #"^[A-Za-z0-9_-]{1,128}$"#, options: .regularExpression) != nil,
           let offset = anchor?["offset"] as? Double, offset.isFinite, abs(offset) <= 100_000 {
            var position: [String: Any] = ["key": key, "offset": offset]
            if let turnId = anchor?["turnId"] as? String, !turnId.isEmpty, turnId.utf8.count <= 512 { position["turnId"] = turnId }
            if let questionKey = anchor?["questionKey"] as? String,
               questionKey.range(of: #"^[A-Za-z0-9_-]{1,128}$"#, options: .regularExpression) != nil {
                position["questionKey"] = questionKey
            }
            if let json = try? JSONSerialization.data(withJSONObject: position) {
                route.queryItems = [URLQueryItem(name: "offlineAnchor", value: String(decoding: json, as: UTF8.self))]
            }
        }
        guard let target = route.url, let encoded = proof.percentEncodedQuery else { return nil }
        return (target, proof.percentEncodedPath + "?" + encoded.replacingOccurrences(of: "+", with: "%2B"))
    }
    private func offlineDate(_ time: Int64) -> String {
        Date(timeIntervalSince1970: Double(time) / 1000).formatted(date: .abbreviated, time: .shortened)
    }
    private func offlineClearSelection() {
        loadOffline({ try $0.available(retained: false) }) { accounts in
            guard !accounts.isEmpty else { self.info(MobileStrings.text("没有可清除的离线缓存")); return }
            let (navigation, content) = self.sheet(MobileStrings.text("选择要清除缓存的电脑"))
            var selection = Set<Int64>()
            for account in accounts {
                content.addArrangedSubview(self.sourceSwitch(self.label(account.name), name: account.name, on: false) { selected in
                    if selected { selection.insert(account.id) } else { selection.remove(account.id) }
                })
            }
            content.addArrangedSubview(self.button(MobileStrings.text("继续"), symbol: "arrow.right") { [weak self, weak navigation] in
                guard !selection.isEmpty else { return }
                navigation?.dismiss(animated: true) { self?.offlineClearDates(Array(selection)) }
            })
        }
    }
    private func offlineClearDates(_ ids: [Int64]) {
        let (navigation, content) = sheet(MobileStrings.text("按原始提问日期清除"))
        let calendar = Calendar.current
        let start = UIDatePicker(), end = UIDatePicker()
        for picker in [start, end] { picker.datePickerMode = .date; picker.preferredDatePickerStyle = .compact }
        start.accessibilityLabel = MobileStrings.text("开始日期")
        end.accessibilityLabel = MobileStrings.text("结束日期")
        content.addArrangedSubview(card([label(MobileStrings.text("开始日期")), start, label(MobileStrings.text("结束日期")), end]))
        content.addArrangedSubview(button(MobileStrings.text("清除选定日期"), symbol: "calendar") { [weak self, weak navigation] in
            let first = calendar.startOfDay(for: start.date), last = calendar.startOfDay(for: end.date)
            guard first <= last, let limit = calendar.date(byAdding: .day, value: 1, to: last) else {
                let alert = UIAlertController(title: MobileStrings.text("结束日期不能早于开始日期"), message: nil, preferredStyle: .alert)
                alert.addAction(UIAlertAction(title: MobileStrings.text("好"), style: .cancel))
                navigation?.present(alert, animated: true); return
            }
            self?.confirmOfflineClear(ids, start: Int64(first.timeIntervalSince1970 * 1000), end: Int64(limit.timeIntervalSince1970 * 1000),
                dates: first.formatted(date: .abbreviated, time: .omitted) + " – " + last.formatted(date: .abbreviated, time: .omitted), from: navigation)
        })
        content.addArrangedSubview(button(MobileStrings.text("全部日期"), symbol: "trash") { [weak self, weak navigation] in
            self?.confirmOfflineClear(ids, start: .min, end: .max, dates: MobileStrings.text("全部日期"), from: navigation)
        })
    }
    private func confirmOfflineClear(_ ids: [Int64], start: Int64, end: Int64, dates: String, from navigation: UINavigationController?) {
        let alert = UIAlertController(title: MobileStrings.text("清除离线缓存？"),
            message: dates + "\n\n" + MobileStrings.text("选定日期内的整轮聊天会从本机缓存移除。"), preferredStyle: .alert)
        alert.addAction(UIAlertAction(title: MobileStrings.text("取消"), style: .cancel))
        alert.addAction(UIAlertAction(title: MobileStrings.text("清除"), style: .destructive) { [weak self, weak navigation] _ in
            navigation?.dismiss(animated: true) {
                guard let self else { return }
                let progress = UIAlertController(title: nil, message: MobileStrings.text("正在释放空间…"), preferredStyle: .alert)
                self.present(progress, animated: false)
                OfflineArchive.queue.async { [weak self] in
                    let result = Result {
                        let archive = self?.offlineArchive
                        guard let archive else { return Int64(0) }
                        let scopes = try archive.legacyScopes(ids, from: start, before: end)
                        let shared = try DisplayStorage.queue.sync { try DisplayStorage.forgetHistory(scopes) }
                        return try shared + archive.clearTurns(ids, from: start, before: end)
                    }
                    DispatchQueue.main.async {
                        progress.dismiss(animated: true) {
                            guard let self else { return }
                            self.pushOfflineState()
                            switch result {
                            case .success(let released):
                                self.routeNotice(String(format: MobileStrings.text("清理完成，已释放 %.2f MB"), Double(released) / 1_000_000))
                            case .failure:
                                self.info(MobileStrings.text("无法更新离线缓存，请重试"))
                            }
                        }
                    }
                }
            }
        })
        navigation?.present(alert, animated: true)
    }
    @objc private func refreshNotificationPermission() {
        updateBackgroundAlertStatus()
        guard let button = notificationPermissionButton else { return }
        UNUserNotificationCenter.current().getNotificationSettings { [weak button] settings in
            DispatchQueue.main.async {
                let allowed = settings.authorizationStatus == .authorized && settings.alertSetting == .enabled
                button?.configuration?.subtitle = MobileStrings.text(allowed ? "已允许" : "前往授权")
                button?.configuration?.subtitleTextAttributesTransformer = UIConfigurationTextAttributesTransformer { attributes in
                    var result = attributes
                    result.foregroundColor = allowed ? .secondaryLabel : .systemRed
                    return result
                }
            }
        }
    }
    private func openNotificationSettings() {
        let destination: String
        if #available(iOS 16.0, *) { destination = UIApplication.openNotificationSettingsURLString }
        else { destination = UIApplication.openSettingsURLString }
        if let url = URL(string: destination) { UIApplication.shared.open(url) }
    }
    @objc private func settings() {
        let (sheet, content) = sheet(MobileStrings.text("设置"))
        populateSettings(sheet, content: content)
    }
    private func settingsButton(_ title: String, symbol: String, action: @escaping () -> Void) -> UIButton {
        let row = homeTextButton(title, symbol: symbol, action: action)
        row.contentHorizontalAlignment = .leading
        row.configuration?.titleAlignment = .leading
        let symbolWidth = row.configuration?.image?.size.width ?? 0
        row.configuration?.imagePadding = max(4, 36 - symbolWidth)
        row.configuration?.contentInsets = NSDirectionalEdgeInsets(top: 8, leading: 0, bottom: 8, trailing: 0)
        row.configuration?.titleLineBreakMode = .byWordWrapping
        row.configuration?.subtitleLineBreakMode = .byWordWrapping
        row.configuration?.titlePadding = 3
        return row
    }
    private func settingsSection(_ title: String, items: [UIView]) -> UIStackView {
        let rows = card(items)
        rows.directionalLayoutMargins = NSDirectionalEdgeInsets(top: 8, leading: 16, bottom: 8, trailing: 16)
        rows.spacing = 4
        let section = column(spacing: 8)
        let heading = label(MobileStrings.text(title), size: 17, weight: .semibold)
        heading.accessibilityTraits.insert(.header)
        section.addArrangedSubview(heading)
        section.addArrangedSubview(rows)
        return section
    }
    private func populateSettings(_ sheet: UINavigationController, content: UIStackView) {
        let tasks = MobileStrings.text("前台任务提醒"), updates = MobileStrings.text("更新提醒")
        let permission = settingsButton(MobileStrings.text("通知权限"), symbol: "bell.badge") { [weak self] in self?.openNotificationSettings() }
        notificationPermissionButton = permission
        let sources = settingsButton(MobileStrings.text("通知来源"), symbol: "desktopcomputer") { [weak self, weak sheet] in
            sheet?.dismiss(animated: true) { self?.notificationSources() }
        }
        let test = settingsButton(MobileStrings.text("发送测试通知"), symbol: "paperplane") { [weak self, weak sheet] in
            sheet?.dismiss(animated: true) { self?.testNotification() }
        }
        test.configuration?.subtitle = MobileStrings.text("10 秒后提醒")
        let permissions = settingsSection("系统权限", items: [permission, sources, test])
        let help = UIButton(type: .infoLight)
        help.accessibilityLabel = MobileStrings.text("前台任务提醒说明")
        help.widthAnchor.constraint(equalToConstant: 44).isActive = true
        help.heightAnchor.constraint(greaterThanOrEqualToConstant: 44).isActive = true
        help.addAction(UIAction { [weak sheet] _ in
            let alert = UIAlertController(title: tasks, message: MobileStrings.text("App 打开时提醒已连接电脑的新任务消息。离开 App 或锁屏后不保证通知；可在电脑端配置 Bark 或 ntfy。"), preferredStyle: .alert)
            alert.addAction(UIAlertAction(title: MobileStrings.text("好"), style: .default))
            sheet?.present(alert, animated: true)
        }, for: .touchUpInside)
        let refreshPermissions = { [weak self, weak permissions] (denied: Bool) in
            guard let self, let permissions else { return }
            permissions.isHidden = !denied && !self.defaults.bool(forKey: "foregroundAlerts") && !self.backgroundAlerts && !self.appUpdates.enabled
            if !permissions.isHidden { self.refreshNotificationPermission() }
        }
        let details = UIStackView(arrangedSubviews: [label(tasks, size: 17), help])
        details.alignment = .center
        let taskSwitch = switchRow(details, name: tasks, on: defaults.bool(forKey: "foregroundAlerts")) { [weak self] toggle in
            let enabling = toggle.isOn
            toggle.isEnabled = false
            self?.toggleForegroundAlerts { [weak toggle] allowed in
                toggle?.setOn(allowed, animated: true); toggle?.isEnabled = true
                refreshPermissions(enabling && !allowed)
            }
        }
        let background = MobileStrings.text("后台任务提醒")
        let backgroundDetails = column(spacing: 4)
        let status = label("", size: 13, secondary: true)
        backgroundAlertStatus = status
        updateBackgroundAlertStatus()
        backgroundDetails.addArrangedSubview(label(background, size: 17))
        backgroundDetails.addArrangedSubview(status)
        let backgroundSwitch = switchRow(backgroundDetails, name: background, on: backgroundAlerts) { [weak self] toggle in
            let enabling = toggle.isOn
            toggle.isEnabled = false
            self?.requestBackgroundAlerts(enabling) { [weak toggle] allowed in
                toggle?.setOn(allowed, animated: true); toggle?.isEnabled = true
                refreshPermissions(enabling && !allowed)
            }
        }
        let updateSwitch = switchRow(label(updates, size: 17), name: updates, on: appUpdates.enabled) { [weak self] toggle in
            self?.appUpdates.enabled = toggle.isOn
            if !toggle.isOn { UNUserNotificationCenter.current().removeDeliveredNotifications(withIdentifiers: ["bridge-app-update"]) }
            self?.cancelSync(); self?.sync()
            refreshPermissions(false)
        }
        for row in [taskSwitch, backgroundSwitch, updateSwitch] { row.heightAnchor.constraint(greaterThanOrEqualToConstant: 44).isActive = true }
        content.addArrangedSubview(settingsSection("通知", items: [taskSwitch, backgroundSwitch, updateSwitch]))
        if let address = pushAddress, notificationSourceEnabled(address), channelEnabled(address) {
            let name = MobileStrings.text("这台电脑的 Apple 推送")
            let enabled = defaults.bool(forKey: "apnsEnabled:" + address)
            let pushSwitch = switchRow(label(name, size: 17), name: name, on: enabled) { [weak self] toggle in
                guard let self, self.pushAddress == address else { toggle.isOn.toggle(); return }
                let desired = toggle.isOn
                toggle.isEnabled = false
                self.changePush(address, enabled: desired) { [weak toggle] success in
                    toggle?.isEnabled = true
                    toggle?.setOn(success ? desired : !desired, animated: true)
                }
            }
            content.addArrangedSubview(self.card([pushSwitch]))
        }
        content.addArrangedSubview(permissions)
        refreshPermissions(false)

        let languages = UISegmentedControl(items: ["简体中文", "English"])
        languages.selectedSegmentIndex = MobileStrings.language == "en" ? 1 : 0
        languages.accessibilityLabel = "语言 / Language"
        languages.addAction(UIAction { [weak self, weak languages, weak sheet, weak content] _ in
            guard let self, let languages, let sheet, let content else { return }
            let language = languages.selectedSegmentIndex == 1 ? "en" : "zh"
            self.defaults.set(language, forKey: "bridge-language")
            self.updateGatewayMenu()
            if let web = self.web, let url = web.url, GatewayURL.same(url, self.documentAddress) {
                web.evaluateJavaScript("window.BridgeNativeLanguage?.apply('\(language)')")
            } else if self.web == nil, self.offlineReader == nil, self.pendingEntry == nil,
                      !self.cloudOpening, self.cloudHomeRows != nil, self.cloudRows === self.cloudHomeRows {
                self.home()
            }
            sheet.topViewController?.title = MobileStrings.text("设置")
            content.arrangedSubviews.forEach { $0.removeFromSuperview() }
            self.populateSettings(sheet, content: content)
        }, for: .valueChanged)
        let themes = ["system", "light", "dark"]
        let choice = UISegmentedControl(items: ["跟随系统", "浅色", "深色"].map(MobileStrings.text))
        choice.accessibilityLabel = MobileStrings.text("主题")
        choice.selectedSegmentIndex = themes.firstIndex(of: theme) ?? 0
        choice.addAction(UIAction { [weak self, weak choice] _ in
            guard let self, let index = choice?.selectedSegmentIndex, themes.indices.contains(index) else { return }
            self.defaults.set(themes[index], forKey: "settingsTheme"); self.applyTheme()
        }, for: .valueChanged)
        let current = Bundle.main.object(forInfoDictionaryKey: "BridgeReleaseVersion") as? String ?? "2.0.0"
        let updateStatus = label("", size: 13, secondary: true)
        updateStatus.isHidden = true
        let cached = settingsButton("", symbol: "doc.text") { [weak self, weak sheet] in
            guard let self, let sheet, let release = self.appUpdates.latest() else { return }
            self.showAppUpdate(release, from: sheet)
        }
        cachedUpdateButton = cached
        refreshCachedUpdate()
        let check = settingsButton(MobileStrings.text("应用更新"), symbol: "arrow.down.circle") {}
        check.configuration?.subtitle = current
        check.addAction(UIAction { [weak self, weak sheet, weak check, weak updateStatus] _ in
            guard let self, let sheet, let check, let updateStatus else { return }
            self.checkUpdate(current: current, sheet: sheet, check: check, status: updateStatus)
        }, for: .touchUpInside)
        let appearance = column(spacing: 8)
        appearance.addArrangedSubview(label(MobileStrings.text("主题"), size: 16))
        appearance.addArrangedSubview(choice)
        appearance.addArrangedSubview(label("语言 / Language", size: 16))
        appearance.addArrangedSubview(languages)
        var app: [UIView] = [appearance, settingsButton(MobileStrings.text("云服务"), symbol: "icloud") { [weak self, weak sheet] in
            sheet?.dismiss(animated: true) { self?.cloudDirectory() }
        }]
        if CloudDiagnostics.enabled {
            app.append(settingsButton(MobileStrings.text("复制云连接诊断"), symbol: "doc.on.doc") { [weak sheet] in
                UIPasteboard.general.string = CloudDiagnostics.text()
                let alert = UIAlertController(title: MobileStrings.text("云连接诊断已复制"), message: nil, preferredStyle: .alert)
                alert.addAction(UIAlertAction(title: MobileStrings.text("好"), style: .default))
                sheet?.present(alert, animated: true)
            })
        }
        app += [
            settingsButton(MobileStrings.text("保留的离线记录"), symbol: "tray.full") { [weak self, weak sheet] in
                sheet?.dismiss(animated: true) { self?.offlineRetained() }
            },
            settingsButton(MobileStrings.text("存储空间"), symbol: "internaldrive") { [weak self, weak sheet] in
                if let sheet { self?.showStorage(sheet) }
            },
            settingsButton(MobileStrings.text("清除离线缓存"), symbol: "trash") { [weak self, weak sheet] in
                sheet?.dismiss(animated: true) { self?.offlineClearSelection() }
            },
            cached, check, updateStatus
        ]
        content.addArrangedSubview(settingsSection("应用", items: app))
        if #available(iOS 16.2, *) {
            let automatic = MobileStrings.text("自动跟踪运行中的聊天")
            let showTitle = MobileStrings.text("显示聊天标题")
            content.addArrangedSubview(settingsSection("灵动岛与锁屏", items: [
                switchRow(label(automatic, size: 17), name: automatic, on: LiveActivityController.shared.automatic) { [weak self] toggle in
                    self?.defaults.set(!toggle.isOn, forKey: "disableAutomaticActivity")
                    if toggle.isOn { self?.syncLiveActivity() }
                    else { Task { await LiveActivityController.shared.stopAutomatic() } }
                },
                switchRow(label(showTitle, size: 17), name: showTitle, on: LiveActivityController.shared.showTitle) { [weak self] toggle in
                    self?.defaults.set(!toggle.isOn, forKey: "hideActivityTitle")
                    if toggle.isOn { self?.syncLiveActivity() }
                    else { Task { await LiveActivityController.shared.hideTitle() } }
                },
                label(MobileStrings.text("也可以从电脑菜单固定一个聊天。标题仅在网关允许时显示，状态过期后显示上次同步时间。"), secondary: true),
                settingsButton(MobileStrings.text("预览灵动岛"), symbol: "capsule") { [weak self, weak sheet] in
                    sheet?.dismiss(animated: true) {
                        Task { do { try await LiveActivityController.shared.preview() }
                            catch { self?.info(error.localizedDescription) } }
                    }
                },
                settingsButton(MobileStrings.text("结束灵动岛显示"), symbol: "xmark.circle") { Task { await LiveActivityController.shared.stop() } }
            ]))
        }
    }
    private final class StoragePage: UIViewController {
        var snapshot: Task<AppStorage, Error>?
        deinit { snapshot?.cancel() }
    }
    private func showStorage(_ navigation: UINavigationController) {
        let page = StoragePage()
        page.title = MobileStrings.text("存储空间")
        page.view.backgroundColor = .systemGroupedBackground
        let content = scrollContent(in: page.view)
        navigation.pushViewController(page, animated: true)
        refreshStorage(page, content: content)
    }
    private func refreshStorage(_ page: StoragePage, content: UIStackView, cleared: Bool = false) {
        content.arrangedSubviews.forEach { $0.removeFromSuperview() }
        let status = label(MobileStrings.text("正在统计…"), secondary: true)
        content.addArrangedSubview(status)
        page.snapshot?.cancel()
        let scan = Task.detached(priority: .utility) { try AppStorage.measure() }
        page.snapshot = scan
        Task { @MainActor [weak self, weak page, weak content, weak status] in
            let result = await scan.result
            guard let self, let page, let content, let status, status.superview === content, !scan.isCancelled else { return }
            guard case .success(let usage) = result else {
                status.text = MobileStrings.text("暂时无法读取存储空间")
                return
            }
            status.removeFromSuperview()
            @MainActor func row(_ name: String, bytes: Int64) -> UIView {
                let total = name == "合计"
                let title = self.label(MobileStrings.text(name), size: 16, weight: total ? .semibold : .regular)
                let size = self.label(MobileStrings.storageSize(bytes), size: 16, weight: total ? .semibold : .regular, secondary: !total)
                size.textAlignment = .right
                size.font = UIFontMetrics.default.scaledFont(for: .monospacedDigitSystemFont(ofSize: 16, weight: total ? .semibold : .regular))
                size.setContentCompressionResistancePriority(.required, for: .horizontal)
                let pair = UIStackView(arrangedSubviews: [title, size])
                pair.spacing = 10
                pair.alignment = .firstBaseline
                pair.heightAnchor.constraint(greaterThanOrEqualToConstant: 32).isActive = true
                return pair
            }
            for (heading, parts) in [("本机数据", AppStorage.data), ("缓存", AppStorage.cache)] {
                var items = parts.filter { usage[$0] > 0 }.map { row($0.rawValue, bytes: usage[$0]) }
                items.append(row("合计", bytes: parts.reduce(0) { $0 + usage[$1] }))
                content.addArrangedSubview(self.settingsSection(heading, items: items))
            }
            let clear = self.button(MobileStrings.text("清除网页缓存"), symbol: "trash") { [weak self, weak page, weak content] in
                guard let page, let content else { return }
                self?.confirmWebCacheClear(page, content: content)
            }
            if cleared { clear.configuration?.subtitle = MobileStrings.text("网页缓存已清除") }
            content.addArrangedSubview(clear)
        }
    }
    private func confirmWebCacheClear(_ page: StoragePage, content: UIStackView) {
        let alert = UIAlertController(title: MobileStrings.text("清除网页缓存？"),
            message: MobileStrings.text("仅清除网页加载缓存。保留登录、配对、草稿和离线记录。"), preferredStyle: .alert)
        alert.addAction(UIAlertAction(title: MobileStrings.text("取消"), style: .cancel))
        alert.addAction(UIAlertAction(title: MobileStrings.text("清除"), style: .destructive) { [weak self, weak page, weak content] _ in
            guard let page, let content, page.navigationController?.topViewController === page else { return }
            content.isUserInteractionEnabled = false
            WKWebsiteDataStore.default().removeData(ofTypes: [WKWebsiteDataTypeDiskCache, WKWebsiteDataTypeMemoryCache],
                                                    modifiedSince: .distantPast) { [weak self, weak page, weak content] in
                guard let page, let content else { return }
                content.isUserInteractionEnabled = true
                self?.refreshStorage(page, content: content, cleared: true)
            }
        })
        page.present(alert, animated: true)
    }
    private func refreshCachedUpdate() {
        guard let button = cachedUpdateButton else { return }
        let release = appUpdates.latest()
        button.configuration?.title = release.map { MobileStrings.text("查看更新") + " " + $0.version }
        button.isHidden = release == nil
    }
    private func checkUpdate(current: String, sheet: UIViewController, check: UIButton, status: UILabel) {
        check.isEnabled = false; status.isHidden = false; status.text = MobileStrings.text("正在检查更新…")
        var request = URLRequest(url: MobileRelease.api); request.timeoutInterval = 20
        request.setValue("application/vnd.github+json", forHTTPHeaderField: "Accept")
        request.setValue("Codex-Mobile-Bridge/" + current, forHTTPHeaderField: "User-Agent")
        let session = URLSession(configuration: .ephemeral, delegate: NoRedirect(), delegateQueue: nil)
        session.dataTask(with: request) { [weak self, weak sheet, weak check, weak status] data, response, error in
            defer { session.finishTasksAndInvalidate() }
            var candidate: MobileRelease?; var failed = false
            do {
                guard error == nil, (response as? HTTPURLResponse)?.statusCode == 200, let data, data.count <= 4 * 1024 * 1024 else { throw URLError(.badServerResponse) }
                candidate = try MobileRelease.select(data, current: current)
            } catch { failed = true }
            DispatchQueue.main.async {
                guard let self, let sheet, sheet.presentingViewController != nil, let check, let status else { return }
                check.isEnabled = true
                if !failed {
                    guard let candidate else { status.text = MobileStrings.text("当前已是此通道最新版本。"); return }
                    self.appUpdates.remember(candidate); self.refreshCachedUpdate()
                    status.isHidden = true
                    self.showAppUpdate(self.appUpdates.latest() ?? candidate, from: sheet)
                    return
                }
                let url = URL(string: MobileRelease.repository + "/releases")!
                status.text = MobileStrings.text("检查失败，请检查网络后重试。也可以打开版本页面。")
                guard sheet.presentedViewController == nil else { return }
                let alert = UIAlertController(title: status.text, message: nil, preferredStyle: .alert)
                alert.addAction(UIAlertAction(title: MobileStrings.text("取消"), style: .cancel))
                alert.addAction(UIAlertAction(title: "GitHub Releases ↗", style: .default) { _ in UIApplication.shared.open(url) })
                sheet.present(alert, animated: true)
            }
        }.resume()
    }
    private func receiveAppUpdate(_ snapshot: [String: Any]) {
        appUpdates.receive(snapshot)
        refreshCachedUpdate()
        guard let release = appUpdates.pending(), UIApplication.shared.applicationState == .active else { return }
        if web == nil, presentedViewController == nil { showPendingAppUpdate(); return }
        guard !updateNotificationPending else { return }
        updateNotificationPending = true
        let center = UNUserNotificationCenter.current()
        center.getNotificationSettings { [weak self] settings in DispatchQueue.main.async {
            guard let self else { return }
            guard self.appUpdates.pending()?.version == release.version, UIApplication.shared.applicationState == .active,
                  settings.authorizationStatus == .authorized || settings.authorizationStatus == .provisional,
                  settings.alertSetting == .enabled else { self.updateNotificationPending = false; return }
            let content = UNMutableNotificationContent()
            content.title = MobileStrings.text("发现新版本") + " " + release.version
            content.body = MobileStrings.text("查看新版与安装指引")
            content.userInfo = ["appUpdate": true]
            center.add(UNNotificationRequest(identifier: "bridge-app-update", content: content, trigger: nil)) { error in DispatchQueue.main.async {
                self.updateNotificationPending = false
                if error == nil { self.appUpdates.shown(release) }
            } }
        } }
    }
    // A notification tap may precede activation. Its release is already marked
    // shown, so the automatic reminder check alone cannot recover the tap.
    private var pendingAppUpdateTap = false
    private func showPendingAppUpdate() {
        if pendingAppUpdateTap { openAppUpdateNotification(); return }
        guard web == nil, presentedViewController == nil, let release = appUpdates.pending() else { return }
        showAppUpdate(release, from: self)
    }
    func openAppUpdateNotification() {
        pendingAppUpdateTap = UIApplication.shared.applicationState != .active || viewIfLoaded?.window == nil
        guard !pendingAppUpdateTap, let release = appUpdates.latest() else { return }
        var presenter: UIViewController = self
        while let next = presenter.presentedViewController { presenter = next }
        showAppUpdate(release, from: presenter)
    }
    private func showAppUpdate(_ release: MobileRelease, from presenter: UIViewController) {
        guard UIApplication.shared.applicationState == .active, presenter.viewIfLoaded?.window != nil,
              presenter.presentedViewController == nil else { return }
        let page = UIViewController(); page.title = MobileStrings.text("发现新版本") + " " + release.version
        page.view.backgroundColor = .systemBackground
        let notes = UIView(), navigation = UINavigationController(rootViewController: page)
        navigation.modalPresentationStyle = .pageSheet
        navigation.sheetPresentationController?.detents = [.medium(), .large()]
        navigation.sheetPresentationController?.prefersGrabberVisible = true
        page.navigationItem.rightBarButtonItem = UIBarButtonItem(systemItem: .close, primaryAction: UIAction { [weak navigation] _ in navigation?.dismiss(animated: true) })
        scrollContent(in: notes).addArrangedSubview(label(release.notes, size: 15))
        let actions = UIStackView(); actions.axis = .horizontal; actions.spacing = 4; actions.distribution = .fillProportionally
        let links = homeTextButton("GitHub Releases ↗") { UIApplication.shared.open(release.page) }
        let update = homeTextButton(MobileStrings.text("更新")) { [weak navigation] in
            guard let navigation else { return }
            let guide = UIAlertController(title: MobileStrings.text("查看新版与安装指引"), message: MobileStrings.text("iOS App 需要使用自己的 Apple 账号重新签名安装，暂不支持 App 内直接覆盖更新。"), preferredStyle: .alert)
            guide.addAction(UIAlertAction(title: MobileStrings.text("取消"), style: .cancel))
            guide.addAction(UIAlertAction(title: MobileStrings.text("安装指引"), style: .default) { _ in
                UIApplication.shared.open(URL(string: MobileRelease.repository + "/blob/v" + release.version + "/mobile/README.md")!)
            })
            navigation.present(guide, animated: true)
        }
        let skip = homeTextButton(MobileStrings.text("跳过")) { [weak self, weak navigation] in self?.appUpdates.skip(release); navigation?.dismiss(animated: true) }
        [links, update, skip].forEach { button in
            button.configuration?.titleTextAttributesTransformer = UIConfigurationTextAttributesTransformer { attributes in
                var result = attributes; result.font = UIFontMetrics.default.scaledFont(for: .systemFont(ofSize: 14)); return result
            }
            button.titleLabel?.numberOfLines = 0; actions.addArrangedSubview(button)
        }
        // Keep the update controls reachable even when the release notes span many screens.
        let safe = page.view.safeAreaLayoutGuide
        for section in [notes, actions] { section.translatesAutoresizingMaskIntoConstraints = false; page.view.addSubview(section) }
        NSLayoutConstraint.activate([
            notes.topAnchor.constraint(equalTo: safe.topAnchor),
            notes.leadingAnchor.constraint(equalTo: safe.leadingAnchor),
            notes.trailingAnchor.constraint(equalTo: safe.trailingAnchor),
            notes.bottomAnchor.constraint(equalTo: actions.topAnchor, constant: -8),
            actions.leadingAnchor.constraint(equalTo: safe.leadingAnchor, constant: 20),
            actions.trailingAnchor.constraint(equalTo: safe.trailingAnchor, constant: -20),
            actions.bottomAnchor.constraint(equalTo: safe.bottomAnchor, constant: -8)
        ])
        presenter.present(navigation, animated: true) { self.appUpdates.shown(release) }
    }
    private var pushSupported: Bool { Bundle.main.object(forInfoDictionaryKey: "BridgePushEnabled") as? Bool == true }
    private var pushAddress: String? {
        guard pushSupported, !cloudView, pageReady, saved.contains(origin), let url = web?.url,
              GatewayURL.same(url, documentAddress) else { return nil }
        if let directBase {
            guard directBase == documentAddress, directPushDocument == offlineDocument,
                  GatewayURL.apiPath(url, directBase) == "/" else { return nil }
        } else if !GatewayURL.same(url, origin) { return nil }
        return origin
    }
    private var currentPushToken: String?
    private var pushRequest: (address: String, generation: Int, completion: (Bool) -> Void)?
    private var registeredPush: (address: String, token: String, generation: Int)?
    func receivedPushToken(_ data: Data) {
        currentPushToken = data.map { String(format: "%02x", $0) }.joined()
        registerNativePush()
    }
    func pushFailed() {
        pushRequest?.completion(false)
        pushRequest = nil
        info(MobileStrings.text("系统推送注册失败，请检查推送签名与网络。"))
    }
    private func changePush(_ address: String, enabled: Bool, completion: @escaping (Bool) -> Void) {
        guard enabled else {
            sendPushRegistration(["kind": "apns", "enabled": false], address: address) { ok in
                if ok {
                    self.registeredPush = nil
                    self.defaults.removeObject(forKey: "apnsEnabled:" + address)
                }
                else { self.info(MobileStrings.text("未能关闭推送，请连接原电脑后重试。")) }
                completion(ok)
            }
            return
        }
        UNUserNotificationCenter.current().requestAuthorization(options: [.alert, .sound, .badge]) { allowed, _ in
            DispatchQueue.main.async {
                guard allowed, self.pushAddress == address else {
                    completion(false)
                    if !allowed { self.info(MobileStrings.text("请在系统设置中允许通知。")) }
                    return
                }
                self.pushRequest = (address, self.generation, completion)
                UIApplication.shared.registerForRemoteNotifications()
            }
        }
    }
    func registerNativePush() {
        if let pending = pushRequest, pending.address != pushAddress || pending.generation != generation {
            pushRequest = nil
            pending.completion(false)
        }
        guard let address = pushAddress else { return }
        let requested = pushRequest != nil
        guard (requested || defaults.bool(forKey: "apnsEnabled:" + address)),
              channelEnabled(address), notificationSourceEnabled(address) else {
            if requested { pushFailed() }
            return
        }
        guard let token = currentPushToken else { UIApplication.shared.registerForRemoteNotifications(); return }
        if !requested, let last = registeredPush, last == (address, token, generation) { return }
        let done = requested ? pushRequest?.completion : nil
        if requested { pushRequest = nil }
        let ticket = generation
        sendPushRegistration(["kind": "apns", "token": token], address: address) { ok in
            guard ok, self.generation == ticket, self.pushAddress == address else {
                done?(false)
                if requested { self.info(MobileStrings.text("网关未确认推送，请检查电脑的 APNs 设置。")) }
                return
            }
            self.defaults.set(true, forKey: "apnsEnabled:" + address)
            self.registeredPush = (address, token, ticket)
            done?(true)
            if #available(iOS 16.2, *) {
                LiveActivityController.shared.pushAvailable = true
                LiveActivityController.shared.onPushToken = { [weak self] attributes, token in
                    guard let self, self.defaults.bool(forKey: "apnsEnabled:" + attributes.origin) else { return }
                    self.sendPushRegistration(["kind": "activity", "token": token, "thread": attributes.thread,
                                               "host": attributes.host], address: attributes.origin)
                }
                LiveActivityController.shared.recoverPushTokens()
            }
        }
    }
    private func sendPushRegistration(_ body: [String: Any], address: String, completion: @escaping (Bool) -> Void = { _ in }) {
        guard address == pushAddress else { completion(false); return }
        let device = defaults.string(forKey: "pushDeviceID") ?? UUID().uuidString
        defaults.set(device, forKey: "pushDeviceID")
        var value = body
        value["deviceId"] = device
        let expected = body["enabled"] as? Bool ?? true
        fetch(address: address, route: "/api/auth") { result in
            guard self.pushAddress == address, case .success(let auth) = result,
                  auth["authenticated"] as? Bool == true, let csrf = auth["csrf"] as? String, !csrf.isEmpty else {
                completion(false); return
            }
            self.fetch(address: address, route: "/api/mobile/push", body: value, csrf: csrf) { reply in
                guard case .success(let response) = reply else { completion(false); return }
                completion(response["registered"] as? Bool == expected)
            }
        }
    }
    private func testNotification() {
        UNUserNotificationCenter.current().requestAuthorization(options: [.alert,.sound,.badge]) { allowed, _ in
            guard allowed else { DispatchQueue.main.async { self.info(MobileStrings.text("请在系统设置允许 Codex Bridge 通知。")) }; return }
            DispatchQueue.main.async {
                let content = UNMutableNotificationContent(); content.title = MobileStrings.text("手机通知测试"); content.body = MobileStrings.text("本机通知已开启"); content.sound = .default
                            NotificationSource.apply(content, provider: "codex", host: "local")
                if !self.origin.isEmpty { content.userInfo = ["origin": self.origin] }
                UNUserNotificationCenter.current().add(UNNotificationRequest(identifier: "preview-test", content: content, trigger: UNTimeIntervalNotificationTrigger(timeInterval: 10, repeats: false))) { error in
                    DispatchQueue.main.async { self.info(error == nil ? MobileStrings.text("10 秒后显示本地测试通知，可以先锁屏。此测试不代表远程推送已经接通。") : MobileStrings.text("测试通知未能创建，请检查系统通知设置。")) }
                }
            }
        }
    }
    private func revokeConnection(_ address: String, _ done: @escaping () -> Void) {
        guard address == origin, let web, let url = web.url, GatewayURL.same(url, documentAddress) else { done(); return }
        web.callAsyncJavaScript("const controller = new AbortController(); const timer = setTimeout(() => controller.abort(), 5000); try { const a = await (await fetch('/api/auth', {signal:controller.signal})).json(); if (a.authenticated) await fetch('/api/logout', {method:'POST', signal:controller.signal, headers:{'Content-Type':'application/json', 'X-CSRF-Token':a.csrf}, body:'{}'}); } finally { clearTimeout(timer); }", arguments: [:], in: nil, in: .page) { _ in done() }
    }
    private func confirmRemove(_ address: String? = nil) {
        let target = address ?? origin
        let (page, content) = sheet(MobileStrings.text("移除这台电脑？"))
        var deleteCache = false
        content.addArrangedSubview(label(target, size: 16, weight: .semibold))
        content.addArrangedSubview(label(MobileStrings.text("清除本机保存的连接和登录状态，电脑上的聊天不受影响。"), secondary: true))
        let cacheLabel = MobileStrings.text("同时删除缓存")
        content.addArrangedSubview(sourceSwitch(label(cacheLabel), name: cacheLabel, on: false) { deleteCache = $0 })
        let remove = button(MobileStrings.text("移除"), symbol: "trash") { [weak self, weak page] in
            page?.dismiss(animated: true) { self?.removeConnection(target, eraseCache: deleteCache) }
        }
        remove.tintColor = .systemRed
        content.addArrangedSubview(remove)
        content.addArrangedSubview(button(MobileStrings.text("取消"), symbol: "xmark") { [weak page] in page?.dismiss(animated: true) })
    }
    private func removeConnection(_ target: String, eraseCache: Bool) {
        WKWebsiteDataStore.default().httpCookieStore.getAllCookies { [weak self] cookies in
            guard let self else { return }
            let webLogins = cookies.filter { DownloadManager.cloudCookieMatches($0, origin: target) }
            self.removeConnection(target, eraseCache: eraseCache, webLogins: webLogins)
        }
    }
    private func removeConnection(_ target: String, eraseCache: Bool, webLogins: [HTTPCookie]) {
        let revision = generation
        let addresses = [target, target == origin ? documentAddress : target]
        removingOfflineRoutes.formUnion(addresses)
        if target == origin { resetOfflineDocument() }
        downloads.cancel(origin: target)
        let archive = offlineArchive
        OfflineArchive.queue.async {
            do {
                if eraseCache, let account = try archive.account(address: target) {
                    let scopes = try archive.legacyScopes([account.id], from: .min, before: .max)
                    try DisplayStorage.queue.sync { try DisplayStorage.forgetHistory(scopes) }
                }
                let retained = try archive.unlink(address: target, erase: eraseCache)
                DispatchQueue.main.async {
                    self.finishRemoveConnection(target, revision: revision, offlineAddresses: addresses, webLogins: webLogins)
                    if retained { self.routeNotice(MobileStrings.text("已保留离线聊天记录")) }
                }
            } catch {
                DispatchQueue.main.async {
                    self.removingOfflineRoutes.subtract(addresses)
                    self.info(MobileStrings.text("无法更新离线缓存，请重试"))
                }
            }
        }
    }
    private func finishRemoveConnection(_ target: String, revision: Int, offlineAddresses: [String], webLogins: [HTTPCookie]) {
        revokeConnection(target) {
            self.defaults.removeObject(forKey: "apnsEnabled:" + target)
            self.clearChannels(target);DeviceBinding.clear(target)
            if #available(iOS 16.2, *) { LiveActivityController.shared.disconnect(target) }
            self.defaults.set(self.saved.filter { $0 != target }, forKey: "origins"); self.computerSnapshots.removeValue(forKey: target)
            if self.defaults.string(forKey: "active") == target { self.defaults.removeObject(forKey: "active") }
            self.retireInboxBaseline(target)
            self.defaults.removeObject(forKey: "notificationsMuted:" + target); self.defaults.removeObject(forKey: "connection:" + target); self.defaults.removeObject(forKey: "cursor:" + target); self.defaults.removeObject(forKey: "stream:" + target); self.defaults.removeObject(forKey: "name:" + target); self.defaults.removeObject(forKey: "last-opened:" + target)
            WKWebsiteDataStore.default().httpCookieStore.getAllCookies { cookies in
                for cookie in cookies {
                    let removedLogin = DownloadManager.cloudCookieMatches(cookie, origin: target)
                        && webLogins.contains { $0.name == cookie.name && $0.value == cookie.value }
                    if removedLogin || self.cookieMatches(cookie, address: target) { WKWebsiteDataStore.default().httpCookieStore.delete(cookie) }
                }
            }
            if self.origin == target { self.origin = "" }
            if self.generation == revision { self.home() }
            self.removingOfflineRoutes.subtract(offlineAddresses)
        }
    }
    private func scan(result: ((String) -> Void)? = nil) {
        AVCaptureDevice.requestAccess(for: .video) { allowed in DispatchQueue.main.async { guard allowed else { self.info(MobileStrings.text("未获得相机权限，请粘贴网关地址。")); return }; let scanner = Scanner(); scanner.result = { [weak self] value in self?.dismiss(animated: true) { if let result { result(value) } else { self?.choose(value) } } }; self.present(scanner, animated: true) } }
    }
}

final class DownloadPanel: UIView {
    var onToggle: (() -> Void)?
    var onCancel: (() -> Void)?
    var onSave: (() -> Void)?
    var onOpen: (() -> Void)?
    private let title = UILabel()
    private let detail = UILabel()
    private let status = UILabel()
    private let progress = UIProgressView(progressViewStyle: .default)
    private let content = UIStackView()
    private let toggle = UIButton(type: .system)
    private let save = UIButton(type: .system)
    private let open = UIButton(type: .system)
    private let cancel = UIButton(type: .system)
    private let collapse = UIButton(type: .system)
    private var collapsed = false
    private var state = DownloadManager.Snapshot()
    override init(frame: CGRect) {
        super.init(frame: frame)
        backgroundColor = .secondarySystemGroupedBackground
        layer.cornerRadius = 16; layer.borderWidth = 0.5; layer.borderColor = UIColor.separator.cgColor
        layer.shadowColor = UIColor.black.cgColor; layer.shadowOpacity = 0.12; layer.shadowRadius = 12; layer.shadowOffset = CGSize(width: 0, height: 4)
        tintColor = UIColor(red: 0.24, green: 0.42, blue: 0.68, alpha: 1)
        let stack = UIStackView(); stack.axis = .vertical; stack.spacing = 6; stack.translatesAutoresizingMaskIntoConstraints = false; addSubview(stack)
        NSLayoutConstraint.activate([stack.leadingAnchor.constraint(equalTo: leadingAnchor, constant: 14), stack.trailingAnchor.constraint(equalTo: trailingAnchor, constant: -10), stack.topAnchor.constraint(equalTo: topAnchor, constant: 8), stack.bottomAnchor.constraint(equalTo: bottomAnchor, constant: -10)])
        let header = UIStackView(); header.axis = .horizontal; header.spacing = 8; header.alignment = .center
        let icon = UIImageView(image: UIImage(systemName: "arrow.down.circle")); icon.tintColor = tintColor; icon.contentMode = .scaleAspectFit
        icon.widthAnchor.constraint(equalToConstant: 22).isActive = true
        title.font = .preferredFont(forTextStyle: .subheadline); title.lineBreakMode = .byTruncatingMiddle; title.setContentCompressionResistancePriority(.defaultLow, for: .horizontal)
        collapse.widthAnchor.constraint(equalToConstant: 44).isActive = true; collapse.heightAnchor.constraint(equalToConstant: 36).isActive = true
        collapse.addAction(UIAction { [weak self] _ in guard let self else { return }; self.collapsed.toggle(); self.render(self.state) }, for: .touchUpInside)
        header.addArrangedSubview(icon); header.addArrangedSubview(title); header.addArrangedSubview(collapse); stack.addArrangedSubview(header)
        content.axis = .vertical; content.spacing = 7; stack.addArrangedSubview(content)
        detail.font = .monospacedDigitSystemFont(ofSize: 12, weight: .regular); detail.textColor = .secondaryLabel; detail.numberOfLines = 2
        status.font = .preferredFont(forTextStyle: .caption1); status.textColor = .secondaryLabel; status.numberOfLines = 2
        progress.progressTintColor = tintColor; progress.trackTintColor = .tertiarySystemFill
        content.addArrangedSubview(detail); content.addArrangedSubview(progress); content.addArrangedSubview(status)
        let actions = UIStackView(); actions.axis = .horizontal; actions.spacing = 8; actions.distribution = .fillEqually; content.addArrangedSubview(actions)
        for button in [toggle, open, save, cancel] {
            var config = UIButton.Configuration.tinted(); config.cornerStyle = .medium
            config.baseForegroundColor = tintColor; config.titleTextAttributesTransformer = UIConfigurationTextAttributesTransformer { incoming in var output = incoming; output.font = .systemFont(ofSize: 14, weight: .medium); return output }
            button.configuration = config; button.heightAnchor.constraint(greaterThanOrEqualToConstant: 40).isActive = true; actions.addArrangedSubview(button)
        }
        toggle.addAction(UIAction { [weak self] _ in self?.onToggle?() }, for: .touchUpInside)
        cancel.addAction(UIAction { [weak self] _ in self?.onCancel?() }, for: .touchUpInside)
        save.addAction(UIAction { [weak self] _ in self?.onSave?() }, for: .touchUpInside)
        open.addAction(UIAction { [weak self] _ in self?.onOpen?() }, for: .touchUpInside)
    }
    required init?(coder: NSCoder) { fatalError("init(coder:) has not been implemented") }
    func expand() { collapsed = false; render(state) }
    func render(_ state: DownloadManager.Snapshot) {
        self.state = state; isHidden = !state.visible; content.isHidden = collapsed
        let percentage = state.total.map { $0 == 0 ? 100 : min(100, Int(Double(state.received) / Double($0) * 100)) }
        let phases: [DownloadManager.Phase: String] = [.connecting: "正在连接…", .downloading: "正在下载…", .paused: "已暂停", .failed: "下载未完成", .complete: "下载完成，可打开或保存", .saved: "已保存", .idle: "", .cancelled: "已取消"]
        let phase = MobileStrings.text(phases[state.phase] ?? "")
        title.text = state.name + (collapsed ? " · " + (state.phase == .downloading ? percentage.map { "\($0)%" } ?? phase : phase) : "")
        title.accessibilityLabel = state.name
        collapse.setImage(UIImage(systemName: collapsed ? "chevron.up" : "chevron.down"), for: .normal)
        collapse.accessibilityLabel = MobileStrings.text(collapsed ? "展开下载" : "收起下载")
        func bytes(_ value: Int64) -> String { ByteCountFormatter.string(fromByteCount: value, countStyle: .file) }
        detail.text = bytes(state.received) + (state.total.map { " / " + bytes($0) } ?? "") +
            (percentage.map { " · \($0)%" } ?? "") + (state.phase == .downloading ? " · " + bytes(Int64(max(0, state.speed))) + "/s" : "")
        status.text = state.message.isEmpty ? phase : MobileStrings.text(state.message)
        progress.isHidden = state.total == nil
        progress.progress = state.total.map { $0 == 0 ? 1 : Float(Double(state.received) / Double($0)) } ?? 0
        toggle.isHidden = ![.connecting, .downloading, .paused, .failed].contains(state.phase)
        toggle.configuration?.title = MobileStrings.text([.connecting, .downloading].contains(state.phase) ? "暂停" : state.canResume ? "继续下载" : "重新下载")
        save.isHidden = state.phase != .complete; save.configuration?.title = MobileStrings.text("保存到文件")
        open.isHidden = state.phase != .complete; open.configuration?.title = MobileStrings.text("打开")
        cancel.configuration?.title = MobileStrings.text([.complete, .saved].contains(state.phase) ? "关闭" : "取消下载")
    }
}

final class Scanner: UIViewController, AVCaptureMetadataOutputObjectsDelegate {
    var result: ((String) -> Void)?
    private let capture = AVCaptureSession()
    private var layer: AVCaptureVideoPreviewLayer?
    private let queue = DispatchQueue(label: "bridge.scan")
    private var found = false
    override func viewDidLoad() {
        super.viewDidLoad(); view.backgroundColor = .black
        guard let device = AVCaptureDevice.default(for: .video), let input = try? AVCaptureDeviceInput(device: device), capture.canAddInput(input) else { dismiss(animated: true); return }
        capture.addInput(input); let output = AVCaptureMetadataOutput(); guard capture.canAddOutput(output) else { return }; capture.addOutput(output); output.setMetadataObjectsDelegate(self, queue: .main); output.metadataObjectTypes = [.qr]
        let preview = AVCaptureVideoPreviewLayer(session: capture); preview.videoGravity = .resizeAspectFill; view.layer.addSublayer(preview); layer = preview
        let close = UIButton(type: .system); close.setTitle(MobileStrings.text("取消扫码"), for: .normal); close.tintColor = .white; close.translatesAutoresizingMaskIntoConstraints = false; view.addSubview(close); close.addAction(UIAction { _ in self.dismiss(animated: true) }, for: .touchUpInside); NSLayoutConstraint.activate([close.topAnchor.constraint(equalTo: view.safeAreaLayoutGuide.topAnchor, constant: 15), close.centerXAnchor.constraint(equalTo: view.centerXAnchor)])
        queue.async { self.capture.startRunning() }
    }
    override func viewDidLayoutSubviews() { super.viewDidLayoutSubviews(); layer?.frame = view.bounds }
    override func viewWillDisappear(_ animated: Bool) { queue.async { self.capture.stopRunning() }; super.viewWillDisappear(animated) }
    func metadataOutput(_ output: AVCaptureMetadataOutput, didOutput objects: [AVMetadataObject], from connection: AVCaptureConnection) { guard !found, let text = (objects.first as? AVMetadataMachineReadableCodeObject)?.stringValue else { return }; found = true; result?(text) }
}

// Product strings only. Chat content and server-provided names are not translated.
// Only notification metadata is shown here; this does not assert live task state.
enum ComputerNotificationSummary {
    static func sources(_ addresses: [String], recent: [String]) -> [String] {
        var remaining = Set(addresses)
        return (recent + addresses).filter { remaining.remove($0) != nil }
    }
    static func clients(_ data: [String: Any]) -> [[String: Any]] {
        let rows = data["clients"] as? [[String: Any]] ?? []
        return ["codex", "claude", "deepseek", "zcode", "antigravity"].compactMap { provider in rows.first { $0["id"] as? String == provider && $0["enabled"] as? Bool == true } }
    }
}

enum MobileStrings {
    static let values: [String: String] = [
        "将音色下载到本机？优先通过网关获取，必要时手机会直接下载基础包。": "Download this voice? The gateway will be used first. This device may download the base pack directly if needed.",
        "从本机删除这个音色或基础包？": "Delete this voice or base pack from this device?",
        "选择语音包或有权使用的音色文件。文件只在本机处理。": "Choose a pack or voice file you have permission to use. Files stay on this device.",
        "将音色导出为 ZIP 文件？": "Export this voice as a ZIP file?",
        "正在下载朗读音色": "Downloading reading voice",
        "正在准备音色包": "Preparing voice pack",
        "云服务": "Cloud service",
        "云电脑": "Cloud computer",
        "复制云连接诊断": "Copy cloud connection diagnostics",
        "云连接诊断已复制": "Cloud connection diagnostics copied",
        "尚未连接": "Not connected",
        "正在读取…": "Loading…",
        "信道暂不可达": "Channel currently unavailable",
        "已切换连接信道": "Switched connection channel",
        "此地址的登录绑定已变化，请重新验证": "Sign-in details for this address have changed. Verify again.",
        "刷新": "Refresh",
        "确定": "OK",
        "国内直连最佳": "Best for direct access in China",
        "更多选项": "More options",
        "官方云服务": "Official cloud service",
        "自建云服务": "Self-hosted cloud service",
        "添加云服务": "Add cloud service",
        "登录云账号": "Sign in to cloud account",
        "服务器地址": "Server address",
        "账号": "Account",
        "密码": "Password",
        "登录": "Sign in",
        "管理": "Manage",
        "管理云服务": "Manage cloud service",
        "仅移除此手机上的配对和电脑条目，保留缓存与草稿。云账号和电脑端不受影响。": "Remove only this phone’s pairing and computer entry. Keep cached chats and drafts. The cloud account and computer are unchanged.",
        "重新登录": "Sign in again",
        "编辑登录配置": "Edit sign-in settings",
        "退出云账号": "Sign out of cloud account",
        "删除云服务配置": "Delete cloud service settings",
        "返回云电脑列表": "Back to cloud computers",
        "更新登录配置？": "Update sign-in settings?",
        "验证成功后替换此配置；更换服务器或账号需重新配对。": "Replace these settings after verification. Changing server or account requires pairing again.",
        "从本机清除此配置、设备别名、配对密钥和云页面草稿。": "Remove these settings, device aliases, pairing keys and cloud page drafts from this device.",
        "退出此账号下所有电脑，保留配置和设备别名。": "Sign out of every computer in this account. Keep settings and device aliases.",
        "本机配置已更新，远端退出暂未确认。": "Local settings were updated. Remote sign-out has not been confirmed.",
        "添加云服务后，登录并选择要连接的电脑。": "Add a cloud service, sign in and choose a computer.",
        "已退出": "Signed out",
        "离线": "Offline",
        "状态未知": "Status unknown",
        "隐藏未配对设备": "Hide unpaired devices",
        "仅影响“我的电脑”列表，可在下方查看并配对全部设备。": "Only affects My Computers. View and pair all devices below.",
        "已配对 · 连接已关闭": "Paired · Access disabled",
        "等待配对确认": "Awaiting pairing confirmation",
        "配对已撤销": "Pairing revoked",
        "连接已关闭，请在电脑端允许此设备连接。": "Access is disabled. Allow this device to connect from your computer.",
        "这台电脑当前离线，请上线后配对": "This computer is offline. Bring it online to pair.",
        "电脑状态未知，请刷新状态": "Computer status is unknown. Refresh to check.",
        "已允许连接": "Ready to connect",
        "需要扫码配对": "Scan to pair",
        "扫码配对": "Scan to pair",
        "重新配对": "Pair again",
        "在电脑云服务页面生成配对二维码。": "Generate a pairing QR code in the computer's cloud service page.",
        "粘贴配对码": "Paste pairing code",
        "粘贴电脑上的完整配对码": "Paste the full pairing code from your computer",
        "配对码": "Pairing code",
        "配对": "Pair",
        "配对已提交，请刷新云电脑状态。": "Pairing submitted. Refresh the cloud computer status.",
        "云连接暂不可用，请重新连接电脑": "Cloud connection unavailable. Reconnect to the computer.",
        "云登录存储暂不可用": "Cloud sign-in storage is unavailable",
        "云服务不可用": "Cloud service is unavailable",
        "云服务请求未完成": "Cloud service request did not complete",
        "离线聊天": "Offline chats",
        "离线会话": "Offline session",
        "保留的离线记录": "Retained offline history",
        "暂无保留的离线记录": "No retained offline history",
        "清除离线缓存": "Clear offline cache",
        "同时删除缓存": "Also delete the cache",
        "已保留离线聊天记录": "Offline chats were kept",
        "此电脑暂无离线缓存": "No offline cache for this computer",
        "暂无可以查看的离线会话": "No offline sessions available",
        "登录状态需要验证。请使用原账号重新连接并打开要恢复的会话。": "Sign in with the original account and open each session you want to restore.",
        "查看离线聊天": "View offline chats",
        "使用设备屏幕锁验证身份": "Verify your identity to view saved offline chats",
        "请先设置系统屏幕锁": "Set up a device screen lock first",
        "系统身份验证不可用": "Device authentication is unavailable",
        "最后同步": "Last synced",
        "只读 · 最后同步": "Read-only · Last synced",
        "本机缓存可能缺少部分聊天记录": "This device may be missing parts of the chat",
        "本机仅保存了部分内容": "Only part of this content is available offline",
        "提问": "Question",
        "回答": "Answer",
        "过程": "Activity",
        "执行过程": "Activity",
        "执行完成": "Completed",
        "执行失败": "Failed",
        "执行中断": "Interrupted",
        "执行错误": "Error",
        "无法读取离线缓存": "Could not read the offline cache",
        "无法更新离线缓存，请重试": "Could not update the offline cache. Try again.",
        "没有可清除的离线缓存": "No offline cache to clear",
        "选择要清除缓存的电脑": "Select computers to clear",
        "按原始提问日期清除": "Clear by original question date",
        "选择日期范围": "Select a date range",
        "清除选定日期": "Clear selected dates",
        "全部日期": "All dates",
        "开始日期": "Start date",
        "结束日期": "End date",
        "结束日期不能早于开始日期": "End date cannot be before the start date",
        "清除离线缓存？": "Clear offline cache?",
        "选定日期内的整轮聊天会从本机缓存移除。": "Entire chat turns within the selected dates will be removed from this device.",
        "正在释放空间…": "Freeing space…",
        "清理完成，已释放 %.2f MB": "Cleanup complete. Freed %.2f MB.",
        "清除缓存": "Clear cache",
        "清除": "Clear",
        "UU 请求正在处理中": "A UU request is already in progress",
        "请安装或更新 UU 远程至 4.42.0 及以上版本": "Install or update UU Remote to version 4.42.0 or later",
        "无法打开 UU 远程": "Could not open UU Remote",
        "UU 设备已绑定，请再次选择小窗或远控": "Device linked. Select picture-in-picture or remote control again.",
        "UU 绑定未完成，请在 UU 中确认账号和设备": "Device linking did not finish. Check your account and device in UU Remote.",
        "UU 小窗已开启": "UU picture-in-picture is open",
        "UU 设备已失效，请重新绑定": "The UU device is no longer available. Link it again.",
        "UU 设备离线": "The UU device is offline",
        "当前设备不支持 UU 小窗，请使用全屏远控": "Picture-in-picture is unavailable. Use full-screen control.",
        "UU 小窗未能开启，请检查设备或重试": "Could not open picture-in-picture. Check the device and try again.",
        "此设备无法使用相机": "Camera is unavailable on this device",
        "粘贴 DSH 客户端 Mobile 功能提供的完整链接": "Paste the full link from your DSH client’s Mobile feature",
        "连接 DSH Mobile？": "Connect to DSH Mobile?",
        "\n请确认这是你自己的 DSH 客户端。将打开它自带的手机界面。": "\nConfirm this is your DSH client. Its own mobile interface will open.",
        "无法保存 DSH Mobile 连接": "Could not save the DSH Mobile connection",
        "连接凭据不可用，请移除后重新添加": "Connection credentials are unavailable. Remove and add this connection again.",
        "连接凭据不可用": "Connection credentials unavailable",
        "Android 8 请使用浏览器打开 DSH Mobile；App 内连接需要 Android 9 或更高版本。": "On Android 8, open DSH Mobile in your browser. In-app access requires Android 9 or later.",
        "连接失败，请刷新重试": "Connection failed. Refresh to retry",
        "DSH Mobile 地址无效": "Invalid DSH Mobile URL",
        "请使用完整的 DSH Mobile HTTPS 链接，或局域网 HTTP 链接。": "Use a full DSH Mobile HTTPS link, or an HTTP link on your local network.",
        "通知来源": "Notification sources",
        "连接中…": "Connecting…",
        "当前信道不可达，请手动切换连接信道": "Current channel is unreachable. Choose another channel.",
        "移除此电脑": "Remove this computer",
        "管理这台电脑": "Manage this computer",
        "仅控制这台手机的任务提醒，不影响聊天和通知收件箱。": "Choose task alerts for this phone. Chats and notification inboxes remain available.",
        "尚未保存电脑连接": "No saved computer connections",
        "主题": "Theme",
        "跟随系统": "System",
        "浅色": "Light",
        "深色": "Dark",
        "正在连接…": "Connecting…",
        "已暂停": "Paused",
        "下载未完成": "Download incomplete",
        "下载完成，可打开或保存": "Downloaded · open or save",
        "暂无可打开此文件的应用": "No app is available to open this file.",
        "已保存": "Saved",
        "已取消": "Cancelled",
        "展开下载": "Expand download",
        "收起下载": "Collapse download",
        "暂停": "Pause",
        "继续下载": "Resume",
        "重新下载": "Restart",
        "保存到文件": "Save to Files",
        "取消下载": "Cancel download",
        "关闭": "Close",
        "当前服务器不支持续传，请重新下载": "This server cannot resume downloads. Restart the download.",
        "下载响应格式不正确，请重新下载": "Invalid download response. Restart the download.",
        "文件已变化，请重新下载": "The file changed. Restart the download.",
        "网关不支持安全续传，请更新网关后重试": "Update the gateway to resume downloads safely.",
        "文件已变化或服务器不支持续传，请重新下载": "The file changed or the server cannot resume it. Restart the download.",
        "下载中断，可继续下载": "Download interrupted. You can resume it.",
        "电脑暂时不可用，可继续下载": "Computer temporarily unavailable. You can resume the download.",
        "无法读取所选文件，请从系统文件选择器重新选择。": "Cannot read the selected file. Select it again using the system file picker.",
        "未读通知": "Unread notifications", "刷新状态": "Refresh status", "最近通知": "Recent notifications", "需要你处理": "Action requested", "已运行完毕": "Completed",
        "重命名": "Rename",
        "重命名电脑": "Rename computer",
        "留空恢复默认名称": "Leave blank to restore the default name",
        "名称最多 80 个字符": "Use no more than 80 characters",
        "保存": "Save",

"Codex 未完成侧边聊天操作，请检查模型接入和运行时版本":"Codex could not complete the side chat operation. Check the model connection and runtime version.",
"临时侧边聊天数量已达上限，请关闭不用的聊天；必要时重启网关":"Too many temporary side chats. End unused chats or restart the gateway.",
"侧边聊天工作目录不一致，已取消创建":"Side chat creation cancelled because the working directory did not match.",
"侧边聊天已关闭或失效":"Side chat closed or expired",
"侧边聊天已失效，请关闭后新建":"Side chat expired. End it and create a new one.",
"侧边聊天执行失败，请检查模型接入后重试":"Side chat failed. Check the model connection and try again.",
"侧边聊天操作结果未确认，请刷新状态，不要重复发送":"Operation unconfirmed. Refresh the status before sending again.",
"侧边聊天的模型接入与主聊天不一致，已取消创建":"Side chat creation cancelled because its model connection did not match the parent.",
"侧边聊天运行时已断开":"Side chat runtime disconnected",
"同一消息标识不能用于不同内容":"A message ID cannot be reused for different content",
"无效侧边聊天操作":"Invalid side chat operation",
"无法确认临时分支，已取消创建":"Could not verify the temporary branch. Creation cancelled.",
"模型 ID 格式不正确":"Invalid model ID",
"此 Codex 运行时不支持临时侧边聊天，请更新 Codex":"This runtime does not support temporary side chats. Update Codex.",
"此侧边聊天已关闭或已失效，请刷新标签":"Side chat closed or expired. Refresh this tab.",
"此次创建的侧边聊天已关闭，请重新打开标签后新建":"This side chat was ended. Reopen the tab to create another.",
"此请求已处理或已失效":"This request was handled or expired",
"此请求暂不支持在侧边聊天处理，请停止本次回复。":"This request is not supported in side chats. Stop this response.",
"此请求暂不支持，请停止本次回复":"Unsupported request. Stop this response.",
"此预览暂支持网关电脑上的聊天，SSH 远程工作区尚未接入侧边聊天":"Side chats currently support the gateway computer. SSH remote workspaces are not supported yet.",
"确认回复格式不正确":"Invalid approval response",
"确认操作无效":"Invalid approval action",
"请先等待回复完成或处理确认请求":"Wait for the response or handle the pending request first",
"请输入 1–20000 字的消息":"Enter a message of 1–20,000 characters",
"请选择有效的推理强度":"Choose a valid reasoning effort",
"请选择本次允许、拒绝或取消":"Choose allow once, deny or cancel",
"请选择本次允许或拒绝":"Choose allow once or deny",
"这个模型不支持所选推理强度":"This model does not support the selected reasoning effort",
"公网地址必须使用 HTTPS；HTTP 仅限局域网":"Public addresses require HTTPS. HTTP is only allowed on a local network.",
"网关地址不应包含路径":"Gateway addresses must not include a path",
"请使用电脑网关提供的地址或二维码":"Use the address or QR code from your computer’s gateway",
"请填写完整网关地址，不含账号或参数":"Enter a complete gateway address without credentials or query parameters",
"请填写完整的 HTTPS 网关地址，或局域网 HTTP 地址，不含路径、账号和参数。":"Enter a complete HTTPS gateway address, or a local HTTP address, without a path, credentials or parameters.",
        "通知收件箱": "Notification inbox",
        "手机设置": "Mobile settings",
"更新提醒": "Update notifications", "更新": "Update", "跳过": "Skip", "安装指引": "Installation guide",
        "应用更新": "App updates",
"手动检查更新，不会自动安装": "Manual update checks, no automatic installation",
"检查更新": "Check for updates",
"正在检查更新…": "Checking for updates…",
"没有可用的浏览器，请在电脑上打开 GitHub Release。": "No browser is available. Open GitHub Releases on your computer.",
"检查失败，请检查网络后重试。也可以打开版本页面。": "Could not check for updates. Check your network and retry, or open the releases page.",
"版本页面": "Releases",
"当前已是此通道最新版本。": "You are up to date on this channel.",
"发现新版本": "Update available",
"跳过此版本": "Skip this version",
"已跳过此版本，仍可手动更新": "This version is skipped; you can still update manually",
"下载后按系统提示覆盖安装，不要先卸载。已保存的电脑与登录状态会保留。": "After downloading, follow the system prompts to update without uninstalling. Saved computers and sign-ins will be retained.",
"稍后": "Later",
"更新说明": "Release notes",
"下载 APK": "Download APK",
"查看新版与安装指引": "View update and installation guide",
"iOS App 需要使用自己的 Apple 账号重新签名安装，暂不支持 App 内直接覆盖更新。": "The iOS app requires signing the new build with your own Apple account. Direct in-app installation is not available yet.",

        "返回电脑列表": "Back to computers",
        "暂时无法连接电脑": "Can’t reach the computer",
        "网关暂时无法访问。请检查电脑和网络后重试，或返回电脑列表。": "The gateway is temporarily unreachable. Check your computer and network, then retry or go back to your computers.",
        "重试": "Try again",
        "外观与显示": "Appearance",
        "隐藏底部 APP 图标": "Hide bottom app icons",
        "显示底部 APP 图标": "Show bottom app icons",
        "刷新页面": "Reload page",
        "好": "OK",
        "电脑上的工作，\n带在身边。": "Your computer’s work,\nalways with you.",
        "继续聊天、查看结果，让电脑替你运行。": "Continue chats and view results while your computer does the work.",
        "扫码连接电脑": "Scan to connect",
        "输入网关地址": "Enter gateway address",
        "我的电脑": "My computers",
        "账号与接入": "Accounts & connections",
        "还没有连接的电脑": "No computers connected yet",
        "在电脑网关中展开“扫码登录”，然后用上方按钮扫描。": "Open “Scan to sign in” on your computer’s gateway, then scan using the button above.",
        "连接 ": "Connect ",
        "外出使用 HTTPS 地址；局域网地址需要连接同一网络。": "Use HTTPS when away. Local addresses require the same network.",
        "连接电脑": "Connect to computer",
        "粘贴电脑网关提供的访问地址": "Paste the address shown by your computer’s gateway",
        "继续": "Continue",
        "取消": "Cancel",
        "连接到这台电脑？": "Connect to this computer?",
        "\n请确认这是你自己的网关。": "\nMake sure this is your own gateway.",
        "连接": "Connect",
        "正在连接 · ": "Connecting · ",
        "电脑与聊天选项": "Computer and chat options",
        "在浏览器打开外部链接？\n": "Open external link in browser?\n",
        "打开": "Open",
        "连接失败，请在更多菜单中刷新": "Connection failed. Reload from the More menu.",
        "没有可用的文件选择器": "No file picker available",
        "已有下载进行中，请稍候": "A download is in progress. Please wait.",
        "此下载不是当前电脑的附件，请在浏览器中打开": "This download is not an attachment from the current computer. Open it in your browser.",
        "正在下载…": "Downloading…",
        "没有可用的文件保存器": "No file saver available",
        "下载失败，请重试": "Download failed. Try again.",
        "文件已保存": "File saved",
        "保存失败，请重试": "Could not save. Try again.",
        "请先扫码保存通知对应的电脑，再打开聊天。": "Scan and save the notification’s computer before opening the chat.",
        "通知链接无效": "Invalid notification link",
        "完成": "Done",
        "请先连接并登录电脑": "Connect and sign in to a computer first",
        "正在读取通知…": "Loading notifications…",
        "请在电脑 Preview 的手机通知中开启“手机 App 通知收件箱”并保存。": "Enable and save “Mobile app notification inbox” in the desktop Preview’s notification settings.",
        "通知": "Notifications",
        "选择电脑": "Computers",
        "电脑暂未连接，请连接后重试": "Computer unavailable. Connect and try again.",
        "清空通知": "Clear notifications",
        "暂无通知": "No notifications yet",
        "在聊天中开启“提醒”，任务完成或需要你处理时，会记录在这里。": "Enable chat notifications to see completed tasks and requests that need your attention here.",
        "任务提醒": "Task notification",
        "额度不足": "Low quota",
        "额度已恢复": "Quota restored",
        "这台电脑的 Apple 推送": "Apple push for this computer",
        "未能关闭推送，请连接原电脑后重试。": "Unable to turn off push. Reconnect to the original computer and try again.",
        "网关未确认推送，请检查电脑的 APNs 设置。": "The gateway did not confirm push registration. Check its APNs settings.",
        "后台任务提醒": "Background task notifications",
        "由 iOS 决定刷新时间，提醒可能延迟。强制退出后请重新打开 App。": "iOS schedules refreshes, so alerts may be delayed. Reopen the app after force quitting.",
        "系统后台刷新不可用，打开 App 可查看通知。": "Background App Refresh is unavailable. Open the app to check notifications.",
        "本轮已结束": "A task finished",
        "有任务等待你确认": "A task is waiting for your confirmation",
        "有任务需要处理": "A task needs your attention",
        "，另有 %d 个会话需要处理": ". %d more chats need attention",
        "查看聊天  ↗": "View chat  ↗",
        "聊天链接无效": "Invalid chat link",
        "设置": "Settings",
        "启用系统后台推送": "Enable system push",
        "通知权限": "Notification permission",
        "等待同步": "Waiting to sync",
        "已连接": "Connected",
        "正在重试": "Retrying",
        "请重新登录": "Sign in again",
        "连接已关闭": "Connection disabled",
        "已允许": "Allowed",
        "前往授权": "Allow in Settings",
        "查看更新": "View update",
        "App 打开时提醒已连接电脑的新任务消息。离开 App 或锁屏后不保证通知；可在电脑端配置 Bark 或 ntfy。": "Receive new task alerts from saved computers while this app is open. Delivery after leaving the app or locking the screen is not guaranteed. Configure Bark or ntfy on your computer for external alerts.",
        "系统权限": "System permissions", "应用": "App",
        "发送测试通知": "Send test notification", "10 秒后提醒": "After 10 seconds",
        "存储空间": "Storage", "正在统计…": "Calculating…",
        "暂时无法读取存储空间": "Could not read storage usage",
        "本机数据": "Local data", "缓存": "Cache", "合计": "Total",
        "离线数据库": "Offline database", "数据库日志": "Database journals",
        "网页数据": "Website data", "云服务与显示设置": "Cloud and display settings", "其他数据": "Other data",
        "朗读音色包": "Reading voice packs",
        "网页缓存": "Web cache", "附件预览": "Attachment previews", "临时下载": "Temporary downloads", "其他缓存": "Other cache",
        "清除网页缓存": "Clear web cache", "清除网页缓存？": "Clear web cache?",
        "仅清除网页加载缓存。保留登录、配对、草稿和离线记录。": "Only cached web resources will be cleared. Sign-ins, pairings, drafts and offline history will be kept.",
        "网页缓存已清除": "Web cache cleared",
        "正在请求配对": "Requesting pairing",
        "配对请求未完成": "Pairing request incomplete",
        "已移除连接": "Connection removed",
        "退出离线记录浏览": "Exit offline history",
        "尚未选择电脑": "No computer selected",
        "返回首页扫码或输入网关地址。": "Return home to scan or enter a gateway address.",
        "移除这台电脑": "Remove",
        "此预览尚未配置系统推送项目。当前仅同步收件箱；配置 Firebase 或厂商推送后才能启用后台任务提醒。": "System push is not configured. Background task alerts require Firebase or a device vendor’s push service.",
        "手机通知测试": "Mobile notification test",
        "本机通知已开启": "Local notifications are enabled",
        "10 秒后显示本地测试通知，可以先返回桌面。此测试不代表远程推送已经接通。": "A local test notification will appear in 10 seconds. You may leave the app. This does not verify remote push delivery.",
        "移除这台电脑？": "Remove this computer?",
        "清除本机保存的连接和登录状态，电脑上的聊天不受影响。": "Remove the saved connection and sign-in on this device. Chats on the computer are unaffected.",
        "移除": "Remove",
        "未获得权限，可继续粘贴地址使用。": "Permission denied. You can still paste an address to connect.",
        "系统推送注册失败，请检查推送签名与网络。": "Push registration failed. Check signing and network access.",
        "电脑与通知": "Computers and notifications",
        "在灵动岛显示此聊天": "Show this chat in Dynamic Island",
        "结束灵动岛显示": "End Live Activity",
        "请先连接通知对应的电脑。": "Connect to the computer for this notification first.",
        "请先扫码保存通知对应的电脑。": "Scan and save this notification’s computer first.",
        "在浏览器打开外部链接？": "Open external link in browser?",
        "连接失败，请检查电脑和地址后刷新": "Connection failed. Check the computer and address, then reload.",
        "确认": "确认",
        "下载失败，请检查登录状态后重试": "Download failed. Check sign-in and try again.",
        "附件超过 50 MB 下载限制": "Attachment exceeds the 50 MB download limit",
        "无法保存下载文件，请检查剩余空间": "Could not save the download. Check available storage.",
        "下载地址发生跳转，已取消。请重新打开电脑附件。": "Download redirect blocked. Reopen the attachment from your computer.",
        "下载失败，请检查网络后重试": "Download failed. Check your network and try again.",
        "请先连接并登录电脑网关": "Connect and sign in to your computer’s gateway first",
        "登录已失效，请重新连接电脑": "Sign-in expired. Reconnect to the computer.",
        "请使用配套电脑 Preview，并检查连接": "Use the matching desktop Preview and check the connection",
        "查看聊天": "View chat",
        "查看额度": "View quota",
        "请在系统设置中允许通知。": "Allow notifications in system settings.",
        "实时活动需要 iOS 16.2 或更新版本。": "Live Activities require iOS 16.2 or later.",
        "请先打开要跟踪的聊天，再选择灵动岛显示。": "Open a chat first, then choose to show it in Dynamic Island.",
        "前台任务提醒": "Foreground task notifications", "前台任务提醒说明": "About foreground task notifications",
        "灵动岛与锁屏": "Dynamic Island and Lock Screen",
        "自动跟踪运行中的聊天": "Track active chats automatically",
        "显示聊天标题": "Show chat title",
        "也可以从电脑菜单固定一个聊天。标题仅在网关允许时显示，状态过期后显示上次同步时间。": "Pin a chat from the computer menu. Titles require gateway permission. When status expires, the last sync time appears.",
        "预览灵动岛": "Preview Live Activity",
        "此预览尚未配置 Apple 推送签名。可在设置中开启后台任务提醒，接收时间由 iOS 安排。": "Apple push signing is not configured. You can enable Background task notifications in Settings. iOS schedules delivery.",
        "请在系统设置允许 Codex Bridge 通知。": "Allow Codex Bridge notifications in system settings.",
        "10 秒后显示本地测试通知，可以先锁屏。此测试不代表远程推送已经接通。": "A local test notification will appear in 10 seconds. You may lock the screen. This does not verify remote push delivery.",
        "测试通知未能创建，请检查系统通知设置。": "Could not schedule the test. Check system notification settings.",
        "未获得相机权限，请粘贴网关地址。": "Camera access denied. Paste the gateway address instead.",
        "检查中…": "Checking…", "在线": "Online", "暂不可达": "Unreachable",
        "取消扫码": "Cancel scan"
    ]
    static var language: String {
        (UserDefaults.standard.string(forKey: "bridge-language") ?? Locale.preferredLanguages.first ?? "zh").hasPrefix("en") ? "en" : "zh"
    }
    private static var english: Bool { language == "en" }
    static func storageSize(_ bytes: Int64) -> String {
        let units = ["B", "KB", "MB", "GB", "TB"]
        var size = Double(bytes), unit = 0
        while size >= 1024 && unit < units.count - 1 { size /= 1024; unit += 1 }
        return unit == 0 ? "\(bytes) B" : String(format: "%.1f", size) + " " + units[unit]
    }
    static func archiveAmount(chats: Int64, turns: Int64, bytes: Int64) -> String {
        let storage = storageSize(bytes)
        if !english { return "\(chats) 个会话，\(turns) 轮交互，约 \(storage)" }
        return "\(chats) " + (chats == 1 ? "chat, " : "chats, ") + "\(turns) " + (turns == 1 ? "turn, ~" : "turns, ~") + storage
    }
    static func text(_ value: String) -> String {
        return english ? values[value] ?? value : value
    }
}
