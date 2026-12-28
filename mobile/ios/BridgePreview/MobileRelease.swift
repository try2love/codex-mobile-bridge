import Foundation

struct MobileRelease {
    static let repository = "https://github.com/try2love/codex-mobile-bridge"
    static let api = URL(string: "https://api.github.com/repos/try2love/codex-mobile-bridge/releases?per_page=100")!
    let version: String
    let notes: String
    var page: URL { URL(string: Self.repository + "/releases/tag/v" + version)! }
    static func channel(_ version: String) -> String {
        let part = version.split(separator: "-", maxSplits: 1).dropFirst().first?.split(separator: ".").first
        return part.map { String($0) } ?? "stable"
    }
    static func parts(_ value: String) -> [Int]? {
        let pattern = #"^(0|[1-9][0-9]*)\.(0|[1-9][0-9]*)\.(0|[1-9][0-9]*)(?:-(alpha|beta|preview|rc)\.(0|[1-9][0-9]*))?$"#
        guard let match = try? NSRegularExpression(pattern: pattern).firstMatch(in: value, range: NSRange(value.startIndex..., in: value)) else { return nil }
        let fields = (1...5).map { index -> String? in guard let range = Range(match.range(at: index), in: value) else { return nil }; return String(value[range]) }
        guard let major = Int(fields[0] ?? ""), let minor = Int(fields[1] ?? ""), let patch = Int(fields[2] ?? ""), let number = Int(fields[4] ?? "0") else { return nil }
        return [major, minor, patch, fields[3].flatMap { ["alpha", "beta", "preview", "rc"].firstIndex(of: $0) } ?? 4, number]
    }
    static func newer(_ candidate: String, than current: String) -> Bool {
        guard let a = parts(candidate), let b = parts(current) else { return false }
        return b.lexicographicallyPrecedes(a)
    }
    static func select(_ data: Data, current: String) throws -> MobileRelease? {
        guard let rows = try JSONSerialization.jsonObject(with: data) as? [[String: Any]] else { throw URLError(.cannotParseResponse) }
        return rows.compactMap { row -> MobileRelease? in
            guard row["draft"] as? Bool == false, let tag = row["tag_name"] as? String, tag.hasPrefix("v") else { return nil }
            let version = String(tag.dropFirst())
            guard newer(version, than: current), current.contains("-") || (row["prerelease"] as? Bool == false && !version.contains("-")) else { return nil }
            let name = "Codex-Mobile-Bridge-\(version)-iOS-source.zip"
            let url = repository + "/releases/download/" + tag + "/" + name
            guard let assets = row["assets"] as? [[String: Any]], assets.contains(where: { $0["name"] as? String == name && $0["browser_download_url"] as? String == url }) else { return nil }
            return MobileRelease(version: version, notes: String((row["body"] as? String ?? "").prefix(12000)))
        }.max { newer($1.version, than: $0.version) }
    }

    // Only the authenticated gateway's bounded iOS catalog is accepted. URLs
    // are derived locally; an Android APK or an arbitrary link is never used.
    static func announcement(_ snapshot: [String: Any], current: String) -> MobileRelease? {
        guard snapshot["schema"] as? Int == 1 else { return nil }
        let rows = snapshot["platform"] as? String == "iOS" ? snapshot["releases"] :
            (snapshot["platforms"] as? [String: Any])?["iOS"]
        guard let rows = rows as? [[String: Any]], rows.count <= 2 else { return nil }
        return rows.compactMap { row -> MobileRelease? in
            guard let version = row["version"] as? String, version.count <= 80,
                  newer(version, than: current), current.contains("-") || (row["prerelease"] as? Bool == false && !version.contains("-")),
                  let size = row["size"] as? Int, size > 0, size <= 512 * 1024 * 1024,
                  let digest = row["sha256"] as? String, digest.range(of: "^[a-f0-9]{64}$", options: .regularExpression) != nil else { return nil }
            return MobileRelease(version: version, notes: String((row["notes"] as? String ?? "").prefix(12000)))
        }.max { newer($1.version, than: $0.version) }
    }
}

/// Reminder state is app-wide and separate from per-gateway task cursors.
final class MobileUpdateNotice {
    private let defaults: UserDefaults
    private let current: String
    private var channel: String { MobileRelease.channel(current) }
    init(defaults: UserDefaults, current: String) { self.defaults = defaults; self.current = current }
    var enabled: Bool {
        get { defaults.object(forKey: "appUpdateNotifications") as? Bool ?? true }
        set { defaults.set(newValue, forKey: "appUpdateNotifications") }
    }
    func receive(_ snapshot: [String: Any]) {
        guard enabled, let candidate = MobileRelease.announcement(snapshot, current: current) else { return }
        remember(candidate)
    }
    // Both authenticated announcements and explicit GitHub checks reach here
    // after platform and channel validation. A slow check must not roll back a newer notice.
    func remember(_ candidate: MobileRelease) {
        if let old = latest(), MobileRelease.newer(old.version, than: candidate.version)
            || (old.version == candidate.version && (candidate.notes.isEmpty || candidate.notes == old.notes)) { return }
        defaults.set(["version": candidate.version, "notes": candidate.notes], forKey: "app-update-latest:" + channel)
    }
    func latest() -> MobileRelease? {
        guard let row = defaults.dictionary(forKey: "app-update-latest:" + channel), let version = row["version"] as? String,
              MobileRelease.newer(version, than: current), current.contains("-") || !version.contains("-") else { return nil }
        return MobileRelease(version: version, notes: String((row["notes"] as? String ?? "").prefix(12000)))
    }
    func pending() -> MobileRelease? {
        guard enabled, let value = latest(),
              defaults.string(forKey: "app-update-shown:" + channel) != value.version,
              defaults.string(forKey: "skip-mobile-update:" + channel) != value.version else { return nil }
        return value
    }
    func shown(_ value: MobileRelease) { defaults.set(value.version, forKey: "app-update-shown:" + channel) }
    func skip(_ value: MobileRelease) { defaults.set(value.version, forKey: "skip-mobile-update:" + channel); shown(value) }
}
