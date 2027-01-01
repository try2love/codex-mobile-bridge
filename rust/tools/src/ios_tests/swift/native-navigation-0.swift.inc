import Foundation
enum WKNavigationType: Int { case other = -1, linkActivated = 0, formSubmitted = 1, backForward = 2, reload = 3 }
enum WKNavigationActionPolicy { case allow, cancel }
final class WKWebView {}
struct Frame { let isMainFrame: Bool }
struct Request { let url: URL? }
struct WKNavigationAction {
    let request: Request
    let navigationType: WKNavigationType
    let sourceFrame: Frame
    let targetFrame: Frame?
}
final class Controller {
    var generation = 7
    let documentAddress = "https://gateway.example/d/0123456789abcdef0123456789abcdef"
