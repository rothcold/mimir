import Foundation

extension Workspace {
    var multiAgent: Bool { supports(.multiAgentV1) }

    func refreshAgents(_ api: NativeAPI) async throws {
        let categories = try await api.agentCategories()
        let roster: AgentRoster = try await api.agentCall(.roster(nil), .roster)
        var cursor = roster.next
        var members = roster.items
        var visited = Set<String>()
        while let after = cursor {
            guard visited.insert(after).inserted else { throw APIError.incompatible }
            let page: AgentRoster = try await api.agentCall(.roster(after), .roster)
            guard page.revision == roster.revision else { throw APIError.rejected(.invalid, "Agents changed. Refresh the directory.") }
            members += page.items
            cursor = page.next
        }
        let chats: [AgentConversation] = try await api.agentPages(.conversations, AgentCommand.conversations)
        guard Set(chats.map(\.id)).count == chats.count, Set(members.map(\.id)).count == members.count else { throw APIError.incompatible }
        agents.roster = members
        agents.revision = roster.revision
        agents.defaultAgent = roster.defaultAgent
        agents.supported = roster.supported ?? []
        agents.commandDeadline = .now.advanced(by: .seconds(15))
        agents.conversations = chats
        directory = WorkspaceDirectory(categories: categories, conversations: agents.visible)
        if case .category(let id) = panel { initializeParticipants(.category(id)) }
        if let code = agents.pairCode, agents.pairProgress == nil || agents.pairProgress == .waiting || agents.pairProgress == .connecting {
            do {
                let progress: AgentPairProgressReply = try await api.agentCall(.pairProgress(code), .pairProgress)
                if agents.pairCode == code { agents.pairProgress = progress.status }
            } catch APIError.rejected(let reason, let detail) where reason != .unauthorized {
                // An expired pairing must not prevent the rest of the workspace from refreshing.
                agents.pairCode = nil
                agents.pairProgress = nil
                message = detail
            }
        }
    }

    func agentInbox(_ api: NativeAPI) async throws -> [InboxEntry] {
        let notices: [AgentNotice] = try await api.agentPages(.inbox, AgentCommand.inbox)
        return notices.map { notice in
            let chat = agents.chat(notice.chat)
            let author = agents.agent(notice.agent)?.label ?? "Agent"
            return InboxEntry(request: notice.id, chat: notice.chat, channel: chat?.channel ?? "Direct Messages", unread: notice.unread,
                              title: chat.map(agents.title) ?? "Conversation", preview: "\(author): \(notice.preview)")
        }
    }

    func refreshAgentPanel(_ api: NativeAPI) async throws {
        let generation = historyGeneration
        let snapshot = panel
        let notices = try await agentInbox(api)
        guard !historySuspended, panel == snapshot, generation == historyGeneration else { return }
        inbox = notices
        guard case .thread(let chat) = snapshot else { return }
        if entryUnread == nil { entryUnread = Set(notices.filter { $0.chat == chat && $0.unread }.map(\.request)) }
        var timeline = agents.timeline
        var visited = Set<String>()
        delta: while let since = timeline.revision {
            guard visited.insert(since).inserted else { throw APIError.incompatible }
            let changes: AgentChanges = try await api.agentCall(.changes(chat: chat, since: since), .changes)
            guard currentHistory(chat, generation) else { return }
            switch changes {
            case .reset: timeline = AgentTimeline(); break delta
            case let .changes(rows, revision, more):
                timeline.merge(rows, revision: revision)
                if !more { break delta }
            }
        }
        if timeline.revision == nil {
            timeline.prepend(try await api.agentCall(.history(chat: chat, older: nil), .history))
        }
        if let target = replyTarget { try await expandHistory(&timeline, chat: chat, until: [target.id], api: api) }
        let work: [AgentWork] = try await api.agentPages(.work) { .work(chat: chat, agent: nil, after: $0) }
        timeline.work = work.filter { $0.chat == chat && $0.resolution != nil }
        if agents.chat(chat)?.dm != nil {
            timeline.handoffs = try await api.agentPages(.handoffs) { .handoffs(dm: chat, after: $0) }
        }
        guard currentHistory(chat, generation) else { return }
        agents.timeline = timeline
        threadHistoryLoaded = true
        historyVerified = true
        try await refreshProfile(api)
        try await loadProfileAvatars(api)
    }

    private func expandHistory(_ timeline: inout AgentTimeline, chat: String, until targets: Set<String>, api: NativeAPI) async throws {
        var visited = Set<String>()
        while let older = timeline.older {
            if !targets.isEmpty && targets.isSubset(of: timeline.entries.filter(\.notifiable).map(\.id)) { break }
            guard visited.insert(older).inserted else { throw APIError.incompatible }
            timeline.prepend(try await api.agentCall(.history(chat: chat, older: older), .history))
            if targets.isEmpty { break }
        }
    }

    func earlierAgentHistory(firstUnread: Bool = false) async {
        guard case .thread(let chat) = panel else { return }
        let generation = historyGeneration
        await use { api in
            let targets = firstUnread ? entryUnread ?? [] : []
            var timeline = agents.timeline
            try await expandHistory(&timeline, chat: chat, until: targets, api: api)
            guard currentHistory(chat, generation) else { return }
            agents.timeline = timeline
            if let first = timeline.entries.first(where: { $0.notifiable && targets.contains($0.id) }) { replyTarget = .firstUnread(first.id) }
        }
    }

    func showAgentActivity(_ delivery: String) async {
        let generation = historyGeneration
        await use { api in
            let rows: [AgentActivity] = try await api.agentPages(.activity) { .activity(delivery: delivery, after: $0) }
            if generation == historyGeneration { agents.timeline.activity[delivery] = rows }
        }
    }

    func agentMutation(_ command: AgentCommand) async {
        await use { api in
            try await api.agentPerform(command)
            try await refreshWorkspace(api)
        }
    }

    func openDM(_ id: String) async {
        await use { api in
            let result: AgentDM = try await api.agentCall(.dm(id), .dm)
            setPanel(.thread(result.chat))
            try await refreshWorkspace(api)
        }
    }

    func checkTasks(agent: String, chat: String?) async {
        await use { api in
            let rows: [AgentWork] = try await api.agentPages(.work) { .work(chat: chat, agent: agent, after: $0) }
            agents.tasks = rows.filter { $0.agent == agent && (chat == nil || chat == $0.chat) && $0.resolution != nil }
            agents.checkedTasks = .init(agent: agent, chat: chat)
        }
    }

    func resolveAgentWork(_ item: AgentWork) async {
        agents.checkedTasks = nil
        await agentMutation(.resolve(item))
    }

    func approveAgentWork(_ item: AgentWork, request: String, choice: AgentWork.Choice) async {
        await use { api in
            guard historyVerified, panel == .thread(item.chat), let index = agents.timeline.work.firstIndex(where: {
                $0.delivery == item.delivery && $0.generation == item.generation && $0.approval?.id == request && $0.approval?.choices.contains(choice) == true
            }) else { return }
            agents.timeline.work.remove(at: index)
            try await api.agentPerform(.decide(item, request: request, choice: choice))
            try await refreshWorkspace(api)
        }
    }

    func submitHandoff(_ proposal: AgentHandoff, draft: HandoffDraft, check: Bool = false) async {
        let generation = historyGeneration
        await use { api in
            guard currentHistory(proposal.dm, generation) else { return }
            let command: AgentCommand = check ? .handoffStatus(proposal, draft) : .confirmHandoff(proposal, draft)
            agents.uncertainHandoffs[proposal.id] = (proposal, draft)
            let result: AgentHandoffResult
            do { result = try await api.agentCall(command, .handoff) }
            catch APIError.rejected(let code, let detail) {
                agents.uncertainHandoffs[proposal.id] = nil
                throw APIError.rejected(code, detail)
            }
            guard result.proposal.id == proposal.id, result.proposal.dm == proposal.dm else { throw APIError.incompatible }
            agents.uncertainHandoffs[proposal.id] = nil
            if currentHistory(proposal.dm, generation), result.proposal.state == .created, let id = result.proposal.createdChat {
                setPanel(.thread(id))
            }
            try await refreshWorkspace(api)
        }
    }

    func cancelHandoff(_ proposal: AgentHandoff) async {
        await use { api in
            let _: AgentHandoffResult = try await api.agentCall(.cancelHandoff(proposal), .handoff)
            try await refreshWorkspace(api)
        }
    }
}
