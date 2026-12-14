import Foundation
import Network
import Security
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
    private struct Event: Decodable {
        let timeMs: Int64
        let stage: String
        let state: String
        let elapsedMs: Int64
    }
    private static let lock = NSLock()
    private static var rows: [Event] = []
    private static let stages: Set<String> = [
        "app.lifecycle", "network.path", "network.type", "network.ip", "network.dns", "network.reset",
        "web.document", "web.auth", "notification.tap", "notice.inbox", "notice.post", "native.open",
        "native.close", "native.notificationSources", "native.devices", "native.account", "native.uploadDiagnostics"
    ]
    private static let pageStates: Set<String> = ["start", "preview", "retry", "success", "rejected", "offline",
        "failed", "timeout", "cancelled", "http_403", "http_503", "http_429", "invalid", "identity_changed"]
    private static let states: Set<String> = ["foreground", "background", "changed", "unchanged", "initial", "wifi",
        "cellular", "wired", "other", "unavailable", "dual", "ipv4", "ipv6", "none", "available", "dispatch",
        "loaded", "open", "start", "received", "shown", "queued", "success", "failed"]
    static func record(_ stage: String, _ state: String, started: Date? = nil) {
        guard stages.contains(stage), (stage == "web.auth" ? pageStates : states).contains(state) else { return }
        let now = Date()
        let elapsed = started.map { Int64(min(86400000, max(0, now.timeIntervalSince($0) * 1000))) } ?? 0
        lock.lock(); defer { lock.unlock() }
        rows.append(Event(timeMs: Int64(now.timeIntervalSince1970 * 1000), stage: stage, state: state, elapsedMs: elapsed))
        if rows.count > 512 { rows.removeFirst(rows.count - 512) }
    }
    static func report() -> [String: Any] {
        lock.lock(); let recent = rows; lock.unlock()
        var native: [Event] = []
        if let result = cloudDiagnosticsSnapshot() {
            defer { cloudFree(result) }
            let data = Data(bytes: result, count: strlen(result))
            native = (try? JSONDecoder().decode([Event].self, from: data)) ?? []
        }
        // Only Rust can contribute transport events. Its callback accepts static literals.
        let swiftRows = recent.map { ($0, $0.stage == "web.auth" ? "web" : "ios") }
        let rustRows = native.suffix(256).map { ($0, "rust") }
        let sorted = (swiftRows + rustRows).sorted { $0.0.timeMs < $1.0.timeMs }
        let events: [[String: Any]] = sorted.map { event, layer in
            ["timeMs": event.timeMs, "stage": event.stage, "state": event.state,
             "elapsedMs": min(86400000, event.elapsedMs), "layer": layer]
        }
        return ["format": "codex-ios-cloud-diagnostics-v1",
                "appVersion": Bundle.main.object(forInfoDictionaryKey: "CFBundleShortVersionString") as? String ?? "0",
                "build": Bundle.main.object(forInfoDictionaryKey: "CFBundleVersion") as? String ?? "0",
                "iosVersion": UIDevice.current.systemVersion,
                "generatedAtMs": Int64(Date().timeIntervalSince1970 * 1000), "events": events]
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
        cloudDiagnosticsEnable(1)
        let started = Date()
        let operation = input["op"] as? String ?? "unknown"
        let stage = ["open", "close", "notificationSources", "devices", "uploadDiagnostics"].contains(operation) ? "native." + operation : "native.account"
        CloudDiagnostics.record(stage, "queued", started: started)
        queue.async {
            CloudDiagnostics.record(stage, "start", started: started)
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
                CloudDiagnostics.record(stage, "success", started: started)
                DispatchQueue.main.async { done(.success(value)) }
            } catch {
                CloudDiagnostics.record(stage, "failed", started: started)
                DispatchQueue.main.async { done(.failure(error)) }
            }
        }
    }
}

// NWPath also changes for metadata that does not invalidate an existing socket.
// Only reachability, selected interfaces, gateways and address/DNS capabilities
// select a new transport. Cost/constrained flags still control offline prefetch.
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
    let cloudOrigin: String?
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
        self.cloudOrigin = value["cloudOrigin"] as? String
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
