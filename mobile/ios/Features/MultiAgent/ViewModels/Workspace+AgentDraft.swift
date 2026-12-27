import Foundation

extension Workspace {
    static let agentMessageLimit = 8_000

    func initializeParticipants(_ scope: DraftScope) {
        guard case .category = scope, draft(scope).participants == nil else { return }
        let selection = agents.agent(agents.defaultAgent).flatMap { $0.routable ? [$0.id] : nil } ?? []
        drafts[scope, default: Draft()].participants = selection
    }

    func participants(_ scope: DraftScope) -> [WorkspaceAgent] {
        switch scope {
        case .category: agents.active(draft(scope).participants ?? [])
        case .thread(let chat): agents.active(agents.chat(chat)?.members ?? [])
        }
    }

    func targets(_ scope: DraftScope) -> [WorkspaceAgent] {
        let members = participants(scope)
        let ids = Set(members.map(\.id))
        return members + agents.roster.filter { $0.routable && !ids.contains($0.id) }
    }

    func isDMScope(_ scope: DraftScope) -> Bool {
        if case .thread(let chat) = scope { return agents.chat(chat)?.dm != nil }
        return false
    }

    func mentionText(for value: Draft) -> String {
        switch value.intent {
        case .all:
            return "@all \(value.text)".replacingOccurrences(of: "\\s+$", with: "", options: .regularExpression)
        case .mention(let ids):
            let tags = ids.compactMap { agents.agent($0).map { "@\($0.username)" } }.joined(separator: " ")
            guard !tags.isEmpty else { return value.text }
            return "\(tags) \(value.text)".replacingOccurrences(of: "\\s+$", with: "", options: .regularExpression)
        case .auto, .command:
            return value.text
        }
    }

    func selectCommand(_ name: String, for agent: WorkspaceAgent, scope: DraftScope) {
        guard !awaitingReceipt(scope) else { return }
        let text = draft(scope).text.trimmingCharacters(in: .whitespacesAndNewlines)
        let args = isSlash(text) ? String(text.drop(while: { !$0.isWhitespace })) : (text.isEmpty ? "" : " " + text)
        setText("/\(name)" + (args.isEmpty ? " " : args), scope: scope)
        drafts[scope]?.intent = .command(agent: agent.id, generation: agent.generation, name: name)
    }

    enum AgentPrompt { case participants, mentions, commands }
    func routingPrompt(_ scope: DraftScope) -> AgentPrompt? {
        guard !awaitingReceipt(scope) else { return nil }
        let participants = participants(scope)
        let draft = draft(scope)
        let dm = isDMScope(scope)
        if approvalCommand(draft.text) != nil {
            message = "Choose an allowed action on a live approval in the work bar."
            return nil
        }
        if participants.isEmpty || (draft.participants.map { $0.count != participants.count } ?? false) {
            message = "Choose active participants before sending."
            return .participants
        }
        let slash = isSlash(draft.text)
        var recipients = participants
        if case let .command(id, generation, name) = draft.intent {
            guard slash,
                  let target = participants.first(where: { $0.id == id && $0.generation == generation }),
                  agents.commands(target).contains(name),
                  draft.text.trimmingCharacters(in: .whitespacesAndNewlines).split(whereSeparator: \.isWhitespace).first == "/\(name)" else {
                message = "Choose a command and its agent from the / menu."
                return .commands
            }
            recipients = [target]
        } else if slash && (participants.count > 1 || draft.intent != .auto) {
            message = "Choose a command and its agent from the / menu."
            return .commands
        }
        switch draft.intent {
        case .auto:
            if automaticSend(deciders: participants.map { $0.features.contains("decide") }) == .needsMention {
                message = "Mention an agent or use @all to send."
                return .mentions
            }
            if participants.count > 1 {
                recipients = participants.filter { $0.features.contains("decide") }
            }
        case .mention(let ids):
            let eligible = targets(scope)
            let eligibleIDs = Set(eligible.map(\.id))
            if ids.isEmpty || !Set(ids).isSubset(of: eligibleIDs) {
                message = "A selected agent is unavailable. Review your mentions."
                return .mentions
            }
            if !dm {
                let participantIDs = Set(participants.map(\.id))
                let missing = Set(ids).subtracting(participantIDs)
                if !missing.isSubset(of: draft.invitations) {
                    message = "A mentioned agent is no longer a participant. Remove or reselect them before sending."
                    return .mentions
                }
                if participantIDs.union(ids).count > 16 {
                    message = "Choose up to 16 participants including mentions."
                    return .mentions
                }
                recipients = eligible.filter { ids.contains($0.id) }
            }
        case .command, .all: break
        }
        if !draft.attachments.isEmpty, let unsupported = recipients.first(where: { !$0.features.contains("attachments") }) {
            message = "@\(unsupported.username) cannot receive files. Change the target or remove the attachments."
            return .mentions
        }
        return nil
    }

    func canSendAgentDraft(_ scope: DraftScope) -> Bool {
        guard !awaitingReceipt(scope) else { return true }
        let value = draft(scope)
        if approvalCommand(value.text) != nil {
            message = "Choose an allowed action on a live approval in the work bar."
            return false
        }
        if routingPrompt(scope) != nil { return false }
        if mentionText(for: value).count > Self.agentMessageLimit {
            message = "Messages are limited to 8,000 characters."
            return false
        }
        return true
    }

    func sendAgentMessage(_ scope: DraftScope) async {
        await use { api in
            if agents.pending[scope] == nil {
                guard canSendAgentDraft(scope) else { return }
                let value = draft(scope)
                let rendered = mentionText(for: value)
                let wire = WireMessage(id: UUID().uuidString.lowercased(), text: rendered, attachments: value.attachments.map(\.id))
                switch scope {
                case .category(let id):
                    var members = participants(scope).map(\.id)
                    if case .mention(let ids) = value.intent {
                        for agentID in ids where !members.contains(agentID) { members.append(agentID) }
                    }
                    agents.pending[scope] = .start(channel: id, members: members, message: wire, intent: value.intent)
                case .thread(let id):
                    guard let chat = agents.chat(id) else { return }
                    agents.pending[scope] = .send(chat: id, revision: chat.revision, message: wire, intent: value.intent)
                }
                pending[scope] = wire
            }
            guard let command = agents.pending[scope] else { return }
            let result: AgentSent
            do { result = try await api.agentCall(command, .sent) }
            catch APIError.rejected(let code, let detail) {
                if code != .unauthorized { pending[scope] = nil; agents.pending[scope] = nil }
                throw APIError.rejected(code, detail)
            }
            guard result.round == pending[scope]?.id else { throw APIError.incompatible }
            if case .thread(let chat) = scope, result.chat != chat { throw APIError.incompatible }
            pending[scope] = nil
            agents.pending[scope] = nil
            drafts[scope] = nil
            if case .category(let id) = scope, panel == .category(id) { setPanel(.thread(result.chat)) }
            try await refreshWorkspace(api)
        }
    }
}
