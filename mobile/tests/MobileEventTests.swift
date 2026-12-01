let first = CommandLine.arguments[1], second = CommandLine.arguments[2]
func spin(_ done: () -> Bool) {
    let deadline = Date(timeIntervalSinceNow: 3)
    while !done() && Date() < deadline { RunLoop.current.run(until: Date(timeIntervalSinceNow: 0.005)) }
    precondition(done(), "Timed out waiting for fixture")
}
func control(_ address: String, _ query: String = "", streams: Bool = false) -> [[String: Any]] {
    var result: [[String: Any]]?
    URLSession.shared.dataTask(with: URL(string: address + "/control?" + query)!) { data, _, _ in
        let json = try! JSONSerialization.jsonObject(with: data!) as! [String: Any]
        DispatchQueue.main.async { result = json["requests"] as? [[String: Any]] }
    }.resume()
    spin { result != nil }
    return result!.filter { ($0["target"] as? String == "/api/updates") == streams }
}
func metric(_ name: String, _ row: [String: Any]) { print("\(name) request_bytes=\(row["requestBytes"]!) response_body_bytes=\(row["responseBodyBytes"]!) target=\(row["target"]!)") }
let controller = BridgeController(), notices = UNUserNotificationCenter.current()
let key = "cursor:" + first, cookies = WKWebsiteDataStore.default().httpCookieStore
func replaceCookie(_ value: String) {
    cookies.cookies = [HTTPCookie(properties: [.name: "codex_mobile_session", .value: value, .domain: "127.0.0.1", .path: "/"])!]
}
func idle(_ seconds: TimeInterval = 0.1) { RunLoop.current.run(until: Date(timeIntervalSinceNow: seconds)) }
func change(_ query: String, address: String = first) {
    let before = control(address).count
    _ = control(address, query)
    spin { control(address).count == before + 1 }
    spin { !controller.loading }
}
func resume(cursor: Int) {
    controller.background()
    let before = control(first).count
    controller.foreground()
    spin { controller.defaults.integer(forKey: key) == cursor && !controller.loading && control(first).count == before + 1 }
}

controller.origin = first
controller.computerNotifications[first] = UILabel()
controller.defaults.set([first], forKey: "origins")
controller.defaults.set(true, forKey: "foregroundAlerts")
controller.foreground(); spin { controller.defaults.integer(forKey: key) == 200 }
precondition(notices.delivered.isEmpty, "Initial foreground must suppress history")
for _ in 0..<4 { controller.follow() }
idle(0.45)
let initial = control(first)
precondition(initial.count == 1 && control(first, streams: true).count == 1, "Idle and heartbeat must not read the inbox or reopen the stream")
metric("initial", initial[0]); precondition(controller.computerNotifications[first]?.text == "200")
change("cursor=201"); precondition(notices.delivered.count == 1)
precondition(notices.titles == ["Codex 需要你处理"], "Attention copy reaches native notification delivery")
let incremental = control(first).last!
precondition(incremental["target"] as? String == "/api/mobile/events?after=200")
metric("one_new", incremental)
change("change=1"); precondition(notices.delivered.count == 1, "Duplicate signal replayed notification")
precondition((control(first).last!["responseBodyBytes"] as! Int) < 250)
controller.defaults.set(202, forKey: "cleared:" + first + ":fixture-stream")
change("cursor=202"); precondition(notices.delivered.count == 1)
change("cursor=203"); precondition(notices.delivered.count == 2, "Clear lost new request")
change("stream=reset-lower&cursor=1"); precondition(controller.defaults.integer(forKey: key) == 1 && notices.delivered.count == 2)
change("cursor=2"); precondition(notices.delivered.count == 3, "Lower reset starved new notifications")
change("stream=reset-higher&cursor=300"); precondition(controller.defaults.integer(forKey: key) == 300 && notices.delivered.count == 3)
change("cursor=301"); precondition(notices.delivered.count == 4)
change("status=401&cursor=302"); precondition(controller.defaults.integer(forKey: key) == 301, "Expired login advanced cursor")
controller.background(); _ = control(first, "status=200"); resume(cursor: 302)
precondition(notices.delivered.count == 4, "Re-login baseline replayed prior notifications")
change("cursor=303"); precondition(notices.delivered.count == 5)
var inbox: [String: Any]?
controller.full { result in inbox = try! result.get() }; spin { inbox != nil }
precondition((inbox!["events"] as! [[String: Any]]).count == 200 && control(first).last!["target"] as? String == "/api/mobile/events", "Explicit inbox still reads history")

controller.defaults.set([first, second], forKey: "origins")
let before = control(first).count
_ = control(first, "hold=1&change=1"); controller.follow()
spin { control(first).count == before + 1 && controller.defaults.integer(forKey: "cursor:" + second) == 200 }
_ = control(second, "cursor=201")
spin { controller.defaults.integer(forKey: "cursor:" + second) == 201 }
precondition(control(first).count == before + 1, "A slow computer received overlapping requests")
precondition(notices.delivered.count == 6, "Slow computer delayed the healthy computer's notification")
let secondAtBackground = control(second).count
controller.background(); controller.follow()
_ = control(first, "release=1"); _ = control(second, "cursor=202"); idle()
precondition(control(second).count == secondAtBackground, "Background requested a computer")
precondition(controller.defaults.integer(forKey: key) == 303, "Background callback advanced cursor")

// Resume while the cancelled old URLSession response is still in flight.
controller.defaults.set([first], forKey: "origins"); _ = control(first, "hold=1")
let previous = control(first).count; controller.foreground(); spin { control(first).count == previous + 1 }; controller.background()
_ = control(first, "cursor=310"); resume(cursor: 310)
_ = control(first, "release=1"); idle()
precondition(controller.defaults.integer(forKey: key) == 310 && notices.delivered.count == 6, "Old batch mutated resumed baseline")
change("cursor=311"); precondition(notices.delivered.count == 7)

// Cancellation before WebKit cookie callback must not start a request.
cookies.delay = true; let delayedBefore = control(first).count
_ = control(first, "change=1"); spin { !cookies.pending.isEmpty }
controller.background(); cookies.flush(); idle()
precondition(control(first).count == delayedBefore, "Cancelled cookie lookup started a request")
resume(cursor: 311)

// An in-flight response from the previous login cannot commit or renew cookies.
let replacementBefore = control(first).count; _ = control(first, "hold=1&cursor=312")
spin { control(first).count == replacementBefore + 1 }; replaceCookie("replacement")
_ = control(first, "release=1"); spin { !controller.loading }
precondition(controller.defaults.integer(forKey: key) == 311 && notices.delivered.count == 7 && cookies.cookies[0].value == "replacement", "Old login committed a cursor or replaced cookie")
resume(cursor: 312); precondition(notices.delivered.count == 7)
replaceCookie("fixture"); resume(cursor: 312)
cookies.afterSet = { replaceCookie("renewal-window") }
change("cursor=313")
precondition(controller.defaults.integer(forKey: key) == 312 && notices.delivered.count == 7, "Login during renewal completion committed old cursor")
resume(cursor: 313); precondition(notices.delivered.count == 7)

let removeBefore = control(first).count; _ = control(first, "hold=1&change=1")
spin { control(first).count == removeBefore + 1 }
controller.defaults.set([], forKey: "origins"); controller.defaults.removeObject(forKey: key); cookies.cookies = []
_ = control(first, "release=1"); spin { !controller.loading }
precondition(controller.defaults.object(forKey: key) == nil && cookies.cookies.isEmpty, "Removed connection resurrected")

controller.defaults.set([first], forKey: "origins"); replaceCookie("fixture")
controller.defaults.set(false, forKey: "foregroundAlerts"); let delivered = notices.delivered.count
resume(cursor: 313); change("cursor=400")
precondition(controller.computerNotifications[first]?.text == "400" && notices.delivered.count == delivered)
controller.defaults.set(400, forKey: "cleared:" + first + ":reset-higher"); change("change=1")
precondition(controller.computerNotifications[first]?.text == "400", "Local clearing changed the gateway count")
change("unread=0"); precondition(controller.computerNotifications[first]?.text == "0", "Other phone read must update count without a new event")
change("stream=summary-reset&cursor=1&unread=1"); precondition(controller.computerNotifications[first]?.text == "1")
change("status=401"); precondition(controller.computerNotifications[first]?.isHidden == true, "Invalid login leaves a visible summary")
controller.background()
print("PASS iOS independent notification streams and inbox summaries; idle and background inbox requests=0")
