import Foundation
enum MobileStrings { static func text(_ value: String) -> String { value } }
enum MobileCloud {
    static var calls: [[String: Any]] = []
    static func run(_ input: [String: Any], _ done: @escaping (Result<[String: Any], Error>) -> Void) { calls.append(input); done(.success([:])) }
}
