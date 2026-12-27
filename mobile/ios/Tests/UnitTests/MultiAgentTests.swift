import Foundation

extension IOSNoiseHarness {
    @MainActor static func multiAgentVectors() throws {
        let url = URL(filePath: "server/noise-protocol/vectors/multi-agent-v1.json")
        guard let vectors = try JSONSerialization.jsonObject(with: Data(contentsOf: url)) as? [String: Any],
              let statuses = vectors["statuses"] as? [[String: Any]], let requests = vectors["requests"] as? [NSDictionary],
              let outcomes = vectors["outcomes"] as? [[String: Any]], let errors = vectors["errors"] as? [[String: Any]] else {
            throw CheckFailed(description: "Missing multi_agent_v1 vectors")
        }
        try verify(errors.count == 8, "MA error vector count")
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
        // Reject malformed conversation, handoff category, work mode, and attachment kind payloads.
        let decoder = JSONDecoder()
        decoder.keyDecodingStrategy = .convertFromSnakeCase
        for badChat in [
            #"{"id":"x","title":"T","revision":"1","activity_seq":"1","channel":"general","dm":"a1","members":[],"archived":false,"pinned":false,"hidden":false}"#,
            #"{"id":"x","title":"T","revision":"1","activity_seq":"1","channel":null,"dm":null,"members":[],"archived":false,"pinned":false,"hidden":false}"#,
            #"{"id":"x","title":"T","revision":"1","activity_seq":"abc","channel":"general","dm":null,"members":[],"archived":false,"pinned":false,"hidden":false}"#
        ] {
            try verify((try? decoder.decode(AgentConversation.self, from: Data(badChat.utf8))) == nil, "MA invalid conversation rejected")
        }
        for badCategory in [
            #"{"kind":"existing"}"#,
            #"{"kind":"new"}"#,
            #"{"kind":"existing","id":"general","name":"Extra"}"#,
            #"{"kind":"new","id":"general","name":"Travel"}"#
        ] {
            try verify((try? decoder.decode(HandoffCategory.self, from: Data(badCategory.utf8))) == nil, "MA invalid handoff category rejected")
        }
        let badMode = #"{"delivery":"d1","generation":"1","round":"r1","chat":"t1","agent":"a1","mode":"broadcast","state":"queued"}"#
        try verify((try? decoder.decode(AgentWork.self, from: Data(badMode.utf8))) == nil, "MA unknown work mode rejected")
        let badAttachment = #"{"id":"e1","round":"r1","origin":"owner","text":"hi","attachments":[{"id":"f1","kind":"script","filename":"a.sh","mime":"text/plain","size":1}],"has_activity":false}"#
        try verify((try? decoder.decode(AgentEntry.self, from: Data(badAttachment.utf8))) == nil, "MA invalid attachment kind rejected")
        // Unknown fields on legacy status stay decodable.
        let statusWithFuture = Data(#"{"type":"status","service":"rothcold-agent","version":1,"capabilities":["multi_agent_v1","future_v9"],"extra_field":true}"#.utf8)
        let decodedStatus = try decoder.decode(ServiceStatus.self, from: statusWithFuture)
        try verify(decodedStatus.capabilities.contains(.multiAgentV1), "MA unknown fields tolerated on status")

        // Late replies splice into their original round rather than appending after newer rounds.
        let twoRounds = Data(#"{"type":"multi_agent","result":{"op":"history","revision":"2","items":[{"id":"r1","round":"r1","origin":"owner","text":"first","attachments":[],"has_activity":false},{"id":"r2","round":"r2","origin":"owner","text":"second","attachments":[],"has_activity":false}]}}"#.utf8)
        let lateReply = Data(#"{"type":"multi_agent","result":{"op":"changes","revision":"3","more":false,"items":[{"id":"d1","round":"r1","origin":"reply","author":"a1","text":"late answer","attachments":[],"has_activity":false}]}}"#.utf8)
        var spliced = AgentTimeline()
        spliced.prepend(try AgentResult<AgentHistory>.decode(twoRounds, expecting: .history))
        guard case let .changes(lateItems, lateRev, _) = try AgentResult<AgentChanges>.decode(lateReply, expecting: .changes) else {
            throw CheckFailed(description: "MA late reply decode")
        }
        spliced.merge(lateItems, revision: lateRev)
        try verify(spliced.entries.map(\.key) == ["owner:r1", "reply:d1", "owner:r2"], "MA late reply splices into its original round")

        // Work status labels and pairing code normalization.
        try verify(unknown.statusLabel(online: true) == "Result unknown", "MA unknown status label")
        try verify(approval.statusLabel(online: true) == "Approval required", "MA approval status label")
        try verify(PairingCode.normalize(" abcd2345 ") == "ABCD-2345", "MA pairing code normalization")

        // WorkspaceAgent.routable requires the chat feature.
        let noChat = Data(#"{"id":"nochat","username":"nochat","display_name":"No Chat","about":"","manual":false,"status":"active","revision":"1","generation":"1","backend":"acp","online":true,"features":["history"],"commands":[]}"#.utf8)
        try verify(!(try decoder.decode(WorkspaceAgent.self, from: noChat)).routable, "MA agent without chat feature is not routable")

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
        // Approval drafts are blocked without triggering the slash command menu; >8000 chars blocked too.
        workspace.drafts[scope]?.intent = .auto
        workspace.setText("/approve once", scope: scope)
        try verify(workspace.routingPrompt(scope) == nil && !workspace.canSendAgentDraft(scope), "MA approval draft blocked cleanly")
        workspace.setText(String(repeating: "a", count: Workspace.agentMessageLimit + 1), scope: scope)
        try verify(!workspace.canSendAgentDraft(scope), "MA 8000-character limit enforced")

        // mentionText rendering and attachment capability validation.
        workspace.setText("check status", scope: scope)
        workspace.drafts[scope]?.intent = .all
        try verify(workspace.mentionText(for: workspace.draft(scope)) == "@all check status", "MA @all prefix")
        workspace.drafts[scope]?.intent = .mention([atlas.id])
        try verify(workspace.mentionText(for: workspace.draft(scope)) == "@atlas check status", "MA @username prefix")

        let legacy = Data(#"{"type":"multi_agent","result":{"op":"history","revision":"3","items":[{"id":"same","round":"same","origin":"owner","text":"question","attachments":[],"has_activity":false},{"id":"same","round":"same","origin":"reply","text":"answer","attachments":[],"has_activity":true}]}}"#.utf8)
        var imported = AgentTimeline()
        let history = try AgentResult<AgentHistory>.decode(legacy, expecting: .history)
        imported.prepend(history)
        imported.merge(history.items, revision: "4")
        try verify(imported.entries.map(\.key) == ["owner:same", "reply:same"], "MA migrated opener and reply keep distinct identity")
        let mentions = Data(#"{"type":"multi_agent","result":{"op":"roster","revision":"1","items":[{"id":"a1","username":"one","display_name":"Echo","about":"","manual":false,"status":"active","revision":"2","generation":"4","backend":"acp","online":false,"features":["chat"],"commands":[]},{"id":"a2","username":"two","display_name":"Echo","about":"","manual":false,"status":"active","revision":"1","generation":"2","backend":"hermes","online":true,"features":["chat","attachments"],"commands":[]}]}}"#.utf8)
        workspace.agents.roster = try AgentResult<AgentRoster>.decode(mentions, expecting: .roster).items
        workspace.setText("@two", scope: scope)
        workspace.drafts[scope]?.intent = .auto
        try verify(workspace.routingPrompt(scope) == .mentions && workspace.draft(scope).text == "@two", "MA plain-text names do not route or alter drafts")
        workspace.drafts[scope]?.intent = .all
        try verify(workspace.routingPrompt(scope) == nil, "MA explicit broadcast reaches mention-only members")
        // Attachment check fails if recipient lacks attachments capability.
        workspace.drafts[scope]?.attachments = [NativeAttachment(id: "f1", filename: "a.txt", mime: "text/plain", kind: "file", size: 4)]
        try verify(workspace.routingPrompt(scope) == .mentions, "MA attachments rejected when recipient lacks capability")
        workspace.drafts[scope]?.attachments = []
        workspace.drafts[scope]?.intent = .mention(["a2"])
        workspace.agents.conversations = [AgentConversation(id: chat.id, title: chat.title, revision: "10", activitySeq: "10", channel: "general", dm: nil, members: ["a1"], archived: false, pinned: false, hidden: false)]
        try verify(workspace.routingPrompt(scope) == .mentions, "MA old mention cannot silently re-invite removed member")
        workspace.drafts[scope]?.invitations.insert("a2")
        try verify(workspace.routingPrompt(scope) == nil, "MA explicit invitation allowed")
        // Single-member thread allows leading / with auto intent.
        workspace.drafts[scope]?.intent = .auto
        workspace.setText("/status", scope: scope)
        try verify(workspace.routingPrompt(scope) == nil, "MA single-member slash allowed with auto intent")
        // Multi-agent inboxThreads preserves agentInbox title and channel.
        workspace.capabilities = [.multiAgentV1]
        workspace.inbox = [InboxEntry(request: "d1", chat: chat.id, channel: "Direct messages", unread: true, title: "Echo @one · Deleted agent", preview: "Final answer")]
        try verify(workspace.inboxThreads.first?.title == "Echo @one · Deleted agent" && workspace.inboxThreads.first?.category == "Direct messages", "MA inbox preserves formatted title and channel")
        workspace.clearWorkspace(keepDrafts: false)
        try verify(workspace.agents.roster.isEmpty && workspace.drafts.isEmpty, "MA session exit clears identity and draft state")
    }
}
