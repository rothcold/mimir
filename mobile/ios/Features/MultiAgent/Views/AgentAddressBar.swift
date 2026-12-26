import SwiftUI

private func trailingMention(in text: String) -> (range: Range<String.Index>, query: String)? {
    guard let at = text.lastIndex(of: "@") else { return nil }
    if at > text.startIndex, let before = text.index(at, offsetBy: -1, limitedBy: text.startIndex),
       !text[before].isWhitespace { return nil }
    let after = text.index(after: at)
    let query = String(text[after...])
    guard query.unicodeScalars.allSatisfy({ CharacterSet.alphanumerics.contains($0) || $0 == "." || $0 == "_" || $0 == "-" }) else { return nil }
    return (at..<text.endIndex, query)
}

private func leadingSlashQuery(in text: String) -> String? {
    let trimmed = text.trimmingCharacters(in: .whitespacesAndNewlines)
    guard trimmed.hasPrefix("/") else { return nil }
    return String(trimmed.dropFirst().prefix(while: { !$0.isWhitespace }))
}

private func agentMatches(_ agent: WorkspaceAgent, query: String) -> Bool {
    let term = query.trimmingCharacters(in: .whitespacesAndNewlines).lowercased()
    guard !term.isEmpty else { return true }
    return agent.username.lowercased().contains(term) || agent.displayName.lowercased().contains(term)
}

struct AgentCandidateOverlay: View {
    let workspace: Workspace
    let palette: Palette
    let scope: Workspace.DraftScope
    @Binding var prompt: Workspace.AgentPrompt?
    @State private var cursor = 0
    @State private var participantSearch = ""

    private var draft: Workspace.Draft { workspace.draft(scope) }
    private var isDM: Bool { workspace.isDMScope(scope) }
    private var participants: [WorkspaceAgent] { workspace.participants(scope) }
    private var selected: [String] {
        switch draft.intent {
        case .mention(let ids): ids
        case .command(let agent, _, _): [agent]
        default: []
        }
    }

    private struct Option: Identifiable {
        let id: String
        let section: String
        let title: String
        let detail: String?
        let agent: WorkspaceAgent?
        let checked: Bool
        let choose: () -> Void
    }

    private func choose(_ intent: AgentIntent) {
        if let match = trailingMention(in: draft.text) {
            var updated = draft.text
            updated.removeSubrange(match.range)
            workspace.setText(updated, scope: scope)
        }
        workspace.drafts[scope, default: Workspace.Draft()].intent = intent
        if case .mention(let ids) = intent { workspace.drafts[scope]?.invitations.formIntersection(ids) }
        else { workspace.drafts[scope]?.invitations = [] }
        workspace.message = nil
        prompt = nil
    }

    private var options: [Option] {
        switch prompt {
        case nil: return []
        case .participants:
            let term = participantSearch.trimmingCharacters(in: .whitespacesAndNewlines)
            return workspace.agents.roster.filter {
                ($0.routable || draft.participants?.contains($0.id) == true) && agentMatches($0, query: term)
            }.map { agent in
                Option(id: agent.id, section: "\(String(format: "%02d", draft.participants?.count ?? 0)) selected",
                       title: agent.label, detail: nil, agent: agent,
                       checked: draft.participants?.contains(agent.id) == true) {
                    var ids = draft.participants ?? []
                    if ids.contains(agent.id) {
                        ids.removeAll { $0 == agent.id }
                        workspace.drafts[scope]?.invitations.remove(agent.id)
                    } else if ids.count < 16 {
                        ids.append(agent.id)
                    }
                    workspace.drafts[scope, default: Workspace.Draft()].participants = ids
                }
            }
        case .mentions:
            let query = trailingMention(in: draft.text)?.query ?? ""
            var items: [Option] = []
            if !isDM && (query.isEmpty || "all".contains(query.lowercased())) {
                items.append(Option(id: "@all", section: "In this thread", title: "@all",
                                    detail: "All current participants", agent: nil, checked: draft.intent == .all) {
                    choose(.all)
                })
            }
            let memberIDs = Set(participants.map(\.id))
            let filtered = workspace.targets(scope).filter { agentMatches($0, query: query) }
            for agent in filtered {
                let inThread = memberIDs.contains(agent.id)
                let section = inThread ? "In this thread" : (isDM ? "Propose new thread" : "Other agents")
                let detail = inThread ? nil : (isDM ? "Propose thread" : "Invite on send")
                items.append(Option(id: agent.id, section: section, title: agent.label,
                                    detail: detail, agent: agent, checked: selected.contains(agent.id)) {
                    var ids: [String] = []
                    if case .mention(let current) = draft.intent { ids = current }
                    if ids.contains(agent.id) {
                        ids.removeAll { $0 == agent.id }
                        workspace.drafts[scope]?.invitations.remove(agent.id)
                    } else if ids.count < 16 {
                        ids.append(agent.id)
                        if !inThread { workspace.drafts[scope, default: Workspace.Draft()].invitations.insert(agent.id) }
                    }
                    choose(ids.isEmpty ? .auto : .mention(ids))
                })
            }
            return items
        case .commands:
            let query = (leadingSlashQuery(in: draft.text) ?? "").lowercased()
            return participants.flatMap { agent -> [Option] in
                let header = "\(agent.displayName) · @\(agent.username) / \(agent.backend?.title ?? "Agent")"
                return workspace.agents.commands(agent)
                    .filter { !["approve", "deny"].contains($0.lowercased()) }
                    .filter { query.isEmpty || $0.lowercased().contains(query) }
                    .map { name in
                        Option(id: "\(agent.id):\(agent.generation):\(name)", section: header,
                               title: "/\(name)", detail: nil, agent: agent, checked: false) {
                            workspace.selectCommand(name, for: agent, scope: scope)
                            workspace.message = nil
                            prompt = nil
                        }
                    }
            }
        }
    }

    var body: some View {
        Group {
            if let prompt {
                let rows = options
                VStack(alignment: .leading, spacing: MeridianSize.space2) {
                    if isDM && prompt == .mentions {
                        Text("Mention someone else to propose a new thread. Nothing is shared until you confirm.")
                            .font(.caption).foregroundStyle(palette.mutedForeground)
                            .fixedSize(horizontal: false, vertical: true)
                    }
                    if prompt == .participants && workspace.agents.roster.count > 4 {
                        TextField("Search agents", text: $participantSearch)
                            .textInputAutocapitalization(.never)
                            .modifier(InputStyle(palette: palette, focused: false))
                    }
                    if rows.isEmpty {
                        Text(prompt == .commands ? "No current commands" : "No matching active agents")
                            .font(.caption).foregroundStyle(palette.mutedForeground)
                            .padding(.vertical, MeridianSize.space1)
                    } else {
                        let sections = Set(rows.map(\.section)).count
                        let listHeight = min(156, CGFloat(rows.count) * 60 + CGFloat(sections) * 24)
                        ScrollViewReader { proxy in
                            ScrollView {
                                LazyVStack(alignment: .leading, spacing: 0) {
                                    ForEach(Array(rows.enumerated()), id: \.element.id) { index, row in
                                        if index == 0 || rows[index - 1].section != row.section {
                                            InstrumentLabel(text: row.section, palette: palette)
                                                .padding(.top, index == 0 ? 2 : MeridianSize.space2)
                                                .padding(.bottom, 2)
                                        }
                                        Button(action: row.choose) {
                                            HStack(alignment: .top, spacing: MeridianSize.space2) {
                                                Image(systemName: row.checked ? "checkmark.circle.fill" : "circle")
                                                    .foregroundStyle(row.checked ? palette.accentForeground : palette.mutedForeground)
                                                    .frame(width: 20, height: 20)
                                                    .padding(.top, 1)
                                                    .accessibilityHidden(true)
                                                VStack(alignment: .leading, spacing: 2) {
                                                    Text(row.title)
                                                        .font(.subheadline.weight(.medium))
                                                        .foregroundStyle(palette.foreground)
                                                    if let detail = row.detail {
                                                        Text(detail).font(.caption).foregroundStyle(palette.accentForeground)
                                                    }
                                                    if let agent = row.agent {
                                                        AgentStatusBadges(agent: agent, palette: palette)
                                                    }
                                                }
                                                Spacer(minLength: 0)
                                            }
                                            .padding(.vertical, 4)
                                        }
                                        .buttonStyle(SheetRowStyle(palette: palette))
                                        .background(index == cursor ? palette.accent : Color.clear)
                                        .id(index)
                                    }
                                }
                            }
                            .frame(height: listHeight)
                            .onChange(of: cursor) { proxy.scrollTo(cursor) }
                        }
                        .background {
                            // Keep external hardware keyboard shortcuts available without taking touch layout height.
                            HStack(spacing: 0) {
                                Button("") { cursor = (cursor + rows.count - 1) % rows.count }.keyboardShortcut(.upArrow, modifiers: .command)
                                Button("") { cursor = (cursor + 1) % rows.count }.keyboardShortcut(.downArrow, modifiers: .command)
                                Button("") { rows[cursor % rows.count].choose() }.keyboardShortcut(.return, modifiers: .command)
                            }
                            .frame(width: 0, height: 0)
                            .opacity(0)
                            .accessibilityHidden(true)
                        }
                    }
                    if prompt == .commands {
                        Text("Selecting a command only fills your draft.")
                            .font(.caption).foregroundStyle(palette.mutedForeground)
                    }
                }
                .padding(MeridianSize.space3)
                .frame(maxWidth: .infinity, alignment: .leading)
                .background(palette.popover, in: RoundedRectangle(cornerRadius: MeridianSize.radiusPanel))
                .overlay {
                    RoundedRectangle(cornerRadius: MeridianSize.radiusPanel)
                        .strokeBorder(palette.border, lineWidth: 1)
                        .allowsHitTesting(false)
                }
                .disabled(workspace.awaitingReceipt(scope) || workspace.busy)
            }
        }
        .onChange(of: prompt, initial: true) { _, current in
            cursor = 0
            participantSearch = ""
            workspace.agents.promptOpen = current != nil
        }
        .onDisappear { workspace.agents.promptOpen = false }
    }
}

struct AgentAddressBar: View {
    let workspace: Workspace
    let palette: Palette
    let scope: Workspace.DraftScope
    @Binding var prompt: Workspace.AgentPrompt?

    private var draft: Workspace.Draft { workspace.draft(scope) }
    private var isDM: Bool { workspace.isDMScope(scope) }
    private var participants: [WorkspaceAgent] { workspace.participants(scope) }
    private var selected: [String] {
        switch draft.intent {
        case .mention(let ids): ids
        case .command(let agent, _, _): [agent]
        default: []
        }
    }
    private var recipients: String {
        switch draft.intent {
        case .auto: return "Mention"
        case .all: return "@all"
        default: return selected.map { "@" + (workspace.agents.agent($0)?.username ?? "Unavailable") }.joined(separator: " ")
        }
    }

    private func clearIntent() {
        workspace.drafts[scope, default: Workspace.Draft()].intent = .auto
        workspace.drafts[scope]?.invitations = []
        workspace.message = nil
        prompt = nil
    }

    private var routingHint: String? {
        switch draft.intent {
        case .command(let id, _, _):
            if let agent = workspace.agents.agent(id) { return "Only @\(agent.username) will run this command." }
            return nil
        case .mention:
            if isDM { return "Sending starts a thread proposal. Your DM stays private." }
            if !draft.invitations.isEmpty { return "Only \(recipients) will receive this request. New participants join on send and can read full history." }
            return "Only \(recipients) will receive this request."
        case .all:
            return "Every current participant will be asked to respond."
        case .auto:
            if !isDM && participants.count > 1 && automaticSend(deciders: participants.map { $0.features.contains("decide") }) == .needsMention {
                return "All participants require a mention or @all."
            }
            return nil
        }
    }

    var body: some View {
        VStack(alignment: .leading, spacing: 2) {
            HStack(spacing: MeridianSize.space2) {
                if case .category = scope {
                    Button { prompt = prompt == .participants ? nil : .participants } label: {
                        Label(participants.count == 1 ? participants[0].username : "\(participants.count) agents", systemImage: "person.2")
                    }
                    .frame(minHeight: 44)
                }
                Button { prompt = prompt == .mentions ? nil : .mentions } label: {
                    Text(draft.intent == .auto ? "@ Mention" : recipients)
                }
                .frame(minHeight: 44)
                Spacer(minLength: 0)
                if draft.intent != .auto {
                    Button(action: clearIntent) { MeridianIcon(systemName: "xmark.circle") }
                        .accessibilityLabel("Clear recipients")
                }
                if prompt != nil {
                    Button("Done") { prompt = nil }
                        .frame(minHeight: 44)
                        .keyboardShortcut(.cancelAction)
                }
            }
            .font(.callout.bold())
            .lineLimit(1)
            .padding(.horizontal, MeridianSize.space1)
            if let hint = routingHint, prompt == nil {
                Text(hint)
                    .font(.caption)
                    .foregroundStyle(palette.mutedForeground)
                    .padding(.horizontal, MeridianSize.space1)
                    .fixedSize(horizontal: false, vertical: true)
            }
        }
        .fixedSize(horizontal: false, vertical: true)
        .onChange(of: draft.text) { old, text in
            if text.hasSuffix("@"), text.count == old.count + 1, text.count == 1 || text.dropLast().last?.isWhitespace == true { prompt = .mentions }
            if workspace.isSlash(text), !workspace.isSlash(old) {
                if case .command = draft.intent {} else { prompt = .commands }
            }
        }
        .disabled(workspace.awaitingReceipt(scope) || workspace.busy)
    }
}
