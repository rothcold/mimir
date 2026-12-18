import Foundation

extension IOSNoiseHarness {
    /// Drives the knowledge view model over verified Noise against the synthetic hosted fixture.
    @MainActor static func hostedKnowledge(command: (String) async throws -> Void, workspace: Workspace) async throws {
        let global = "00000000-0000-4000-b000-000000000001"
        try await command("capabilities/knowledge")
        await reverify(workspace)
        try verify(workspace.knowledgeAvailable && workspace.screen == .workspace, "official session advertises knowledge")
        let knowledge = workspace.knowledge

        await workspace.navigate(.knowledge)
        let groups = knowledge.groups
        try verify(groups.global.count == 1 && groups.current.map(\.name) == ["Hermes · atlas-test"]
                   && groups.unbound.map(\.name) == ["Hermes · old-laptop"] && knowledge.pending.count == 2,
                   "libraries split into global, current Agent and unbound, with pending items")
        try verify(groups.current[0].head == nil && groups.global[0].cloneUrl.hasPrefix("ssh://git@"), "empty library and clone address")

        try await offlinePages(command: command, owner: workspace, library: global)
        try await offlineAuthorization(command: command, owner: workspace, library: global)
        try await command("knowledge/reset")
        try await knowledgeLimits(command: command, workspace: workspace, global: global, empty: groups.current[0].id)
        try await knowledgeLinks(command: command, workspace: workspace, library: groups.current[0].id)
        await workspace.browse(library: global)
        try verify(knowledge.listing?.items.map(\.path) == ["archive", "notes", "work", "b.md"], "root lists folders first")
        await workspace.toggleKnowledgeFolder("work")
        try verify(knowledge.folders["work"]?.items.map(\.name) == ["README.md", "gate.md", "release-checklist.md"], "folder lists its files")

        await workspace.openKnowledgeFile(library: global, path: "work/README.md")
        guard let opened = knowledge.editor, case .published(let head) = opened.publish else {
            throw CheckFailed(description: "Opened file is not published")
        }
        try verify(knowledge.route == .file && !knowledge.editing && knowledge.history.isEmpty, "file opens for reading")
        await workspace.showKnowledgeHistory()
        try verify(!knowledge.history.isEmpty, "history loads on request")
        knowledge.editor?.edit(text: opened.text + "- Get sign-off.\n")
        try verify(knowledge.editor?.publish == .unpublished, "typing is unpublished")
        await workspace.saveKnowledge()
        guard case .published(let saved)? = knowledge.editor?.publish, saved != head else {
            throw CheckFailed(description: "Save did not publish one commit: \(workspace.message ?? "")")
        }
        try verify(knowledge.editor?.awaitingReceipt == false && !(knowledge.editor?.isDirty ?? true), "save receipt clears the request")

        // Another client moves main; this editor's next save must not overwrite it.
        try await asPeer(workspace) { other in
            guard case .saved = try await other.knowledge(.save(request: UUID().uuidString.lowercased(), library: global, base: saved,
                                                                changes: [.write(path: "work/other.md", content: .inline(text: "x\n"))])) else {
                throw CheckFailed(description: "Peer save")
            }
        }
        knowledge.editor?.edit(text: "stale base\n")
        await workspace.saveKnowledge()
        guard case .needsResolution? = knowledge.editor?.publish else { throw CheckFailed(description: "Stale save was not held for resolution") }

        await workspace.search("发布", library: nil)
        try verify(knowledge.route == .search && knowledge.hits.contains { $0.path == "notes/发布规范.md" && $0.line == nil },
                   "CJK name search returns a path match")
        await workspace.search("回归测试", library: global)
        try verify(knowledge.hits.count == 1 && knowledge.hits[0].line == 2 && knowledge.hits[0].library == global
                   && knowledge.hits[0].commit.count == 40, "CJK text search returns library, path, line and commit")

        await workspace.knowledgeBack()
        await workspace.openKnowledgeHome()
        await workspace.openPending()
        await workspace.openProposal("00000000-0000-4000-b000-0000000000f1")
        try verify(knowledge.proposal?.changes.count == 2, "proposal lists its file changes")
        await workspace.loadProposalDiff(path: "work/release-checklist.md")
        try verify(knowledge.proposal?.diffs["work/release-checklist.md"]?.isEmpty == false, "proposal diff loads")
        try await command("knowledge/disk-full")
        await workspace.decideProposal(approve: true)
        try verify(knowledge.proposal != nil && knowledge.decision == nil && !knowledge.decisionLost
                   && workspace.message == "Workspace limit exceeded Nothing was published.", "disk quota refuses approval without losing review")
        try await command("knowledge/disk-ready")
        await workspace.decideProposal(approve: true)
        try verify(knowledge.proposal == nil && !knowledge.pending.contains { $0.kind == .proposal }, "approval applies once")

        try await knowledgeResolution(workspace, global: global, command: command)
        try await knowledgeSettings(command: command, workspace: workspace)
        try await command("capabilities/hosted")
        await reverify(workspace)
        try verify(!workspace.knowledgeAvailable, "knowledge hidden when not advertised")
        print("Hosted knowledge: limits, drafts, links, CJK search, proposals, merge previews, Git keys and pairing passed")
    }

    @MainActor private static func offlinePages(command: (String) async throws -> Void, owner: Workspace, library: String) async throws {
        guard let selection = owner.selection else { throw CheckFailed(description: "Missing test selection") }
        let store = FixtureCredentialStore()
        let app = Workspace(store: store, preferences: owner.preferences)
        await app.establish(selection)
        await app.signInPassword(username: "fixture-owner", password: " fixture password ", name: "Offline reader")
        await app.openKnowledgeHome()
        await app.browse(library: library)
        let work = "work/README.md"
        let archive = "archive/README.md"
        let state = app.knowledge
        await app.toggleKnowledgeFolder("work")
        await app.toggleKnowledgeFolder("archive")
        await app.openKnowledgeFile(library: library, path: work)
        state.editor?.edit(text: "Work draft")
        await app.showFileTree()
        try verify(state.expanded == ["archive", "work"] && state.selectedPath == work, "same revision keeps sibling folders and selection")
        await app.openKnowledgeFile(library: library, path: archive)
        try verify(!state.editing && state.editor?.text.contains("Archived release notes") == true, "a new route starts in its own reader")
        state.editor?.edit(text: "Archive draft")
        await app.showFileTree()
        await app.toggleKnowledgeFolder("work")
        await app.search("release", library: library)
        await app.openKnowledgeFile(library: library, path: work)
        await app.showFileTree()
        try verify(state.visiblePages.map(\.path).contains(work) && state.selectedPath == work && state.expanded.count == 2,
                   "search reveals a closed ancestor without collapsing siblings")
        try verify(state.visiblePages.contains { $0.path == "work/release-checklist.md" }, "second page of a pinned folder")
        // Root, archive and two pages of work, including the search round trip.
        try await command("knowledge/listings/4")
        await app.openKnowledgeFile(library: library, path: work)
        guard let base = state.editor?.base, let cache = state.cache, let device = app.device else {
            throw CheckFailed(description: "Missing cached enrollment")
        }
        try await command("knowledge/offline")
        await app.refresh()
        try verify(app.screen == .workspace && app.offline && state.editor?.text == "Work draft", "disconnect preserves the document")
        state.editor?.edit(text: "Offline edit")
        app.suspendForBackground()
        let restarted = Workspace(store: store, preferences: owner.preferences)
        await restarted.establish(selection)
        let restored = restarted.knowledge
        try verify(restarted.offline && restarted.screen == .workspace && restarted.device?.id == device.id, "offline restart restores this enrollment")
        await restarted.browse(library: library)
        await restarted.toggleKnowledgeFolder("notes")
        try verify(restored.notice?.contains("not cached") == true && !restored.expanded.contains("notes"), "uncached folder is not empty")
        await restarted.toggleKnowledgeFolder("archive")
        await restarted.openKnowledgeFile(library: library, path: archive)
        try verify(restored.editor?.text == "Archive draft" && !restored.editing, "same basename has a separate persistent draft")
        await restarted.showFileTree()
        await restarted.toggleKnowledgeFolder("work")
        await restarted.openKnowledgeFile(library: library, path: work)
        try verify(restored.editor?.text == "Offline edit" && restored.editor?.base == base, "cold read keeps the original commit")
        await restarted.saveKnowledge()
        try await command("knowledge/saves/0")
        try await command("knowledge/online")
        restarted.showOfflineNotice = false
        restarted.nextReconnect = .now
        await restarted.tick()
        try verify(!restarted.offline && restored.editor?.text == "Offline edit", "dismissed notice does not stop pinned reconnect")
        try await command("knowledge/saves/0")
        try await command("knowledge/merge-next")
        await restarted.saveKnowledge()
        try await command("knowledge/saves/1")
        let merged = cache.read("file:\(library):\(work)", as: KnowledgeCache.File.self)
        try verify(merged?.text == "Offline edit\nPeer addition.\n" && restored.editor?.text == merged?.text
                   && restored.editor?.publishedCommit == merged?.commit, "the reader and cache use the committed merge, not submitted text")
        await restarted.showFileTree()
        await restarted.openKnowledgeFile(library: library, path: archive)
        try verify(restored.newerVersion && restored.editor?.base == base && restored.editor?.text == "Archive draft",
                   "a newer version warns without silently rebasing another draft")
        await restarted.signOut()
        try verify(cache.read("device", as: Device.self) == nil && cache.read("file:\(library):\(work)", as: KnowledgeCache.File.self) == nil
                   && restored.folders.isEmpty && restored.editor == nil, "sign-out clears scoped pages and documents")
        print("Knowledge: persistent tree, scoped offline restart, explicit publish, merge readback and sign-out passed")
    }

    @MainActor private static func offlineAuthorization(command: (String) async throws -> Void, owner: Workspace, library: String) async throws {
        guard let selection = owner.selection else { throw CheckFailed(description: "Missing peer endpoint") }
        let store = FixtureCredentialStore()
        let reader = Workspace(store: store, preferences: owner.preferences)
        await reader.establish(selection)
        await reader.signInPassword(username: "fixture-owner", password: " fixture password ", name: "Revocable reader")
        await reader.openKnowledgeHome()
        await reader.browse(library: library)
        await reader.openKnowledgeFile(library: library, path: "b.md")
        guard let device = reader.device, let cache = reader.knowledge.cache else {
            throw CheckFailed(description: "Missing revocable enrollment")
        }
        reader.knowledge.editor?.edit(text: "private synthetic draft")
        reader.knowledge.flushDraft()
        await reader.changeServer()
        try verify(reader.knowledge.editor == nil && reader.knowledge.folders.isEmpty, "server change clears in-memory navigation")
        try await command("knowledge/offline")
        let expired = Device(id: device.id, name: device.name, createdAt: device.createdAt, expiresAt: 1, kind: device.kind, lastActiveAt: nil)
        try verify(cache.write("device", expired), "seed expired enrollment")
        let cold = Workspace(store: store, preferences: owner.preferences)
        await cold.establish(selection)
        try verify(cold.screen != .workspace && cold.knowledge.cache == nil, "expired enrollment cannot restore offline content")
        try verify(cache.write("device", device), "restore live enrollment")
        await reader.establish(selection)
        try verify(reader.offline && reader.knowledge.librariesLoaded, "cached enrollment before revocation")
        try await command("knowledge/online")
        await owner.revoke(device.id)
        await reader.reconnect()
        try verify(reader.screen == .signIn && reader.knowledge.cache == nil && reader.knowledge.libraries.isEmpty
                   && cache.read("device", as: Device.self) == nil && cache.read("draft:\(library):file:b.md", as: KnowledgeEditSession.self) == nil,
                   "confirmed revocation removes the enrollment cache, including unpublished drafts")
    }

    @MainActor private static func knowledgeResolution(_ workspace: Workspace, global: String,
                                                       command: (String) async throws -> Void) async throws {
        let knowledge = workspace.knowledge
        let conflictID = "00000000-0000-4000-b000-0000000000f2"
        await workspace.openConflict(conflictID)
        await workspace.openConflictFile("work/gate.md")
        guard let file = knowledge.conflictFile, file.regions.count == 1, file.currentText != nil, file.candidateText != nil,
              file.draft == nil, file.regionChoices == nil else {
            throw CheckFailed(description: "Conflict file did not load its region and texts")
        }
        try verify(knowledge.conflict?.ready == false, "publish waits for every file")
        await workspace.resolveConflictFile(.content(content: .inline(text: String(repeating: "a", count: 524_289))))
        try verify(workspace.message == "work/gate.md is larger than 512 KiB." && knowledge.conflictFile?.draft == nil,
                   "oversized manual resolution is not staged")
        // Main moves while the regions are on screen: the choice is refused and the file reloads.
        try await asPeer(workspace) { other in
            guard case .saved = try await other.knowledge(.save(request: UUID().uuidString.lowercased(), library: global, base: file.current,
                                                                changes: [.write(path: "work/moved.md", content: .inline(text: "x\n"))])) else {
                throw CheckFailed(description: "Peer save on main")
            }
        }
        knowledge.conflictFile?.choices[0] = .current
        await workspace.resolveConflictRegions()
        guard let reloaded = knowledge.conflictFile, reloaded.current != file.current, reloaded.current == knowledge.conflict?.current,
              reloaded.draft == nil, reloaded.regionChoices == nil else {
            throw CheckFailed(description: "A stale region choice was not refused and reloaded: \(workspace.message ?? "")")
        }
        try verify(workspace.message == nil && knowledge.notice?.contains("Review this file again") == true,
                   "the user is told to review the file again")
        // Both sides changed line 5; only the Agent changed line 10. The client sends only the choice.
        knowledge.conflictFile?.choices[0] = .current
        await workspace.resolveConflictRegions()
        guard let built = knowledge.conflictFile, case .regions(let choices, _, _, _)? = built.draft, choices == [.current],
              let text = built.draftText else {
            throw CheckFailed(description: "Region choice did not produce a server draft: \(workspace.message ?? "")")
        }
        let lines = text.split(separator: "\n", omittingEmptySubsequences: false)
        try verify(lines.count == 19 && lines[4] == "- Step 5 on main." && lines[9] == "- Step 10 by the Agent.",
                   "the server-built draft keeps the Agent's line 10 next to the chosen region")
        try verify(built.choices == [.current], "saved choices show as chosen")
        await workspace.openConflictFile("archive/README.md")
        await workspace.resolveConflictFile(.current)
        try verify(knowledge.conflict?.ready == true, "all files resolved")
        await workspace.publishResolution()
        try verify(knowledge.conflict != nil && workspace.message == nil, "publish needs a merge preview first")

        try await command("knowledge/disk-full")
        await workspace.previewResolution()
        try verify(knowledge.resolutionPreview == nil && workspace.message == "Workspace limit exceeded Nothing was published.",
                   "disk limit prevents a merge preview")
        try await command("knowledge/disk-ready")
        // The final review is the whole merge, including b.md, which only the Agent changed.
        await workspace.previewResolution()
        guard let first = knowledge.resolutionPreview,
              let agentOnly = first.changes.first(where: { $0.path == "b.md" }),
              let resolved = first.changes.first(where: { $0.path == "work/gate.md" }) else {
            throw CheckFailed(description: "Merge preview did not list every changed file: \(workspace.message ?? "")")
        }
        try verify(first.automatic(agentOnly) && !first.automatic(resolved), "b.md is labeled as merged automatically")
        await workspace.loadResolutionDiff(path: "b.md")
        try verify(knowledge.resolutionPreview?.diffs["b.md"]?.flatMap(\.lines)
                    .contains { $0.kind == .added && $0.text == "Shared note, updated by the Agent." } == true,
                   "the automatic merge shows its diff against main")

        // Another device changes the draft after this preview: the shown preview is refused and replaced.
        try await asPeer(workspace) { other in
            _ = try await other.knowledge(.resolveFile(id: conflictID, path: "work/gate.md", current: first.current,
                                                       resolution: .regions(choices: [.candidate])))
        }
        await workspace.publishResolution()
        guard let second = knowledge.resolutionPreview, second.preview != first.preview, knowledge.conflict != nil,
              knowledge.publishRequest == nil else {
            throw CheckFailed(description: "A changed draft was not sent back for a new review: \(workspace.message ?? "")")
        }
        try verify(workspace.message == nil && knowledge.notice?.contains("Nothing was published") == true,
                   "nothing is published until the new preview is confirmed")
        try await command("knowledge/disk-full")
        await workspace.publishResolution()
        try verify(knowledge.resolutionPreview == second && knowledge.publishRequest == nil
                   && workspace.message == "Workspace limit exceeded Nothing was published.", "refusal keeps the reviewed preview")
        try await command("knowledge/disk-ready")
        await workspace.publishResolution()
        try verify(knowledge.conflict == nil && knowledge.notice?.hasPrefix("Resolution published") == true,
                   "the confirmed new preview is published: \(workspace.message ?? "")")

    }

    @MainActor private static func knowledgeSettings(command: (String) async throws -> Void, workspace: Workspace) async throws {
        let knowledge = workspace.knowledge
        // A global library without a formal commit reviews its first proposal against the empty tree.
        try await command("knowledge/empty-global")
        await workspace.openKnowledgeHome()
        await workspace.openPending()
        await workspace.openProposal("00000000-0000-4000-b000-0000000000f3")
        guard let empty = knowledge.proposal, empty.current.isEmpty, empty.result != nil, empty.changes.count == 2,
              empty.changes.allSatisfy({ $0.change == .added }) else {
            throw CheckFailed(description: "Empty-library proposal did not list its files as added: \(workspace.message ?? "")")
        }
        await workspace.loadProposalDiff(path: "notes/first.md")
        try verify(knowledge.proposal?.diffs["notes/first.md"]?.flatMap(\.lines).allSatisfy { $0.kind == .added } == true,
                   "every line of the first proposal is added")
        await workspace.decideProposal(approve: true)
        try verify(knowledge.proposal == nil && workspace.message == nil && knowledge.pending.isEmpty,
                   "approval against the empty library sends an empty current: \(workspace.message ?? "")")

        await workspace.navigate(.settings)
        try verify(knowledge.keysLoaded && knowledge.keys.count == 1 && knowledge.hostKeys.count == 1, "Settings 10 lists keys")
        let refused = await workspace.addGitKey("-----BEGIN OPENSSH PRIVATE KEY-----\nb3BlbnNzaC1rZXktdjE=\n-----END OPENSSH PRIVATE KEY-----")
        try verify(!refused && knowledge.keys.count == 1, "private key never sent")
        try await command("knowledge/key-adds/0")
        let added = await workspace.addGitKey("ssh-ed25519 AAAAC3NzaC1lZDI1NTE5AAAAISyntheticPublicKeyBodyForFixture01 phone@example.invalid")
        try verify(added && knowledge.keys.count == 2, "public key added")
        if let key = knowledge.keys.last { await workspace.removeGitKey(key.id) }
        try verify(knowledge.keys.count == 1, "key removed")
        // The list reached ten on a different device between viewing the list and submitting.
        try await command("knowledge/full-keys")
        let extra = "ssh-ed25519 SyntheticBodyOverLimit extra"
        let refusedByServer = await workspace.addGitKey(extra)
        try verify(!refusedByServer && knowledge.keyRequest == nil && knowledge.keys.count == 10
                   && knowledge.keyNotice == "You can add up to 10 keys. Remove one first." && workspace.message == nil,
                   "the server limit refreshes personal keys and explains how to proceed")
        let refusedLocally = await workspace.addGitKey(extra)
        try verify(!refusedLocally && knowledge.keyRequest == nil && knowledge.keys.count == 10, "a full list prevents an eleventh key")

        try await command("knowledge/key-adds/2")
        try await knowledgePairing(command: command, workspace: workspace)
    }

    @MainActor private static func knowledgePairing(command: (String) async throws -> Void, workspace: Workspace) async throws {
        let knowledge = workspace.knowledge
        // Pairing requires an explicit library choice; a bound library is replaced only on explicit confirmation.
        try await command("pair-code/KMNP-2345/kb-host")
        let pairing = HermesPairing(workspace: workspace, code: "KMNP-2345")
        try await settle(pairing) { $0.preview != nil }
        try verify(pairing.needsLibraryChoice && !pairing.canAllow && pairing.libraries?.map(\.name) == ["Hermes · atlas-test", "Hermes · old-laptop"],
                   "pairing lists Agent libraries and waits for a choice")
        await pairing.act(.allow)
        try verify(pairing.preview != nil && !pairing.submitted, "allow without a library choice sends nothing")
        let bound = "00000000-0000-4000-b000-000000000002"
        pairing.libraryChoice = .existing(id: bound, replace: true)
        await pairing.act(.allow)
        try await settle(pairing) { $0.status != nil }
        try verify(pairing.status == .waiting, "allowed with the confirmed library replacement")
        try await command("pair-activate")
        await workspace.navigate(.settings)
        try verify(workspace.agentConnection?.bound == true, "agent connected for the Connect panel checks")
        try verify(knowledge.agent?.key == .registered && knowledge.agent?.access == true, "Connect panel shows the agent key")
        let generation = workspace.agentConnection?.generation
        let keys = knowledge.keys
        await workspace.regenerateAgentKey()
        try verify(knowledge.agent?.key == .waiting && knowledge.agent?.library == bound, "regenerate waits without changing the library")
        await workspace.setAgentKnowledgeAccess(false)
        try verify(knowledge.agent?.access == false, "knowledge access can be turned off separately")
        await workspace.setAgentKnowledgeAccess(true)
        await workspace.navigate(.settings)
        try verify(knowledge.agent?.access == true && knowledge.agent?.library == bound && knowledge.keys == keys
                   && workspace.agentConnection?.bound == true && workspace.agentConnection?.generation == generation,
                   "restore preserves the connection, bound library and personal keys")
        try await command("pair-code/JKLM-2345/kb-host")
        let cancel = HermesPairing(workspace: workspace, code: "JKLM-2345")
        try await settle(cancel) { $0.preview != nil }
        try verify(!cancel.canAllow && cancel.libraryChoice == nil, "matching instance name does not inherit a library")
        cancel.libraryChoice = .new
        await cancel.act(.allow)
        try await settle(cancel) { $0.status == .waiting }
        await cancel.act(.cancel)
        await workspace.openKnowledgeHome()
        try verify(knowledge.groups.current.first?.id == bound && knowledge.libraries.count == 3, "cancel before activation keeps binding")
        for (code, choice) in [("MPQR-2345", KnowledgePairChoiceInput.new),
                               ("PQRS-2345", .existing(id: "00000000-0000-4000-b000-000000000003", replace: false))] {
            try await command("pair-code/\(code)/kb-host")
            let next = HermesPairing(workspace: workspace, code: code)
            try await settle(next) { $0.preview != nil }
            next.libraryChoice = choice
            await next.act(.allow)
            try await settle(next) { $0.status == .waiting }
            try await command("pair-activate")
            await workspace.openKnowledgeHome()
            try verify(knowledge.groups.current.count == 1 && knowledge.libraries.count == 4, "one binding after activation")
            switch choice {
            case .new: try verify(knowledge.groups.current[0].head == nil && knowledge.groups.current[0].id != bound, "new empty library")
            case .existing(let id, _): try verify(knowledge.groups.current[0].id == id, "link the chosen unbound library")
            }
        }
    }

    @MainActor private static func knowledgeLinks(command: (String) async throws -> Void, workspace: Workspace, library: String) async throws {
        let state = workspace.knowledge
        let dir = FileManager.default.temporaryDirectory.appending(path: UUID().uuidString)
        try FileManager.default.createDirectory(at: dir, withIntermediateDirectories: false)
        defer { try? FileManager.default.removeItem(at: dir) }
        let source = dir.appending(path: "notes.pdf")
        try Data(repeating: 42, count: 98_345).write(to: source)
        workspace.newKnowledgeFile(library: library)
        state.editor?.edit(text: "# Links\n[mistake](mimir://attachment/00000000-0000-4000-b000-000000001234)", path: "links.md")
        let cursor = await workspace.attachToKnowledgeFile(source, at: NSRange(location: 8, length: 0))
        try verify(cursor != nil && state.editor?.text.hasPrefix("# Links\n[notes.pdf](mimir://attachment/") == true && state.links == nil,
                   "Noise upload inserts a link but does not grant a reference before publishing")
        await workspace.saveKnowledge()
        guard let head = state.editor?.publishedCommit, let linked = state.links, let items = linked.references else {
            throw CheckFailed(description: "Missing committed links")
        }
        try verify(linked.commit == head && items.count == 2 && items[0].attachment?.filename == "notes.pdf"
                   && items[0].attachment?.size == 98_345 && items[1].attachment == nil, "valid and invalid links on the formal version")
        try await command("knowledge/rebuilding")
        await workspace.knowledgeBack()
        await workspace.openKnowledgeFile(library: library, path: "links.md")
        try verify(state.links?.rebuilding == true && state.links?.commit == head && state.editor?.text.contains("notes.pdf") == true,
                   "missing links during rebuild do not hide the published document")
        state.editor?.edit(text: "local draft", path: "renamed.md")
        let draft = state.editor
        try await command("knowledge/ready")
        await workspace.refreshKnowledgeLinks()
        try verify(state.links == linked && state.editor == draft, "refresh uses original path and preserves unpublished text and move")
        try await asPeer(workspace) { peer in
            _ = try await peer.knowledge(.save(request: UUID().uuidString.lowercased(), library: library, base: head,
                                                changes: [.write(path: "links.md", content: .inline(text: "no links"))]))
        }
        await workspace.refreshKnowledgeLinks()
        try verify(state.links?.references == [] && state.links?.commit != head && state.editor == draft,
                   "refresh drops removed references without rebasing the draft when main moves")
        state.editor?.discard()
        await workspace.openKnowledgeHome()
    }

    @MainActor private static func knowledgeLimits(command: (String) async throws -> Void, workspace: Workspace,
                                                   global: String, empty: String) async throws {
        let state = workspace.knowledge
        let query = "release"
        for (action, notice) in [("search-timeout", "The search took too long. Use more specific words."),
                                 ("search-rate", "Too many searches. Wait a moment and try again.")] {
            try await command("knowledge/\(action)")
            await workspace.search(query, library: global)
            try verify(state.route == .search && state.searchError == notice && state.query == query && state.searchLibrary == global
                       && state.searched == nil && state.hitsNext == nil && workspace.message == nil, "a failed search is not an empty result")
        }
        await workspace.search(state.query, library: state.searchLibrary)
        try verify(state.searchError == nil && state.searched == query && !state.hits.isEmpty, "explicit search retry succeeds")
        await workspace.openKnowledgeHome()
        workspace.newKnowledgeFile(library: empty)
        state.editor?.edit(text: String(repeating: "a", count: 512 * 1024 + 1), path: "large.md")
        await workspace.saveKnowledge()
        try verify(state.editor?.rejection == "large.md is larger than 512 KiB. Nothing was published."
                   && state.editor?.receiptLost == false, "oversize text is never staged")
        let folder = FileManager.default.temporaryDirectory.appending(path: UUID().uuidString)
        try FileManager.default.createDirectory(at: folder, withIntermediateDirectories: false)
        defer { try? FileManager.default.removeItem(at: folder) }
        let file = folder.appending(path: "note.md")
        let archive = folder.appending(path: "notes.zip")
        try Data("synthetic attachment".utf8).write(to: file)
        let zip = Process()
        zip.executableURL = URL(filePath: "/usr/bin/zip")
        zip.currentDirectoryURL = folder
        try FileManager.default.createDirectory(at: folder.appending(path: "archive"), withIntermediateDirectories: false)
        try Data("old note".utf8).write(to: folder.appending(path: "archive/note.md"))
        try Data([0, 255]).write(to: folder.appending(path: "photo.bin"))
        zip.arguments = ["-q", "notes.zip", "note.md", "archive/note.md", "photo.bin"]
        try zip.run()
        zip.waitUntilExit()
        try verify(zip.terminationStatus == 0, "create synthetic ZIP")
        let large = folder.appending(path: "large.zip")
        try Data([0]).write(to: large)
        let handle = try FileHandle(forWritingTo: large)
        try handle.truncate(atOffset: Workspace.importLimit + 1)
        try handle.close()
        state.editor?.edit(text: "keep draft", path: "note.md")
        let cursor = NSRange(location: 0, length: 0)
        let oversized = await workspace.attachToKnowledgeFile(large, at: cursor)
        try verify(oversized == nil && state.editor?.attachmentError == "File exceeds the transfer limit.", "25 MiB attachment cap")
        try await command("knowledge/attachment-limit")
        let denied = await workspace.attachToKnowledgeFile(file, at: cursor)
        try verify(denied == nil && state.editor?.attachmentError == "Workspace limit exceeded" && state.editor?.text == "keep draft",
                   "attachment rejection inserts no link")
        await workspace.knowledgeBack()
        await workspace.importArchive(large, library: empty)
        try verify(state.importing == nil && state.importError == "The ZIP archive is larger than 32 MiB.", "ZIP size checked before upload")
        try await command("knowledge/import-limit")
        await workspace.importArchive(archive, library: empty)
        await workspace.confirmImport()
        try verify(state.importing == nil && state.route == .libraries && state.importError == KnowledgeLimits.preview,
                   "refused ZIP preview cannot be confirmed")
        // Counts: search, save, upload, preview, confirm, add key. No automatic retries or local oversize uploads.
        try await command("knowledge/counts/3/0/2/1/0/0")
        await workspace.openKnowledgeHome()
        try verify(state.library(empty)?.head == nil, "no commit for failed preview")
        workspace.newKnowledgeFile(library: empty)
        try verify(state.editor?.text == "keep draft", "new file draft restored")
        await workspace.saveKnowledge()
        guard let first = state.editor?.publishedCommit else { throw CheckFailed(description: "Create in empty library") }
        await workspace.showKnowledgeHistory()
        guard let latest = state.history.first else { throw CheckFailed(description: "No saved file history") }
        await workspace.showCommitDiff(latest)
        try verify(state.commitDiff?.commit.id == first, "recent commit has the published version")
        state.editor?.edit(path: "moved.md")
        await workspace.saveKnowledge()
        guard let moved = state.editor?.publishedCommit, moved != first else { throw CheckFailed(description: "Move note") }
        await workspace.knowledgeBack()
        await workspace.browse(library: empty)
        try verify(state.listing?.items.map(\.path) == ["moved.md"] && state.listing?.commit == moved, "move keeps one path")
        await workspace.openKnowledgeFile(library: empty, path: "moved.md")
        state.editor?.edit(text: "unpublished synthetic text")
        try await command("knowledge/save-limit")
        await workspace.saveKnowledge()
        try verify(state.editor?.publish == .unpublished && state.editor?.rejection == "Workspace limit exceeded Nothing was published."
                   && state.editor?.receiptLost == false && state.editor?.request == nil, "tree limit is not a lost receipt")
        await workspace.knowledgeBack()
        await workspace.openKnowledgeFile(library: global, path: "b.md")
        await workspace.openKnowledgeFile(library: empty, path: "moved.md")
        try verify(state.editor?.text == "unpublished synthetic text" && state.editor?.base == moved, "reopening preserves original base")
        try await command("knowledge/counts/3/3/2/1/0/0")
        await workspace.saveKnowledge()
        guard let published = state.editor?.publishedCommit, published != moved else { throw CheckFailed(description: "Fresh save ID") }
        try await command("knowledge/disk-full")
        state.editor?.edit(text: "blocked by disk quota")
        await workspace.saveKnowledge()
        try verify(state.editor?.rejection == "Workspace limit exceeded Nothing was published." && state.editor?.publish == .unpublished,
                   "disk and account quotas refuse writes")
        state.editor?.discard()
        await workspace.openKnowledgeFile(library: empty, path: "moved.md")
        try verify(state.editor?.publishedCommit == published && state.editor?.text == "unpublished synthetic text", "read while full")
        await workspace.saveKnowledge(delete: true)
        await workspace.browse(library: empty)
        try verify(state.listing?.items.isEmpty == true && state.listing?.commit != published, "pure deletion while full")
        try await command("knowledge/disk-ready")
        await workspace.openKnowledgeHome()
        try await knowledgeImport(archive, library: empty, workspace: workspace, command: command)
        try await command("knowledge/counts/3/6/4/3/1/0")
    }

    @MainActor private static func knowledgeImport(_ archive: URL, library: String, workspace: Workspace,
                                                   command: (String) async throws -> Void) async throws {
        let state = workspace.knowledge
        let before = state.library(library)?.head
        await workspace.importArchive(archive, library: library)
        try verify(state.route == .importPreview && state.importing?.base == before && state.importing?.summary.added.map(\.path) == ["note.md", "archive/note.md"]
                   && state.importing?.summary.skipped.first?.rule == .binary && state.importError == nil, "a new archive can be previewed after rejection")
        await workspace.cancelImport()
        await workspace.openKnowledgeHome()
        try verify(state.importing == nil && state.library(library)?.head == before, "cancel leaves the head unchanged")
        await workspace.importArchive(archive, library: library)
        try await command("knowledge/disk-full")
        await workspace.confirmImport()
        try verify(state.importing != nil && state.importing?.request == nil && workspace.message == "Workspace limit exceeded Nothing was published.",
                   "a refused confirmation does not become a receipt retry")
        try await command("knowledge/disk-ready")
        await workspace.confirmImport()
        await workspace.confirmImport()
        await workspace.openKnowledgeFile(library: library, path: "note.md")
        await workspace.showKnowledgeHistory()
        try verify(state.editor?.text == "synthetic attachment" && state.history.first?.parents.first == before,
                   "one confirmed preview publishes one new commit")
        await workspace.openKnowledgeFile(library: library, path: "archive/note.md")
        try verify(state.editor?.text == "old note", "same name in a different folder stays distinct")
        await workspace.browse(library: library)
        try verify(state.listing?.items.map(\.path) == ["archive", "note.md"], "skipped binary absent from listing")
        await workspace.openKnowledgeHome()
    }

    /// Runs `body` as a second signed-in device of the same account.
    @MainActor private static func asPeer(_ workspace: Workspace, _ body: (NativeAPI) async throws -> Void) async throws {
        guard let selection = workspace.selection else { throw CheckFailed(description: "No selection") }
        let other = NativeAPI(selection: selection)
        try await other.connect()
        _ = try await other.loginPassword(username: "fixture-owner", password: " fixture password ", name: "Knowledge peer")
        try await body(other)
        try await other.perform(.logout)
        await other.close()
    }

    @MainActor private static func reverify(_ workspace: Workspace) async {
        await workspace.api?.close()
        workspace.screen = .reconnect
        await workspace.reconnect()
    }
}
