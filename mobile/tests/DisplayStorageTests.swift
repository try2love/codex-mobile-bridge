import Foundation

@main struct DisplayStorageTests {
    static var checks = 0
    static func check(_ value: Bool) { precondition(value, "Display storage assertion \(checks + 1)"); checks += 1 }
    static func main() throws {
        let root = URL(fileURLWithPath: CommandLine.arguments[1], isDirectory: true)
        let manager = FileManager.default
        try manager.createDirectory(at: root, withIntermediateDirectories: true)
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
}
