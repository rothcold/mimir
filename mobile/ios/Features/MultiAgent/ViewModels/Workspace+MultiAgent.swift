import Foundation

extension Workspace {
    var multiAgent: Bool { supports(.multiAgentV1) }

    func refreshAgents(_ api: NativeAPI) async throws {
        let categories = try await api.agentCategories()
        let first: AgentRoster = try await api.agentCall(.roster(nil), .roster)
        var latest = first
        var cursor = first.next
        var members = first.items
        var visited = Set<String>()
        while let after = cursor {
            guard visited.insert(after).inserted else { throw APIError.incompatible }
            let page: AgentRoster = try await api.agentCall(.roster(after), .roster)
            latest = page
            members += page.items
            cursor = page.next
        }
        let chats: [AgentConversation] = try await api.agentPages(.conversations, AgentCommand.conversations)
        guard Set(chats.map(\.id)).count == chats.count, Set(members.map(\.id)).count == members.count else { throw APIError.incompatible }
        agents.roster = members
        agents.revision = latest.revision
        agents.defaultAgent = latest.defaultAgent
        agents.supported = latest.supported ?? first.supported ?? []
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
                agents.pairTarget = nil
                agents.pairProgress = nil
                message = detail
            }
        }
    }

    func agentInbox(_ api: NativeAPI) async throws -> [InboxEntry] {
        let notices: [AgentNotice] = try await api.agentPages(.inbox, AgentCommand.inbox)
        let categories = Dictionary(uniqueKeysWithValues: (directory?.categories ?? []).map { ($0.id, $0.name) })
        return notices.map { notice in
            let chat = agents.chat(notice.chat)
            let dm = chat?.dm
            let peer = agents.agent(dm)
            let responder = agents.agent(notice.agent)
            let channelLabel = dm != nil ? "Direct messages" : (chat?.channel.flatMap { categories[$0] } ?? chat?.channel ?? "Direct messages")
            var title = peer?.displayName ?? chat?.title ?? "Conversation"
            if let responder {
                let name = "\(responder.displayName) @\(responder.username)\(responder.status == .deleted ? " · Deleted agent" : "")"
                title = responder.id == dm ? name : "\(title) · \(name)"
            }
            return InboxEntry(request: notice.id, chat: notice.chat, channel: channelLabel, unread: notice.unread,
                              title: title, preview: notice.preview)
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
        var targetPages = max(1, timeline.loadedPages)
        var visited = Set<String>()
        delta: while let since = timeline.revision {
            guard visited.insert(since).inserted else { throw APIError.incompatible }
            let changes: AgentChanges = try await api.agentCall(.changes(chat: chat, since: since), .changes)
            guard currentHistory(chat, generation) else { return }
            switch changes {
            case .reset:
                timeline = AgentTimeline()
                break delta
            case let .changes(rows, revision, more):
                timeline.merge(rows, revision: revision)
                if !more { break delta }
            }
        }
        if timeline.revision == nil {
            timeline.prepend(try await api.agentCall(.history(chat: chat, older: nil), .history))
            var pageCursors = Set<String>()
            while timeline.loadedPages < targetPages, let older = timeline.older {
                guard pageCursors.insert(older).inserted else { throw APIError.incompatible }
                timeline.prepend(try await api.agentCall(.history(chat: chat, older: older), .history))
            }
            targetPages = timeline.loadedPages
        }
        if let target = replyTarget { try await expandHistory(&timeline, chat: chat, until: [target.id], api: api) }
        let work: [AgentWork] = try await api.agentPages(.work) { .work(chat: chat, agent: nil, after: $0) }
        timeline.work = work.filter { $0.chat == chat && $0.resolution != nil }
        if agents.chat(chat)?.dm != nil {
            timeline.handoffs = try await api.agentPages(.handoffs) { .handoffs(dm: chat, after: $0) }
        }
        guard currentHistory(chat, generation) else { return }
        agents.timeline = timeline
        let scope = DraftScope.thread(chat)
        if let sent = pending[scope], timeline.entries.contains(where: { $0.round == sent.id }) {
            pending[scope] = nil
            agents.pending[scope] = nil
            drafts[scope] = nil
        }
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
        let scope = agents.checkedTasks
        agents.checkedTasks = nil
        await use { api in
            try await api.agentPerform(.resolve(item))
            try await refreshWorkspace(api)
            if let scope {
                let rows: [AgentWork] = try await api.agentPages(.work) { .work(chat: scope.chat, agent: scope.agent, after: $0) }
                agents.tasks = rows.filter { $0.agent == scope.agent && (scope.chat == nil || scope.chat == $0.chat) && $0.resolution != nil }
                agents.checkedTasks = scope
            }
        }
    }

    func approveAgentWork(_ item: AgentWork, request: String, choice: AgentWork.Choice) async {
        let key = "\(item.delivery):\(request)"
        guard !agents.pendingApprovals.contains(key) else { return }
        agents.pendingApprovals.insert(key)
        defer { agents.pendingApprovals.remove(key) }
        await use { api in
            guard historyVerified, panel == .thread(item.chat), agents.timeline.work.contains(where: {
                $0.delivery == item.delivery && $0.generation == item.generation && $0.approval?.id == request && $0.approval?.choices.contains(choice) == true
            }) else { return }
            try await api.agentPerform(.decide(item, request: request, choice: choice))
            try await refreshWorkspace(api)
        }
    }

    func regenerateMultiAgentKey(_ agent: WorkspaceAgent) async {
        agents.knowledgeNotice = nil
        await use { api in
            _ = try await api.knowledge(.regenerateAgentKey(generation: agent.generation))
            agents.knowledgeNotice = "Old Git key revoked. The new key takes effect after the agent reconnects."
            try await refreshWorkspace(api)
        }
    }

    func requestBioRefresh(_ agent: WorkspaceAgent) async {
        agents.bioNotice = nil
        await use { api in
            try await api.agentPerform(.refreshBio(agent))
            agents.bioNotice = "Bio refresh requested."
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
                if code != .storage { agents.uncertainHandoffs[proposal.id] = nil }
                throw APIError.rejected(code, detail)
            }
            guard result.proposal.id == proposal.id, result.proposal.dm == proposal.dm else { throw APIError.incompatible }
            agents.uncertainHandoffs[proposal.id] = nil
            if currentHistory(proposal.dm, generation), result.proposal.state == .created, let id = result.proposal.createdChat {
                setPanel(.thread(id))
            } else if check {
                message = "Creation was not confirmed. Review this proposal."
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
