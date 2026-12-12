import Foundation
@main struct MobileReleaseTests {
 static func main() throws {
  func check(_ value: Bool) { precondition(value) }
  func row(_ version: String, draft: Bool = false, prerelease: Bool = true, trusted: Bool = true, asset: Bool = true) -> [String: Any] {
   let name = "Codex-Mobile-Bridge-\(version)-iOS-source.zip"
   return ["tag_name":"v"+version,"draft":draft,"prerelease":prerelease,"assets": asset ? [["name":name,"browser_download_url":trusted ? MobileRelease.repository+"/releases/download/v"+version+"/"+name : "https://evil.example/source.zip"]] : []]
  }
  func select(_ rows: [[String: Any]], _ current: String = "2.0.0-preview.1") throws -> String? {
   try MobileRelease.select(JSONSerialization.data(withJSONObject: rows),current:current)?.version
  }
  let rows = [row("2.0.0-preview.2"),row("2.0.0-preview.10"),row("3.0.0",draft:true)]
  check(try select(rows) == "2.0.0-preview.10")
  check(try select(rows,"1.4.0") == nil)
  for r in [row("2.0.0-preview.2",prerelease:false),row("2.0.0",trusted:false),row("2.0.0",asset:false),row("2.0.0-preview.02")] { check(try select([r],"1.4.0") == nil) }
  check(try select([row("2.0.0",prerelease:false)]) == "2.0.0")
  check(try select([row("2.0.0-preview.1")]) == nil)
  precondition(!MobileRelease.newer("2.0.0-preview.999999999999999999999999",than:"2.0.0"))
  precondition(MobileRelease.channel("2.0.0-preview.1") == "preview")
  precondition(MobileRelease.channel("2.0.0") == "stable")
  let suite = "bridge-release-tests-" + UUID().uuidString, defaults = UserDefaults(suiteName: suite)!
  defer { defaults.removePersistentDomain(forName: suite) }
  let notices = MobileUpdateNotice(defaults: defaults, current: "2.0.0-preview.1")
  func snapshot(_ version: String, cloud: Bool = false) -> [String: Any] {
   let release: [String: Any] = ["version": version, "notes": "Update", "size": 1234, "sha256": String(repeating: "a", count: 64), "prerelease": version.contains("-")]
   return cloud ? ["schema": 1, "releases": [], "platforms": ["iOS": [release]]] : ["schema": 1, "platform": "iOS", "releases": [release]]
  }
  notices.receive(snapshot("2.0.0-preview.2"))
  check(notices.pending()?.version == "2.0.0-preview.2")
  notices.shown(notices.pending()!)
  notices.receive(snapshot("2.0.0-preview.2", cloud: true)); check(notices.pending() == nil)
  notices.receive(snapshot("2.0.0-preview.3", cloud: true)); check(notices.pending()?.version == "2.0.0-preview.3")
  notices.skip(notices.pending()!); check(notices.pending() == nil)
  check(MobileUpdateNotice(defaults: defaults, current: "2.0.0-preview.1").pending() == nil)
  notices.receive(snapshot("2.0.0-preview.2")); check(notices.latest()?.version == "2.0.0-preview.3")
  var wrong = snapshot("2.0.0-preview.4"); wrong["platform"] = "Android"
  notices.receive(wrong); check(notices.latest()?.version == "2.0.0-preview.3")
  check(MobileRelease.announcement(snapshot("2.1.0-preview.1"), current: "2.0.0") == nil)
  notices.enabled = false; notices.receive(snapshot("2.0.0-preview.4")); check(notices.pending() == nil)
  check(notices.latest()?.version == "2.0.0-preview.3")
  var manual = row("2.0.0-preview.4"); manual["body"] = "Saved release notes"
  let checked = try MobileRelease.select(JSONSerialization.data(withJSONObject: [manual]), current: "2.0.0-preview.1")!
  notices.remember(checked)
  check(notices.pending() == nil)
  let reopened = MobileUpdateNotice(defaults: defaults, current: "2.0.0-preview.1")
  check(!reopened.enabled && reopened.latest()?.notes == "Saved release notes")
  reopened.remember(MobileRelease(version: checked.version, notes: ""))
  reopened.remember(MobileRelease(version: "2.0.0-preview.2", notes: "Stale response"))
  check(reopened.latest()?.notes == "Saved release notes")
  notices.enabled = true; notices.receive(snapshot("2.0.0-preview.4")); check(notices.pending()?.version == "2.0.0-preview.4")
  notices.skip(checked); check(reopened.pending() == nil && reopened.latest()?.version == checked.version)
  check(MobileUpdateNotice(defaults: defaults, current: "2.0.0-preview.4").latest() == nil)
  print("Swift: mobile release channel, version and asset checks passed")
 }
}
