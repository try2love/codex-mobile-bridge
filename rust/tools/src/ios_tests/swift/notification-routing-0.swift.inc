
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
class UIViewController { var presentedViewController: UIViewController? }
final class UIApplication {
    enum State { case background, inactive, active }
    static let shared = UIApplication()
    var applicationState: State = .active
}
struct Notices {
    func pending() -> String? { nil } // Posted notifications are already marked shown.
    func latest() -> String? { "2.2.7" }
}
final class BridgeController: UIViewController {
    var viewIfLoaded: View? = View()
    var routes: [String] = []
    var updateTaps = 0
    let appUpdates = Notices()
    var web: Bool?
    func activate() { showPendingAppUpdate() }
    func showAppUpdate(_ release: String, from presenter: UIViewController) {
        if UIApplication.shared.applicationState == .active { updateTaps += 1 }
    }
UPDATE_METHODS
    func openNotification(_ origin: String, thread: String?, host: String) {
        routes.append(origin + "/" + (thread ?? "") + "/" + host)
    }
}
final class AppDelegate {
    let controller = BridgeController()
    private var pendingNotification: UNNotificationResponse?
    private var lastNotificationRoute: (response: UNNotificationResponse, fromScene: Bool)?
