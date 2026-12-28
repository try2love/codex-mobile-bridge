
import Foundation
enum CloudDiagnostics { static func record(_ stage: String, _ state: String) {} }

struct UNNotificationRequest { let identifier: String; let content: UNNotificationContent }
struct UNNotificationContent { let userInfo: [String: Any] }
struct UNNotification { let request: UNNotificationRequest }
final class UNNotificationResponse {
    let notification: UNNotification
    let actionIdentifier: String
    init(notification: UNNotification, actionIdentifier: String) {
        self.notification = notification
        self.actionIdentifier = actionIdentifier
    }
}
struct UNUserNotificationCenter {}
final class View { var window: Bool? }
final class BridgeController {
    var viewIfLoaded: View? = View()
    var routes: [String] = []
    var updateTaps = 0
    func openAppUpdateNotification() { updateTaps += 1 }
    func openNotification(_ origin: String, thread: String?, host: String) {
        routes.append(origin + "/" + (thread ?? "") + "/" + host)
    }
}
final class AppDelegate {
    let controller = BridgeController()
    private var pendingNotification: UNNotificationResponse?
    private var lastNotificationRoute: (response: UNNotificationResponse, fromScene: Bool)?
