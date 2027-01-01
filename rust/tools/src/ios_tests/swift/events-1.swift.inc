
var routeDiscovery: ConnectionDiscovery?
var routeAttempted = false

@MainActor final class BridgeController: NSObject {
    var cloudConnection: CloudConnection?
    var cloudNetworkRecovery: DispatchWorkItem?
    var entryRecovery: DispatchWorkItem?
    var retryEntryWhenActive = false
    func recoverFailedEntry() { retryEntryWhenActive = false }
    var cloudView: Bool { cloudConnection != nil }
    var cloudLastDirectory: [String: Any]?
    var cloudArchives: [String: [String: String]] { defaults.dictionary(forKey: "cloud-archives-v1") as? [String: [String: String]] ?? [:] }
    func renderCloud(_ data: [String: Any]) {}
    var pendingEntry: (address: String, url: URL, interrupted: Bool)?
    var web: FixtureWeb?
    var directBase: String?
    var directPushDocument: Int?
    var offlineDocument = 0
    var documentAddress: String { directBase ?? cloudConnection?.archiveOrigin ?? origin }
    var testedPushAddress: String? { pushAddress }
    var pageReady = false
    var connectionError: String?
    var recentAuthenticated = false
    func rememberRecentConnection() {}
    func openComputer(_ address: String, _ url: URL, userInitiated: Bool = true) { pendingEntry = nil }
    func rollbackPeer() {}

    var channelMonitor: ConnectionDiscovery?
    var channelCatalogTimer: Timer?
    var lastChannelProbe: (key: String, time: TimeInterval)?
    var channelSignature = "", channelTicket = 0
    func watchChannels() {}
    func cancelChannelJobs() {}
    var origin = ""
    var computerNotifications: [String: UILabel] = [:]
    var computerSnapshots: [String: [String: Any]] = [:]
    var generation = 0
    var bindingRevision = 0
    var arrivingVia: String?
    let uu = UURemote()
    var uuAvailability = ""
    let defaults = MemoryDefaults()
    let appUpdates = (enabled: true, placeholder: false)
    var appUpdateSnapshots = 0
    func receiveAppUpdate(_ snapshot: [String: Any]) { appUpdateSnapshots += 1 }
    func showPendingAppUpdate() {}
    var foregroundBaselines = Set<String>()
    var loading: Bool { !polling.isEmpty }
    var polling = Set<String>()
    var inboxStreams: [String: Task<Void, Never>] = [:]

    let downloads = Downloads()
    let replyReader = FixtureReplyReader()
    var offlineWiFi = false
    func resumeOfflineReader() {}
    func pushOfflineState(foreground: Bool? = nil) {}
