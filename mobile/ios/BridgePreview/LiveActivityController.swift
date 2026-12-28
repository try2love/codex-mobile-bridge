import Foundation
import ActivityKit
import UIKit

@available(iOS 16.2, *)
@MainActor
final class LiveActivityController {
    static let shared = LiveActivityController()
    var pushAvailable = false
    var onPushToken: ((TaskActivity, String) -> Void)?
    private var tokenTask: Task<Void, Never>?
    private var observedActivity: String?
    private var revision = 0
    private var current: Activity<TaskActivity>? { Activity<TaskActivity>.activities.first }
    private var lastAuto: [String]?
    private var titleSources = Set<String>()
    var automatic: Bool { !UserDefaults.standard.bool(forKey: "disableAutomaticActivity") }
    var showTitle: Bool { !UserDefaults.standard.bool(forKey: "hideActivityTitle") }

    // One snapshot on a live detail change. No polling and no message bodies or prompts.
    static let snapshot = #"""
    (() => {
      if (document.hidden || window.BridgeChatForeground === false || window.OfflineChatReader?.enabled ||
          window.BridgeOfflineReads?.active() || document.getElementById('app')?.hidden !== false ||
          typeof clientNavigation === 'undefined' || typeof isCodexClient !== 'function') return null;
      const codex = isCodexClient(clientNavigation.provider);
      const view = codex ? chatTimeline : desktopSessions;
      if (!view || (codex ? !visibleChat() || view.cached || !view.meta?.connected || view.meta.loadingHistory :
          !view.visibleActivity() || !view.freshDetail || view.provider !== clientNavigation.provider)) return null;
      const state = codex ? view.meta : view.state;
      if (!state || state.loadingHistory || state.connected === false) return null;
      const thread = codex ? currentId : view.sid, host = codex ? currentHost : 'desktop:' + view.provider;
      if (!thread || !host || (state.id && state.id !== thread)) return null;
      let order = -Infinity, turn = '', status = '', start, end;
      const rows = codex ? view.rows.values() : view.lastMessages || [];
      let index = 0;
      for (const item of rows) {
        const row = codex ? item.row : item;
        index++;
        if (!row?.turnId || row.turnId === 'history') continue;
        const rank = Number.isFinite(row.order) ? row.order : index;
        if (turn !== row.turnId) {
          if (rank < order) continue;
          turn = row.turnId; status = ''; start = end = undefined;
        }
        if (rank >= order && row.turnStatus) status = row.turnCompletionKnown === false && row.turnStatus !== 'inProgress' ? '' : row.turnStatus;
        order = Math.max(order, rank);
        if (row.turnStartedAt != null) start = row.turnStartedAt;
        if (row.turnCompletedAt != null) end = row.turnCompletedAt;
      }
      const phase = state.requests?.length ? 'waiting' : state.status === 'active' ? 'running' :
        status === 'failed' ? 'failed' : ['interrupted','cancelled','canceled'].includes(status) ? 'interrupted' :
        status === 'completed' ? 'ended' : 'ready';
      const active = phase === 'running' || phase === 'waiting';
      if (active && status !== 'inProgress') { turn = ''; start = end = undefined; }
      const instant = value => String(chatMessageDate(value)?.getTime() || '');
      const title = state.title || (codex ? document.getElementById('chat-title')?.textContent : '');
      return {thread, host, phase, turn: String(turn), title: String(title || '').trim().slice(0, 240),
              start: instant(start), end: active ? '' : instant(end)};
    })()
    """#
    static func script(token: String) -> String {
        """
        (() => {
          let last = '', reported = 0;
          document.addEventListener('bridge-chat-visible', () => {
            const task = \(snapshot);
            if (!task) return;
            const key = JSON.stringify(task), now = Date.now();
            if (key === last && now - reported < 30000) return;
            last = key; reported = now;
            window.webkit.messageHandlers.liveTask.postMessage({token:'\(token)', task});
          });
        })();
        """
    }

    private func replace(_ attributes: TaskActivity, state: TaskActivity.ContentState) async throws {
        guard ActivityAuthorizationInfo().areActivitiesEnabled else { throw Failure.disabled }
        revision += 1; let ticket = revision
        tokenTask?.cancel(); tokenTask = nil; observedActivity = nil
        for item in Activity<TaskActivity>.activities { await item.end(nil, dismissalPolicy: .immediate) }
        guard ticket == revision, UIApplication.shared.applicationState == .active else { return }
        var state = state
        if !titleSources.contains(attributes.origin) || !showTitle { state.title = nil }
        let push = pushAvailable && !attributes.demo && UUID(uuidString: attributes.thread) != nil &&
            UserDefaults.standard.bool(forKey: "apnsEnabled:" + attributes.origin)
        let activity = try Activity.request(attributes: attributes, content: ActivityContent(state: state, staleDate: state.staleDate), pushType: push ? .token : nil)
        if push { observeTokens(activity) }
    }
    func preview() async throws {
        let now = Date()
        try await replace(TaskActivity(origin: "", thread: "", host: "local", demo: true),
                          state: .init(phase: "running", updatedAt: now, language: UserDefaults.standard.string(forKey: "bridge-language"), startedAt: now))
        guard let item = current, item.attributes.demo else { return }
        Task {
            try? await Task.sleep(nanoseconds: 60_000_000_000)
            if self.current?.id == item.id { await item.end(nil, dismissalPolicy: .immediate) }
        }
    }
    func observe(_ task: [String: String], origin: String, manual: Bool = false) async throws {
        guard UIApplication.shared.applicationState == .active, let host = task["host"], let thread = task["thread"] else { return }
        let item = current
        let matches = item?.attributes.matches(origin: origin, thread: thread, host: host) == true
        let previous = matches ? item?.content.state : nil
        guard let state = TaskActivity.ContentState.snapshot(task, previous: previous,
            showTitle: showTitle && titleSources.contains(origin), now: Date()) else { return }
        let key = [origin, host, thread, state.turn ?? ""]
        if matches, let item, !manual {
            if state.active { lastAuto = key } else if lastAuto?.prefix(3) == key.prefix(3) { lastAuto = nil }
            await refresh(item, state: state)
            return
        }
        if !manual {
            guard state.active else {
                if lastAuto?.prefix(3) == key.prefix(3) { lastAuto = nil }
                return
            }
            guard automatic, key != lastAuto, item?.attributes.pinned != true else { return }
        }
        try await replace(TaskActivity(origin: origin, thread: thread, host: host, demo: false, pinned: manual), state: state)
        if state.active && current?.attributes.matches(origin: origin, thread: thread, host: host) == true { lastAuto = key }
    }
    private func refresh(_ item: Activity<TaskActivity>, state: TaskActivity.ContentState) async {
        let content = ActivityContent(state: state, staleDate: state.staleDate)
        if !state.active && item.attributes.pinned != true {
            await item.end(content, dismissalPolicy: .after(Date().addingTimeInterval(300)))
        } else {
            await item.update(content)
        }
    }
    func allowTitles(_ allowed: Bool, origin: String) -> Bool {
        if allowed { return titleSources.insert(origin).inserted }
        titleSources.remove(origin)
        if let item = current, item.attributes.origin == origin, item.content.state.title != nil {
            Task { if self.current?.id == item.id && !self.titleSources.contains(origin) { await self.hideTitle() } }
        }
        return false
    }
    func receive(origin: String, events: [[String: Any]]) {
        guard let item = current, item.attributes.origin == origin, !item.attributes.demo else { return }
        var state = item.content.state
        if !titleSources.contains(origin) || !showTitle { state.title = nil }
        if let event = events.last(where: {
            $0["host"] as? String == item.attributes.host && $0["threadId"] as? String == item.attributes.thread &&
            ["request", "completion", "attention"].contains($0["kind"] as? String ?? "")
        }), let next = state.applying(event, now: Date()) { state = next }
        guard state != item.content.state else { return }
        let ticket = revision
        Task {
            guard ticket == self.revision, self.current?.id == item.id, item.content.state.updatedAt <= state.updatedAt else { return }
            if !self.titleSources.contains(origin) || !self.showTitle { state.title = nil }
            await self.refresh(item, state: state)
        }
    }
    func hideTitle() async {
        guard let item = current, item.content.state.title != nil else { return }
        var state = item.content.state
        state.title = nil
        await refresh(item, state: state)
    }
    func disconnect(_ origin: String) {
        titleSources.remove(origin)
        if lastAuto?.first == origin { lastAuto = nil }
        guard let item = current, item.attributes.origin == origin else { return }
        Task { if self.current?.id == item.id { await self.stop() } }
    }
    private func observeTokens(_ activity: Activity<TaskActivity>) {
        guard pushAvailable, !activity.attributes.demo, UUID(uuidString: activity.attributes.thread) != nil,
              UserDefaults.standard.bool(forKey: "apnsEnabled:" + activity.attributes.origin) else { return }
        if let token = activity.pushToken { onPushToken?(activity.attributes, token.map { String(format: "%02x", $0) }.joined()) }
        guard observedActivity != activity.id else { return }
        tokenTask?.cancel(); observedActivity = activity.id
        tokenTask = Task { for await token in activity.pushTokenUpdates { self.onPushToken?(activity.attributes, token.map { String(format: "%02x", $0) }.joined()) } }
    }
    func recoverPushTokens() { if let activity = current { observeTokens(activity) } }
    func stopAutomatic() async {
        lastAuto = nil
        if let item = current, !item.attributes.demo, item.attributes.pinned != true { await stop() }
    }
    func stop() async {
        tokenTask?.cancel(); tokenTask = nil; observedActivity = nil
        revision += 1
        for item in Activity<TaskActivity>.activities { await item.end(nil, dismissalPolicy: .immediate) }
    }
    enum Failure: LocalizedError {
        case disabled
        var errorDescription: String? { "请在系统设置中允许 Bridge Preview 的实时活动。" }
    }
}
