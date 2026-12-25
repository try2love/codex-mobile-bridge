import Foundation
import Security
import Network
import UIKit

@_silgen_name("cmb_cloud_call")
private func cloudCall(_ input: UnsafePointer<CChar>, _ state: UnsafePointer<CChar>, _ save: @convention(c) (UnsafePointer<CChar>?, UnsafeMutableRawPointer?) -> Int32, _ context: UnsafeMutableRawPointer?) -> UnsafeMutablePointer<CChar>?
@_silgen_name("cmb_cloud_free")
private func cloudFree(_ result: UnsafeMutablePointer<CChar>)

@_silgen_name("cmb_cloud_network_changed")
private func cloudNetworkChanged()

@_silgen_name("cmb_cloud_diagnostics_enable")
private func cloudDiagnosticsEnable(_ enabled: Int32)
@_silgen_name("cmb_cloud_diagnostics")
private func cloudDiagnosticsSnapshot() -> UnsafeMutablePointer<CChar>?

enum CloudDiagnostics {
    static let enabled = Bundle.main.object(forInfoDictionaryKey: "BridgeTestDiagnostics") as? Bool == true
    private static let lock = NSLock()
    private static var rows: [[String: Any]] = []
    static func record(_ stage: String, _ state: String, started: Date? = nil) {
        guard enabled else { return }
        lock.lock(); defer { lock.unlock() }
        rows.append(["timeMs": Int64(Date().timeIntervalSince1970 * 1000), "stage": stage, "state": state,
                     "elapsedMs": started.map { max(0, Int(Date().timeIntervalSince($0) * 1000)) } ?? 0])
        if rows.count > 256 { rows.removeFirst(rows.count - 256) }
    }
    static func text() -> String {
        lock.lock(); let recent = Array(rows.suffix(30)); lock.unlock()
        var native: [[String: Any]] = []
        if let result = cloudDiagnosticsSnapshot() {
            defer { cloudFree(result) }
            native = (try? JSONSerialization.jsonObject(with: Data(bytes: result, count: strlen(result)))) as? [[String: Any]] ?? []
        }
        let formatter = DateFormatter(); formatter.dateFormat = "HH:mm:ss.SSS"
        func lines(_ rows: [[String: Any]]) -> String {
            rows.reversed().map { row in
                let time = formatter.string(from: Date(timeIntervalSince1970: ((row["timeMs"] as? NSNumber)?.doubleValue ?? 0) / 1000))
                return "\(time) \(row["stage"] as? String ?? "") \(row["state"] as? String ?? "") ms=\(row["elapsedMs"] as? Int ?? 0)"
            }.joined(separator: "\n")
        }
        return "BridgeTestDiag/iOS \(Bundle.main.object(forInfoDictionaryKey: "BridgeReleaseVersion") as? String ?? "") tz=\(TimeZone.current.identifier)\n[iOS] newest first\n" + lines(recent) + "\n[Native] newest first\n" + lines(Array(native.suffix(30)))
    }
}

enum MobileCloud {
    // Socket cancellation must not wait behind a management request.
    static func networkChanged() { CloudDiagnostics.record("network.reset", "dispatch"); cloudNetworkChanged() }
    static let queue = DispatchQueue(label: "bridge.cloud.management")
    private static var key: [String: Any] {
        [kSecClass as String: kSecClassGenericPassword,
         kSecAttrService as String: (Bundle.main.bundleIdentifier ?? "Bridge") + ".cloud",
         kSecAttrAccount as String: "cloud-v1"]
    }
    static func run(_ input: [String: Any], _ done: @escaping (Result<[String: Any], Error>) -> Void) {
        cloudDiagnosticsEnable(CloudDiagnostics.enabled ? 1 : 0)
        let started = Date()
        let operation = input["op"] as? String ?? "unknown"
        let stage = ["open", "close", "notificationSources", "devices"].contains(operation) ? "native." + operation : "native.account"
        CloudDiagnostics.record(stage, "queued")
        queue.async {
            CloudDiagnostics.record(stage, "start", started: started)
            defer { CloudDiagnostics.record(stage, "done", started: started) }
            do {
                var data: CFTypeRef?
                var query = key; query[kSecReturnData as String] = true
                let status = SecItemCopyMatching(query as CFDictionary, &data)
                guard status == errSecSuccess || status == errSecItemNotFound else { throw CloudFailure("云登录存储暂不可用") }
                let saved = String(decoding: (data as? Data) ?? Data(), as: UTF8.self)
                let root = try FileManager.default.url(for: .applicationSupportDirectory, in: .userDomainMask, appropriateFor: nil, create: true)
                    .appendingPathComponent("cloud-state-v1", isDirectory: true)
                try FileManager.default.createDirectory(at: root, withIntermediateDirectories: true,
                    attributes: [.protectionKey: FileProtectionType.completeUntilFirstUserAuthentication])
                var excluded = root, values = URLResourceValues(); values.isExcludedFromBackup = true
                try excluded.setResourceValues(values)
                var command = input; command["stateRoot"] = root.path
                command["deviceModel"] = MobileClientIdentity.model
                let raw = try JSONSerialization.data(withJSONObject: command)
                let result = String(decoding: raw, as: UTF8.self).withCString { command in saved.withCString { state in
                    cloudCall(command, state, { text, _ in
                        guard let text else { return 0 }
                        let bytes = Data(bytes: text, count: strlen(text))
                        let values: [String: Any] = [kSecValueData as String: bytes,
                            kSecAttrAccessible as String: kSecAttrAccessibleWhenUnlockedThisDeviceOnly]
                        var result = SecItemUpdate(MobileCloud.key as CFDictionary, values as CFDictionary)
                        if result == errSecItemNotFound { result = SecItemAdd(MobileCloud.key.merging(values) { _, b in b } as CFDictionary, nil) }
                        return result == errSecSuccess ? 1 : 0
                    }, nil)
                }}
                guard let result else { throw CloudFailure("云服务不可用") }
                defer { cloudFree(result) }
                let response = try JSONSerialization.jsonObject(with: Data(bytes: result, count: strlen(result))) as? [String: Any]
                guard response?["ok"] as? Bool == true, let value = response?["result"] as? [String: Any] else {
                    throw CloudFailure(response?["error"] as? String ?? "云服务请求未完成")
                }
                DispatchQueue.main.async { done(.success(value)) }
            } catch { DispatchQueue.main.async { done(.failure(error)) } }
        }
    }
}

struct CloudNetworkPath: Equatable {
    let available: Bool
    let interfaces: [String]
    let gateways: [String]
    let ipv4: Bool
    let ipv6: Bool
    let dns: Bool

    init(_ path: NWPath) {
        available = path.status == .satisfied
        interfaces = path.availableInterfaces.filter { path.usesInterfaceType($0.type) }
            .map { "\($0.index):\($0.name):\($0.type)" }.sorted()
        gateways = path.gateways.map { String(describing: $0) }.sorted()
        ipv4 = path.supportsIPv4
        ipv6 = path.supportsIPv6
        dns = path.supportsDNS
    }
}

// The stable archive identity comes from the verified account and desktop key in
// Rust. The loopback capability authorizes only this native view's API traffic.
struct CloudConnection {
    let profile: String
    let binding: String
    let name: String
    let entry: URL
    let origin: String
    let archiveOrigin: String
    let authority: String
    static func isArchiveOrigin(_ address: String) -> Bool {
        address.range(of: "^https://[a-f0-9]{64}\\.cloud\\.codexbridge\\.invalid$", options: .regularExpression) != nil
    }
    init?(value: [String: Any], profile: String, binding: String, name: String) {
        guard let entry = (value["entry"] as? String).flatMap(URL.init(string:)),
              entry.scheme == "http", entry.host == "127.0.0.1", entry.port != nil,
              entry.path == "/", entry.query == nil, entry.user == nil, entry.password == nil,
              let fragment = entry.fragment,
              fragment.range(of: "^cmb-cloud=[a-f0-9]{32}$", options: .regularExpression) != nil,
              let archive = value["archiveOrigin"] as? String, Self.isArchiveOrigin(archive)
        else { return nil }
        self.profile = profile; self.binding = binding; self.name = value["name"] as? String ?? name
        self.entry = entry; self.origin = GatewayURL.httpOrigin(entry.absoluteString)
        self.archiveOrigin = archive; self.authority = String(fragment.dropFirst("cmb-cloud=".count))
    }
    func target(thread: String?, host: String = "local", provider: String? = nil) throws -> URL {
        var target = URLComponents(url: entry, resolvingAgainstBaseURL: false)!
        if let thread {
            let chat = try GatewayURL.chat(origin, thread: thread, host: host)
            let fragment = URLComponents(url: chat, resolvingAgainstBaseURL: false)!.percentEncodedFragment!
            let encoded = fragment.addingPercentEncoding(withAllowedCharacters: .alphanumerics)!
            target.percentEncodedFragment = "cmb-cloud=" + authority + "&chat=" + encoded
        } else if let provider, ["codex", "claude", "deepseek", "zcode", "antigravity"].contains(provider) {
            target.queryItems = [URLQueryItem(name: "client", value: provider)]
        }
        return target.url!
    }
    func headers(for target: URL) -> [String: String]? {
        guard GatewayURL.same(target, origin), target.fragment == nil,
              GatewayURL.apiPath(target, origin).hasPrefix("/api/") else { return nil }
        return ["X-CMB-Cloud-View": authority]
    }
    var credential: HTTPCookie? {
        HTTPCookie(properties: [.name: "cmb_cloud_view", .value: authority,
            .domain: URL(string: archiveOrigin)!.host!, .path: "/"])
    }
}

final class CloudLoginForm: UIViewController {
    private let type = UISegmentedControl(items: [MobileStrings.text("官方云服务"), MobileStrings.text("自建云服务")])
    private let server = UITextField(), login = UITextField(), password = UITextField()
    private var serverRow: UIStackView?
    private var customOrigin = ""
    var profile: [String: Any]?
    var submit: (([String: Any]) -> Void)?
    override func viewDidLoad() {
        super.viewDidLoad(); title = MobileStrings.text("登录云账号"); view.backgroundColor = .systemBackground
        navigationItem.leftBarButtonItem = UIBarButtonItem(title: MobileStrings.text("取消"), style: .plain, target: self, action: #selector(cancel))
        navigationItem.rightBarButtonItem = UIBarButtonItem(title: MobileStrings.text("登录"), style: .done, target: self, action: #selector(send))
        let scroll = UIScrollView(); scroll.keyboardDismissMode = .interactive
        scroll.translatesAutoresizingMaskIntoConstraints = false; view.addSubview(scroll)
        let serverRow = fieldRow(server, title: "服务器地址"); self.serverRow = serverRow
        let stack = UIStackView(arrangedSubviews: [type, serverRow, fieldRow(login, title: "账号"), fieldRow(password, title: "密码")])
        stack.axis = .vertical; stack.spacing = 20; stack.translatesAutoresizingMaskIntoConstraints = false; scroll.addSubview(stack)
        NSLayoutConstraint.activate([scroll.topAnchor.constraint(equalTo: view.safeAreaLayoutGuide.topAnchor),
            scroll.bottomAnchor.constraint(equalTo: view.keyboardLayoutGuide.topAnchor),
            scroll.leadingAnchor.constraint(equalTo: view.leadingAnchor), scroll.trailingAnchor.constraint(equalTo: view.trailingAnchor),
            stack.topAnchor.constraint(equalTo: scroll.contentLayoutGuide.topAnchor, constant: 22),
            stack.bottomAnchor.constraint(equalTo: scroll.contentLayoutGuide.bottomAnchor, constant: -22),
            stack.leadingAnchor.constraint(equalTo: scroll.contentLayoutGuide.leadingAnchor, constant: 20),
            stack.trailingAnchor.constraint(equalTo: scroll.contentLayoutGuide.trailingAnchor, constant: -20),
            stack.widthAnchor.constraint(equalTo: scroll.frameLayoutGuide.widthAnchor, constant: -40)])
        for (field, hint) in [(server, "服务器地址"), (login, "账号"), (password, "密码")] {
            field.borderStyle = .none
            field.attributedPlaceholder = NSAttributedString(string: MobileStrings.text(hint),
                attributes: [.foregroundColor: UIColor.label.withAlphaComponent(0.65)])
            field.backgroundColor = .secondarySystemBackground; field.layer.cornerRadius = 12; field.layer.borderWidth = 1
            field.font = .preferredFont(forTextStyle: .body); field.adjustsFontForContentSizeCategory = true
            field.leftView = UIView(frame: CGRect(x: 0, y: 0, width: 14, height: 1)); field.leftViewMode = .always
            field.rightView = UIView(frame: CGRect(x: 0, y: 0, width: 14, height: 1)); field.rightViewMode = .always
            field.autocorrectionType = .no; field.autocapitalizationType = .none
            field.heightAnchor.constraint(greaterThanOrEqualToConstant: 52).isActive = true
            field.addTarget(self, action: #selector(validateForm), for: .editingChanged)
        }
        server.keyboardType = .URL; login.textContentType = .username; password.textContentType = .password; password.isSecureTextEntry = true
        type.selectedSegmentIndex = profile?["serverType"] as? String == "custom" ? 1 : 0
        customOrigin = profile?["customOrigin"] as? String ?? ""; server.text = customOrigin
        serverRow.isHidden = type.selectedSegmentIndex == 0; login.text = profile?["login"] as? String
        updateFieldBorders()
        type.addTarget(self, action: #selector(modeChanged), for: .valueChanged); validateForm()
    }
    private func fieldRow(_ field: UITextField, title: String) -> UIStackView {
        let label = UILabel(); label.text = MobileStrings.text(title); label.font = .preferredFont(forTextStyle: .subheadline)
        label.adjustsFontForContentSizeCategory = true
        field.accessibilityLabel = label.text
        let row = UIStackView(arrangedSubviews: [label, field]); row.axis = .vertical; row.spacing = 8; return row
    }
    private func updateFieldBorders() {
        for field in [server, login, password] { field.layer.borderColor = UIColor.separator.resolvedColor(with: traitCollection).cgColor }
    }
    override func traitCollectionDidChange(_ previousTraitCollection: UITraitCollection?) {
        super.traitCollectionDidChange(previousTraitCollection); updateFieldBorders()
    }
    @objc private func modeChanged() {
        if type.selectedSegmentIndex == 0 { customOrigin = server.text ?? "" }
        else { server.text = customOrigin }
        serverRow?.isHidden = type.selectedSegmentIndex == 0; password.text = ""; validateForm()
    }
    @objc private func validateForm() {
        navigationItem.rightBarButtonItem?.isEnabled = login.hasText && password.hasText && (type.selectedSegmentIndex == 0 || server.hasText)
    }
    @objc private func cancel() { password.text = ""; dismiss(animated: true) }
    @objc private func send() {
        var input: [String: Any] = ["op": "login", "serverType": type.selectedSegmentIndex == 0 ? "official" : "custom",
            "login": (login.text ?? "").trimmingCharacters(in: .whitespacesAndNewlines), "password": password.text ?? ""]
        if type.selectedSegmentIndex == 1 { input["origin"] = (server.text ?? "").trimmingCharacters(in: .whitespacesAndNewlines) }
        if let id = profile?["id"] as? String {
            input["replaceProfile"] = id
            let confirmation = UIAlertController(title: MobileStrings.text("更新登录配置？"),
                message: MobileStrings.text("验证成功后替换此配置；更换服务器或账号需重新配对。"), preferredStyle: .alert)
            confirmation.addAction(UIAlertAction(title: MobileStrings.text("取消"), style: .cancel))
            confirmation.addAction(UIAlertAction(title: MobileStrings.text("继续"), style: .default) { [weak self] _ in self?.finish(input) })
            present(confirmation, animated: true)
        } else { finish(input) }
    }
    private func finish(_ input: [String: Any]) {
        password.text = ""; let callback = submit; dismiss(animated: true) { callback?(input) }
    }
}

private struct CloudFailure: LocalizedError {
    let message: String
    init(_ message: String) { self.message = message }
    var errorDescription: String? { message }
}

// Only gateway URL sessions opt into this transport. The original URL remains
// the identity used by cookie selection, transfer ownership and cancellation.
final class DirectGatewayProtocol: URLProtocol, URLSessionDataDelegate, @unchecked Sendable {
    static var configuration: URLSessionConfiguration {
        let value = URLSessionConfiguration.ephemeral
        value.protocolClasses = [DirectGatewayProtocol.self] + (value.protocolClasses ?? [])
        return value
    }

    static func handles(_ address: String) -> Bool {
        guard let url = URL(string: address), let host = url.host, address == GatewayURL.httpOrigin(address),
              !["127.0.0.1","localhost","::1","[::1]"].contains(host),
              !CloudConnection.isArchiveOrigin(address) else { return false }
        return (try? GatewayURL.origin(address)) == address
    }
    static func lan(_ url: String) -> Bool {
        guard handles(url), let host = URL(string: url)?.host else { return false }
        return GatewayURL.local(host)
    }
    static func secure(_ address: String) -> String {
        address.hasPrefix("http://") && handles(address) ? "https" + address.dropFirst(4) : address
    }
    static func close(_ base: String?) {
        if let base { MobileCloud.run(["op":"directClose", "base":base]) { _ in } }
    }
    static func command(_ input: [String:Any]) async throws -> [String:Any] {
        try await withCheckedThrowingContinuation { continuation in
            MobileCloud.run(input) { result in continuation.resume(with: result) }
        }
    }

    override class func canInit(with request: URLRequest) -> Bool {
        guard let url = request.url, url.path.hasPrefix("/api/") else { return false }
        return handles(GatewayURL.httpOrigin(url.absoluteString))
    }
    override class func canonicalRequest(for request: URLRequest) -> URLRequest { request }
    private let lock = NSLock()
    private var stopped = false
    private var session: URLSession?
    private var target: URL?

    override func startLoading() {
        guard let original = request.url else { fail(); return }
        let origin = GatewayURL.httpOrigin(original.absoluteString)
        let supplied = request.value(forHTTPHeaderField:"Cookie") ?? ""
        let saved = DeviceBinding.load(origin)
        let sessions = supplied.split(separator:";").compactMap { item -> String? in
            let pair = item.trimmingCharacters(in:.whitespaces)
            let fields = pair.split(separator:"=",maxSplits:1)
            return fields.count == 2 && DeviceBinding.valid(String(fields[0])) ? pair : nil
        }
        let cookie = sessions.count == 1 ? sessions[0] : saved?.cookie
        var input:[String:Any] = ["op":"directRoute", "origin":origin]
        if let verifier = URLProtocol.property(forKey:"BridgeVerifier", in:request) as? String {
            input["verifier"] = verifier
        } else if let cookie { input["cookie"] = cookie }
        MobileCloud.run(input) { [weak self] result in
            guard let self else { return }
            guard case .success(let value) = result, let base = value["base"] as? String,
                  base.range(of:#"^http://127\.0\.0\.1:[0-9]+/d/[a-f0-9]{32}$"#,options:.regularExpression) != nil,
                  let local = URL(string:base + original.absoluteString.dropFirst(origin.count)) else { self.fail(); return }
            self.begin(local, origin:origin)
        }
    }
    private func fail() {
        client?.urlProtocol(self, didFailWithError:URLError(.cannotConnectToHost))
    }
    private func begin(_ url: URL, origin: String) {
        let configuration = URLSessionConfiguration.ephemeral
        configuration.httpCookieStorage = nil
        configuration.httpShouldSetCookies = false
        configuration.urlCache = nil
        configuration.urlCredentialStorage = nil
        var local = request
        local.url = url
        local.setValue(nil, forHTTPHeaderField:"Host")
        local.setValue(Self.secure(origin), forHTTPHeaderField:"Origin")
        lock.lock()
        defer { lock.unlock() }
        guard !stopped else { return }
        target = url
        let session = URLSession(configuration:configuration, delegate:self, delegateQueue:nil)
        self.session = session
        session.dataTask(with:local).resume()
    }
    override func stopLoading() {
        lock.lock()
        stopped = true
        let current = session
        session = nil
        lock.unlock()
        current?.invalidateAndCancel()
    }
    func urlSession(_ session: URLSession, task: URLSessionTask, willPerformHTTPRedirection response: HTTPURLResponse,
                    newRequest request: URLRequest, completionHandler: @escaping (URLRequest?) -> Void) {
        completionHandler(nil)
    }
    func urlSession(_ session: URLSession, dataTask: URLSessionDataTask, didReceive response: URLResponse,
                    completionHandler: @escaping (URLSession.ResponseDisposition) -> Void) {
        guard let original = request.url, let raw = response as? HTTPURLResponse, response.url == target,
              let restored = HTTPURLResponse(url:original,statusCode:raw.statusCode,httpVersion:"HTTP/1.1",
                                             headerFields:raw.allHeaderFields as? [String:String]) else {
            completionHandler(.cancel)
            return
        }
        client?.urlProtocol(self,didReceive:restored,cacheStoragePolicy:.notAllowed)
        completionHandler(.allow)
    }
    func urlSession(_ session: URLSession, dataTask: URLSessionDataTask, didReceive data: Data) {
        client?.urlProtocol(self,didLoad:data)
    }
    func urlSession(_ session: URLSession, task: URLSessionTask, didCompleteWithError error: Error?) {
        session.finishTasksAndInvalidate()
        lock.lock()
        let active = !stopped
        lock.unlock()
        guard active else { return }
        if let error { client?.urlProtocol(self, didFailWithError:error) }
        else { client?.urlProtocolDidFinishLoading(self) }
    }
}
