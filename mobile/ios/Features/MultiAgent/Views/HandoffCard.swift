import SwiftUI

struct HandoffCard: View {
    let workspace: Workspace
    let palette: Palette
    let proposal: AgentHandoff
    @State private var title = ""
    @State private var summary = ""
    @State private var category = ""
    @State private var newCategory = false
    @State private var name = ""
    @State private var members: [String] = []
    @State private var initialized = false
    private var categories: [DirectoryCategory] { workspace.directory?.categories.filter { !$0.archived } ?? [] }
    private var valid: Bool {
        !title.trimmingCharacters(in: .whitespacesAndNewlines).isEmpty && !summary.trimmingCharacters(in: .whitespacesAndNewlines).isEmpty &&
        members.contains(proposal.agent) && members.count > 1 && workspace.agents.active(members).count == members.count &&
        (newCategory ? !name.trimmingCharacters(in: .whitespacesAndNewlines).isEmpty : categories.contains { $0.id == category })
    }
    var body: some View {
        WorkspaceCard(palette: palette) {
            if let (original, draft) = workspace.agents.uncertainHandoffs[proposal.id] {
                Text("Creation receipt missing. Check this exact proposal before continuing.")
                Button("Check creation status") { Task { await workspace.submitHandoff(original, draft: draft, check: true) } }
            } else {
                switch proposal.state {
                case .created:
                    if let id = proposal.createdChat {
                        Button("Open thread: \(proposal.title)") { Task { await workspace.navigate(.thread(id)) } }
                    }
                case .pending: form
                case .generating: Text("Preparing a thread summary…")
                case .failed, .expired, .cancelled: Text("Thread proposal · \(proposal.state.rawValue)").font(.callout)
                }
                if proposal.state == .pending || proposal.state == .generating {
                    Button("Cancel proposal") { Task { await workspace.cancelHandoff(proposal) } }
                }
            }
        }
        .buttonStyle(ActionStyle(palette: palette))
        .disabled(workspace.busy || workspace.offline)
        .onAppear {
            guard !initialized else { return }
            initialized = true
            title = proposal.title
            summary = proposal.summary
            category = proposal.category?.id ?? ""
            newCategory = proposal.category?.kind == .new
            name = proposal.category?.name ?? ""
            members = [proposal.agent] + proposal.members.filter { $0 != proposal.agent }
        }
    }
    @ViewBuilder private var form: some View {
        Text(proposal.manual ? "Write a thread summary" : "Review thread proposal").font(.headline)
        Text("Only the confirmed summary goes to the new thread. Your DM stays private.").font(.callout)
        TextField("Thread title", text: $title).modifier(InputStyle(palette: palette, focused: false))
        TextField("Summary", text: $summary, axis: .vertical).lineLimit(3...9).modifier(InputStyle(palette: palette, focused: false))
        Toggle("New category", isOn: $newCategory)
        if newCategory { TextField("Category name", text: $name).modifier(InputStyle(palette: palette, focused: false)) }
        else if categories.isEmpty { Text("Choose New category to continue.") }
        else {
            Picker("Category", selection: $category) {
                Text("Choose category").tag("")
                ForEach(categories) { Text($0.name).tag($0.id) }
            }
        }
        Text("\(workspace.agents.agent(proposal.agent)?.label ?? "DM agent") stays in the thread. Only invited agents answer first.").font(.callout)
        ForEach(workspace.agents.roster.filter { ($0.routable || members.contains($0.id)) && $0.id != proposal.agent }) { agent in
            Toggle("\(agent.label) · \(agent.availability)", isOn: Binding(get: { members.contains(agent.id) }, set: { on in
                members.removeAll { $0 == agent.id }
                if on && members.count < 16 { members.append(agent.id) }
            }))
        }
        Button("Create thread") {
            let choice = newCategory ? HandoffCategory(kind: .new, name: name) : HandoffCategory(kind: .existing, id: category)
            let draft = HandoffDraft(title: title, summary: summary, category: choice, members: members)
            Task { await workspace.submitHandoff(proposal, draft: draft) }
        }.buttonStyle(ActionStyle(palette: palette, variant: .primary)).disabled(!valid)
    }
}
