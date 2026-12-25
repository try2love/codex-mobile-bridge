import Foundation

// Foundation fixtures exercise loopback HTTP, with no platform credential vault.
// The production signer and TLS listener are exercised by test-mobile-direct.py.
enum DirectGatewayProtocol {
    static var configuration: URLSessionConfiguration { .ephemeral }
    static func secure(_ address: String) -> String {
        guard address.hasPrefix("http://"), let host = URL(string: address)?.host,
              !["127.0.0.1", "localhost", "::1", "[::1]"].contains(host) else { return address }
        return "https" + address.dropFirst(4)
    }
    static func lan(_ address: String) -> Bool {
        guard let host = URL(string: address)?.host else { return false }
        return host.hasPrefix("10.") || host.hasPrefix("192.168.")
    }
    static func command(_ input: [String:Any]) async throws -> [String:Any] {
        guard input["op"] as? String == "directStage" else { throw URLError(.unsupportedURL) }
        return [:]
    }
}
