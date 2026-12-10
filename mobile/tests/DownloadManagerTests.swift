import Foundation

@main enum DownloadManagerTests {
    static func wait(_ message: @autoclosure () -> String, seconds: Double = 12, until condition: () -> Bool) {
        let limit = Date().addingTimeInterval(seconds)
        while !condition(), Date() < limit { RunLoop.current.run(until: Date().addingTimeInterval(0.01)) }
        precondition(condition(), message())
    }
    static func settle(_ seconds: Double = 0.15) { RunLoop.current.run(until: Date().addingTimeInterval(seconds)) }
    static func cloudChecks(_ origin: String, scratch: URL) throws {
        let gateway = "/d/01234567-89ab-cdef-0123-456789abcdef", scope = origin + "/d/01234567-89ab-cdef-0123-456789abcdef"
        let path = "/api/desktop-sessions/claude/workspace/download"
        let document = URL(string: scope + "/?client=claude#chat")!
        precondition(DownloadManager.documentScope(document, origin: origin) == scope)
        precondition(DownloadManager.documentScope(URL(string: origin + "/#chat")!, origin: origin) == origin)
        let legacy = origin + "/d/" + String(repeating: "a", count: 32)
        precondition(DownloadManager.documentScope(URL(string: legacy + "/#chat")!, origin: legacy) == legacy)
        precondition(!DownloadManager.allows(URL(string: scope + path)!, origin: origin))
        for badDocument in ["https://other.invalid/", scope + "/html-preview-shell", scope + "/../", scope + "/%2e%2e/", scope.replacingOccurrences(of: "01234567-", with: "0123456-") + "/", legacy + "/"] {
            precondition(DownloadManager.documentScope(URL(string: badDocument)!, origin: origin) == nil, badDocument)
        }
        let other = origin + "/d/ffffffff-ffff-ffff-ffff-ffffffffffff"
        for target in [other + path, origin + path, scope + "/api/auth", scope + "/../" + path, scope + "/%2e%2e/" + path, scope.replacingOccurrences(of: "http://", with: "http://user@") + path, "https://evil.invalid" + gateway + path] {
            precondition(!DownloadManager.allows(URL(string: target)!, origin: origin, scope: scope), target)
        }
        for badScope in [other, "https://evil.invalid", scope + "/html-preview-shell"] {
            precondition(!DownloadManager.allows(URL(string: scope + path)!, origin: origin, scope: badScope))
        }
        let thread = "aaaaaaaa-bbbb-cccc-dddd-eeeeeeeeeeee"
        for route in [path, "/api/sessions/diagnostics", "/api/sessions/\(thread)/files/" + String(repeating: "a", count: 64), "/api/sessions/\(thread)/desktop-images/" + String(repeating: "a", count: 64) + "?download=1"] {
            precondition(DownloadManager.allows(URL(string: scope + route)!, origin: origin, scope: scope))
        }
        func cookie(_ name: String = "__Host-bridge_web_client", domain: String = "cloud.example", path: String = "/", secure: Bool = true, expired: Bool = false) -> HTTPCookie {
            var properties: [HTTPCookiePropertyKey: Any] = [.name: name, .value: "fixture", .domain: domain, .path: path, .expires: Date().addingTimeInterval(expired ? -60 : 3600)]
            if secure { properties[.secure] = "TRUE" }
            return HTTPCookie(properties: properties)!
        }
        let cloudOrigin = "https://cloud.example", cloudScope = cloudOrigin + gateway
        precondition(DownloadManager.cloudCookieMatches(cookie(), origin: cloudOrigin, scope: cloudScope))
        for invalid in [cookie("__Host-bridge_web_client_guest"), cookie("codex_mobile_session"), cookie(domain: "other.example"), cookie(domain: ".cloud.example"), cookie(path: gateway + "/"), cookie(secure: false), cookie(expired: true), cookie("bridge_dev_web_client", secure: false)] {
            precondition(!DownloadManager.cloudCookieMatches(invalid, origin: cloudOrigin, scope: cloudScope))
        }
        precondition(!DownloadManager.cloudCookieMatches(cookie(), origin: cloudOrigin, scope: cloudOrigin))
        precondition(!DownloadManager.cloudCookieMatches(cookie(), origin: cloudOrigin, scope: "https://other.example" + gateway))
        precondition(!DownloadManager.cloudCookieMatches(cookie(), origin: "http://cloud.example", scope: "http://cloud.example" + gateway))
        let localCookie = cookie("bridge_dev_web_client", domain: "127.0.0.1", secure: false)
        precondition(DownloadManager.cloudCookieMatches(localCookie, origin: origin, scope: scope))

        for scenario in ["pause", "revoked", "redirect", "unauthorized", "cancel-before-auth"] {
            let manager = DownloadManager(scratch: scratch)
            var snapshot = DownloadManager.Snapshot(), paused = false, credentialReads = 0, revoked = false
            var lastProgress = Date()
            manager.credentials = { owner, captured, target, done in
                precondition(owner == origin && captured == scope)
                precondition(DownloadManager.allows(target, origin: owner, scope: captured))
                credentialReads += 1
                let current = revoked ? nil : "bridge_dev_web_client=" + (credentialReads > 1 ? "renewed" : "fixture")
                if scenario == "cancel-before-auth" { DispatchQueue.main.asyncAfter(deadline: .now() + 0.2) { done(current) } }
                else { done(current) }
            }
            manager.onChange = { value in
                if value.received != snapshot.received { lastProgress = Date() }
                snapshot = value
                if ["pause", "revoked"].contains(scenario), !paused, value.phase == .downloading, value.received > 65536 { paused = true; manager.pause() }
            }
            manager.start(URL(string: scope + path + "?case=" + scenario)!, origin: origin, scope: scope)
            if scenario == "cancel-before-auth" {
                wait("cloud credentials started") { credentialReads == 1 }
                manager.cancel(origin: origin); wait("cloud owner cancelled") { snapshot.phase == .cancelled }; settle(0.3)
                precondition(snapshot.phase == .cancelled)
                continue
            }
            if ["pause", "revoked"].contains(scenario) {
                wait("cloud pause \(scenario): phase=\(snapshot.phase.rawValue), received=\(snapshot.received), credentialReads=\(credentialReads), pauseRequested=\(paused), message=\(snapshot.message)") { snapshot.phase == .paused }
                manager.cancel(origin: other); settle(); precondition(snapshot.phase == .paused)
                revoked = scenario == "revoked"
                manager.resume()
            }
            wait("cloud completion \(scenario): phase=\(snapshot.phase.rawValue), received=\(snapshot.received), credentialReads=\(credentialReads), secondsSinceProgress=\(Date().timeIntervalSince(lastProgress)), message=\(snapshot.message)") { [.failed, .complete].contains(snapshot.phase) }
            precondition(snapshot.origin == origin)
            if scenario == "pause" {
                precondition(snapshot.phase == .complete && credentialReads > 1)
                let data = try Data(contentsOf: snapshot.file!)
                precondition(data.count == 3 * 1024 * 1024 + 301)
                precondition(data.enumerated().allSatisfy { $0.element == UInt8($0.offset % 251) })
            } else { precondition(snapshot.phase == .failed) }
            manager.cancel(origin: origin); wait("cloud cleanup") { snapshot.phase == .cancelled }
        }
        print("Account-Web scope, cookies, exact bytes, resume, revocation, redirect and cancellation passed")
    }
    static func main() throws {
        let origin = CommandLine.arguments[1], scratch = URL(fileURLWithPath: CommandLine.arguments[2])
        CloudCredentialController.test()
        try cloudChecks(origin, scratch: scratch)
        let path = "/api/desktop-sessions/claude/workspace/download"
        precondition(DownloadManager.allows(URL(string: origin + path + "?path=a")!, origin: origin))
        precondition(!DownloadManager.allows(URL(string: "https://other.invalid" + path)!, origin: origin))
        precondition(!DownloadManager.allows(URL(string: origin + "/api/desktop-sessions/claude/send")!, origin: origin))
        let diagnostic = "/api/sessions/diagnostics", thread = "aaaaaaaa-bbbb-cccc-dddd-eeeeeeeeeeee"
        for imagePath in ["/api/sessions/\(thread)/uploads/\(thread)/preview", "/api/sessions/\(thread)/desktop-images/" + String(repeating: "a", count: 64), "/api/desktop-sessions/zcode/uploads/\(thread)/preview", "/api/desktop-sessions/deepseek/images/" + String(repeating: "a", count: 64)] {
            precondition(DownloadManager.allows(URL(string: origin + imagePath + "?download=1&sessionId=fixture")!, origin: origin))
            for suffix in ["", "?download=0", "?download=1&download=0", "?download=1#fragment"] {
                precondition(!DownloadManager.allows(URL(string: origin + imagePath + suffix)!, origin: origin))
            }
            precondition(!DownloadManager.allows(URL(string: "https://other.invalid" + imagePath + "?download=1")!, origin: origin))
        }
        precondition(DownloadManager.allows(URL(string: origin + diagnostic)!, origin: origin))
        precondition(DownloadManager.allows(URL(string: origin + diagnostic + "?thread=" + thread)!, origin: origin))
        for suffix in ["?thread=bad", "?thread=" + thread + "&extra=1", "?other=1", "/extra", "#fragment"] {
            precondition(!DownloadManager.allows(URL(string: origin + diagnostic + suffix)!, origin: origin))
        }
        let scopeA = origin + "/d/" + String(repeating: "a", count: 32)
        let scopeB = origin + "/d/" + String(repeating: "b", count: 32)
        precondition(DownloadManager.allows(URL(string: scopeA + diagnostic)!, origin: scopeA))
        precondition(!DownloadManager.allows(URL(string: scopeA + diagnostic)!, origin: scopeB))
        let report = DownloadManager(scratch: scratch)
        var reportState = DownloadManager.Snapshot()
        report.credentials = { _, _, _, done in done("codex_mobile_session=fixture") }
        report.onChange = { reportState = $0 }
        report.start(URL(string: origin + diagnostic)!, origin: origin)
        wait("diagnostic download did not finish") { reportState.phase == .complete }
        precondition(reportState.name == "codex-session-diagnostics.json")
        let reportData = try Data(contentsOf: reportState.file!)
        precondition(reportData == Data("{\"hosts\":[],\"phase\":\"discovery\"}".utf8))
        report.cancel(); wait("diagnostic cleanup") { reportState.phase == .cancelled }
        let partialReport = DownloadManager(scratch: scratch)
        var partialState = DownloadManager.Snapshot(), pausedReport = false
        partialReport.credentials = { _, _, _, done in done("codex_mobile_session=fixture") }
        partialReport.onChange = { value in
            partialState = value
            if !pausedReport, value.phase == .downloading, value.received > 65536 {
                pausedReport = true; partialReport.pause()
            }
        }
        partialReport.start(URL(string: origin + diagnostic + "?thread=" + thread)!, origin: origin)
        wait("diagnostic partial did not pause") { partialState.phase == .paused }
        precondition(partialState.received > 0 && !partialState.canResume, "dynamic report partial was resumable")
        partialReport.cancel(); wait("diagnostic partial cleanup") { partialState.phase == .cancelled }
        precondition(DownloadManager.filename("../folder/hello.txt") == "hello.txt")
        precondition(DownloadManager.filename("..") == "download")
        for scenario in ["pause", "changed", "changed-409", "offline-409", "etag", "ignored-range", "revoked", "cancel", "wrong-range", "redirect", "unauthorized", "oversize", "no-etag", "unknown", "unknown-range", "empty", "large"] {
            let manager = DownloadManager(scratch: scratch)
            var snapshot = DownloadManager.Snapshot(), requestedPause = false, cookie: String? = "codex_mobile_session=fixture"
            var credentialReads = 0, sawUnknownTotal = false
            let pauses = ["pause", "changed", "changed-409", "offline-409", "etag", "ignored-range", "revoked", "cancel"].contains(scenario)
            manager.credentials = { _, _, _, done in credentialReads += 1; done(cookie) }
            manager.onChange = { value in
                snapshot = value
                if value.phase == .downloading, value.total == nil { sawUnknownTotal = true }
                if pauses, !requestedPause, value.phase == .downloading, value.received > 65536 {
                    requestedPause = true; manager.pause()
                }
            }
            manager.start(URL(string: origin + path + "?case=" + scenario)!, origin: origin)
            if pauses {
                wait("did not pause " + scenario) { snapshot.phase == .paused }
                let offset = snapshot.received
                precondition(offset > 0 && offset < 3 * 1024 * 1024, "Pause must preserve a real partial file")
                settle(); precondition(snapshot.received == offset, "Paused download still grew")
                manager.markSaved(); settle(); precondition(snapshot.phase == .paused, "An incomplete transfer became saved")
                if scenario == "cancel" {
                    manager.cancel(origin: "https://another.invalid"); settle(); precondition(snapshot.phase == .paused)
                    manager.cancel(origin: origin); wait("source removal did not cancel") { snapshot.phase == .cancelled }
                    print(scenario + " passed"); continue
                }
                if scenario == "revoked" { cookie = nil } else { cookie = "codex_mobile_session=renewed" }
                manager.resume()
                wait("resume did not complete " + scenario) { [.complete, .failed].contains(snapshot.phase) }
                precondition(credentialReads >= 2, "Resume reused cached credentials")
                if scenario != "pause" {
                    precondition(snapshot.phase == .failed && snapshot.received == offset, "Bad resume appended incompatible bytes: " + scenario)
                    if ["revoked", "offline-409"].contains(scenario) { precondition(snapshot.canResume, "Recoverable failure lost the resumable partial file") }
                    else { precondition(!snapshot.canResume, "Changed file offered an unsafe continue") }
                    manager.cancel(); wait("cleanup") { snapshot.phase == .cancelled }; print(scenario + " passed"); continue
                }
            } else { wait("download did not settle \(scenario): phase=\(snapshot.phase.rawValue), received=\(snapshot.received), total=\(String(describing: snapshot.total)), credentialReads=\(credentialReads), message=\(snapshot.message)") { [.complete, .failed].contains(snapshot.phase) } }
            if ["wrong-range", "redirect", "unauthorized", "oversize", "no-etag"].contains(scenario) {
                precondition(snapshot.phase == .failed && snapshot.received == 0, "Rejected response wrote data: " + scenario)
            } else {
                precondition(snapshot.phase == .complete && snapshot.file != nil, "Expected a completed file: " + scenario)
                let data = try Data(contentsOf: snapshot.file!)
                let expected = scenario == "empty" ? 0 : scenario == "unknown" ? 30000 : scenario == "large" ? 55 * 1024 * 1024 : 3 * 1024 * 1024 + 301
                precondition(data.count == expected)
                precondition(data.enumerated().allSatisfy { $0.element == UInt8($0.offset % 251) }, "Resumed file bytes differ from source")
                if scenario == "unknown" { precondition(sawUnknownTotal && snapshot.total == nil, "Unknown total was fabricated") }
                precondition(snapshot.phase != .saved, "Network completion must not claim export")
                manager.markSaved(); wait("export result was not recorded") { snapshot.phase == .saved }
            }
            manager.cancel(); wait("cleanup") { snapshot.phase == .cancelled }
            print(scenario + " passed")
        }
        let reused = DownloadManager(scratch: scratch)
        var reusedState = DownloadManager.Snapshot(), pauseNext = false
        reused.credentials = { _, _, _, done in done("codex_mobile_session=fixture") }
        reused.onChange = { value in
            reusedState = value
            if pauseNext, value.received > 65536, value.phase == .downloading { pauseNext = false; reused.pause() }
        }
        reused.start(URL(string: origin + path + "?case=unknown")!, origin: origin)
        wait("first reused task") { reusedState.phase == .complete }
        reused.markSaved(); wait("saved before reuse") { reusedState.phase == .saved }
        pauseNext = true; reused.start(URL(string: origin + path + "?case=reuse")!, origin: origin)
        wait("second reused task") { reusedState.phase == .paused }
        precondition(reusedState.canResume, "Previous file's unsupported Range leaked into a new download")
        reused.cancel(); wait("reused cleanup") { reusedState.phase == .cancelled }
        let cancelled = DownloadManager(scratch: scratch)
        var cancelledState = DownloadManager.Snapshot()
        cancelled.onChange = { cancelledState = $0 }
        cancelled.credentials = { _, _, _, done in DispatchQueue.main.asyncAfter(deadline: .now() + 0.2) { done("codex_mobile_session=fixture") } }
        cancelled.start(URL(string: origin + path + "?case=cancel-before-auth")!, origin: origin)
        wait("cancel credential setup") { cancelledState.phase == .connecting }
        cancelled.cancel(origin: origin); wait("cancel credential callback") { cancelledState.phase == .cancelled }; settle(0.3)
        precondition(cancelledState.phase == .cancelled, "Delayed credentials resurrected a cancelled task")
        let remaining = try FileManager.default.contentsOfDirectory(atPath: scratch.path)
        precondition(remaining.isEmpty, "Cancelled/saved download files leaked")
        print("iOS download streaming, range resume, lifecycle and rejection checks passed")
    }
}
