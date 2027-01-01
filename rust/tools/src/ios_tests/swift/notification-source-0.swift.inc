import Foundation
final class UNMutableNotificationContent { var subtitle = ""; var attachments: [UNNotificationAttachment] = [] }
struct UNNotificationAttachment {
    let identifier: String; let url: URL
    init(identifier: String, url: URL) throws {
        guard FileManager.default.isReadableFile(atPath: url.path) else { throw CocoaError(.fileReadNoSuchFile) }
        self.identifier = identifier; self.url = url
    }
}
