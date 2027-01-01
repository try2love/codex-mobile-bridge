import Foundation

/// Read file metadata on demand. Category names never determine what can be erased.
struct AppStorage {
    enum Part: String {
        case archive = "离线数据库", journal = "数据库日志", web = "网页数据"
        case settings = "云服务与显示设置", voices = "朗读音色包", other = "其他数据"
        case webCache = "网页缓存", attachments = "附件预览", downloads = "临时下载", otherCache = "其他缓存"
    }
    static let data: [Part] = [.archive, .journal, .web, .settings, .voices, .other]
    static let cache: [Part] = [.webCache, .attachments, .downloads, .otherCache]
    private var bytes: [Part: Int64] = [:]

    subscript(part: Part) -> Int64 { bytes[part, default: 0] }

    static func measure(home: URL = URL(fileURLWithPath: NSHomeDirectory(), isDirectory: true)) throws -> AppStorage {
        let keys: Set<URLResourceKey> = [.isRegularFileKey, .isSymbolicLinkKey, .totalFileAllocatedSizeKey, .fileAllocatedSizeKey]
        guard let files = FileManager.default.enumerator(at: home, includingPropertiesForKeys: Array(keys)) else {
            throw CocoaError(.fileReadUnknown)
        }
        var usage = AppStorage()
        for case let file as URL in files {
            try Task.checkCancellation()
            guard let values = try? file.resourceValues(forKeys: keys) else { continue }
            if values.isSymbolicLink == true { files.skipDescendants(); continue }
            guard values.isRegularFile == true, let size = values.totalFileAllocatedSize ?? values.fileAllocatedSize else { continue }
            // Enumerated URLs can start with /private/var even when the container starts with /var.
            let relative = file.pathComponents.suffix(files.level).joined(separator: "/")
            guard let part = classify(relative) else { continue }
            usage.bytes[part, default: 0] += Int64(size)
        }
        return usage
    }

    private static func classify(_ path: String) -> Part? {
        let support = "Library/Application Support/"
        if path.hasPrefix(support + "voice-v1/") { return .voices }
        let database = support + "OfflineArchive/history.sqlite"
        if path == database { return .archive }
        if path.hasPrefix(database + "-") { return .journal }
        if path.hasPrefix(support + "display-cache/") || path.hasPrefix(support + "cloud-state-v1/") { return .settings }
        if path.hasPrefix("Library/WebKit/") || path.hasPrefix("Library/Cookies/") || path.hasPrefix("Library/HTTPStorages/") { return .web }
        if path.hasPrefix("Library/Caches/OfflineAttachmentView/") { return .attachments }
        if path.hasPrefix("Library/Caches/") {
            return path.contains("/WebKit/") || path.hasPrefix("Library/Caches/com.apple.WebKit.") ? .webCache : .otherCache
        }
        if path.hasPrefix("tmp/bridge-download-") { return .downloads }
        if path.hasPrefix("tmp/") { return .otherCache }
        if path.hasPrefix("Library/") || path.hasPrefix("Documents/") { return .other }
        return nil
    }
}
