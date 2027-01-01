
    func accepts(_ address: String) -> Bool { isIsolatedShell(URL(string: address)!) }
}
func check(_ condition: @autoclosure () -> Bool, _ message: String) {
    if !condition() { fatalError(message) }
}
let origins = ["https://bridge.example", "https://relay.example/d/0123456789abcdef0123456789abcdef"]
for origin in origins {
    let controller = Controller(origin)
    for path in ["/html-preview-shell", "/mermaid-render-shell", "/visualize-shell"] {
        check(controller.accepts(origin + path), "exact shell should be allowed: \(origin + path)")
        for suffix in ["-other", "/extra", "?x=1", "#fragment"] {
            check(!controller.accepts(origin + path + suffix), "shell suffix should be rejected: \(path + suffix)")
        }
        check(!controller.accepts("https://elsewhere.example" + path), "external origin should be rejected")
        check(!controller.accepts("http://bridge.example" + path), "different scheme should be rejected")
    }
}
let relay = Controller(origins[1])
check(!relay.accepts(origins[0] + "/mermaid-render-shell"), "relay shell must remain device scoped")
check(!relay.accepts(origins[0] + "/visualize-shell"), "visualize shell must remain device scoped")
print("iOS isolated shell navigation passed")
