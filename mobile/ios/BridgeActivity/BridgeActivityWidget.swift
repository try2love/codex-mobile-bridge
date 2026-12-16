import SwiftUI
import WidgetKit
import ActivityKit

private struct TaskStatus {
    let context: ActivityViewContext<TaskActivity>
    var state: TaskActivity.ContentState { context.state }
    var title: String { context.attributes.demo ? state.text("灵动岛演示", "Live Activity preview") : state.title ?? "Codex Bridge" }
    var label: String { context.isStale ? state.text("上次状态", "Last status") + " " + state.label : state.label }
    var shortLabel: String {
        if context.isStale { return state.phase == "waiting" ? state.text("上次待回应", "Was waiting") : state.text("上次运行中", "Was running") }
        switch state.phase {
        case "running": return state.text("运行中", "Running")
        case "waiting": return state.text("待回应", "Waiting")
        case "ended": return state.text("已结束", "Ended")
        default: return state.label
        }
    }
    var color: Color {
        if context.isStale { return .secondary }
        switch state.phase {
        case "waiting", "attention": return .orange
        case "interrupted", "failed": return .red
        case "ended": return .green
        case "paused", "offline": return .secondary
        default: return .cyan
        }
    }
    var icon: some View {
        Image(systemName: context.isStale ? "clock.arrow.circlepath" : state.symbol)
            .foregroundStyle(color).accessibilityLabel(label)
    }
    @ViewBuilder var time: some View {
        if context.isStale {
            Text(state.updatedAt, style: .time).font(.caption).foregroundStyle(.secondary)
        } else if state.phase == "running", let start = state.startedAt {
            Text(start, style: .timer).monospacedDigit().lineLimit(1).multilineTextAlignment(.trailing)
                .frame(maxWidth: 92).minimumScaleFactor(0.75)
        } else if let start = state.startedAt, let end = state.finishedAt, end >= start {
            Text(Duration.seconds(end.timeIntervalSince(start)).formatted(.time(pattern: .hourMinuteSecond)))
                .monospacedDigit().lineLimit(1)
        }
    }
    var row: some View {
        HStack(spacing: 12) {
            icon.font(.title2).frame(width: 40, height: 40).background(color.opacity(0.14), in: Circle())
            VStack(alignment: .leading, spacing: 3) {
                Text(title).font(.headline).lineLimit(1).truncationMode(.tail).privacySensitive()
                Text(label).font(.subheadline).lineLimit(2).foregroundStyle(.secondary)
            }.layoutPriority(1)
            Spacer(minLength: 0)
            time
        }
    }
}

@main
struct BridgeActivityWidget: Widget {
    var body: some WidgetConfiguration {
        ActivityConfiguration(for: TaskActivity.self) { context in
            TaskStatus(context: context).row.padding(16)
                .activityBackgroundTint(Color(.secondarySystemBackground))
                .widgetURL(context.attributes.demo ? URL(string: "codexbridge://preview") : context.attributes.link)
        } dynamicIsland: { context in
            let status = TaskStatus(context: context)
            return DynamicIsland {
                DynamicIslandExpandedRegion(.bottom) { status.row.padding(.horizontal, 4) }
            } compactLeading: {
                status.icon
            } compactTrailing: {
                if !context.isStale && status.state.phase == "running" && status.state.startedAt != nil {
                    status.time.font(.caption2).frame(width: 54)
                } else {
                    Text(status.shortLabel)
                        .font(.caption2).lineLimit(1).minimumScaleFactor(0.75)
                }
            } minimal: {
                status.icon
            }
            .keylineTint(status.color)
            .widgetURL(context.attributes.demo ? URL(string: "codexbridge://preview") : context.attributes.link)
        }
    }
}
