import Foundation

extension IOSNoiseHarness {
    @MainActor static func multiAgentVectors() throws {
        let url = URL(filePath: "server/noise-protocol/vectors/multi-agent-v1.json")
        guard let vectors = try JSONSerialization.jsonObject(with: Data(contentsOf: url)) as? [String: Any],
              let statuses = vectors["statuses"] as? [[String: Any]], let requests = vectors["requests"] as? [NSDictionary],
              let outcomes = vectors["outcomes"] as? [[String: Any]] else { throw CheckFailed(description: "Missing multi_agent_v1 vectors") }
        let workspace = Workspace()
        for item in statuses {
            let data = try JSONSerialization.data(withJSONObject: item)
            workspace.capabilities = Set(try JSONDecoder().decode(ServiceStatus.self, from: data).capabilities)
            let supported = (item["capabilities"] as? [String])?.contains("multi_agent_v1") == true
            try verify(workspace.multiAgent == supported && (!supported || !workspace.usesHistoryWindow), "MA negotiation and legacy fallback")
        }
        var agents: [WorkspaceAgent] = [], chats: [AgentConversation] = [], work: [AgentWork] = [], proposals: [AgentHandoff] = []
        var preview: AgentPreview?
        var timeline = AgentTimeline()
        for item in outcomes {
            let data = try JSONSerialization.data(withJSONObject: item)
            let envelope = try JSONDecoder().decode(AgentResult<EmptyResult>.self, from: data)
            func decode<T: Decodable & Sendable>(_ type: T.Type) throws -> T { try AgentResult<T>.decode(data, expecting: envelope.op) }
            switch envelope.op {
            case .ok: break
            case .roster: agents += try decode(AgentRoster.self).items
            case .conversations: chats += try decode(Page<AgentConversation>.self).items
            case .work: work += try decode(Page<AgentWork>.self).items
            case .handoffs: proposals += try decode(Page<AgentHandoff>.self).items
            case .pairPreview: preview = try decode(AgentPairResult.self).preview
            case .pairProgress: _ = try decode(AgentPairProgressReply.self)
            case .dm: _ = try decode(AgentDM.self)
            case .sent: _ = try decode(AgentSent.self)
            case .activity: _ = try decode(Page<AgentActivity>.self)
            case .inbox: _ = try decode(Page<AgentNotice>.self)
            case .handoff: _ = try decode(AgentHandoffResult.self)
            case .history:
                let page = try decode(AgentHistory.self)
                timeline.prepend(page)
                timeline.prepend(page)
                try verify(timeline.entries.count == page.items.count, "MA history deduplicates overlapping pages")
            case .changes:
                guard case let .changes(items, revision, _) = try decode(AgentChanges.self) else { throw CheckFailed(description: "MA changes") }
                timeline.merge(items, revision: revision)
                let keys = timeline.entries.map(\.key)
                timeline.merge(items, revision: revision)
                try verify(timeline.entries.map(\.key) == keys && timeline.revision == revision, "MA change replay and revision")
            case .reset:
                guard case .reset = try AgentResult<AgentChanges>.decode(data, expecting: .changes) else { throw CheckFailed(description: "MA reset") }
            }
        }
        guard let atlas = agents.first(where: { $0.id == "a1" }), let archived = agents.first(where: { $0.id == "a3" }), let chat = chats.first(where: { $0.id == "t1" }), let preview,
              let unknown = work.first(where: { $0.id == "d4" }), let approval = work.first(where: { $0.id == "d3" }),
              let handoff = proposals.first(where: { $0.id == "h2" }), let manual = proposals.first(where: { $0.id == "h3" }) else {
            throw CheckFailed(description: "MA fixture identities")
        }
        let cursor = "9007199254740993"
        let draft = HandoffDraft(title: "Routes", summary: "Compare alternatives", category: .init(kind: .new, name: "Travel"), members: ["a1", "a2"])
        let commands: [AgentCommand] = [
            .roster(nil), .conversations(cursor), .knowledgeAccess(atlas, true), .defaultAgent("a1", revision: "7"), .defaultAgent(nil, revision: "8"),
            .edit(atlas, AgentProfile(username: "atlas", displayName: "Atlas", about: "Maps routes"), suggestion: "bio1"),
            .refreshBio(atlas), .dismissBio(atlas, "bio1"), .manage(atlas, .disconnect), .manage(atlas, .archive), .manage(archived, .restore),
            .manage(archived, .delete), .manage(atlas, .revoke), .pairPreview(preview.code), .pairProgress(preview.code),
            .pairDecide(preview, allow: true, target: nil, profile: AgentProfile(username: "echo", displayName: "Echo", about: "Reviews routes")),
            .pairDecide(preview, allow: true, target: atlas, profile: nil), .pairDecide(preview, allow: false, target: nil, profile: nil),
            .dm(atlas.id), .dmPreferences(chat: "dm1", pinned: true, hidden: false), .members(chat, ["a1", "a2"]),
            .start(channel: "general", members: ["a1", "a2"], message: .init(id: "m1", text: "Check this route", attachments: ["file1"]), intent: .all),
            .send(chat: "t1", revision: "9", message: .init(id: "m2", text: "Any concerns?", attachments: []), intent: .auto),
            .send(chat: "t1", revision: "9", message: .init(id: "m3", text: "Review together", attachments: []), intent: .mention(["a2", "a1"])),
            .send(chat: "t1", revision: "9", message: .init(id: "m4", text: "/map", attachments: []), intent: .command(agent: "a1", generation: "2", name: "map")),
            .history(chat: "t1", older: "9007199254740995"), .changes(chat: "t1", since: "9007199254740997"),
            .work(chat: "t1", agent: nil, after: nil), .work(chat: nil, agent: "a2", after: cursor), .activity(delivery: "d3", after: cursor),
            .resolve(unknown), .decide(approval, request: "approval1", choice: .once), .decide(approval, request: "approval1", choice: .session),
            .decide(approval, request: "approval1", choice: .deny), .inbox(cursor), .read(chat: "t1", delivery: "d1"), .readThread("t1"),
            .handoffs(dm: "dm1", after: nil), .confirmHandoff(handoff, draft), .cancelHandoff(handoff), .handoffStatus(handoff, draft),
            .confirmHandoff(manual, .init(title: "Maps", summary: "Check the map", category: .init(kind: .existing, id: "general"), members: ["a1"]))
        ]
        try verify(commands.count == requests.count, "MA vector count")
        var remaining = requests
        for (index, command) in commands.enumerated() {
            let encoded = try JSONSerialization.jsonObject(with: AgentRequest(command: command).encoded()) as? NSDictionary
            guard let match = remaining.firstIndex(where: { $0 == encoded }) else { throw CheckFailed(description: "MA request vector \(index)") }
            remaining.remove(at: match)
        }
        workspace.agents.roster = agents
        workspace.agents.conversations = chats
        workspace.agents.defaultAgent = atlas.id
        let new = Workspace.DraftScope.category("general")
        workspace.initializeParticipants(new)
        workspace.agents.defaultAgent = nil
        workspace.initializeParticipants(new)
        try verify(workspace.participants(new).map(\.id) == [atlas.id], "MA default only preselects a new draft")
        let scope = Workspace.DraftScope.thread(chat.id)
        workspace.setText("/map here", scope: scope)
        try verify(workspace.routingPrompt(scope) == .commands, "MA typed slash cannot broadcast")
        workspace.agents.commandDeadline = .now.advanced(by: .seconds(10))
        workspace.selectCommand("map", for: atlas, scope: scope)
        try verify(workspace.routingPrompt(scope) == nil && workspace.draft(scope).text == "/map here", "MA structured target preserves parameters")
        workspace.agents.commandDeadline = .now
        try verify(workspace.routingPrompt(scope) == .commands, "MA expired command remains a draft")
        let legacy = Data(#"{"type":"multi_agent","result":{"op":"history","revision":"3","items":[{"id":"same","round":"same","origin":"owner","text":"question","attachments":[],"has_activity":false},{"id":"same","round":"same","origin":"reply","text":"answer","attachments":[],"has_activity":true}]}}"#.utf8)
        var imported = AgentTimeline()
        let history = try AgentResult<AgentHistory>.decode(legacy, expecting: .history)
        imported.prepend(history)
        imported.merge(history.items, revision: "4")
        try verify(imported.entries.map(\.key) == ["owner:same", "reply:same"], "MA migrated opener and reply keep distinct identity")
        let mentions = Data(#"{"type":"multi_agent","result":{"op":"roster","revision":"1","items":[{"id":"a1","username":"one","display_name":"Echo","about":"","manual":false,"status":"active","revision":"2","generation":"4","backend":"acp","online":false,"features":["chat"],"commands":[]},{"id":"a2","username":"two","display_name":"Echo","about":"","manual":false,"status":"active","revision":"1","generation":"2","backend":"hermes","online":true,"features":["chat"],"commands":[]}]}}"#.utf8)
        workspace.agents.roster = try AgentResult<AgentRoster>.decode(mentions, expecting: .roster).items
        workspace.setText("@two", scope: scope)
        workspace.drafts[scope]?.intent = .auto
        try verify(workspace.routingPrompt(scope) == .mentions && workspace.draft(scope).text == "@two", "MA plain-text names do not route or alter drafts")
        workspace.drafts[scope]?.intent = .all
        try verify(workspace.routingPrompt(scope) == nil, "MA explicit broadcast reaches mention-only members")
        workspace.drafts[scope]?.intent = .mention(["a2"])
        workspace.agents.conversations = [AgentConversation(id: chat.id, title: chat.title, revision: "10", activitySeq: "10", channel: "general", dm: nil, members: ["a1"], archived: false, pinned: false, hidden: false)]
        try verify(workspace.routingPrompt(scope) == .mentions, "MA old mention cannot silently re-invite removed member")
        workspace.drafts[scope]?.invitations.insert("a2")
        try verify(workspace.routingPrompt(scope) == nil, "MA explicit invitation allowed")
        workspace.clearWorkspace(keepDrafts: false)
        try verify(workspace.agents.roster.isEmpty && workspace.drafts.isEmpty, "MA session exit clears identity and draft state")
    }
}
