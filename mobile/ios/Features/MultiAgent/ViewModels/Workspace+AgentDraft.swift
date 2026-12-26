import Foundation

extension Workspace {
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
        guard case .thread = scope else { return members }
        let ids = Set(members.map(\.id))
        return members + agents.roster.filter { $0.routable && !ids.contains($0.id) }
    }

    func selectCommand(_ name: String, for agent: WorkspaceAgent, scope: DraftScope) {
        guard !awaitingReceipt(scope) else { return }
        let text = draft(scope).text.trimmingCharacters(in: .whitespacesAndNewlines)
        let args = isSlash(text) ? String(text.drop(while: { !$0.isWhitespace })) : " " + text
        setText("/\(name)" + (args.isEmpty ? " " : args), scope: scope)
        drafts[scope]?.intent = .command(agent: agent.id, generation: agent.generation, name: name)
    }

    enum AgentPrompt { case participants, mentions, commands }
    func routingPrompt(_ scope: DraftScope) -> AgentPrompt? {
        guard !awaitingReceipt(scope) else { return nil }
        let participants = participants(scope)
        let draft = draft(scope)
        if participants.isEmpty || (draft.participants.map { $0.count != participants.count } ?? false) {
            message = "Choose active participants before sending."
            return .participants
        }
        let slash = isSlash(draft.text)
        if case let .command(id, generation, name) = draft.intent, slash,
           let target = participants.first(where: { $0.id == id && $0.generation == generation }),
           agents.commands(target).contains(name), draft.text.split(whereSeparator: \.isWhitespace).first == "/\(name)" { return nil }
        if slash {
            message = "Select a current command and one agent before sending."
            return .commands
        }
        switch draft.intent {
        case .auto:
            if automaticSend(deciders: participants.map { $0.features.contains("decide") }) == .needsMention {
                message = "Mention an agent or use @all to send."
                return .mentions
            }
        case .mention(let ids):
            let missing = Set(ids).subtracting(participants.map(\.id))
            if ids.isEmpty || !Set(ids).isSubset(of: targets(scope).map(\.id)) || !missing.isSubset(of: draft.invitations) {
                message = "A mentioned agent is unavailable. Review the recipients."
                return .mentions
            }
        case .command:
            message = "Clear or reselect the command target."
            return .commands
        case .all: break
        }
        return nil
    }

    func sendAgentMessage(_ scope: DraftScope) async {
        await use { api in
            guard routingPrompt(scope) == nil else { return }
            let value = draft(scope)
            let message = WireMessage(id: UUID().uuidString.lowercased(), text: value.text, attachments: value.attachments.map(\.id))
            if agents.pending[scope] == nil {
                switch scope {
                case .category(let id):
                    agents.pending[scope] = .start(channel: id, members: participants(scope).map(\.id), message: message, intent: value.intent)
                case .thread(let id):
                    guard let chat = agents.chat(id) else { return }
                    agents.pending[scope] = .send(chat: id, revision: chat.revision, message: message, intent: value.intent)
                }
                pending[scope] = message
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
            if case .category = scope { setPanel(.thread(result.chat)) }
            try await refreshWorkspace(api)
        }
    }
}
