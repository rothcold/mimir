import SwiftUI

struct AgentWorkBar: View {
    let workspace: Workspace
    let palette: Palette
    @State private var expanded = false
    var body: some View {
        let work = workspace.agents.timeline.work
        if !work.isEmpty {
            let approvals = work.filter { $0.approval != nil }.count
            DisclosureGroup(isExpanded: $expanded) {
                ScrollView {
                    ForEach(work) { item in AgentWorkRow(workspace: workspace, palette: palette, item: item, live: true) }
                }.frame(maxHeight: 190)
            } label: {
                VStack(alignment: .leading) {
                    Text("\(work.count) working · \(approvals) approvals").font(.subheadline.bold())
                    Text(work.compactMap { workspace.agents.agent($0.agent)?.username }.joined(separator: ", ")).font(.caption).lineLimit(1)
                }.frame(minHeight: 44)
            }
            .padding(.horizontal, 16).background(palette.sidebar)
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
            Text("\(workspace.agents.tasks.count) unfinished tasks")
            ForEach(workspace.agents.tasks) { item in AgentWorkRow(workspace: workspace, palette: palette, item: item, live: false) }
        }
        Button("Check unfinished tasks") { Task { await workspace.checkTasks(agent: agent, chat: chat) } }
            .disabled(workspace.busy || workspace.offline)
            .task(id: agent) {
                workspace.agents.checkedTasks = nil
                await workspace.checkTasks(agent: agent, chat: chat)
            }
    }
}

private struct AgentWorkRow: View {
    let workspace: Workspace
    let palette: Palette
    let item: AgentWork
    let live: Bool
    @State private var confirming = false
    var body: some View {
        WorkspaceCard(palette: palette) {
            if let agent = workspace.agents.agent(item.agent) { AgentLabel(workspace: workspace, palette: palette, agent: agent, compact: true) }
            Text("\(item.state.rawValue.capitalized) · \(item.mode)").font(.subheadline.bold())
            if let chat = workspace.agents.chat(item.chat) { Text(workspace.agents.title(chat)).font(.caption) }
            Text("Message: \(item.round)").font(.caption.monospaced()).textSelection(.enabled)
            if let progress = item.progress { Text(progress).font(.callout) }
            if live, let approval = item.approval, workspace.historyVerified {
                Text(approval.text)
                ForEach(approval.choices, id: \.rawValue) { choice in
                    Button(choice == .deny ? "Deny" : choice == .session ? "Allow for session" : "Allow once") {
                        Task { await workspace.approveAgentWork(item, request: approval.id, choice: choice) }
                    }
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
        }.buttonStyle(ActionStyle(palette: palette)).disabled(workspace.busy || workspace.offline)
    }
}
