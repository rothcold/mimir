import Foundation

extension IOSNoiseHarness {
    /// View-model rules for Mimir knowledge: the publish state machine, request reuse after a lost
    /// receipt, import grouping, proposal binding and private key rejection.
    @MainActor static func knowledgeUnitTests() async throws {
        try editSessionStates()
        try offlineEditing()
        try cachedFolders()
        try quotaRules()
        try importAndDecisions()
        try await privateKeysStayLocal()
        try knowledgeVectors()
        try conflictRules()
        try attachmentReferences()
        print("Knowledge view-model rules and wire vectors passed")
    }

    @MainActor private static func offlineEditing() throws {
        let selection = try ServerSelection(address: "127.0.0.1:8768", pin: String(repeating: "01", count: 32))
        let cache = KnowledgeCache(selection: selection, credential: Data(UUID().uuidString.utf8))
        defer { cache.clear() }
        let state = KnowledgeBase()
        state.cache = cache
        state.openEditor(.init(library: "lib", path: "work/README.md", commit: "base", text: "old"))
        state.editor?.edit(text: "local draft")
        state.flushDraft()
        let fresh = KnowledgeEditSession(library: "lib", path: "work/README.md", commit: "latest", text: "new")
        let other = KnowledgeCache(selection: selection, credential: Data(UUID().uuidString.utf8))
        try verify(other.read(fresh.draftKey, as: KnowledgeEditSession.self) == nil, "another enrollment cannot read this draft")
        let restored = KnowledgeBase()
        restored.cache = cache
        restored.openEditor(fresh)
        try verify(restored.editor?.text == "local draft" && restored.editor?.base == "base" && !restored.editing,
                   "a relaunch restores the draft for reading without changing its base")
        restored.editor?.discard()
        try verify(cache.read(fresh.draftKey, as: KnowledgeEditSession.self) == nil, "discard removes the local draft")
    }

    @MainActor private static func cachedFolders() throws {
        let secret = Data(UUID().uuidString.utf8)
        let pin = String(repeating: "01", count: 32)
        let selection = try ServerSelection(address: "127.0.0.1:8768", pin: pin, official: true)
        let cache = KnowledgeCache(selection: selection, credential: secret)
        defer { cache.clear() }
        let state = KnowledgeBase()
        state.cache = cache
        state.libraries = [.init(id: "lib", kind: .global, name: "Global", bound: false,
                                 head: "c1", updatedAt: nil, cloneUrl: "")]
        let entry = KnowledgeEntry(path: "work", kind: .directory, size: nil)
        let legacy = KnowledgeCache.Folder(commit: "c1", items: [.init(entry)], complete: nil)
        try verify(cache.write("tree:lib:", legacy) && state.restoreListing(library: "lib", path: "")
                   && state.listing?.partial == true, "a legacy cache cannot claim the directory is complete")
        let differentPin = try ServerSelection(address: "127.0.0.1:8768", pin: String(repeating: "02", count: 32), official: true)
        let differentHost = try ServerSelection(address: "127.0.0.1:9999", pin: pin, official: true)
        for other in [differentPin, differentHost] {
            let scoped = KnowledgeCache(selection: other, credential: secret)
            try verify(scoped.read("tree:lib:", as: KnowledgeCache.Folder.self) == nil, "cache requires the same pin and endpoint")
        }
        state.storeFolder(.init(library: "lib", path: "", commit: "c1", items: [entry]))
        state.storeFolder(.init(library: "lib", path: "work", commit: "c1", items: [.init(path: "work/a", kind: .file, size: 1)]))
        state.expanded.insert("work")
        state.selectedPath = "work/a"
        try verify(state.visiblePages.map(\.path) == ["work", "work/a"], "the expanded tree includes the child")
        state.storeFolder(.init(library: "lib", path: "", commit: "c2", items: [entry]))
        try verify(state.expanded.isEmpty && state.selectedPath == nil && !state.restoreListing(library: "lib", path: "work")
                   && state.visiblePages.map(\.path) == ["work"], "a newer root never mixes in older children")
    }

    private static func editSessionStates() throws {
        var ids = ["r1", "r2", "r3", "r4"].makeIterator()
        let next = { ids.next() ?? "unexpected" }
        var file = KnowledgeEditSession(library: "lib", path: "work/README.md", commit: "c0", text: "a\n")
        try verify(file.publish == .published(commit: "c0") && !file.isDirty && file.changes.isEmpty, "opened file is published")
        try verify(file.beginSave(newID: next) == nil, "nothing to save without a change")

        file.edit(text: "a\nb\n")
        try verify(file.publish == .unpublished && file.isDirty, "typing makes the file unpublished")
        let first = file.beginSave(newID: next)
        try verify(first == .save(request: "r1", library: "lib", base: "c0",
                                  changes: [.write(path: "work/README.md", content: .inline(text: "a\nb\n"))]), "one save with base and request")
        try verify(file.beginSave(newID: next) == nil, "no second save while the first is unanswered")
        file.edit(text: "ignored")
        try verify(file.text == "a\nb\n", "no edits while a save is unanswered")

        let staged = KnowledgeCall.save(request: "r1", library: "lib", base: "c0",
                                        changes: [.write(path: "work/README.md", content: .staged(upload: "u1"))])
        file.sent(staged)
        let cached = try JSONEncoder().encode(file)
        file = try JSONDecoder().decode(KnowledgeEditSession.self, from: cached)
        file.lostReceipt()
        try verify(file.receiptLost && file.beginSave(newID: next) == staged, "lost receipt retries the same request and staged changes")
        file.finish(.saved(library: "other", commit: "x"))
        try verify(file.receiptLost && file.awaitingReceipt, "an answer for another library is not this save's receipt")
        try verify(file.beginSave(newID: next) == staged, "still the same request")
        file.finish(.saved(library: "lib", commit: "c1"))
        try verify(file.publish == .published(commit: "c1") && file.base == "c1" && !file.isDirty && !file.awaitingReceipt,
                   "saved file is published at the new commit")

        file.edit(path: "archive/README.md")
        try verify(file.changes == [.move(from: "work/README.md", to: "archive/README.md")], "rename without text change is one move")
        file.edit(text: "c\n")
        let moved = file.beginSave(newID: next)
        try verify(moved == .save(request: "r2", library: "lib", base: "c1", changes: [
            .move(from: "work/README.md", to: "archive/README.md"), .write(path: "archive/README.md", content: .inline(text: "c\n")),
        ]), "a new change gets a new request ID")
        file.rejected()
        try verify(!file.awaitingReceipt && file.publish == .unpublished, "a rejection keeps the unpublished change")
        _ = file.beginSave(newID: next)
        file.finish(.needsResolution(library: "lib", pending: "p1"))
        try verify(file.publish == .needsResolution(pending: "p1") && !file.awaitingReceipt, "a conflicting base needs resolution")
        file.edit(text: "d\n")
        try verify(file.publish == .needsResolution(pending: "p1") && file.beginSave(newID: next) == nil,
                   "needs resolution stays distinct and does not save again")

        var created = KnowledgeEditSession(library: "lib", directory: "notes", base: nil)
        try verify(created.publish == .unpublished && created.path == "notes/untitled.md", "new file starts unpublished")
        created.edit(text: "hello\n", path: "notes/hello.md")
        try verify(created.beginSave(newID: { "n1" }) == .save(request: "n1", library: "lib", base: nil,
                                                                changes: [.write(path: "notes/hello.md", content: .inline(text: "hello\n"))]),
                   "a new file in an empty library has no base")

        var doomed = KnowledgeEditSession(library: "lib", path: "old.md", commit: "c5", text: "x")
        try verify(doomed.beginSave(delete: true, newID: { "d1" }) == .save(request: "d1", library: "lib", base: "c5",
                                                                             changes: [.delete(path: "old.md")]), "delete is one save")
        doomed.finish(.saved(library: "lib", commit: "c6"))
        try verify(!doomed.isPublishedFile && doomed.publish == .published(commit: "c6"), "deleted file leaves the library")
    }

    @MainActor private static func quotaRules() throws {
        try verify(KnowledgeLimits.search(.rateLimited) == "Too many searches. Wait a moment and try again."
                   && KnowledgeLimits.search(.limit) == "The search took too long. Use more specific words."
                   && KnowledgeLimits.search(.unauthorized) == nil, "only search limits replace the server error")
        let boundary = String(repeating: "é", count: 256 * 1024)
        try KnowledgeLimits.checkText(boundary, path: "a.md")
        do {
            try KnowledgeLimits.checkText(boundary + "a", path: "a.md")
            throw CheckFailed(description: "Accepted more than 512 KiB")
        } catch APIError.rejected(.limit, let detail) {
            try verify(detail == "a.md is larger than 512 KiB.", "the UTF-8 byte limit names the path only")
        }
        let state = KnowledgeBase()
        let file = KnowledgeEditSession(library: "a", path: "note.md", commit: "c0", text: "published")
        state.openEditor(file)
        state.editor?.edit(text: "private draft", path: "move.md")
        _ = state.editor?.beginSave(newID: { "denied" })
        state.editor?.rejected(limit: "Workspace limit exceeded")
        state.openEditor(.init(library: "b", path: "note.md", commit: "c1", text: "other"))
        try verify(state.editor?.text == "other", "same path in another library has no draft")
        state.openEditor(.init(library: "a", path: "note.md", commit: "c2", text: "peer"))
        guard var draft = state.editor else { throw CheckFailed(description: "Lost rejected draft") }
        try verify(draft.publish == .unpublished && draft.base == "c0" && draft.path == "move.md" && draft.text == "private draft"
                   && !draft.awaitingReceipt && !draft.receiptLost && draft.rejection == "Workspace limit exceeded Nothing was published.",
                   "tree and disk rejection preserve the draft and original base without offering a receipt retry")
        draft.discard()
        try verify(draft.rejection == nil && draft.beginSave(delete: true, newID: { "delete" }) == .save(
            request: "delete", library: "a", base: "c0", changes: [.delete(path: "note.md")]), "pure deletion remains available")
        state.openEditor(.init(library: "b", directory: "", base: nil))
        state.reset()
        state.openEditor(file)
        try verify(state.editor == file, "sign-out drops all drafts")

        let url = FileManager.default.temporaryDirectory.appending(path: UUID().uuidString)
        defer { try? FileManager.default.removeItem(at: url) }
        try Data([1]).write(to: url)
        let handle = try FileHandle(forWritingTo: url)
        defer { try? handle.close() }
        for (limit, message) in [(Workspace.importLimit, KnowledgeLimits.archive), (Workspace.knowledgeAttachmentLimit, KnowledgeLimits.attachment)] {
            try handle.truncate(atOffset: limit)
            let accepted = try AttachmentInput(url: URL(filePath: url.path), limit: limit, oversized: message)
            try verify(accepted.size == limit, "exact transfer limit is allowed")
            try accepted.handle.close()
            try handle.truncate(atOffset: limit + 1)
            do {
                _ = try AttachmentInput(url: URL(filePath: url.path), limit: limit, oversized: message)
                throw CheckFailed(description: "Oversized transfer accepted")
            } catch APIError.rejected(.limit, let detail) {
                try verify(detail == message, "oversized archive and attachment fail before upload")
            }
        }
        try verify(KnowledgeLimits.preview.contains("Nothing was written.") && KnowledgeLimits.keyCount == 10
                   && KnowledgeLimits.keys == "You can add up to 10 keys. Remove one first.", "import and personal key limits")
    }

    private static func importAndDecisions() throws {
        let entries: [KnowledgeImportEntry] = [
            .init(path: "work/README.md", action: .add, rule: nil),
            .init(path: "archive/README.md", action: .add, rule: .unresolvedLink),
            .init(path: "README.md", action: .skip, rule: .collision),
            .init(path: "Readme.md", action: .skip, rule: .caseCollision),
            .init(path: "photo.jpg", action: .skip, rule: .binary),
            .init(path: "empty", action: .skip, rule: .emptyDirectory),
        ]
        let summary = KnowledgeImportSummary(entries)
        try verify(summary.added.map(\.path) == ["work/README.md"] && summary.unresolvedLinks.map(\.path) == ["archive/README.md"]
                   && summary.collisions.count == 2 && summary.skipped.map(\.path) == ["photo.jpg", "empty"],
                   "import preview groups files, collisions, links and skipped entries")

        let first = KnowledgeProposalDecision.next(id: "p", proposal: "b", current: "m1", approve: true, previous: nil, newID: { "d1" })
        try verify(first.call == .decideProposal(request: "d1", id: "p", proposal: "b", current: "m1", approve: true), "decision binds commits")
        let retried = KnowledgeProposalDecision.next(id: "p", proposal: "b", current: "m1", approve: true, previous: first, newID: { "d2" })
        try verify(retried.request == "d1", "a lost decision retries with the same request")
        let moved = KnowledgeProposalDecision.next(id: "p", proposal: "b", current: "m2", approve: true, previous: first, newID: { "d3" })
        try verify(moved.request == "d3" && moved.current == "m2", "a moved baseline is a new decision")
        let rejected = KnowledgeProposalDecision.next(id: "p", proposal: "b", current: "m1", approve: false, previous: first, newID: { "d4" })
        try verify(rejected.request == "d4", "a different decision is a new request")

        let groups = knowledgeLibraryGroups(libraries: [
            .init(id: "a", kind: .agent, name: "old", bound: false, head: nil, updatedAt: nil, cloneUrl: ""),
            .init(id: "g", kind: .global, name: "Global", bound: false, head: nil, updatedAt: nil, cloneUrl: ""),
            .init(id: "b", kind: .agent, name: "now", bound: true, head: nil, updatedAt: nil, cloneUrl: ""),
        ])
        try verify(groups.global.map(\.id) == ["g"] && groups.current.map(\.id) == ["b"] && groups.unbound.map(\.id) == ["a"],
                   "libraries split into global, current Agent and unbound")
    }

    @MainActor private static func privateKeysStayLocal() async throws {
        let openssh = "-----BEGIN OPENSSH PRIVATE KEY-----\nb3BlbnNzaC1rZXktdjEAAAAABG5vbmU=\n-----END OPENSSH PRIVATE KEY-----\n"
        for input in [openssh, "-----BEGIN EC PRIVATE KEY-----", "openssh-key-v1 pasted body"] {
            try verify(GitKeyInput.problem(input) == "This is a private key. Upload only the .pub public key.", "reject private key input")
        }
        try verify(GitKeyInput.problem("  \n") != nil && GitKeyInput.problem("ssh-ed25519 AAAAC3Nza laptop") == nil, "public key input")
        let suite = "org.rothcold.agent.ios-knowledge-\(UUID().uuidString.lowercased())"
        guard let preferences = UserDefaults(suiteName: suite) else { throw CheckFailed(description: "Disposable preferences") }
        defer { preferences.removePersistentDomain(forName: suite) }
        let workspace = Workspace(store: FixtureCredentialStore(), preferences: preferences,
                                  officialConfig: OfficialServerConfig(info: [:], environment: [:]))
        let marker = UUID().uuidString
        for raw in [openssh, Data("openssh-key-v1\0".utf8).base64EncodedString()] {
            let added = await workspace.addGitKey(raw + marker)
            try verify(!added && workspace.knowledge.keyRequest == nil && workspace.knowledge.keyNotice == GitKeyInput.problem(openssh),
                       "a private key is refused before any request is prepared")
            let stored = try PropertyListSerialization.data(fromPropertyList: preferences.persistentDomain(forName: suite) ?? [:],
                                                            format: .xml, options: 0)
            try verify(stored.range(of: Data(marker.utf8)) == nil && workspace.message == nil, "no synthetic key in preferences or errors")
        }
    }

    /// Region choices are sent only when every region has one, and the merge preview labels files
    /// that were not in conflict as merged automatically.
    private static func conflictRules() throws {
        let region = KnowledgeConflictRegion(base: .init(start: 5, count: 1), current: .init(start: 5, count: 1),
                                             candidate: .init(start: 5, count: 1))
        var file = KnowledgeBase.ConflictFile(path: "work/gate.md", kind: .content, current: "c1", regions: [region, region],
                                              draft: nil, choices: [nil, nil])
        try verify(file.regionChoices == nil, "no regions resolution until every region is chosen")
        file.choices = [.current, nil]
        try verify(file.regionChoices == nil, "a partly chosen file sends nothing")
        file.choices = [.current, .candidate]
        try verify(file.regionChoices == [.current, .candidate], "one choice per region, in order")
        let json = try JSONSerialization.jsonObject(with: knowledgeRequest(call: .resolveFile(
            id: "p", path: file.path, current: file.current, resolution: .regions(choices: [.current])))) as? NSDictionary
        try verify(json?.isEqual(to: ["type": "knowledge_resolve_file", "id": "p", "path": "work/gate.md", "current": "c1",
                                      "resolution": ["type": "regions", "choices": ["current"]]]) == true,
                   "a region choice carries the commit it was made on and no file text")

        var conflict = KnowledgeBase.Conflict(id: "p", library: "l", base: "c0", current: "c1", candidate: "c2",
                                              files: [.init(path: "work/gate.md", kind: .content, resolved: false)])
        try verify(!conflict.ready, "an unresolved file blocks the preview")
        conflict.files[0] = .init(path: "work/gate.md", kind: .content, resolved: true)
        try verify(conflict.ready, "every file resolved")
        conflict.files = []
        try verify(conflict.ready, "after main moves, a merge with no conflicting file can be previewed")

        let preview = KnowledgeBase.ResolutionPreview(id: "p", library: "l", current: "c1", candidate: "c2", preview: "m1",
                                                       conflicted: ["work/gate.md"])
        try verify(preview.automatic(.init(path: "b.md", change: .modified, previous: nil))
                   && !preview.automatic(.init(path: "work/gate.md", change: .modified, previous: nil))
                   && !preview.automatic(.init(path: "work/gate-2.md", change: .renamed, previous: "work/gate.md")),
                   "files outside the conflict are labeled as merged automatically")
    }

    /// An uploaded attachment is inserted at the cursor as an image or a link, with its name escaped.
    private static func attachmentReferences() throws {
        let rebuilding = KnowledgeBase.Links(commit: "abcdef123", references: nil)
        let empty = KnowledgeBase.Links(commit: rebuilding.commit, references: [])
        let invalid = KnowledgeBase.Links(commit: rebuilding.commit, references: [.init(id: "unlinked", attachment: nil)])
        try verify(rebuilding.rebuilding && rebuilding.heading == "Attachment references · abcdef1" && !empty.rebuilding
                   && !invalid.rebuilding && empty != invalid, "missing, empty and invalid links are distinct at the same version")
        let image = knowledgeAttachmentMarkdown(filename: "a[1].png", id: "i1", kind: "image")
        let file = knowledgeAttachmentMarkdown(filename: "notes\\v2.pdf", id: "i2", kind: "file")
        try verify(image == "![a\\[1\\].png](mimir://attachment/i1)" && file == "[notes\\\\v2.pdf](mimir://attachment/i2)",
                   "image and file references escape brackets and backslashes")
        var editor = KnowledgeEditSession(library: "lib", path: "a.md", commit: "c0", text: "# 标题\nend\n")
        let cursor = editor.insert(image, at: NSRange(location: 5, length: 0))
        try verify(editor.text == "# 标题\n\(image)end\n" && cursor == NSRange(location: 5 + (image as NSString).length, length: 0)
                   && editor.publish == .unpublished, "the reference replaces the selection at a UTF-16 cursor")
        let replaced = editor.insert(file, at: NSRange(location: 0, length: 4))
        try verify(editor.text.hasPrefix(file + "\n") && replaced?.location == (file as NSString).length, "a selection is replaced")
        _ = editor.insert("x", at: NSRange(location: 10_000, length: 3))
        try verify(editor.text.hasSuffix("end\nx"), "an out-of-range cursor inserts at the end")
        _ = editor.beginSave(newID: { "s1" })
        try verify(editor.insert("y", at: NSRange(location: 0, length: 0)) == nil && !editor.text.hasPrefix("y"),
                   "no insertion while a save is unanswered")
    }

    private static func knowledgeVectors() throws {
        let url = URL(filePath: "server/noise-protocol/vectors/host-knowledge-v1.json")
        guard let vectors = try JSONSerialization.jsonObject(with: Data(contentsOf: url)) as? [String: [[String: Any]]],
              let requests = vectors["requests"], let outcomes = vectors["outcomes"] else { throw CheckFailed(description: "Missing knowledge vectors") }
        let save = try JSONSerialization.jsonObject(with: knowledgeRequest(call: .save(
            request: "00000000-0000-4000-8000-0000000000c1", library: "00000000-0000-4000-8000-0000000000a1", base: nil,
            changes: [.write(path: "README.md", content: .inline(text: "# 发布规范\n"))]))) as? NSDictionary
        guard let expected = requests.first(where: { $0["type"] as? String == "knowledge_save" }) else {
            throw CheckFailed(description: "Missing save vector")
        }
        try verify(save?.isEqual(to: expected) == true, "Swift save call matches the wire vector")
        let status = try JSONDecoder().decode(ServiceStatus.self, from: JSONSerialization.data(withJSONObject: outcomes[0]))
        try verify(status.capabilities.contains(.knowledgeBaseV1), "knowledge capability decodes")
        let regions = try JSONSerialization.jsonObject(with: knowledgeRequest(call: .resolveFile(
            id: "00000000-0000-4000-8000-0000000000f2", path: "work/README.md", current: String(repeating: "2", count: 40),
            resolution: .regions(choices: [.current, .candidate])))) as? NSDictionary
        try verify(requests.contains { regions?.isEqual(to: $0) == true }, "Swift region resolve call matches the wire vector")
        for outcome in outcomes.dropFirst() {
            _ = try knowledgeOutcome(json: JSONSerialization.data(withJSONObject: outcome))
        }
        try verify((try? knowledgeOutcome(json: JSONSerialization.data(withJSONObject: outcomes[0]))) == nil,
                   "a non-knowledge outcome is not accepted as knowledge")
    }
}
