import Foundation
import CryptoKit

// File IO stays off the main thread; only the host supplies the verified binding.
enum DisplayStorage {
    static let queue = DispatchQueue(label: "bridge.display-storage")
    static func digest(_ value: String) -> String { SHA256.hash(data: Data(value.utf8)).map { String(format: "%02x", $0) }.joined() }
    @discardableResult
    static func forgetHistory(_ scopes: Set<String>) throws -> Int64 {
        guard !scopes.isEmpty else { return 0 }
        var released: Int64 = 0
        let manager = FileManager.default
        let root = try manager.url(for: .applicationSupportDirectory, in: .userDomainMask, appropriateFor: nil, create: true).appendingPathComponent("display-cache", isDirectory: true)
        guard manager.fileExists(atPath: root.path) else { return 0 }
        for binding in try manager.contentsOfDirectory(at: root, includingPropertiesForKeys: [.isDirectoryKey]) {
            guard try binding.resourceValues(forKeys: [.isDirectoryKey]).isDirectory == true else { continue }
            for file in try manager.contentsOfDirectory(at: binding, includingPropertiesForKeys: nil) where file.pathExtension == "json" {
                let data = try Data(contentsOf: file)
                guard let row = try? JSONSerialization.jsonObject(with: data) as? [String: Any], let key = row["key"] as? String,
                      key.hasPrefix("history:"), let entry = try? JSONSerialization.jsonObject(with: Data(key.dropFirst(8).utf8)) as? [String],
                      let scope = entry.first, scopes.contains(scope) else { continue }
                try manager.removeItem(at: file)
                released += Int64(data.count)
            }
        }
        return released
    }
    static func gateway(_ auth: [String: Any]) -> String? {
        guard auth["authenticated"] as? Bool == true, let display = auth["displayPreferences"] as? [String: Any],
              display["version"] as? Int == 1, let id = display["gatewayId"] as? String,
              id.range(of: "^[0-9a-f]{32}$", options: .regularExpression) != nil else { return nil }
        return id
    }
    static func execute(binding: String, gateway: String? = nil, command: [String: Any]) throws -> Any {
        let directory = try FileManager.default.url(for: .applicationSupportDirectory, in: .userDomainMask, appropriateFor: nil, create: true).appendingPathComponent("display-cache", isDirectory: true)
        return try execute(root: directory, binding: binding, gateway: gateway, command: command)
    }
    static func execute(root directory: URL, binding: String, gateway: String? = nil, command: [String: Any]) throws -> Any {
        let manager = FileManager.default
        var root = directory.appendingPathComponent(digest(binding), isDirectory: true)
        let key = command["key"] as? String ?? "", op = command["op"] as? String ?? ""
        guard key.utf8.count <= 32768 else { throw CocoaError(.fileReadCorruptFile) }
        // Appearance and toolbar layout follow the verified computer, even after re-pairing.
        // Chat history keeps the full credential-bound namespace.
        let legacyRoot = root
        var previousRoot = root
        let preference = ["appearance", "composer-preferences"].contains(key) && binding.contains("\0")
        if preference, let separator = binding.firstIndex(of: "\0") {
            let oldIdentity = String(binding[..<separator])
            previousRoot = directory.appendingPathComponent(digest(oldIdentity + "\\0preferences-v1"), isDirectory: true)
            let identity = gateway.flatMap { $0.range(of: "^[0-9a-f]{32}$", options: .regularExpression) == nil ? nil : $0 } ?? oldIdentity
            root = directory.appendingPathComponent(digest(identity + "\\0preferences-v1"), isDirectory: true)
        }
        if op == "list" {
            return (try? manager.contentsOfDirectory(at: root, includingPropertiesForKeys: nil))?.filter { $0.pathExtension == "json" }.compactMap { url -> String? in
                guard let data = try? Data(contentsOf: url), let row = try? JSONSerialization.jsonObject(with: data) as? [String: Any], let stored = row["key"] as? String, stored.hasPrefix(key) else { return nil }; return stored
            } ?? []
        }
        let file = root.appendingPathComponent(digest(key) + ".json")
        func row(_ file: URL) throws -> [String: Any]? {
            guard manager.fileExists(atPath: file.path) else { return nil }
            guard let value = try JSONSerialization.jsonObject(with: Data(contentsOf: file)) as? [String: Any], value["key"] as? String == key, value["value"] != nil else { throw CocoaError(.fileReadCorruptFile) }
            return value
        }
        func save(_ value: [String: Any]) throws {
            try manager.createDirectory(at: root, withIntermediateDirectories: true)
            var attributes = URLResourceValues(); attributes.isExcludedFromBackup = true; try root.setResourceValues(attributes)
            try JSONSerialization.data(withJSONObject: value).write(to: file, options: .atomic)
        }
        if preference && ["read", "write"].contains(op) {
            var selected = try row(file), changed = false
            for source in [previousRoot, legacyRoot].map({ $0.appendingPathComponent(file.lastPathComponent) }) where source != file {
                if let old = try row(source), selected == nil || (old["updatedAt"] as? Int64 ?? 0) > (selected?["updatedAt"] as? Int64 ?? 0) { selected = old; changed = true }
            }
            // Untimestamped legacy values fill empty destinations only. Keep
            // every source record so migration can be rolled back safely.
            if changed, let selected { try save(selected) }
        }
        if op == "read" {
            if !manager.fileExists(atPath: file.path) {
                let legacy = legacyRoot.appendingPathComponent(digest(key) + ".json")
                guard root != legacyRoot, manager.fileExists(atPath: legacy.path) else { return NSNull() }
                try manager.createDirectory(at: root, withIntermediateDirectories: true)
                var attributes = URLResourceValues(); attributes.isExcludedFromBackup = true; try root.setResourceValues(attributes)
                try Data(contentsOf: legacy).write(to: file, options: .atomic)
            }
            let row = try JSONSerialization.jsonObject(with: Data(contentsOf: file)) as? [String: Any]
            return row?["value"] ?? NSNull()
        }
        if op == "remove" { if manager.fileExists(atPath: file.path) { try manager.removeItem(at: file) }; return true }
        guard op == "write", let value = command["value"] else { throw CocoaError(.fileReadCorruptFile) }
        let previous = preference ? try row(file) : nil, explicit = command["explicit"] as? Bool ?? true
        if preference && !explicit && previous != nil { return true }
        var record: [String: Any] = ["key": key, "value": value]
        if preference && explicit {
            let clock = directory.appendingPathComponent("preferences-clock.json")
            let stamp = manager.fileExists(atPath: clock.path) ? try JSONSerialization.jsonObject(with: Data(contentsOf: clock)) as? [String: Any] : nil
            let next = max(Int64(Date().timeIntervalSince1970 * 1000), max(stamp?["updatedAt"] as? Int64 ?? 0, previous?["updatedAt"] as? Int64 ?? 0) + 1)
            try manager.createDirectory(at: directory, withIntermediateDirectories: true)
            try JSONSerialization.data(withJSONObject: ["updatedAt": next]).write(to: clock, options: .atomic)
            record["updatedAt"] = next
        }
        try save(record)
        return true
    }
}
