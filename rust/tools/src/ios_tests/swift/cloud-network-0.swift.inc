
import Foundation
struct NWInterface: Equatable {
    enum Kind { case wifi, cellular, wiredEthernet, other }
    let index: Int; let name: String; let type: Kind
}
struct NWPath: Equatable {
    enum Status { case satisfied, unsatisfied }
    var status: Status = .satisfied
    var availableInterfaces: [NWInterface] = [.init(index: 1, name: "en0", type: .wifi)]
    var gateways = ["192.0.2.1"]
    var supportsIPv4 = true, supportsIPv6 = false, supportsDNS = true
    var isExpensive = false, isConstrained = false
    var metadataRevision = 0
    func usesInterfaceType(_ type: NWInterface.Kind) -> Bool { availableInterfaces.contains { $0.type == type } }
}
final class NWPathMonitor {}
final class DispatchWorkItem {
    let body: () -> Void
    private(set) var cancelled = false
    init(block: @escaping () -> Void) { body = block }
    func cancel() { cancelled = true }
    func perform() { body() } // A cancelled item already dequeued must still be fenced.
}
struct Deadline {
    static func now() -> Self { Self() }
    static func + (_ value: Self, _ seconds: Double) -> Self { value }
}
enum DispatchQueue {
    final class Queue {
        var items: [DispatchWorkItem] = []
        func asyncAfter(deadline: Deadline, execute: DispatchWorkItem) { items.append(execute) }
        func drain() { let pending = items; items = []; for item in pending where !item.cancelled { item.perform() } }
    }
    static let main = Queue()
}
enum MobileCloud { static var resets = 0; static func networkChanged() { resets += 1 } }
enum CloudDiagnostics { static func record(_ stage: String, _ state: String) {} }
final class Reader { var calls = 0; func evaluateJavaScript(_ script: String) { calls += 1 } }
final class Controller {
    var channelMonitor: NWPathMonitor? = NWPathMonitor()
    var transferPath: PATH_TYPE?
    var networkEpoch = UUID().uuidString
    var cloudNetworkRecovery: DispatchWorkItem?
    var entryRecovery: DispatchWorkItem?
    var channelTicket = 0
    let origin = "https://fixture.invalid"
    var offlineForeground = true, offlineWiFi = false, channelWiFi = false, readerSawUnavailable = false
    var readerAddress: String? = "fixture"
    var offlineReader: Reader? = Reader()
    var channelSignature = ""
    var web: Reader? = Reader()
    var cancelled = 0, subscriptions = 0, hints = 0
    var networkHint: Bool?
    func cancelSync() { cancelled += 1 }
    func retryCloudNotificationSources() { subscriptions += 1 }
    func notifyWebNetwork(_ online: Bool, repeatHint: Bool = false) {
        guard repeatHint || networkHint != online else { return }
        networkHint = online; hints += 1
    }
    func checkComputers() {}
    func recoverFailedEntry() {}
    func offlineList(_ address: String, automatic: Bool) {}
    @discardableResult func checkChannels(failure: Bool, reason: String) -> Bool { true }
    METHOD
}
