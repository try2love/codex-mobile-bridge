
final class Controller {
    struct UpdatePreferences { var enabled = true }
    var appUpdates = UpdatePreferences()
    var cloudConnection: CloudConnection?
    var cloudNotificationConnections: [String: CloudConnection] = [:]
    var cloudOpening = false
    var cloudView: Bool { cloudConnection != nil }
    func notificationCloud(_ address: String) -> CloudConnection? { cloudNotificationConnections[address] ?? (cloudConnection?.archiveOrigin == address ? cloudConnection : nil) }
    var origin = "", generation = 0, pollGeneration = 0
    var computerSnapshots: [String: [String: Any]] = [:]
    var cloudArchives: [String: [String: String]] = [:]
    var pollTasks: [String: URLSessionDataTask] = [:]
    let downloads: DownloadManager
    let session: URLSession
    var inboxSession: URLSession { session }
    init(work: URL) {
        downloads = DownloadManager(scratch: work)
        let configuration = URLSessionConfiguration.ephemeral
        configuration.httpCookieStorage = nil; configuration.httpShouldSetCookies = false; configuration.urlCredentialStorage = nil
        session = URLSession(configuration: configuration, delegate: NoRedirect(), delegateQueue: nil)
    }
    func canFinishInbox(_ value: Int) -> Bool { value == pollGeneration }
