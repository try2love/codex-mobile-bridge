import Foundation
for (provider, host, expected) in [("codex", "local", "Codex"), ("claude", "desktop:claude", "Claude"), ("deepseek", "desktop:deepseek", "DeepSeek Harness"), ("zcode", "desktop:zcode", "ZCode"), ("antigravity", "desktop:antigravity", "Antigravity"), ("unknown", "desktop:antigravity", "Antigravity"), ("unknown", "desktop:zcode", "ZCode"), ("unknown", "desktop:claude", "Claude"), ("unknown", "desktop:claude:" + String(repeating: "a", count: 32), "Claude"), ("unknown", "desktop:deepseek:" + String(repeating: "b", count: 32), "DeepSeek Harness")] {
    let content = UNMutableNotificationContent()
    NotificationSource.apply(content, provider: provider, host: host)
    precondition(content.subtitle == expected)
    precondition(content.attachments.count == 1, "Missing bundled source artwork")
    precondition(FileManager.default.isReadableFile(atPath: content.attachments[0].url.path), "Attachment was deleted before notification scheduling")
}
print("iOS source attachment file lifetime passed (OS notification types substituted)")
