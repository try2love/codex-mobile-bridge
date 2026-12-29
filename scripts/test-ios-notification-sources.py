#!/usr/bin/env python3
"""Exercise iOS notification source choices with queued inbox callbacks."""
from pathlib import Path
import os
import subprocess

ROOT = Path(__file__).resolve().parents[1]
WORK = Path(os.environ.get('BRIDGE_MOBILE_TEST_WORK', ROOT / '.tmp/ios-notification-source-tests'))
WORK.mkdir(parents=True, exist_ok=True)
source = (ROOT / 'mobile/ios/BridgePreview/App.swift').read_text()
methods = source[source.index('    private func cancelSync()'):source.index('    private func sync()')]
methods += source[source.index('    private var inboxDirty:'):source.index('    private func sourceSwitch(')]
methods = methods.replace('private func', 'func')
methods += source[source.index('    private func channelRecord('):source.index('    private var lastChannelProbe')]
methods += source[source.index('    private func preferenceKey('):source.index('    private func addresses(')]
channels = (ROOT / 'mobile/ios/BridgePreview/ConnectionDiscovery.swift').read_text()
selection = channels[channels.index('enum GatewayChannels {'):channels.index('    static func vault(')] + '}'
swift = r'''
import Foundation
CHANNEL_SELECTION
final class InboxTransfer {
 func cancel(_ address: String) {}
 func start(_ address: String, receipts: [String]) { preconditionFailure("No background transfer for foreground sources") }
}
final class LiveActivityController {
 static let shared = LiveActivityController()
 var deliveries: [String] = []
 func disconnect(_ origin: String) {}
 func allowTitles(_ allowed: Bool, origin: String) -> Bool { false }
 func receive(origin: String, events: [[String: Any]]) {
   if !events.isEmpty { deliveries.append(origin) }
 }
}
final class MemoryDefaults {
 var values: [String: Any] = [:]
 func dictionary(forKey key: String) -> [String: Any]? { values[key] as? [String: Any] }
 func bool(forKey key: String) -> Bool { values[key] as? Bool ?? false }
 func integer(forKey key: String) -> Int { values[key] as? Int ?? 0 }
 func string(forKey key: String) -> String? { values[key] as? String }
 func stringArray(forKey key: String) -> [String]? { values[key] as? [String] }
 func set(_ value: Any, forKey key: String) { values[key] = value }
}
final class UIApplication { enum State { case active, background }; static let shared = UIApplication(); var applicationState = State.active }
final class FakeView { var arrangedSubviews: [FakeView] = []; func removeFromSuperview() {} }
final class FakeTask { var cancelled = false; func cancel() { cancelled = true } }
enum MobileStrings { static func text(_ text: String) -> String { text } }
enum CloudDiagnostics { static func record(_ stage: String, _ state: String, started: Date? = nil) {} }
final class UNMutableNotificationContent { var title = "", body = ""; enum Sound { case `default` }; var sound: Sound?; var userInfo: [String: Any] = [:] }
struct UNNotificationRequest { let identifier: String; let content: UNMutableNotificationContent; let trigger: String? }
final class UNUserNotificationCenter { static let instance = UNUserNotificationCenter(); static func current() -> UNUserNotificationCenter { instance }; var requests: [UNNotificationRequest] = []; func add(_ request: UNNotificationRequest, withCompletionHandler completion: @escaping (Error?) -> Void) { requests.append(request); completion(nil) } }
enum NotificationSource { static func apply(_ content: UNMutableNotificationContent, provider: String?, host: String?) {} }
final class Controller {
 let defaults = MemoryDefaults()
 var origin = ""
 var registeredPush: (address: String, token: String, generation: Int)?
 func syncLiveActivity() {}
 var updateSnapshots = 0
 func receiveAppUpdate(_ snapshot: [String: Any]) { updateSnapshots += 1 }
 var saved: [String] { defaults.stringArray(forKey: "origins") ?? [] }
 func knownConnection(_ address: String) -> Bool { saved.contains(address) }
 func notificationCloud(_ address: String) -> String? { nil }
 var pollGeneration = 0, pollsStarted = 0
 var polling = Set<String>(), foregroundBaselines = Set<String>()
 var pollTasks: [String: FakeTask] = [:], computerNotifications: [String: FakeView] = [:]
 var inboxStreams: [String: FakeTask] = [:]
 var computerSnapshots: [String: [String: Any]] = [:]
 struct Pending { let address: String; let complete: (Result<[String: Any], Error>) -> Void }
 var pending: [Pending] = []
 func sync() {
   guard UIApplication.shared.applicationState == .active else { return }
   for address in saved where channelEnabled(address) && inboxStreams[address] == nil {
     inboxStreams[address] = FakeTask()
     refreshInbox(address, ticket: pollGeneration)
   }
 }
 func stopCloudInbox() {}
 func signalChange() {
   for address in inboxStreams.keys.sorted() { refreshInbox(address, ticket: pollGeneration) }
 }
 func updateComputerNotifications(_ value: [String: Any]?, address: String) { if let value { computerSnapshots[address] = value } }
 func fetch(address: String, after: Int, poll: Int, completion: @escaping (Result<[String: Any], Error>) -> Void) { pending.append(Pending(address: address, complete: completion)); pollTasks[address] = FakeTask(); pollsStarted += 1 }
 METHODS
 func finish(_ cursor: Int) {
   let callbacks = pending; pending.removeAll()
   for item in callbacks { item.complete(.success(["appUpdate": ["schema": 1, "platform": "iOS", "releases": []], "enabled": true, "streamId": "test", "cursor": cursor, "events": [["id": "event-" + String(cursor), "sequence": cursor, "title": "Synthetic", "body": "fixture"]]])) }
   // The controller advances each source only after the main-queue notification acknowledgement.
   let deadline = Date().addingTimeInterval(1)
   while !polling.isEmpty && Date() < deadline { RunLoop.current.run(until: Date().addingTimeInterval(0.001)) }
   precondition(polling.isEmpty)
 }
}
func check(_ value: Bool, _ message: String) { precondition(value, message) }
let c = Controller(), center = UNUserNotificationCenter.current()
let addresses = ["http://computer:8787", "https://computer.example", "http://computer:8788", "https://test.example"]
c.defaults.set(addresses, forKey: "origins"); c.defaults.set(true, forKey: "foregroundAlerts")
c.sync(); c.finish(200); check(center.requests.isEmpty, "Initial baseline does not replay history")
c.signalChange(); c.finish(201); check(center.requests.count == 4, "Four saved addresses default to enabled")
check(LiveActivityController.shared.deliveries.sorted() == addresses.sorted(), "Fresh events reach each activity source")
for address in addresses.dropFirst() { c.setNotificationSource(address, enabled: false) }
c.finish(202); let before = center.requests.count
c.signalChange(); c.finish(203)
check(center.requests.count == before + 1 && center.requests.last!.content.userInfo["origin"] as? String == addresses[0], "Only selected source alerts")
check(c.defaults.integer(forKey: "cursor:" + addresses[1]) == 203 && c.computerSnapshots[addresses[1]]?["cursor"] as? Int == 203, "Muted source still updates cursor and inbox")
check(c.updateSnapshots > 4, "Muted task sources still receive independent update snapshots")
let restored = Controller(); restored.defaults.values = c.defaults.values; check(!restored.notificationSourceEnabled(addresses[1]), "Stored choice restores in another controller")
c.signalChange(); let old = c.pending; c.pending.removeAll(); let tasks = Array(c.inboxStreams.values) + Array(c.pollTasks.values)
c.setNotificationSource(addresses[1], enabled: true); c.setNotificationSource(addresses[1], enabled: false); c.setNotificationSource(addresses[1], enabled: true)
check(tasks.allSatisfy { $0.cancelled }, "Changing source retires streams and pending reads")
let count = center.requests.count, activities = LiveActivityController.shared.deliveries
for pending in old { pending.complete(.success(["enabled": true, "streamId": "test", "cursor": 204, "events": [["id": "late", "sequence": 204]]])) }
check(center.requests.count == count && c.defaults.integer(forKey: "cursor:" + addresses[1]) == 203, "Late callbacks cannot deliver or commit cursor")
check(LiveActivityController.shared.deliveries == activities, "Late callbacks cannot update live activities")
c.finish(205); check(center.requests.filter { $0.content.userInfo["origin"] as? String == addresses[1] }.count == 1, "Re-enabled source baselines instead of replaying muted backlog")
c.signalChange(); c.finish(206); check(center.requests.last!.content.userInfo["origin"] as? String == addresses[1], "New events after baseline resume alerts")
let generation = c.pollGeneration; c.setNotificationSource("https://unsaved.example", enabled: false); check(c.pollGeneration == generation, "Unsaved addresses cannot alter subscriptions")
let otherPhone = Controller(); check(otherPhone.notificationSourceEnabled(addresses[1]), "Choices remain local to this phone")
UIApplication.shared.applicationState = .background; let requests = c.pollsStarted; c.signalChange(); c.sync(); check(c.pollsStarted == requests, "No accidental iOS background reads")
print("PASS iOS four-source selection, persistent choices, inbox continuity, late response rejection, baseline on re-enable and foreground-only boundary")
'''.replace('METHODS', methods).replace('CHANNEL_SELECTION', selection)
(WORK / 'main.swift').write_text(swift)
subprocess.run(['swiftc', '-module-cache-path', str(WORK / 'module-cache'),
                str(ROOT / 'mobile/tests/DirectGatewayFixture.swift'),
                str(WORK / 'main.swift'), '-o', str(WORK / 'sources')], check=True)
subprocess.run([str(WORK / 'sources')], check=True)
