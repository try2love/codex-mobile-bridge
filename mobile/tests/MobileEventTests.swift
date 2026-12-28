let first = CommandLine.arguments[1], second = CommandLine.arguments[2]
do {
    typealias State = TaskActivity.ContentState
    let now = Date(timeIntervalSince1970: 1800000000)
    var task = ["phase":"running", "title":" Design\nreview ", "turn":"A", "start":"1799999981000"]
    let start = State.snapshot(task, previous:nil, showTitle:true, now:now)!
    precondition(start.title == "Designreview" && start.startedAt == now.addingTimeInterval(-19))
    precondition(start.staleDate == now.addingTimeInterval(300))
    task["start"] = ""
    let waiting = start.applying(["kind":"request","ageMs":1000], now:now.addingTimeInterval(3))!
    precondition(waiting.phase == "waiting" && waiting.startedAt == start.startedAt)
    precondition(waiting.applying(["kind":"completion","ageMs":3000], now:now.addingTimeInterval(4)) == nil)
    precondition(waiting.applying(["kind":"lowQuota","ageMs":0], now:now.addingTimeInterval(4)) == nil)
    let end = waiting.applying(["kind":"completion","ageMs":0], now:now.addingTimeInterval(4))!
    precondition(end.phase == "ended" && end.staleDate == nil)
    let same = State.snapshot(task, previous:waiting, showTitle:false, now:now)!
    precondition(same.title == nil && same.startedAt == start.startedAt)
    task["turn"] = "B"; task["start"] = "1800000010000"
    precondition(State.snapshot(task, previous:start, showTitle:true, now:now)?.startedAt == nil)
    task["phase"] = "unknown"
    precondition(State.snapshot(task, previous:nil, showTitle:true, now:now) == nil)
    let oldPayload = Data(#"{"phase":"waiting","updatedAt":2000}"#.utf8)
    let decoded = try! JSONDecoder().decode(State.self, from: oldPayload)
    precondition(decoded.phase == "waiting" && decoded.title == nil && decoded.startedAt == nil)
    print("PASS iOS Live Activity privacy, timing, and notification transitions")
}
func spin(line: UInt = #line, _ done: () -> Bool) {
    let deadline = Date(timeIntervalSinceNow: 5)
    while !done() && Date() < deadline { RunLoop.current.run(until: Date(timeIntervalSinceNow: 0.005)) }
    precondition(done(), "Timed out waiting for fixture at line \(line)")
}
let controlSession = URLSession(configuration: .ephemeral)
func control(_ address: String, _ query: String = "", streams: Bool = false) -> [[String: Any]] {
    var result: [[String: Any]]?
    controlSession.dataTask(with: URL(string: address + "/control?" + query)!) { data, _, _ in
        let json = try! JSONSerialization.jsonObject(with: data!) as! [String: Any]
        DispatchQueue.main.async { result = json["requests"] as? [[String: Any]] }
    }.resume()
    spin { result != nil }
    return result!.filter { row in
        let target = row["target"] as? String ?? ""
        return streams ? target == "/api/updates" : target.hasPrefix("/api/mobile/events")
    }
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

let push = BridgeController()
push.origin = first
push.web = FixtureWeb()
push.web?.url = try! GatewayURL.connection(first)
push.pageReady = true
push.defaults.set([first], forKey: "origins")
let phone = UIApplication.shared
push.registerNativePush()
push.pushSupported = true
push.registerNativePush()
precondition(phone.registrationRequests == 0)
let localDocument = "http://127.0.0.1:51900/d/" + String(repeating:"a", count:32)
push.directBase = localDocument
push.web?.url = try! GatewayURL.connection(localDocument)
precondition(push.testedPushAddress == nil)
push.directPushDocument = push.offlineDocument
precondition(push.testedPushAddress == first, "verified direct view must register its physical gateway")
push.web?.url = URL(string:localDocument + "/assets")
precondition(push.testedPushAddress == nil)
push.web?.url = try! GatewayURL.connection(localDocument)
push.offlineDocument += 1
precondition(push.testedPushAddress == nil)
push.directBase = nil
push.web?.url = try! GatewayURL.connection(first)
var pushed: Bool?
push.optIntoPush(true) { pushed = $0 }
spin { phone.registrationRequests == 1 }
push.generation += 1
push.receivedPushToken(Data(repeating: 0xab, count: 32))
precondition(pushed == false && !push.defaults.bool(forKey: "apnsEnabled:" + first))
pushed = nil
push.optIntoPush(true) { pushed = $0 }
spin { phone.registrationRequests == 2 }
push.receivedPushToken(Data(repeating: 0xab, count: 32))
spin { pushed == true }
precondition(push.defaults.bool(forKey: "apnsEnabled:" + first))
push.registerNativePush()
pushed = nil
push.optIntoPush(false) { pushed = $0 }
spin { pushed == true }
precondition(!push.defaults.bool(forKey: "apnsEnabled:" + first))
print("PASS iOS push opt-in, stale callback rejection, authenticated registration and device-scoped removal")

controller.origin = first
controller.computerNotifications[first] = UILabel()
controller.defaults.set([first], forKey: "origins")
controller.defaults.set(true, forKey: "foregroundAlerts")
controller.foreground(); spin { controller.defaults.integer(forKey: key) == 200 }
precondition(controller.state(first) == .receiving, "A source is connected only after receiving its authenticated inbox")
precondition(notices.delivered.isEmpty, "Initial foreground must suppress history")
for _ in 0..<4 { controller.follow() }
idle(0.45)
let initial = control(first)
precondition(initial.count == 1 && control(first, streams: true).count == 1, "Idle and heartbeat must not read the inbox or reopen the stream")
metric("initial", initial[0]); precondition(controller.computerNotifications[first]?.text == "200")
change("cursor=201"); precondition(notices.delivered.count == 1)
precondition(notices.titles == ["Codex 需要你处理"], "Attention copy reaches native notification delivery")
let incremental = control(first).last!
precondition(incremental["target"] as? String == "/api/mobile/events?after=200&appUpdates=1")
metric("one_new", incremental)
let directUpdates = controller.appUpdateSnapshots
change("appUpdate=1")
precondition(controller.appUpdateSnapshots == directUpdates + 1 && notices.delivered.count == 1, "Direct update metadata does not replay task notifications")
change("appUpdate=0")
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
precondition(controller.state(first) == .signIn, "A rejected inbox must show that the source needs a new login")
controller.background(); _ = control(first, "status=200"); resume(cursor: 302)
precondition(notices.delivered.count == 4, "Re-login baseline replayed prior notifications")
change("cursor=303"); precondition(notices.delivered.count == 5)
var inbox: [String: Any]?
controller.full { result in inbox = try! result.get() }; spin { inbox != nil }
precondition((inbox!["events"] as! [[String: Any]]).count == 200 && control(first).last!["target"] as? String == "/api/mobile/events?appUpdates=1", "Explicit inbox still reads history")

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
controller.defaults.set([first], forKey: "origins"); replaceCookie("fixture")
controller.defaults.set(true, forKey: "foregroundAlerts")
for status in [404, 405, 501] {
    let noticesBefore = notices.delivered.count, streamsBefore = control(first, streams: true).count
    _ = control(first, "status=200&streamStatus=\(status)&stream=legacy-\(status)&cursor=200")
    controller.foreground()
    spin { controller.defaults.integer(forKey: key) == 200 && !controller.loading }
    precondition(notices.delivered.count == noticesBefore, "Legacy baseline replayed old notifications")
    _ = control(first, "cursor=201")
    spin { controller.defaults.integer(forKey: key) == 201 && !controller.loading }
    precondition(notices.delivered.count == noticesBefore + 1, "Legacy gateway lost a new event after HTTP \(status)")
    precondition(control(first, streams: true).count == streamsBefore + 1, "Known absent subscription was repeatedly retried")
    if status == 404 {
        _ = control(first, "status=403")
        spin { controller.computerNotifications[first]?.isHidden == true && !controller.loading }
        let rejectedReads = control(first).count
        idle(3.1)
        precondition(control(first).count == rejectedReads, "Rejected legacy login kept polling")
        replaceCookie("legacy-relogin")
        _ = control(first, "status=200&cursor=250")
        let reloginNotices = notices.delivered.count
        controller.remember()
        spin { controller.defaults.integer(forKey: key) == 250 && !controller.loading }
        precondition(!controller.rejected(first) && notices.delivered.count == reloginNotices, "Foreground reauthentication must establish a fresh silent baseline")
        _ = control(first, "cursor=251")
        spin { controller.defaults.integer(forKey: key) == 251 && !controller.loading }
        precondition(notices.delivered.count == reloginNotices + 1, "Legacy login did not resume alerts without a lifecycle restart")
    }
    if status == 405 {
        let reads = control(first).count
        _ = control(first, "hold=1&cursor=202")
        spin { control(first).count > reads }
        controller.background(); _ = control(first, "release=1"); idle()
        precondition(controller.defaults.integer(forKey: key) == 201 && notices.delivered.count == noticesBefore + 1, "Cancelled legacy response committed a cursor")
    }
    controller.background()
}
for status in [401, 403] {
    let reads = control(first).count
    _ = control(first, "streamStatus=\(status)")
    controller.foreground(); idle(0.15)
    precondition(control(first).count == reads, "Rejected subscription fell back to a data read")
    precondition(controller.state(first) == .signIn, "A rejected event stream must report a login problem")
    controller.background()
}
let streamsBeforeRetry = control(first, streams: true).count
_ = control(first, "streamStatus=500&stream=transient&cursor=220")
controller.foreground(); spin { control(first, streams: true).count > streamsBeforeRetry }
spin { controller.state(first) == .retrying }
_ = control(first, "streamStatus=200")
spin { controller.defaults.integer(forKey: key) == 220 && !controller.loading }
precondition(controller.state(first) == .receiving, "Successful retry must remove the stale failure state")
precondition(control(first, streams: true).count >= streamsBeforeRetry + 2, "Temporary server failure disabled subscriptions")
controller.background()
// An old response after a same-foreground Cookie replacement is a retired
// identity, not a refusal of the newly authenticated connection.
replaceCookie("fixture")
_ = control(first, "status=200&streamStatus=200&stream=foreground-identity&cursor=500")
controller.foreground(); spin { controller.defaults.integer(forKey: key) == 500 && !controller.loading }
let identityNotices = notices.delivered.count, identitySummary = controller.computerNotifications[first]?.text
let identityReads = control(first).count
_ = control(first, "hold=1&cursor=501")
spin { control(first).count > identityReads }; replaceCookie("foreground-replacement")
_ = control(first, "release=1"); spin { !controller.loading }
precondition(!controller.rejected(first), "A retired login response rejected the new Cookie")
precondition(controller.defaults.integer(forKey: key) == 500 && controller.computerNotifications[first]?.text == identitySummary && controller.computerNotifications[first]?.isHidden == false, "A retired login response changed the accepted inbox summary")
controller.remember()
spin { controller.defaults.integer(forKey: key) == 501 && !controller.loading }
precondition(notices.delivered.count == identityNotices, "Reauthentication replayed the old identity backlog")
change("cursor=502"); precondition(notices.delivered.count == identityNotices + 1)
change("status=401&cursor=503")
precondition(controller.rejected(first), "A current server rejection must stop reception")
let identityRejectedReads = control(first).count
_ = control(first, "status=200&cursor=504"); controller.follow(); idle(0.15)
precondition(control(first).count == identityRejectedReads, "Sync bypassed a current login refusal")
controller.remember()
spin { controller.defaults.integer(forKey: key) == 504 && !controller.loading }
precondition(!controller.rejected(first) && notices.delivered.count == identityNotices + 1, "Verified same-Cookie reauthentication did not resume with a silent baseline")
change("cursor=505"); precondition(notices.delivered.count == identityNotices + 2)
controller.background()
print("PASS iOS independent notification streams and inbox summaries; idle and background inbox requests=0")

// Cloud-only foreground reception uses native scoped loopback grants while the
// workbench is closed; stable archive identities own the notification cursors.
let third = CommandLine.arguments[3]
let cloudA = "https://" + String(repeating: "a", count: 64) + ".cloud.codexbridge.invalid"
let cloudB = "https://" + String(repeating: "b", count: 64) + ".cloud.codexbridge.invalid"
func source(_ network: String, address: String, profile: String, binding: String, authority: String) -> [String: Any] {
    ["profile": profile, "binding": binding, "archiveOrigin": address, "name": "Cloud fixture",
     "entry": network + "/#cmb-cloud=" + authority, "authority": authority]
}
controller.defaults.set([], forKey: "origins"); cookies.cookies = []; controller.origin = ""
controller.defaults.set(true, forKey: "foregroundAlerts")
controller.computerNotifications[cloudA] = UILabel(); controller.computerNotifications[cloudB] = UILabel()
_ = control(first, "status=200&streamStatus=200&stream=cloud-stream&cursor=200&unread=200")
_ = control(second, "status=200&streamStatus=200&stream=cloud-stream&cursor=200&unread=200")
MobileCloud.sources = [source(first, address: cloudA, profile: "account-a", binding: "binding-a", authority: String(repeating: "a", count: 32)),
                       source(second, address: cloudB, profile: "account-b", binding: "binding-b", authority: String(repeating: "b", count: 32))]
let cloudBefore = notices.delivered.count
controller.foreground()
spin { controller.defaults.integer(forKey: "cursor:" + cloudA) == 200 && controller.defaults.integer(forKey: "cursor:" + cloudB) == 200 && !controller.loading }
precondition(controller.cloudConnection == nil && notices.delivered.count == cloudBefore, "Cloud-only home baselines without opening or replaying a workbench")
precondition(controller.state(cloudA) == .receiving && controller.state(cloudB) == .receiving)
controller.retryNotifications()
spin { controller.state(cloudA) == .receiving && controller.state(cloudB) == .receiving && !controller.loading }
precondition(notices.delivered.count == cloudBefore, "Manual refresh must not replay prior notifications")
precondition(controller.computerNotifications[cloudA]?.text == "200", "Cloud source supplies the home summary")
_ = control(first, "cursor=201")
spin { controller.defaults.integer(forKey: "cursor:" + cloudA) == 201 && !controller.loading }
precondition(notices.delivered.count == cloudBefore + 1 && notices.delivered.last!.hasPrefix(cloudA), "New cloud event posts with stable identity")
var readDone = false
controller.clearCloud(["streamId": "cloud-stream", "cursor": 201], address: cloudA) { readDone = true }
spin { readDone && !controller.loading }
precondition(controller.computerSnapshots[cloudA]?["clients"] as? [[String: Any]] != nil, "Cloud mark-read returns the production summary")
precondition(controller.computerNotifications[cloudB]?.text == "200", "Marking one cloud source read leaves another computer unread")
_ = control(third, "status=200&streamStatus=200&stream=cloud-stream&cursor=201&unread=1")
MobileCloud.sources[0] = source(third, address: cloudA, profile: "account-a", binding: "binding-a", authority: String(repeating: "c", count: 32))
let portNotices = notices.delivered.count
controller.reloadCloudSources()
spin { control(third).contains { $0["target"] as? String == "/api/mobile/events?after=201&appUpdates=1" } && !controller.loading }
precondition(notices.delivered.count == portNotices, "Changing a cloud loopback port does not replay history")
_ = control(third, "cursor=202")
spin { controller.defaults.integer(forKey: "cursor:" + cloudA) == 202 && !controller.loading }
precondition(notices.delivered.count == portNotices + 1, "Cloud reception survives loopback recreation")
let removingReads = control(third).count
_ = control(third, "hold=1&cursor=203")
spin { control(third).count > removingReads }
MobileCloud.sources.removeFirst(); controller.reloadCloudSources()
_ = control(third, "release=1"); idle(0.1)
precondition(controller.defaults.integer(forKey: "cursor:" + cloudA) == 202 && !controller.knownConnection(cloudA), "Removed cloud profile cannot advance a pending cursor")
_ = control(second, "cursor=201")
spin { controller.defaults.integer(forKey: "cursor:" + cloudB) == 201 && !controller.loading }
let backgroundCloudReads = control(second).count
controller.background(); _ = control(second, "cursor=202"); idle(0.2)
precondition(control(second).count == backgroundCloudReads && controller.defaults.integer(forKey: "cursor:" + cloudB) == 201, "iOS cloud source stays foreground-only")
precondition(control(third).filter { ($0["cloudGrant"] as? String) != nil }.allSatisfy { $0["cookie"] == nil || $0["cookie"] is NSNull }, "Native cloud requests do not use WebKit Cookie credentials")
print("PASS iOS production cloud sources: closed workbench, native grants, multiple computers, stable port-independent cursor, per-source read, removal race and foreground boundary")
MobileCloud.offline = true
controller.foreground(); idle(0.05)
let failedCalls = MobileCloud.calls
precondition(!controller.knownConnection(cloudB), "Offline startup must not claim a cloud source is current")
for _ in 0..<4 { controller.follow() }; idle(0.05)
precondition(MobileCloud.calls == failedCalls, "A cloud source failure must not cause a hot native request loop")
MobileCloud.offline = false; controller.retryCloudSources()
spin { controller.knownConnection(cloudB) && controller.defaults.integer(forKey: "cursor:" + cloudB) == 202 && !controller.loading }
precondition(MobileCloud.calls == failedCalls + 1, "Explicit network or manual refresh must retry a failed cloud source generation")
let cloudUpdates = controller.appUpdateSnapshots, beforeUpdateNotice = notices.delivered.count
_ = control(second, "appUpdate=1")
spin { controller.appUpdateSnapshots == cloudUpdates + 1 && !controller.loading }
precondition(controller.defaults.integer(forKey: "cursor:" + cloudB) == 202 && notices.delivered.count == beforeUpdateNotice, "Cloud update metadata uses the same native grant without changing task state")
controller.background()
print("PASS iOS offline cloud startup, no failure hot loop, and explicit source recovery")

// iOS schedules these callbacks. Supply each grant explicitly and use real HTTP
// to distinguish finishing an existing read from starting another subscription.
func refreshOnce(_ expected: Bool = true, line: UInt = #line) {
    var results: [Bool] = []
    controller.runInboxRefresh { results.append($0) }
    spin(line: line) { !results.isEmpty }
    precondition(results == [expected], "Refresh completion mismatch at line \(line)")
}
let noGrantReads = control(second).count
refreshOnce(false)
precondition(control(second).count == noGrantReads, "Opted-out refresh contacted a source")
controller.defaults.set(true, forKey: "backgroundAlerts")
controller.foreground()
spin { controller.state(cloudB) == .receiving && !controller.loading }
controller.background()
let oldStreams = control(second, streams: true).count
let cloudNoticeCount = notices.delivered.count
// No scheduled refresh, no new stream. A quiet transition must keep the
// verified cloud stream capable of delivering a later request.
idle(0.15)
_ = control(second, "cursor=205")
spin { controller.defaults.integer(forKey: "cursor:" + cloudB) == 205 }
precondition(notices.delivered.count == cloudNoticeCount + 1 && notices.titles.last == "任务提醒")
let firstExpiry = UIApplication.shared
precondition(firstExpiry.granted == 1 && firstExpiry.ended == 0)
firstExpiry.expire?()
precondition(firstExpiry.ended == 1)
idle(0.1)
print("PASS iOS authenticated cloud stream handoff without background reconnect")
precondition(controller.defaults.integer(forKey: "cursor:" + cloudB) == 205 && control(second, streams: true).count == oldStreams, "Background work opened SSE or failed to update cursor")
refreshOnce()
precondition(notices.delivered.count == cloudNoticeCount + 1, "A duplicate grant replayed the cloud message")
_ = control(second, "cursor=204")
refreshOnce(false)
precondition(controller.defaults.integer(forKey: "cursor:" + cloudB) == 205, "A stale same-stream snapshot moved the checkpoint back")
_ = control(second, "cursor=206")
notices.rejectNext = true
refreshOnce(false)
precondition(controller.defaults.integer(forKey: "cursor:" + cloudB) == 205, "Notification submission failure consumed the event")
refreshOnce()
precondition(notices.delivered.count == cloudNoticeCount + 2)
_ = control(second, "cursor=207&age=3600000")
refreshOnce()
_ = control(second, "cursor=208&age=0&seen=1")
refreshOnce()
precondition(notices.delivered.count == cloudNoticeCount + 2, "Expired or read events should stay silent")
let originalSources = MobileCloud.sources
MobileCloud.sources[0]["binding"] = "different-binding"
let previousReads = control(second, "cursor=209&seen=0").count
refreshOnce()
precondition(control(second).count == previousReads, "A different cloud binding inherited the old notification scope")
MobileCloud.sources = originalSources
MobileCloud.offline = true; refreshOnce(false)
MobileCloud.offline = false
controller.foreground()
spin { controller.defaults.integer(forKey: "cursor:" + cloudB) == 209 && !controller.loading }
precondition(notices.delivered.count == cloudNoticeCount + 3, "Return did not catch up the missed notification once")
controller.background()
UIApplication.shared.expire?()
precondition(UIApplication.shared.ended == UIApplication.shared.granted)
print("PASS iOS opt-in one-shot cloud refresh, no new stream, rebind, offline failure, and foreground catch-up")

let isolated = BridgeController()
isolated.defaults.set([first], forKey: "origins")
isolated.defaults.set(true, forKey: "backgroundAlerts")
isolated.defaults.set(true, forKey: "foregroundAlerts")
MobileCloud.sources = []; replaceCookie("fixture")
_ = control(first, "cursor=300&stream=background")
isolated.foreground()
spin { isolated.defaults.integer(forKey: key) == 300 && !isolated.loading }
let directCount = notices.delivered.count
let heldReads = control(first, "hold=1&cursor=301").count
spin { control(first).count == heldReads + 1 }
let app = UIApplication.shared
let previousGrants = app.granted
isolated.background()
precondition(app.granted == previousGrants + 1 && app.ended == previousGrants)
_ = control(first, "release=1")
spin { app.ended == previousGrants + 1 && isolated.defaults.integer(forKey: key) == 301 }
precondition(notices.delivered.count == directCount + 1 && notices.titles.last == "任务提醒", "In-flight response should post only a generic background reminder")
let previousExpiry = app.expire
precondition(isolated.inboxTransfer.receipts.first == String(repeating: "c", count: 64),
             "The foreground response that lands after Home must replace invalidated receipts")
let expiredReads = control(first, "hold=1&cursor=302").count
var expired: [Bool] = []
let refreshTicket = isolated.runInboxRefresh { expired.append($0) }!
spin { control(first).count == expiredReads + 1 }
previousExpiry?()
precondition(expired.isEmpty, "Old expiration interrupted the next grant")
isolated.expireInboxRefresh(refreshTicket); isolated.expireInboxRefresh(refreshTicket)
_ = control(first, "release=1"); idle()
precondition(expired == [false] && isolated.defaults.integer(forKey: key) == 301 && notices.delivered.count == directCount + 1, "Expired work posted or consumed an event")
isolated.foreground()
spin { isolated.defaults.integer(forKey: key) == 302 }
precondition(notices.delivered.count == directCount + 2, "Missed event was not recovered")
isolated.background()
var rejected: Bool?
_ = control(first, "status=401&cursor=303")
isolated.runInboxRefresh { rejected = $0 }
spin { rejected != nil }
precondition(rejected == false && isolated.defaults.integer(forKey: key) == 302)
_ = control(first, "status=200")
isolated.foreground()
spin { isolated.defaults.integer(forKey: key) == 303 && !isolated.loading }
precondition(notices.delivered.count == directCount + 2, "Reauthentication replayed the rejected inbox")
isolated.background()
print("PASS iOS direct snapshot handoff, expiration, single completion, resume, and auth refusal")

// No read is in flight when Home is pressed. Deliver the change only after the foreground stream is gone.
let standby = BridgeController()
standby.defaults.set([first], forKey: "origins")
standby.defaults.set(true, forKey: "backgroundAlerts")
_ = control(first, "cursor=400&stream=idle&longPoll=1")
standby.foreground()
spin { standby.defaults.integer(forKey: key) == 400 && !standby.loading }
let priorGrants = app.granted, priorNotices = notices.delivered.count
let idleStreams = control(first, streams: true).count
let idleReads = control(first, "hold=1").count
standby.background()
spin { control(first).count == idleReads + 1 }
let waitQuery = control(first).last!["target"] as! String
precondition(waitQuery.hasPrefix("/api/mobile/events?after=400&wait=") && waitQuery.contains("&streamId=idle&revision=" + String(repeating: "f", count: 32)))
_ = control(first, "cursor=401&release=1")
spin { standby.defaults.integer(forKey: key) == 401 && app.ended == priorGrants + 1 }
precondition(notices.delivered.count == priorNotices + 1 && notices.titles.last == "任务提醒")
_ = control(first, "cursor=402"); idle()
precondition(control(first).count == idleReads + 1 && control(first, streams: true).count == idleStreams, "Idle handoff must not restart SSE or poll again")
standby.foreground()
spin { standby.defaults.integer(forKey: key) == 402 && !standby.loading }
precondition(notices.delivered.count == priorNotices + 2, "A missed background request must survive foreground banners being off")
_ = control(first, "cursor=403")
spin { standby.defaults.integer(forKey: key) == 403 && !standby.loading }
precondition(notices.delivered.count == priorNotices + 2, "New foreground messages must still be silent")
standby.defaults.set(true, forKey: "notificationsMuted:" + first)
_ = control(first, "cursor=404")
spin { standby.defaults.integer(forKey: key) == 404 && !standby.loading }
let mutedReads = control(first).count
standby.background(); idle()
precondition(control(first).count == mutedReads && app.granted == priorGrants + 1, "Muted source must not start a wait")
print("PASS iOS idle Home transition, single bounded request, notification after backgrounding, no background stream or repeat, muted source")

let handoff = BridgeController()
handoff.defaults.set([first], forKey: "origins")
handoff.defaults.set(true, forKey: "backgroundAlerts")
handoff.defaults.set(true, forKey: "foregroundAlerts")
_ = control(first, "cursor=500&stream=handoff&longPoll=2")
handoff.foreground()
spin { handoff.defaults.integer(forKey: key) == 500 && !handoff.loading }
let priorHandoff = notices.delivered.count
let stateReads = control(first, "hold=1&change=1").count
spin { control(first).count == stateReads + 1 }
handoff.background()
_ = control(first, "release=1")
spin { control(first).count == stateReads + 2 }
_ = control(first, "change=1")
spin { control(first).count == stateReads + 3 }
_ = control(first, "cursor=501")
spin { control(first).count == stateReads + 4 && handoff.defaults.integer(forKey: key) == 501 }
_ = control(first, "cursor=506")
spin { handoff.defaults.integer(forKey: key) == 506 }
precondition(notices.delivered.count == priorHandoff + 4)
precondition(notices.titles.suffix(4) == ["Chat 501", "Chat a", "任务提醒", "Chat c"])
precondition(notices.bodies.suffix(4) == ["本轮已结束", "有任务等待你确认", "有任务需要处理", "本轮已结束"])
precondition(notices.delivered.suffix(4).map { String($0.split(separator: ":").last!) } == ["event-501","event-503","event-504","event-506"])
app.expire?()
let expiredHandoff = control(first).count
_ = control(first, "change=1")
idle()
precondition(control(first).count == expiredHandoff && notices.delivered.count == priorHandoff + 4)
notices.rejectSequence = 508
_ = control(first, "cursor=508")
var accepted: Bool?
handoff.runInboxRefresh { accepted = $0 }
spin { accepted != nil }
precondition(accepted == false && handoff.defaults.integer(forKey: key) == 507)
accepted = nil
handoff.runInboxRefresh { accepted = $0 }
spin { accepted != nil }
precondition(accepted == true && handoff.defaults.integer(forKey: key) == 508)
precondition(notices.titles.suffix(2) == ["Chat 507", "Chat 508"] && notices.delivered.count == priorHandoff + 6)
_ = control(first, "cursor=514")
accepted = nil
handoff.runInboxRefresh { accepted = $0 }
spin { accepted != nil }
precondition(accepted == true && handoff.defaults.integer(forKey: key) == 514)
precondition(notices.delivered.count == priorHandoff + 9 && notices.bodies.suffix(3).first!.contains("3"))
precondition(!notices.bodies.suffix(9).joined().contains("Private answer"))
_ = control(first, "cursor=516")
accepted = nil
notices.onSubmit = { handoff.retireLogin(first) }
handoff.runInboxRefresh { accepted = $0 }
spin { accepted != nil }
notices.onSubmit = nil
precondition(accepted == false && handoff.defaults.integer(forKey: key) == 514 && notices.delivered.count == priorHandoff + 10,
             "An individual login retired during notification submission must stop the batch and preserve its cursor")
print("PASS iOS background handoff across in-flight and state-only changes, latest pending per chat, private previews, partial delivery retry and bounded catch-up")

let resting = BridgeController()
resting.defaults.set([first], forKey:"origins")
resting.defaults.set(true, forKey:"backgroundAlerts")
resting.defaults.set(true, forKey:"foregroundAlerts")
_ = control(first, "cursor=600&stream=handoff&longPoll=0")
resting.foreground()
spin { resting.defaults.integer(forKey:key) == 600 && !resting.loading }
notices.rejectNext = true
_ = control(first, "cursor=601")
spin { !notices.rejectNext && !resting.loading }
precondition(resting.defaults.integer(forKey:key) == 600, "A rejected foreground submission cannot consume the event")
resting.background()
precondition(resting.inboxTransfer.started == [first])
precondition(resting.inboxTransfer.receipts == [String(repeating: "a", count: 64), String(repeating: "b", count: 64)])
// A brief activation during lock must not abandon the system download
// before a replacement foreground snapshot is available.
resting.foreground()
resting.background()
precondition(resting.inboxTransfer.started == [first])
_ = control(first, "cursor=602")
let beforeWake = notices.delivered.count
var wakes = 0
resting.finishInboxTransfer(first) { wakes += 1 }
spin { wakes == 1 }
precondition(resting.defaults.integer(forKey:key) == 602 && notices.delivered.count == beforeWake + 2)
precondition(notices.titles.last == "Chat 602" && !notices.bodies.last!.contains("Private answer"))
let beforeOverlap = control(first, "cursor=603").count
notices.onSubmit = {
    notices.onSubmit = nil
    resting.finishInboxTransfer(first) { wakes += 1 }
}
resting.finishInboxTransfer(first) { wakes += 1 }
spin { wakes == 3 }
let afterOverlap = control(first)
precondition(afterOverlap.count == beforeOverlap + 2 && (afterOverlap.last?["target"] as? String)?.contains("after=603") == true)
precondition(resting.defaults.integer(forKey:key) == 603 && notices.delivered.count == beforeWake + 3,
             "A follow-up during submission must read from the committed cursor without a duplicate")
_ = control(first, "cursor=604")
resting.finishInboxTransfer(first) { wakes += 1 }
spin { wakes == 4 }
precondition(notices.titles.suffix(2) == ["Chat 603", "Chat 604"])
resting.retireLogin(first)
let afterWake = control(first).count
resting.finishInboxTransfer(first) { wakes += 1 }
precondition(wakes == 5 && resting.inboxTransfer.started.isEmpty && control(first).count == afterWake)
print("PASS iOS paired signals, overlapping submissions, failed foreground post recovery and revoked wake rejection")

let returning = BridgeController()
returning.defaults.set([first], forKey: "origins")
returning.defaults.set(true, forKey: "backgroundAlerts")
_ = control(first, "cursor=501&stream=handoff&longPoll=0")
returning.foreground()
spin { returning.defaults.integer(forKey:key) == 501 && !returning.loading }
returning.background()
let priorReturn = notices.delivered.count
_ = control(first, "cursor=506")
returning.foreground()
spin { returning.defaults.integer(forKey:key) == 506 && !returning.loading }
precondition(notices.delivered.count == priorReturn + 1 && notices.bodies.last!.contains("1")
             && notices.delivered.last!.hasSuffix("event-504"), "Return should summarize pending chats once")
returning.background()
_ = control(first, "cursor=507&stream=aged&age=0")
returning.foreground()
spin { returning.defaults.integer(forKey:key) == 507 && !returning.loading }
returning.background()
_ = control(first, "cursor=509&age=120000&seen=0")
returning.foreground()
spin { returning.defaults.integer(forKey:key) == 509 && !returning.loading }
precondition(notices.delivered.count == priorReturn + 1, "Old completions should stay in the inbox on return")
returning.background()
print("PASS iOS foreground recovery coalesces outstanding actions without replaying old completions")
