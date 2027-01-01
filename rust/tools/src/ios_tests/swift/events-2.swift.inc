
    func checkComputers() {}
    func stopComputerChecks() {}
    var pushSupported = false
    func optIntoPush(_ enabled: Bool, _ done: @escaping (Bool) -> Void) {
        changePush(origin, enabled: enabled, completion: done)
    }
    nonisolated func syncLiveActivity() {}
    func follow() { sync() }
    func reloadCloudSources() { cancelSync(); sync() }
    func retryCloudSources() { retryCloudNotificationSources() }
    func clearCloud(_ data: [String: Any], address: String, done: @escaping () -> Void) { clearInbox(data, address: address, done: done) }
    func info(_ message: String) { preconditionFailure(message) }
    func foreground() { UIApplication.shared.applicationState = .active; active() }
    func background() {
        let previousStops = replyReader.stops
        UIApplication.shared.applicationState = .background
        inactive()
        precondition(replyReader.stops == previousStops + 1, "Leaving the foreground must stop reply playback")
    }
    func full(_ done: @escaping (Result<[String: Any], Error>) -> Void) { fetch(done) }
    func remember() { rememberConnection() }
    func rejected(_ address: String) -> Bool { inboxRejected.contains(address) }
    func state(_ address: String) -> InboxState? { inboxStates[address] }
    func retryNotifications() { refreshNotificationSources() }
    func retireLogin(_ address: String) { retireInboxBaseline(address) }
    func markOfflineStatus(_ address: String, _ status: String) {}
    func rejectedOfflineStatus(_ auth: [String: Any]) -> String { "unknownRejected" }
    func routeNotice(_ message: String) {}
    func enrollChannels(_ auth: [String: Any], address: String, cookie: HTTPCookie, ticket: Int) { precondition(auth["mobileRoutes"] == nil, "Legacy fixture does not enroll mobile routes") }
}
