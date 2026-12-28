
    func arm(_ web: WKWebView, _ url: URL, type: WKNavigationType) {
        nativeMainNavigation = TOKEN
    }
    func webView(_ webView: WKWebView, action: WKNavigationAction, decisionHandler: (WKNavigationActionPolicy) -> Void) {
        guard let url = action.request.url else { decisionHandler(.cancel); return }
GUARD
        decisionHandler(.allow)
    }
}
let controller = Controller(), web = WKWebView(), otherWeb = WKWebView()
let url = URL(string: controller.documentAddress + "/?client=codex")!
func check(_ expected: WKNavigationActionPolicy, _ name: String, armed: Bool = true,
           actualType: WKNavigationType = .reload, expectedType: WKNavigationType = .reload,
           sourceMain: Bool = false, targetMain: Bool? = true, useOtherWeb: Bool = false,
           stale: Bool = false, actualURL: URL? = nil) {
    controller.nativeMainNavigation = nil
    if armed { controller.arm(web, url, type: expectedType) }
    if stale { controller.generation += 1 }
    let action = WKNavigationAction(request: Request(url: actualURL ?? url), navigationType: actualType,
                                   sourceFrame: Frame(isMainFrame: sourceMain), targetFrame: targetMain.map(Frame.init))
    var result: WKNavigationActionPolicy?
    controller.webView(useOtherWeb ? otherWeb : web, action: action) { result = $0 }
    precondition(result == expected, name)
    if !useOtherWeb && targetMain == true && armed { precondition(controller.nativeMainNavigation == nil, "Token is single-use") }
    print(name + " passed")
}
check(.allow, "exact native reload")
check(.allow, "exact native load", actualType: .other, expectedType: .other)
check(.cancel, "reload cannot consume load token", actualType: .reload, expectedType: .other)
check(.cancel, "load cannot consume reload token", actualType: .other, expectedType: .reload)
check(.cancel, "link cannot consume native token", actualType: .linkActivated)
check(.cancel, "unarmed non-main source", armed: false)
check(.cancel, "different web view", useOtherWeb: true)
check(.cancel, "stale generation", stale: true)
check(.cancel, "different URL", actualURL: URL(string: controller.documentAddress + "/?client=claude"))
check(.cancel, "different gateway", actualURL: URL(string: "https://elsewhere.example/"))
check(.cancel, "different relay device", actualURL: URL(string: "https://gateway.example/d/ffffffffffffffffffffffffffffffff/"))
check(.cancel, "missing target frame", targetMain: nil)
check(.allow, "main-frame page navigation", armed: false, actualType: .linkActivated, sourceMain: true)
