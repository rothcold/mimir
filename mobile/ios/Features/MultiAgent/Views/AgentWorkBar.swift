import SwiftUI

struct AgentWorkBar: View {
    let workspace: Workspace
    let palette: Palette
    @State private var expanded = false

    private var grouped: [(agentID: String, items: [AgentWork])] {
        var order: [String] = []
        var buckets: [String: [AgentWork]] = [:]
        for item in workspace.agents.timeline.work {
            if buckets[item.agent] == nil { order.append(item.agent) }
            buckets[item.agent, default: []].append(item)
        }
        return order.map { ($0, buckets[$0] ?? []) }
    }

    var body: some View {
        let work = workspace.agents.timeline.work
        if !work.isEmpty {
            let groups = grouped
            let approvals = work.filter { $0.approval != nil }.count
            let names = groups.compactMap { workspace.agents.agent($0.agentID)?.username }.joined(separator: ", ")
            let summary = approvals > 0
                ? "\(groups.count) working · \(approvals) \(approvals == 1 ? "approval" : "approvals")"
                : "\(groups.count) working"
            DisclosureGroup(isExpanded: $expanded) {
                ScrollView {
                    VStack(alignment: .leading, spacing: MeridianSize.space2) {
                        ForEach(groups, id: \.agentID) { group in
                            if let agent = workspace.agents.agent(group.agentID) {
                                AgentLabel(workspace: workspace, palette: palette, agent: agent, compact: true)
                            }
                            ForEach(group.items) { item in
                                AgentWorkRow(workspace: workspace, palette: palette, item: item, live: true, showAgent: false)
                            }
                        }
                    }
                    .padding(.vertical, MeridianSize.space2)
                }
                .frame(maxHeight: approvals > 0 ? 280 : 210)
            } label: {
                HStack(spacing: MeridianSize.space2) {
                    VStack(alignment: .leading, spacing: 2) {
                        Text(summary)
                            .font(.subheadline.bold())
                            .foregroundStyle(approvals > 0 ? palette.warning : palette.foreground)
                        Text(names).font(.caption).foregroundStyle(palette.mutedForeground).lineLimit(1)
                    }
                    Spacer(minLength: 0)
                    if approvals > 0 {
                        Text("\(approvals)")
                            .font(.caption2.bold())
                            .foregroundStyle(palette.warning)
                            .padding(.horizontal, 8)
                            .padding(.vertical, 3)
                            .background(palette.warningSurface, in: Capsule())
                    }
                }
                .frame(minHeight: 44)
            }
            .padding(.horizontal, MeridianSize.space4)
            .background(palette.sidebar)
            .overlay(alignment: .top) { palette.border.frame(height: 1) }
        }
    }
}

struct AgentTaskList: View {
    let workspace: Workspace
    let palette: Palette
    let agent: String
    let chat: String?
    private var scope: AgentWorkspace.TaskScope { .init(agent: agent, chat: chat) }
    var body: some View {
        InstrumentLabel(text: chat == nil ? "Unfinished work / All threads and DM" : "Unfinished work / This thread only", palette: palette)
        if workspace.agents.checkedTasks == scope {
            Text("\(workspace.agents.tasks.count) unfinished \(workspace.agents.tasks.count == 1 ? "task" : "tasks")")
                .font(.callout).foregroundStyle(palette.mutedForeground)
            ForEach(workspace.agents.tasks) { item in
                AgentWorkRow(workspace: workspace, palette: palette, item: item, live: false, showAgent: false)
            }
        }
        Button("Check unfinished tasks") { Task { await workspace.checkTasks(agent: agent, chat: chat) } }
            .disabled(workspace.busy || workspace.offline)
            .task(id: "\(agent):\(chat ?? "")") {
                workspace.agents.checkedTasks = nil
                while workspace.busy {
                    do { try await Task.sleep(for: .milliseconds(50)) } catch { return }
                }
                await workspace.checkTasks(agent: agent, chat: chat)
            }
    }
}

private struct AgentWorkRow: View {
    let workspace: Workspace
    let palette: Palette
    let item: AgentWork
    let live: Bool
    var showAgent = true
    @State private var confirming = false
    @State private var showActivity = false

    private var agent: WorkspaceAgent? { workspace.agents.agent(item.agent) }
    private var needsAttention: Bool { item.approval != nil || item.state == .unknown }
    private var sourcePreview: String {
        if let entry = workspace.agents.timeline.entries.first(where: {
            $0.round == item.round && ($0.origin == .owner || $0.origin == .handoffSummary)
        }), !entry.text.isEmpty {
            return String(entry.text.prefix(120))
        }
        return "Message \(item.round.prefix(8))"
    }

    var body: some View {
        VStack(alignment: .leading, spacing: MeridianSize.space2) {
            if showAgent, let agent { AgentLabel(workspace: workspace, palette: palette, agent: agent, compact: true) }
            Text(item.statusLabel(online: agent?.online ?? false))
                .font(.caption.weight(.semibold))
                .foregroundStyle(needsAttention ? palette.warning : palette.accentForeground)
                .padding(.horizontal, 8)
                .padding(.vertical, 3)
                .background(needsAttention ? palette.warningSurface : palette.accent, in: Capsule())
            if !live, let chat = workspace.agents.chat(item.chat) {
                Text(workspace.agents.title(chat)).font(.caption).foregroundStyle(palette.mutedForeground)
            }
            Text(sourcePreview).font(.caption).foregroundStyle(palette.mutedForeground).lineLimit(2)
            if let progress = item.progress, !progress.isEmpty { Text(progress).font(.callout) }
            if live, let approval = item.approval, workspace.historyVerified {
                let submitting = workspace.agents.pendingApprovals.contains("\(item.delivery):\(approval.id)")
                Text(approval.text).font(.callout).foregroundStyle(palette.foreground)
                ForEach(approval.choices, id: \.rawValue) { choice in
                    if choice == .deny {
                        Button("Deny", role: .destructive) {
                            Task { await workspace.approveAgentWork(item, request: approval.id, choice: choice) }
                        }
                        .disabled(submitting)
                    } else if choice == .once {
                        Button("Allow once") {
                            Task { await workspace.approveAgentWork(item, request: approval.id, choice: choice) }
                        }
                        .buttonStyle(ActionStyle(palette: palette, variant: .primary))
                        .disabled(submitting)
                    } else {
                        Button("Allow for session") {
                            Task { await workspace.approveAgentWork(item, request: approval.id, choice: choice) }
                        }
                        .disabled(submitting)
                    }
                }
            }
            if live {
                DisclosureGroup("Activity", isExpanded: $showActivity) {
                    let steps = workspace.agents.timeline.activity[item.delivery] ?? []
                    if steps.isEmpty { Text("No steps recorded yet.").font(.caption).foregroundStyle(palette.mutedForeground) }
                    ForEach(steps) { step in
                        Text(step.text).font(.caption).frame(maxWidth: .infinity, alignment: .leading)
                        WorkspaceTimestamp(seconds: step.at, palette: palette, id: "liveStep-\(step.id)")
                    }
                }.onChange(of: showActivity) {
                    if showActivity { Task { await workspace.showAgentActivity(item.delivery) } }
                }
            }
            if let title = item.resolution {
                Button(title, role: .destructive) { confirming = true }
                    .confirmationDialog(title, isPresented: $confirming, titleVisibility: .visible) {
                        Button(title, role: .destructive) { Task { await workspace.resolveAgentWork(item) } }
                    } message: {
                        Text(item.state == .queued ? "Cancel this queued delivery only. Other recipients keep their tasks." : "This does not stop remote execution. A late result belongs to the original message. Release unknown results separately.")
                    }
            }
        }
        .padding(MeridianSize.space3)
        .frame(maxWidth: .infinity, alignment: .leading)
        .background(palette.card, in: RoundedRectangle(cornerRadius: MeridianSize.radiusControl))
        .overlay {
            RoundedRectangle(cornerRadius: MeridianSize.radiusControl)
                .strokeBorder(needsAttention ? palette.warning.opacity(0.45) : palette.border, lineWidth: 1)
                .allowsHitTesting(false)
        }
        .buttonStyle(ActionStyle(palette: palette))
        .disabled(workspace.busy || workspace.offline)
    }
}
