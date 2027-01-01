import Foundation

@main struct DisplayStorageTests {
    static var checks = 0
    static func check(_ value: Bool) { precondition(value, "Display storage assertion \(checks + 1)"); checks += 1 }
    static func main() throws {
        let root = URL(fileURLWithPath: CommandLine.arguments[1], isDirectory: true)
        let manager = FileManager.default
        try manager.createDirectory(at: root, withIntermediateDirectories: true)
        try verifyStorage(root)
        let a = String(repeating: "a", count: 32), b = String(repeating: "b", count: 32)
        let direct = a + "\0token1", cloud = "https://cloud-one.invalid\0cloud", other = "https://cloud-two.invalid\0cloud"
        func read(_ binding: String, _ gateway: String? = nil, _ key: String = "appearance") throws -> Any {
            try DisplayStorage.execute(root: root, binding: binding, gateway: gateway, command: ["op": "read", "key": key])
        }
        func write(_ binding: String, _ gateway: String?, _ value: Int, _ key: String = "appearance", _ explicit: Bool = true) throws {
            _ = try DisplayStorage.execute(root: root, binding: binding, gateway: gateway, command: ["op": "write", "key": key, "value": value, "explicit": explicit])
        }
        func legacy(_ identity: String, _ key: String, _ value: Int) throws -> URL {
            let dir = root.appendingPathComponent(DisplayStorage.digest(identity))
            try manager.createDirectory(at: dir, withIntermediateDirectories: true)
            let file = dir.appendingPathComponent(DisplayStorage.digest(key) + ".json")
            try JSONSerialization.data(withJSONObject: ["key": key, "value": value]).write(to: file)
            return file
        }
        try write(direct, nil, 18)
        check(try read(cloud, a) as? Int == 18)
        try write(cloud, a, 22)
        check(try read(a + "\0token2") as? Int == 22)
        check(try read(other, b) is NSNull)
        try write(other, b, 30)
        check(try read(cloud, a) as? Int == 22)
        try write(cloud, nil, 25)
        check(try read(cloud, a) as? Int == 25)
        check(try read(direct) as? Int == 25)
        check(try read(cloud) as? Int == 25)
        try write(direct, nil, 26)
        check(try read(cloud, a) as? Int == 26)
        try write(cloud, a, 11, "appearance", false)
        check(try read(cloud, a) as? Int == 26)
        _ = try legacy("https://old.invalid\\0preferences-v1", "appearance", 7)
        check(try read("https://old.invalid\0cloud", a) as? Int == 26)
        let old = try legacy("https://legacy.invalid\0cloud", "composer-preferences", 8)
        check(try read("https://legacy.invalid\0cloud", a, "composer-preferences") as? Int == 8)
        check(manager.fileExists(atPath: old.path))
        try write(cloud, a, 9, "history:fixture")
        check(try read(direct, nil, "history:fixture") is NSNull)
        check(try read(cloud, b, "history:fixture") as? Int == 9)
        try write(cloud, "invalid", 13, "composer-preferences")
        check(try read(cloud, nil, "composer-preferences") as? Int == 13)
        _ = try legacy("cloud\\0preferences-v1", "appearance", 99)
        check(try read("https://unknown.invalid\0cloud") is NSNull)
        check(DisplayStorage.gateway(["authenticated": true, "displayPreferences": ["version": 1, "gatewayId": a]]) == a)
        check(DisplayStorage.gateway(["authenticated": false, "displayPreferences": ["version": 1, "gatewayId": a]]) == nil)
        check(DisplayStorage.gateway(["authenticated": true, "displayPreferences": ["version": 2, "gatewayId": a]]) == nil)
        check(DisplayStorage.gateway(["authenticated": true, "displayPreferences": ["version": 1, "gatewayId": "cloud-account"]]) == nil)
        print("PASS production Swift display storage: \(checks) assertions; isolated directory, no iPhone runtime")
    }

    static func verifyStorage(_ root: URL) throws {
        let manager = FileManager.default
        let home = root.appendingPathComponent("private/var/mobile/sandbox", isDirectory: true)
        let files: [(String, AppStorage.Part)] = [
            ("Library/Application Support/OfflineArchive/history.sqlite", .archive),
            ("Library/Application Support/OfflineArchive/history.sqlite-wal", .journal),
            ("Library/Application Support/OfflineArchive/history.sqlite-shm", .journal),
            ("Library/Application Support/display-cache/appearance", .settings),
            ("Library/Application Support/cloud-state-v1/config", .settings),
            ("Library/Application Support/voice-v1/readers/voice/data", .voices),
            ("Library/Application Support/voice-v1/readers/base/model", .voices),
            ("Library/Application Support/voice-v1-other/data", .other),
            ("Library/WebKit/WebsiteData/session", .web),
            ("Library/Cookies/Cookies.binarycookies", .web),
            ("Library/Caches/app/WebKit/NetworkCache/record", .webCache),
            ("Library/Caches/OfflineAttachmentView/preview", .attachments),
            ("Library/Caches/unrelated", .otherCache),
            ("tmp/bridge-download-example/file", .downloads),
            ("Documents/example", .other)
        ]
        var expected: [AppStorage.Part: Int64] = [:]
        for (path, part) in files {
            let file = home.appendingPathComponent(path)
            try manager.createDirectory(at: file.deletingLastPathComponent(), withIntermediateDirectories: true)
            try Data(repeating: 42, count: 16384).write(to: file)
            let values = try file.resourceValues(forKeys: [.totalFileAllocatedSizeKey, .fileAllocatedSizeKey])
            expected[part, default: 0] += Int64(values.totalFileAllocatedSize ?? values.fileAllocatedSize ?? 0)
        }
        try manager.createSymbolicLink(at: home.appendingPathComponent("Documents/link"), withDestinationURL: home.appendingPathComponent("Library"))
        // iOS may expose /var/mobile/... as the home while Foundation enumerates /private/var/mobile/....
        let alias = root.appendingPathComponent("var")
        try manager.createSymbolicLink(at: alias, withDestinationURL: root.appendingPathComponent("private/var"))
        let usage = try AppStorage.measure(home: home)
        let aliased = try AppStorage.measure(home: alias.appendingPathComponent("mobile/sandbox", isDirectory: true))
        for part in AppStorage.data + AppStorage.cache {
            check(usage[part] > 0 && usage[part] == expected[part])
            check(aliased[part] == usage[part])
        }
        check(manager.fileExists(atPath: home.appendingPathComponent("Library/Cookies/Cookies.binarycookies").path))
    }
}
