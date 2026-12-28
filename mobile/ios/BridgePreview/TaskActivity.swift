import Foundation
#if os(iOS)
import ActivityKit
#endif

@available(iOS 16.2, *)
struct TaskActivity {
    struct ContentState: Codable, Hashable {
        var phase: String
        var updatedAt: Date
        var language: String? = nil
        var startedAt: Date? = nil
        var finishedAt: Date? = nil
        var title: String? = nil
        var turn: String? = nil
        var active: Bool { phase == "running" || phase == "waiting" }
        var staleDate: Date? { active ? updatedAt.addingTimeInterval(300) : nil }

        static func date(_ value: String?, through now: Date) -> Date? {
            guard let value, let ms = Double(value), ms.isFinite, ms > 0 else { return nil }
            let date = Date(timeIntervalSince1970: ms / 1000)
            return date <= now ? date : nil
        }
        static func displayTitle(_ raw: String?) -> String? {
            guard let raw else { return nil }
            let cleaned = raw.unicodeScalars.filter { !CharacterSet.controlCharacters.contains($0) }
            let value = String(String(cleaned).prefix(120)).trimmingCharacters(in: .whitespacesAndNewlines)
            return value.isEmpty || value.utf8.count > 512 ? nil : value
        }
        // Dates come from this turn's timeline, never from opening the chat.
        static func snapshot(_ task: [String: String], previous: Self?, showTitle: Bool, now: Date) -> Self? {
            guard let phase = task["phase"], ["running", "waiting", "ready", "ended", "failed", "interrupted"].contains(phase) else { return nil }
            let turn = task["turn"].flatMap { $0.isEmpty || $0.utf8.count > 256 ? nil : $0 }
            let same = turn != nil && previous?.turn == turn
            let start = date(task["start"], through: now) ?? (same ? previous?.startedAt : nil)
            let finish = date(task["end"], through: now)
            let terminal = phase == "ready" && (previous?.active == true || (same && previous?.phase == "ended"))
            return Self(phase: terminal ? "ended" : phase, updatedAt: now,
                        language: UserDefaults.standard.string(forKey: "bridge-language"),
                        startedAt: start, finishedAt: finish.flatMap { $0 >= (start ?? .distantFuture) ? $0 : nil },
                        title: showTitle ? displayTitle(task["title"]) : nil, turn: turn)
        }
        func applying(_ event: [String: Any], now: Date) -> Self? {
            guard active, let age = event["ageMs"] as? Int, age >= 0 else { return nil }
            let observed = now.addingTimeInterval(-Double(age) / 1000)
            guard observed > updatedAt else { return nil }
            var next = self
            switch event["kind"] as? String {
            case "request": next.phase = "waiting"
            case "completion": next.phase = "ended"
            case "attention": next.phase = "attention"
            default: return nil
            }
            next.updatedAt = observed
            return next
        }
        func text(_ zh: String, _ en: String) -> String { (language ?? Locale.preferredLanguages.first ?? "zh").hasPrefix("en") ? en : zh }
        var label: String {
            switch phase {
            case "running": return text("正在执行", "Running")
            case "waiting": return text("等待回应", "Waiting for you")
            case "ended": return text("本轮已结束", "Turn ended")
            case "failed": return text("运行失败", "Failed")
            case "interrupted": return text("已中断", "Stopped")
            case "attention": return text("需要处理", "Needs attention")
            case "paused": return text("打开 App 同步", "Open app to sync")
            case "offline": return text("暂未连接", "Disconnected")
            default: return text("已连接", "Connected")
            }
        }
        var symbol: String {
            switch phase {
            case "running": return "waveform"
            case "waiting": return "hand.raised.fill"
            case "ended": return "checkmark.circle.fill"
            case "failed", "attention": return "exclamationmark.circle.fill"
            case "interrupted": return "stop.circle.fill"
            case "paused", "offline": return "arrow.clockwise"
            default: return "desktopcomputer"
            }
        }
    }
    var origin: String
    var thread: String
    var host: String
    var demo: Bool
    var pinned: Bool? = nil
    func matches(origin: String, thread: String, host: String) -> Bool {
        !demo && self.origin == origin && self.thread == thread && self.host == host
    }
    var link: URL? {
        var c = URLComponents(); c.scheme = "codexbridge"; c.host = "open"
        c.queryItems = [URLQueryItem(name: "origin", value: origin), URLQueryItem(name: "thread", value: thread), URLQueryItem(name: "host", value: host)]
        return c.url
    }
}

#if os(iOS)
@available(iOS 16.2, *)
extension TaskActivity: ActivityAttributes {}
#endif
