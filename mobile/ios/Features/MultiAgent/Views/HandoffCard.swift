import SwiftUI

struct HandoffCard: View {
    let workspace: Workspace
    let palette: Palette
    let proposal: AgentHandoff
    @State private var reviewing = false

    private var sourceAgentName: String {
        workspace.agents.agent(proposal.agent)?.displayName ?? "DM agent"
    }

    private var guestLabels: String {
        let guests = proposal.members
            .filter { $0 != proposal.agent }
            .compactMap { workspace.agents.agent($0).map { "@\($0.username)" } }
        return guests.joined(separator: ", ")
    }

    var body: some View {
        if proposal.state == .cancelled {
            EmptyView()
        } else {
            WorkspaceCard(palette: palette) {
                if let (original, draft) = workspace.agents.uncertainHandoffs[proposal.id] {
                    InstrumentLabel(text: "Thread handoff / Recovery", palette: palette, foreground: palette.warning)
                    Text("Creation receipt missing. Check this exact proposal before continuing.")
                        .font(.callout)
                    Button("Check creation status") {
                        Task { await workspace.submitHandoff(original, draft: draft, check: true) }
                    }
                    .buttonStyle(ActionStyle(palette: palette, variant: .primary))
                    .task(id: workspace.offline) {
                        guard !workspace.offline && !workspace.busy else { return }
                        await workspace.submitHandoff(original, draft: draft, check: true)
                    }
                } else {
                    switch proposal.state {
                    case .created:
                        if let id = proposal.createdChat {
                            InstrumentLabel(text: "Thread created", palette: palette)
                            Button("Open thread: \(proposal.title)") { Task { await workspace.navigate(.thread(id)) } }
                        }
                    case .pending:
                        InstrumentLabel(text: proposal.manual ? "Thread handoff / Manual" : "Thread handoff / Proposal", palette: palette)
                        Text(proposal.manual ? "Write a thread summary" : "Summary by \(sourceAgentName)")
                            .font(.headline)
                            .foregroundStyle(palette.foreground)
                        Text(proposal.manual
                             ? "\(sourceAgentName) can’t generate a summary. Write only what you want to share."
                             : "Only the confirmed summary goes to the new thread. Your DM stays private.")
                            .font(.callout).foregroundStyle(palette.mutedForeground)
                        if !proposal.title.isEmpty {
                            Text(proposal.title).font(.subheadline.weight(.semibold)).foregroundStyle(palette.foreground)
                        }
                        if !proposal.summary.isEmpty {
                            Text(proposal.summary).font(.callout).foregroundStyle(palette.body).lineLimit(3)
                        }
                        if !guestLabels.isEmpty {
                            Text("Inviting \(guestLabels) · \(sourceAgentName) stays in the thread.")
                                .font(.caption).foregroundStyle(palette.mutedForeground)
                        }
                        if proposal.isExpired {
                            MeridianAlert(text: "This proposal expired. Mention an agent again to start a new one.", tone: .warning, palette: palette)
                        }
                        Button("Review & create thread") { reviewing = true }
                            .buttonStyle(ActionStyle(palette: palette, variant: .primary))
                            .disabled(proposal.isExpired)
                    case .generating:
                        InstrumentLabel(text: "Thread handoff", palette: palette)
                        Text("Preparing a thread summary…").font(.callout)
                    case .failed, .expired, .cancelled:
                        Text("Thread proposal · \(proposal.state.rawValue)")
                            .font(.callout).foregroundStyle(palette.mutedForeground)
                    }
                    if proposal.state == .pending || proposal.state == .generating {
                        Button("Cancel proposal") { Task { await workspace.cancelHandoff(proposal) } }
                    }
                }
            }
            .buttonStyle(ActionStyle(palette: palette))
            .disabled(workspace.busy || workspace.offline)
            .sheet(isPresented: $reviewing) {
                HandoffEditorSheet(workspace: workspace, palette: palette, proposal: proposal, done: { reviewing = false })
            }
        }
    }
}

private struct HandoffEditorSheet: View {
    let workspace: Workspace
    let palette: Palette
    let proposal: AgentHandoff
    let done: () -> Void
    @State private var title = ""
    @State private var summary = ""
    @State private var category = ""
    @State private var newCategory = false
    @State private var name = ""
    @State private var members: [String] = []
    @State private var initialized = false

    private var categories: [DirectoryCategory] { workspace.directory?.categories.filter { !$0.archived } ?? [] }
    private var archivedCategorySelected: Bool {
        guard !newCategory, !category.isEmpty else { return false }
        return workspace.directory?.categories.first(where: { $0.id == category })?.archived == true
    }
    private var trimmedTitle: String { title.trimmingCharacters(in: .whitespacesAndNewlines) }
    private var trimmedSummary: String { summary.trimmingCharacters(in: .whitespacesAndNewlines) }
    private var trimmedName: String { name.trimmingCharacters(in: .whitespacesAndNewlines) }
    private var tooLong: Bool {
        trimmedTitle.count > 80 || trimmedSummary.count > 8_000 || (newCategory && trimmedName.count > 80)
    }
    private var valid: Bool {
        !proposal.isExpired && !tooLong &&
        !trimmedTitle.isEmpty && !trimmedSummary.isEmpty &&
        members.contains(proposal.agent) && members.count > 1 && members.count <= 16 &&
        workspace.agents.active(members).count == members.count &&
        (newCategory ? !trimmedName.isEmpty : categories.contains { $0.id == category })
    }
    private var sourceAgentName: String {
        workspace.agents.agent(proposal.agent)?.displayName ?? "DM agent"
    }

    var body: some View {
        WorkspaceSheet(title: proposal.manual ? "Write a thread summary" : "Summary by \(sourceAgentName)",
                       section: "Direct message / Handoff", palette: palette, done: done) {
            if let message = workspace.message { MeridianAlert(text: message, tone: .error, palette: palette) }
            Text(proposal.manual
                 ? "\(sourceAgentName) can’t generate a summary. Write only what you want to share."
                 : "Only the confirmed summary goes to the new thread. Your DM stays private.")
                .font(.callout).foregroundStyle(palette.mutedForeground)
            if proposal.isExpired {
                MeridianAlert(text: "This proposal expired. Mention an agent again to start a new one.", tone: .warning, palette: palette)
            }
            if archivedCategorySelected {
                MeridianAlert(text: "The suggested category is archived. Choose an active category or create a new one.", tone: .warning, palette: palette)
            }
            TextField("Thread title", text: $title).modifier(InputStyle(palette: palette, focused: false))
            TextField("Summary", text: $summary, axis: .vertical).lineLimit(3...9).modifier(InputStyle(palette: palette, focused: false))
            MeridianSwitch(title: "New category", isOn: $newCategory, palette: palette)
            if newCategory {
                TextField("Category name", text: $name).modifier(InputStyle(palette: palette, focused: false))
                Text("Created with this thread, not before.").font(.caption).foregroundStyle(palette.mutedForeground)
            } else if categories.isEmpty {
                Text("Choose New category to continue.").font(.callout).foregroundStyle(palette.mutedForeground)
            } else {
                Picker("Category", selection: $category) {
                    Text("Choose category").tag("")
                    ForEach(categories) { Text($0.name).tag($0.id) }
                }
            }
            Text("\(workspace.agents.agent(proposal.agent)?.label ?? "DM agent") stays in the thread. Only invited agents answer first.")
                .font(.callout).foregroundStyle(palette.mutedForeground)
            ForEach(workspace.agents.roster.filter { ($0.routable || members.contains($0.id)) && $0.id != proposal.agent }) { agent in
                Toggle(isOn: Binding(get: { members.contains(agent.id) }, set: { on in
                    members.removeAll { $0 == agent.id }
                    if on && members.count < 16 { members.append(agent.id) }
                })) {
                    VStack(alignment: .leading, spacing: 2) {
                        Text(agent.label).font(.subheadline.weight(.medium))
                        AgentStatusBadges(agent: agent, palette: palette)
                    }
                }
            }
            if tooLong {
                Text("Title and category names are limited to 80 characters; summaries to 8,000 characters.")
                    .font(.caption).foregroundStyle(palette.destructive)
            } else if !valid && !proposal.isExpired {
                Text("Title, category and summary are required.")
                    .font(.caption).foregroundStyle(palette.mutedForeground)
            }
            Button("Create thread") {
                let choice = newCategory ? HandoffCategory(kind: .new, name: trimmedName) : HandoffCategory(kind: .existing, id: category)
                let draft = HandoffDraft(title: trimmedTitle, summary: trimmedSummary, category: choice, members: members)
                done()
                Task { await workspace.submitHandoff(proposal, draft: draft) }
            }
            .buttonStyle(ActionStyle(palette: palette, variant: .primary))
            .disabled(!valid || workspace.busy || workspace.offline)
            Button("Cancel") { done() }
        }
        .buttonStyle(ActionStyle(palette: palette))
        .onAppear {
            guard !initialized else { return }
            initialized = true
            if let (_, saved) = workspace.agents.uncertainHandoffs[proposal.id] {
                title = saved.title
                summary = saved.summary
                category = saved.category.id ?? ""
                newCategory = saved.category.kind == .new
                name = saved.category.name ?? ""
                members = [proposal.agent] + saved.members.filter { $0 != proposal.agent }
            } else {
                title = proposal.title
                summary = proposal.summary
                category = proposal.category?.id ?? ""
                newCategory = proposal.category?.kind == .new
                name = proposal.category?.name ?? ""
                members = [proposal.agent] + proposal.members.filter { $0 != proposal.agent }
            }
        }
    }
}
