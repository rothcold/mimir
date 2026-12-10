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

        await workspace.browse(library: global)
        try verify(knowledge.listing?.items.map(\.path) == ["archive", "notes", "work", "b.md"], "root lists folders first")
        await workspace.browse(library: global, path: "work")
        try verify(knowledge.listing?.items.map(\.name) == ["README.md", "gate.md", "release-checklist.md"], "folder lists its files")

        await workspace.openKnowledgeFile(library: global, path: "work/README.md")
        guard let opened = knowledge.editor, case .published(let head) = opened.publish else {
            throw CheckFailed(description: "Opened file is not published")
        }
        try verify(knowledge.route == .file && !knowledge.history.isEmpty, "file opens with recent commits")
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
        await workspace.decideProposal(approve: true)
        try verify(knowledge.proposal == nil && !knowledge.pending.contains { $0.kind == .proposal }, "approval applies once")

        let conflictID = "00000000-0000-4000-b000-0000000000f2"
        await workspace.openConflict(conflictID)
        await workspace.openConflictFile("work/gate.md")
        guard let file = knowledge.conflictFile, file.regions.count == 1, file.currentText != nil, file.candidateText != nil,
              file.draft == nil, file.regionChoices == nil else {
            throw CheckFailed(description: "Conflict file did not load its region and texts")
        }
        try verify(knowledge.conflict?.ready == false, "publish waits for every file")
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
        await workspace.publishResolution()
        try verify(knowledge.conflict == nil && knowledge.notice?.hasPrefix("Resolution published") == true,
                   "the confirmed new preview is published: \(workspace.message ?? "")")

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
        let added = await workspace.addGitKey("ssh-ed25519 AAAAC3NzaC1lZDI1NTE5AAAAISyntheticPublicKeyBodyForFixture01 phone@example.invalid")
        try verify(added && knowledge.keys.count == 2, "public key added")
        if let key = knowledge.keys.last { await workspace.removeGitKey(key.id) }
        try verify(knowledge.keys.count == 1, "key removed")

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
        do {
            try verify(knowledge.agent?.key == .registered && knowledge.agent?.access == true, "Connect panel shows the agent key")
            await workspace.regenerateAgentKey()
            try verify(knowledge.agent?.key == .waiting, "regenerate revokes and waits for the agent")
            await workspace.setAgentKnowledgeAccess(false)
            try verify(knowledge.agent?.access == false, "knowledge access can be turned off separately")
        }

        try await command("capabilities/hosted")
        await reverify(workspace)
        try verify(!workspace.knowledgeAvailable, "knowledge hidden when not advertised")
        print("Hosted knowledge: libraries, browse, save receipts, stale base, CJK search, proposal, server-built conflict regions, merge preview, empty-library proposal and Git keys passed")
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
