
let base = CommandLine.arguments[1]
for (route, expected) in [("valid",true),("html",false),("wrong",false),("large",false),("error",false),("redirect",false),("offline",false),("slow",true),("timeout",false),("drip",false)] {
    let probe = GatewayReachability(); var result: Bool? = nil
    let start = Date(); probe.start(base + "/" + route) { result = $0 }
    while result == nil && Date().timeIntervalSince(start) < 13 { RunLoop.current.run(until: Date(timeIntervalSinceNow: 0.02)) }
    precondition(result == expected, "Unexpected probe result: " + route)
    print(route + " passed")
}
let cancelled = GatewayReachability(); var called = false
cancelled.start(base + "/cancel") { _ in called = true }
RunLoop.current.run(until: Date(timeIntervalSinceNow: 5))
cancelled.cancel()
RunLoop.current.run(until: Date(timeIntervalSinceNow: 0.2))
precondition(!called, "Cancelled probe updated the screen")
print("cancel passed")
