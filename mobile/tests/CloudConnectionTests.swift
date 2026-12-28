import Foundation

@main
struct CloudConnectionTests {
    static func check(_ result: Bool, _ message: String) { precondition(result, message) }
    @MainActor
    static func main() async throws {
        let origin = CommandLine.arguments[1], work = URL(fileURLWithPath: CommandLine.arguments[2])
        let authority = String(repeating: "a", count: 32)
        let scope = "https://" + String(repeating: "b", count: 64) + ".cloud.codexbridge.invalid"
        let value: [String: Any] = ["entry": origin + "/#cmb-cloud=" + authority, "archiveOrigin": scope, "authority": authority]
        let cloud = CloudConnection(value: value, profile: "account-a", binding: "desktop-a", name: "Fixture")!
        let controller = Controller(work: work)
        controller.cloudConnection = cloud; controller.origin = cloud.archiveOrigin
        controller.cloudArchives[scope] = ["profile": cloud.profile]
        check(cloud.headers(for: URL(string: origin + "/api/auth")!) == ["X-CMB-Cloud-View": authority], "Native grant authorizes its own API origin")
        for target in [scope + "/api/auth", "http://127.0.0.1:1/api/auth", "https://example.invalid/api/auth", origin + "/api/auth#fragment", origin + "/index.html"] {
            check(cloud.headers(for: URL(string: target)!) == nil, "Grant must not leave its exact loopback API origin")
        }
        for entry in ["https://example.invalid/#cmb-cloud=" + authority, origin + "/api/auth#cmb-cloud=" + authority, origin + "/#cmb-cloud=bad"] {
            var changed = value; changed["entry"] = entry
            check(CloudConnection(value: changed, profile: "a", binding: "b", name: "Fixture") == nil, "Only Rust loopback root entries may be opened")
        }
        var malformed = value; malformed["archiveOrigin"] = "https://arbitrary.invalid"
        check(CloudConnection(value: malformed, profile: "a", binding: "b", name: "Fixture") == nil, "Archive scope must have the verified identity format")

        let thread = "thread/%&中文"
        let initial = try cloud.target(thread: thread, host: "desktop:claude")
        let encoded = URLComponents(url: initial, resolvingAgainstBaseURL: false)!.percentEncodedFragment!
        let route = String(encoded.split(separator: "&", maxSplits: 1)[1].dropFirst(5)).removingPercentEncoding!
        let expectedRoute = URLComponents(url: try GatewayURL.chat(origin, thread: thread, host: "desktop:claude"), resolvingAgainstBaseURL: false)!.percentEncodedFragment!
        check(encoded.hasPrefix("cmb-cloud=" + authority + "&chat=") && route == expectedRoute, "Initial cloud URL preserves exact notification route and capability")
        check(try cloud.target(thread: nil, provider: "claude").query == "client=claude", "Initial provider selection avoids a second document")
        check(try cloud.target(thread: nil, provider: "untrusted").query == nil, "Unknown providers do not become query parameters")
        do { _ = try cloud.target(thread: "not-a-uuid", host: "local"); preconditionFailure("Malformed notification route accepted") } catch {}

        let response = await withCheckedContinuation { continuation in
            controller.fetchCloud(cloud, route: "/api/auth") { continuation.resume(returning: $0) }
        }
        check(try response.get()["fixture"] as? Bool == true, "Production native cloud auth uses loopback HTTP")
        for cursor in [42, 43] {
            controller.appUpdates.enabled = cursor == 42
            let events = await withCheckedContinuation { continuation in
                controller.fetchCloud(cloud, after: cursor, route: "/api/mobile/events") { continuation.resume(returning: $0) }
            }
            check(try events.get()["fixture"] as? Bool == true, "Cloud inbox polling survives disabling update reminders")
        }
        let redirected = await withCheckedContinuation { continuation in
            controller.fetchCloud(cloud, route: "/api/redirect") { continuation.resume(returning: $0) }
        }
        if case .success = redirected { preconditionFailure("Native cloud requests must not follow redirects") }
        var lateCommitted = false
        controller.fetchCloud(cloud, route: "/api/late") { _ in lateCommitted = true }
        controller.generation += 1
        try await Task.sleep(nanoseconds: 600_000_000)
        check(!lateCommitted, "A retired view cannot accept late auth or notification callbacks")

        let downloadURL = URL(string: origin + "/api/sessions/12345678-1234-1234-1234-123456789012/workspace/download?path=fixture.bin")!
        controller.downloads.authorizationHeaders = { address, scope, target, done in
            check(scope == address, "Native cloud downloads keep the listener scope")
            guard let current = controller.cloudConnection, address == current.origin else { done(nil); return }
            done(current.headers(for: target))
        }
        let download = await withCheckedContinuation { continuation in
            var finished = false
            controller.downloads.onChange = { state in
                guard !finished, state.phase == .complete || state.phase == .failed else { return }
                finished = true; continuation.resume(returning: state)
            }
            controller.downloads.start(downloadURL, origin: origin)
        }
        check(download.phase == .complete, "Production downloader streams a cloud attachment")
        check(try Data(contentsOf: download.file!).count == 251 * 9000, "All three authorized chunks are preserved")

        let archive = OfflineArchive(url: work.appendingPathComponent("cloud-fixture.sqlite"))
        let direct = try archive.bind(address: "https://direct.invalid", name: "Direct", gateway: "desktop", identity: "login")
        let first = try archive.bind(address: scope, name: "Cloud A", gateway: controller.offlineGateway("desktop", address: scope), identity: "login")
        let otherScope = "https://" + String(repeating: "c", count: 64) + ".cloud.codexbridge.invalid"
        controller.cloudArchives[otherScope] = ["profile": "account-b"]
        let second = try archive.bind(address: otherScope, name: "Cloud B", gateway: controller.offlineGateway("desktop", address: otherScope), identity: "login")
        check(Set([direct.id, first.id, second.id]).count == 3, "Direct and distinct cloud accounts never merge native archive identities")
        let session = "[\"codex\",\"local\",\"12345678-1234-1234-1234-123456789012\"]"
        _ = try archive.composer(first, action: "composerWrite", input: ["sessionId": session, "revision": 0,
            "value": ["draft": ["text": "Cloud A draft"], "outbox": [] as [Any]]])
        check(try archive.previewAccount(address: scope, gateway: first.gateway, identity: first.identity)?.id == first.id, "Valid same-account cache is readable before auth")
        check(try archive.previewAccount(address: scope, gateway: second.gateway, identity: first.identity) == nil, "Preview rejects another cloud account")
        check(try archive.previewAccount(address: scope, gateway: first.gateway, identity: "other") == nil, "Preview rejects a different identity")
        check(try archive.summary(first).channel == nil && first.gateway.hasPrefix("cloud:"), "Cloud display never includes the synthetic origin")
        check(try archive.summary(direct).channel == "direct.invalid", "Direct history shows the channel")
        let turn: [String: Any] = ["id": "retained", "questionTime": Int64(1200), "messages": [
            ["key": "answer", "version": "v1", "role": "assistant", "text": "Saved", "order": 1,
             "row": ["role": "assistant", "order": 1]]]]
        try archive.merge(first, event: ["sessionId": session, "title": "History", "turns": [turn],
                                        "clearRevision": first.clearRevision, "syncedAt": Int64(1234)], manual: false)
        let stored = try archive.summary(first).bytes
        check(stored > 0, "Archive reports saved message bytes")
        check(try archive.summary(direct).bytes == 0, "Another account does not inherit the storage total")
        try archive.status(first, "loggedOut")
        check(try archive.previewAccount(address: scope, gateway: first.gateway, identity: first.identity) == nil, "Logged-out cache does not authorize preview")
        check(try archive.account(id: direct.id)?.status == "valid" && archive.account(id: second.id)?.status == "valid", "Cloud logout does not revoke direct or other-account archives")
        let savedDraft = try archive.composer(try archive.account(id: first.id)!, action: "composerRead", input: ["sessionId": session])
        check(((savedDraft["value"] as? [String: Any])?["draft"] as? [String: Any])?["text"] as? String == "Cloud A draft", "Cloud logout preserves this account's isolated draft")
        check(try archive.unlink(address: scope, erase: false), "Unlink retains chosen local history")
        let detached = try archive.account(id: first.id)!
        let counts = try archive.summary(detached)
        check(counts.bytes == stored, "Unlink without erasure retains the storage total")
        check(counts.chats == 1 && counts.turns == 1, "Retained counts exclude the draft on the same thread")
        check(try archive.summary(detached).channel == nil && archive.sessions(detached).count == 1, "Retained account is readable without a route")
        check(try archive.account(address: scope) == nil, "Opening retained rows cannot recreate a route")
        controller.retireCloud()
        check(controller.cloudConnection == nil && controller.origin.isEmpty, "Closing a cloud view clears the native connection")
        check(MobileCloud.calls.last?["op"] as? String == "close", "Closing a view tears down Rust Noise/P2P and loopback resources")
        try await Task.sleep(nanoseconds: 50_000_000)
        check(download.file.map { !FileManager.default.fileExists(atPath: $0.path) } == true, "Cloud logout discards its native attachment staging file")
        print("PASS cloud grant boundary, late-view rejection, native transfer, account archive isolation and native close")
    }
}
