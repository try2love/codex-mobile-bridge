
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
