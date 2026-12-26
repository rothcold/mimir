import SwiftUI

struct AgentAddressBar: View {
    let workspace: Workspace
    let palette: Palette
    let scope: Workspace.DraftScope
    @Binding var prompt: Workspace.AgentPrompt?
    @State private var cursor = 0
    private var draft: Workspace.Draft { workspace.draft(scope) }
    private var selected: [String] {
        switch draft.intent {
        case .mention(let ids): ids
        case .command(let agent, _, _): [agent]
        default: []
        }
    }
    private var isDM: Bool {
        if case .thread(let chat) = scope { return workspace.agents.chat(chat)?.dm != nil }
        return false
    }
    private var recipients: String {
        switch draft.intent {
        case .auto: return "Mention"
        case .all: return "@all"
        default: return selected.map { "@" + (workspace.agents.agent($0)?.username ?? "Unavailable") }.joined(separator: " ")
        }
    }
    private struct Option: Identifiable {
        let id: String
        let title: String
        let checked: Bool
        let choose: () -> Void
    }
    private var options: [Option] {
        switch prompt {
        case nil: return []
        case .participants:
            return workspace.agents.roster.filter { $0.routable || draft.participants?.contains($0.id) == true }.map { agent in
                Option(id: agent.id, title: "\(agent.label) · \(agent.availability)", checked: draft.participants?.contains(agent.id) == true) {
                    var ids = draft.participants ?? []
                    if ids.contains(agent.id) { ids.removeAll { $0 == agent.id } }
                    else if ids.count < 16 { ids.append(agent.id) }
                    workspace.drafts[scope, default: Workspace.Draft()].participants = ids
                }
            }
        case .mentions:
            var options: [Option] = []
            if !isDM {
                options.append(Option(id: "@all", title: "@all · All participants", checked: draft.intent == .all) {
                    choose(.all)
                })
            }
            let participants = Set(workspace.participants(scope).map(\.id))
            options += workspace.targets(scope).map { agent in
                let invitation = participants.contains(agent.id) ? "" : (isDM ? "Propose thread · " : "Invite · ")
                return Option(id: agent.id, title: "\(invitation)\(agent.label) · \(agent.availability)", checked: selected.contains(agent.id)) {
                    var ids: [String] = []
                    if case .mention(let current) = draft.intent { ids = current }
                    if ids.contains(agent.id) {
                        ids.removeAll { $0 == agent.id }
                        workspace.drafts[scope]?.invitations.remove(agent.id)
                    } else {
                        if isDM { ids = [] }
                        ids.append(agent.id)
                        if !participants.contains(agent.id) { workspace.drafts[scope, default: Workspace.Draft()].invitations.insert(agent.id) }
                    }
                    choose(ids.isEmpty ? .auto : .mention(ids))
                }
            }
            return options
        case .commands:
            return workspace.participants(scope).flatMap { agent in
                workspace.agents.commands(agent).map { name in
                    Option(id: "\(agent.id):\(agent.generation):\(name)", title: "@\(agent.username) /\(name) · \(agent.availability)", checked: false) {
                        workspace.selectCommand(name, for: agent, scope: scope)
                        workspace.message = nil
                        prompt = nil
                    }
                }
            }
        }
    }
    private func choose(_ intent: AgentIntent) {
        if draft.text.last == "@" { workspace.setText(String(draft.text.dropLast()), scope: scope) }
        workspace.drafts[scope, default: Workspace.Draft()].intent = intent
        if case .mention(let ids) = intent { workspace.drafts[scope]?.invitations.formIntersection(ids) }
        else { workspace.drafts[scope]?.invitations = [] }
        workspace.message = nil
        prompt = nil
    }
    var body: some View {
        VStack(spacing: 0) {
            HStack(spacing: 4) {
                if case .category = scope {
                    Button { prompt = prompt == .participants ? nil : .participants } label: {
                        let members = workspace.participants(scope)
                        Label(members.count == 1 ? members[0].username : "\(members.count) agents", systemImage: "person.2")
                    }
                }
                Button { prompt = prompt == .mentions ? nil : .mentions } label: {
                    Text(draft.intent == .auto ? "@ Mention" : recipients)
                }
                Spacer(minLength: 0)
                if draft.intent != .auto {
                    Button { choose(.auto) } label: { MeridianIcon(systemName: "xmark.circle") }.accessibilityLabel("Clear recipients")
                }
                if prompt != nil { Button("Done") { prompt = nil }.keyboardShortcut(.cancelAction) }
            }.font(.callout.bold()).lineLimit(2).frame(minHeight: 44).fixedSize(horizontal: false, vertical: true)
            if let prompt {
                if isDM && prompt == .mentions { Text("Mention someone else to propose a new thread. Nothing is shared until you confirm.").font(.caption).fixedSize(horizontal: false, vertical: true) }
                let rows = options
                if rows.isEmpty { Text(prompt == .commands ? "No current commands" : "No active agents").font(.caption) }
                else {
                    HStack {
                        Button("Previous") { cursor = (cursor + rows.count - 1) % rows.count }.keyboardShortcut(.upArrow, modifiers: .command)
                        Button("Next") { cursor = (cursor + 1) % rows.count }.keyboardShortcut(.downArrow, modifiers: .command)
                        Button("Choose") { rows[cursor % rows.count].choose() }.keyboardShortcut(.return, modifiers: .command)
                    }.font(.caption).frame(minHeight: 44)
                }
                ScrollViewReader { proxy in
                    ScrollView {
                        LazyVStack(spacing: 0) {
                            ForEach(Array(rows.enumerated()), id: \.element.id) { index, row in
                                Button(action: row.choose) {
                                    Label(row.title, systemImage: row.checked ? "checkmark.circle.fill" : "circle")
                                }.buttonStyle(SheetRowStyle(palette: palette)).background(index == cursor ? palette.accent : Color.clear).id(index)
                            }
                        }
                    }.frame(height: rows.isEmpty ? 0 : rows.count == 1 ? 60 : 132).onChange(of: cursor) { proxy.scrollTo(cursor) }
                }
            }
        }
        .fixedSize(horizontal: false, vertical: true)
        .onChange(of: prompt) { cursor = 0 }
        .onChange(of: draft.text) { old, text in
            if text.hasSuffix("@"), text.count == old.count + 1, text.count == 1 || text.dropLast().last?.isWhitespace == true { prompt = .mentions }
            if workspace.isSlash(text), !workspace.isSlash(old), case .auto = draft.intent { prompt = .commands }
        }
        .disabled(workspace.awaitingReceipt(scope) || workspace.busy)
    }
}
