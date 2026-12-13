#!/usr/bin/env python3
"""Run the production iOS network callback with deterministic path updates."""
from pathlib import Path
import argparse
import os
import subprocess

ROOT = Path(__file__).resolve().parents[1]
WORK = Path(os.environ.get('BRIDGE_MOBILE_TEST_WORK', ROOT / '.tmp/ios-cloud-network-tests'))


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument('--baseline-ref', help='Run the same checks on an older tracked callback')
    parser.add_argument('--generate-only', action='store_true')
    args = parser.parse_args()
    WORK.mkdir(parents=True, exist_ok=True)
    source = (ROOT / 'mobile/ios/BridgePreview/App.swift').read_text(encoding='utf-8')
    account = (ROOT / 'mobile/ios/BridgePreview/CloudAccount.swift').read_text(encoding='utf-8')
    policy = account[account.index('struct CloudNetworkPath:'):account.index('// The stable archive identity')]
    method = source[source.index('    private func receiveNetworkPath('):]
    method = method[:method.index('\n    private ', 10)].replace('private func', 'func', 1)
    path_type = 'CloudNetworkPath'
    if args.baseline_ref:
        old = subprocess.check_output(['git', 'show', args.baseline_ref + ':mobile/ios/BridgePreview/App.swift'], cwd=ROOT).decode('utf-8')
        body = old.split('monitor.pathUpdateHandler = { [weak self, weak monitor] path in\n', 1)[1].split('\n        }\n        monitor.start', 1)[0]
        body = body.replace('guard let self, self.channelMonitor === monitor else { return }', 'guard self.channelMonitor === monitor else { return }')
        method = 'func receiveNetworkPath(_ path: NWPath, monitor: NWPathMonitor, first: Bool) {\n' + body + '\n}'
        path_type = 'NWPath'
    preamble = r'''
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
    @discardableResult func checkChannels(failure: Bool, reason: String) -> Bool { true }
    METHOD
}
'''
    cases = r'''
func check(_ condition: Bool, _ reason: String) { precondition(condition, reason) }
let controller = Controller(), monitor = controller.channelMonitor!
var wifi = NWPath()
controller.receiveNetworkPath(wifi, monitor: monitor, first: true)
let initialEpoch = controller.networkEpoch
check(controller.subscriptions == 1 && controller.cancelled == 0, "First callback initializes subscriptions once")
// Whole NWPath values differ while the usable network remains identical.
for revision in 1...30 {
    wifi.metadataRevision = revision
    controller.receiveNetworkPath(wifi, monitor: monitor, first: false)
    DispatchQueue.main.drain()
}
check(MobileCloud.resets == 0 && controller.cancelled == 0, "Equivalent path updates must not tear down healthy cloud sockets")
check(controller.subscriptions == 1 && controller.hints == 1, "Equivalent updates must not restart directories or force page retries")
check(controller.networkEpoch == initialEpoch, "Metadata-only callbacks preserve transfer epoch")
wifi.isExpensive = true; wifi.isConstrained = true
controller.receiveNetworkPath(wifi, monitor: monitor, first: false)
DispatchQueue.main.drain()
check(!controller.offlineWiFi && controller.hints == 2 && MobileCloud.resets == 0, "Cost changes update prefetch without resetting transport")
var cellular = wifi
cellular.availableInterfaces = [.init(index: 2, name: "pdp_ip0", type: .cellular)]
cellular.gateways = ["198.51.100.1"]
controller.receiveNetworkPath(cellular, monitor: monitor, first: false)
let retired = controller.cloudNetworkRecovery!
wifi.isExpensive = false; wifi.isConstrained = false
controller.receiveNetworkPath(wifi, monitor: monitor, first: false)
retired.perform()
check(MobileCloud.resets == 0, "A superseded recovery cannot reset the newer network")
DispatchQueue.main.drain()
check(MobileCloud.resets == 1 && controller.subscriptions == 2, "Rapid Wi-Fi/cellular transitions recover only the latest path")
controller.receiveNetworkPath(cellular, monitor: monitor, first: false)
DispatchQueue.main.drain()
check(MobileCloud.resets == 2, "A stable cellular handover rebuilds transport")
cellular.status = .unsatisfied
controller.receiveNetworkPath(cellular, monitor: monitor, first: false)
DispatchQueue.main.drain()
check(controller.networkHint == false && MobileCloud.resets == 2, "Unavailable networks do not start a handshake")
cellular.status = .satisfied
controller.receiveNetworkPath(cellular, monitor: monitor, first: false)
DispatchQueue.main.drain()
check(MobileCloud.resets == 3 && controller.offlineReader!.calls == 1, "Reachability restoration recovers sockets and the cached reader")
cellular.gateways = ["198.51.100.2"]
controller.receiveNetworkPath(cellular, monitor: monitor, first: false)
DispatchQueue.main.drain()
check(MobileCloud.resets == 4, "A changed gateway on the same interface is a real handover")
cellular.supportsIPv6 = true
controller.receiveNetworkPath(cellular, monitor: monitor, first: false)
DispatchQueue.main.drain()
check(MobileCloud.resets == 5, "Changed IP capabilities refresh transport")
cellular.supportsDNS = false
controller.receiveNetworkPath(cellular, monitor: monitor, first: false)
controller.offlineForeground = false
DispatchQueue.main.drain()
check(MobileCloud.resets == 5, "Background transition fences pending recovery")
controller.offlineForeground = true
let replacement = NWPathMonitor(); controller.channelMonitor = replacement
let cancellations = controller.cancelled
controller.receiveNetworkPath(wifi, monitor: monitor, first: false)
check(controller.cancelled == cancellations, "Retired monitor cannot change current network")
controller.receiveNetworkPath(cellular, monitor: replacement, first: true)
DispatchQueue.main.drain()
check(MobileCloud.resets == 5, "Resuming on the same network does not reset a live business socket")
print("PASS iOS cloud repeated paths, cost policy, handover, recovery coalescing and stale/background fencing")
'''
    fixture = WORK / ('Baseline.swift' if args.baseline_ref else 'CloudNetworkFixture.swift')
    fixture.write_text(preamble.replace('PATH_TYPE', path_type).replace('    METHOD', method) + policy + cases, encoding='utf-8')
    if args.generate_only:
        print(fixture)
        return
    # The fixture controls system callbacks; separately compile the real NWPath adapter.
    adapter = WORK / 'NetworkAdapter.swift'
    adapter.write_text('import Network\n' + policy, encoding='utf-8')
    subprocess.run(['xcrun', 'swiftc', '-typecheck', str(adapter)], check=True)
    binary = WORK / ('baseline' if args.baseline_ref else 'cloud-network-tests')
    subprocess.run(['xcrun', 'swiftc', str(fixture), '-o', str(binary)], check=True)
    subprocess.run([str(binary)], check=True)


if __name__ == '__main__':
    main()
