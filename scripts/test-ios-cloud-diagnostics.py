#!/usr/bin/env python3
"""Compile and exercise the production iOS diagnostics collector."""
from pathlib import Path
import os
import subprocess

ROOT = Path(__file__).resolve().parents[1]
WORK = Path(os.environ.get('BRIDGE_MOBILE_TEST_WORK', ROOT / '.tmp/ios-cloud-diagnostics-tests'))


def main():
    WORK.mkdir(parents=True, exist_ok=True)
    source = (ROOT / 'mobile/ios/BridgePreview/CloudAccount.swift').read_text(encoding='utf-8')
    collector = source[source.index('enum CloudDiagnostics {'):source.index('enum MobileCloud {')]
    preamble = r'''
import Foundation
struct UIDevice { static let current = UIDevice(); let systemVersion = "18.2" }
func cloudDiagnosticsSnapshot() -> UnsafeMutablePointer<CChar>? {
    let events = (1...260).reversed().map { ["timeMs": $0, "stage": "vnt.tcp", "state": "ipv6", "elapsedMs": 7] as [String: Any] }
    return strdup(String(decoding: try! JSONSerialization.data(withJSONObject: events), as: UTF8.self))
}
func cloudFree(_ result: UnsafeMutablePointer<CChar>) { free(result) }
'''
    checks = r'''
func check(_ condition: @autoclosure () -> Bool, _ message: String) {
    if !condition() { fatalError(message) }
}
for _ in 0..<520 { CloudDiagnostics.record("network.path", "changed") }
CloudDiagnostics.record("web.auth", "success")
CloudDiagnostics.record("web.auth", "https://gateway.test/?token=private")
CloudDiagnostics.record("network.path", "token=private")
CloudDiagnostics.record("business.connect", "success")
let report = CloudDiagnostics.report()
check(report["format"] as? String == "codex-ios-cloud-diagnostics-v1", "versioned format missing")
check(report["build"] is String && report["iosVersion"] as? String == "18.2", "version metadata missing")
let events = report["events"] as! [[String: Any]]
check(events.count == 768, "ring capacity must remain bounded")
check(events.prefix(256).allSatisfy { $0["layer"] as? String == "rust" }, "missing transport events")
check(events.prefix(256).compactMap { $0["timeMs"] as? Int64 } == (1...256).map { Int64($0) }, "incorrect snapshot order or truncation")
check(events.dropFirst(256).dropLast().allSatisfy { $0["layer"] as? String == "ios" && $0["state"] as? String == "changed" }, "unapproved events entered the report")
check(events.last?["layer"] as? String == "web" && events.last?["state"] as? String == "success", "missing Web event")
check(events.allSatisfy { ($0["timeMs"] as? Int64 ?? 0) > 0 && ($0["elapsedMs"] as? Int64 ?? -1) >= 0 }, "invalid event timing")
let data = try! JSONSerialization.data(withJSONObject: report)
check(data.count <= 128 * 1024, "report exceeds upload limit")
let serialized = String(decoding: data, as: UTF8.self)
check(!serialized.contains("gateway.test") && !serialized.contains("token=private"), "private input reached the export")
print("PASS iOS diagnostics allowlist, bounded ring, ordering and private-data exclusion")
'''
    fixture = WORK / 'CloudDiagnosticsFixture.swift'
    fixture.write_text(preamble + collector + checks, encoding='utf-8')
    binary = WORK / 'ios-cloud-diagnostics-tests'
    subprocess.run(['xcrun', 'swiftc', str(fixture), '-o', str(binary)], check=True)
    subprocess.run([str(binary)], check=True)


if __name__ == '__main__':
    main()
