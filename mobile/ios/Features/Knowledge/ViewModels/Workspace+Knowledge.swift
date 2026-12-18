import Foundation

/// Mimir knowledge operations. Each runs as one workspace request; uncertain saves and decisions
/// keep their request ID so a retry cannot publish twice.
extension Workspace {
    var knowledgeAvailable: Bool { isOfficialSession && supports(.knowledgeBaseV1) }

    private func newRequestID() -> String { UUID().uuidString.lowercased() }
    /// D12: one import archive is at most 32 MiB.
    static let importLimit: UInt64 = 32 * 1024 * 1024
    /// D10: one knowledge attachment is at most 25 MiB.
    static let knowledgeAttachmentLimit: UInt64 = 25 * 1024 * 1024

    // MARK: Libraries and browsing

    func refreshKnowledge(_ api: NativeAPI) async throws {
        guard knowledgeAvailable else { return }
        switch knowledge.route {
        case .libraries:
            try await loadLibraries(api)
            try await loadPending(api, append: false)
        case .pending:
            try await loadPending(api, append: false)
        case .browse(let library):
            let selection = knowledge.selectedPath
            try await loadLibraries(api)
            let changed = knowledge.listing == nil
            try await prepareTree(api, library: library, selected: changed ? selection : nil)
            if let selection, changed, knowledge.visiblePages.contains(where: { $0.path == selection }) {
                knowledge.selectedPath = selection
                knowledge.revealPath = selection
            }
        case .file:
            if let editor = knowledge.editor, let path = editor.originalPath {
                try await loadLibraries(api)
                if knowledge.library(editor.library)?.head != knowledge.links?.commit || knowledge.publishedReadPending {
                    try await loadDocument(api, library: editor.library, path: path, refreshing: true)
                }
            }
        default: break
        }
    }

    private func loadLibraries(_ api: NativeAPI) async throws {
        guard case .libraries(let libraries) = try await api.knowledge(.libraries) else { throw APIError.incompatible }
        if let tree = knowledge.listing, !libraries.contains(where: { $0.id == tree.library && $0.head == tree.commit }) {
            knowledge.clearTree()
        }
        knowledge.libraries = libraries
        knowledge.librariesLoaded = true
        knowledge.cache?.write("libraries", libraries.map(KnowledgeCache.Library.init))
    }

    func openKnowledgeHome() async {
        knowledge.notice = nil
        knowledge.importError = nil
        knowledge.flushDraft()
        knowledge.routes = [.libraries]
        if offline { panel = .knowledge; return }
        if panel == .knowledge { await use { try await refreshKnowledge($0) } }
        else { await navigate(.knowledge) }
    }

    func knowledgeBack() async {
        let leaving = knowledge.route
        knowledge.pop()
        if offline { return }
        if leaving == .importPreview, let preview = knowledge.importing, preview.request == nil {
            await use { api in
                _ = try await api.knowledge(.importCancel(preview: preview.preview))
                knowledge.importing = nil
            }
        }
        await use { try await refreshKnowledge($0) }
    }

    func showFileTree() async {
        guard let editor = knowledge.editor else { return }
        await browse(library: editor.library, selected: editor.originalPath)
        knowledge.flushDraft()
    }

    func browse(library: String, selected: String? = nil) async {
        knowledge.notice = nil
        knowledge.importError = nil
        if offline {
            if knowledge.listing?.library != library && !knowledge.restoreListing(library: library, path: "") {
                knowledge.notice = "This folder is not cached on this device."
                return
            }
            if let selected { revealCachedPath(selected, library: library) }
        } else {
            await use { api in try await prepareTree(api, library: library, selected: selected) }
        }
        guard knowledge.listing?.library == library else { return }
        if let selected {
            if knowledge.selectedPath != selected { knowledge.revealPath = selected }
            knowledge.selectedPath = selected
        }
        knowledge.routes = [.libraries, .browse(library: library)]
    }

    private func revealCachedPath(_ selected: String, library: String) {
        var path = ""
        for part in selected.split(separator: "/").dropLast() {
            path = path.isEmpty ? String(part) : "\(path)/\(part)"
            if knowledge.folders[path] == nil && !knowledge.restoreListing(library: library, path: path) {
                knowledge.notice = "This folder is not cached on this device."
                return
            }
            knowledge.expanded.insert(path)
        }
    }

    /// A root read picks a revision. Every expanded folder and page must belong to that revision.
    private func fetchFolder(_ api: NativeAPI, library: String, path: String, commit: String?) async throws -> KnowledgeBase.Listing {
        var rows: [KnowledgeEntry] = []
        var revision = commit
        var cursor: String?
        repeat {
            guard case .entries(let id, let head, let listed, let items, let next) =
                    try await api.knowledge(.list(library: library, path: path, commit: revision, after: cursor)),
                  id == library, listed == path, revision == nil || head == revision else { throw APIError.incompatible }
            rows += items
            revision = head
            cursor = next
        } while cursor != nil
        return .init(library: library, path: path, commit: revision, items: rows)
    }

    private func prepareTree(_ api: NativeAPI, library: String, selected: String?) async throws {
        if knowledge.listing?.library != library || knowledge.listing?.partial == true {
            let root = try await fetchFolder(api, library: library, path: "", commit: nil)
            if root.commit != knowledge.library(library)?.head { try await loadLibraries(api) }
            knowledge.storeFolder(root)
        }
        guard let head = knowledge.listing?.commit else { return }
        for path in knowledge.expanded where knowledge.folders[path]?.partial == true {
            knowledge.storeFolder(try await fetchFolder(api, library: library, path: path, commit: head))
        }
        guard let selected else { return }
        var parent = ""
        for part in selected.split(separator: "/").dropLast() {
            let path = parent.isEmpty ? String(part) : "\(parent)/\(part)"
            guard knowledge.folders[parent]?.items.contains(where: { $0.path == path && $0.kind == .directory }) == true else { return }
            if knowledge.folders[path] == nil || knowledge.folders[path]?.partial == true {
                knowledge.storeFolder(try await fetchFolder(api, library: library, path: path, commit: head))
            }
            knowledge.expanded.insert(path)
            parent = path
        }
    }

    func toggleKnowledgeFolder(_ path: String) async {
        guard let root = knowledge.listing, let commit = root.commit else { return }
        knowledge.notice = nil
        if knowledge.expanded.remove(path) != nil { return }
        if knowledge.folders[path] == nil || (!offline && knowledge.folders[path]?.partial == true) {
            if offline {
                guard knowledge.restoreListing(library: root.library, path: path) else {
                    knowledge.notice = "This folder is not cached on this device."
                    return
                }
            } else {
                await use { api in
                    let folder = try await fetchFolder(api, library: root.library, path: path, commit: commit)
                    guard knowledge.listing?.library == root.library, knowledge.listing?.commit == commit else { return }
                    knowledge.storeFolder(folder)
                }
            }
        }
        if knowledge.folders[path] != nil { knowledge.expanded.insert(path) }
    }

    func search(_ query: String, library: String?, after: String? = nil) async {
        let trimmed = query.trimmingCharacters(in: .whitespacesAndNewlines)
        guard !trimmed.isEmpty else { return }
        await use { api in
            knowledge.searchError = nil
            if after == nil {
                knowledge.query = query
                knowledge.searchLibrary = library
                knowledge.searched = nil
                knowledge.hits = []
                knowledge.hitsNext = nil
            }
            do {
                guard case .search(let items, let next) = try await api.knowledge(.search(library: library, query: trimmed, after: after)) else {
                    throw APIError.incompatible
                }
                knowledge.hits += items
                knowledge.hitsNext = next
                knowledge.searched = trimmed
            } catch APIError.rejected(let code, let detail) {
                guard let error = KnowledgeLimits.search(code) else { throw APIError.rejected(code, detail) }
                knowledge.searchError = error
            }
            if knowledge.route != .search { knowledge.push(.search) }
        }
    }

    func loadMoreHits() async {
        guard let query = knowledge.searched, let after = knowledge.hitsNext else { return }
        await search(query, library: knowledge.searchLibrary, after: after)
    }

    // MARK: Editor

    private func loadDocument(_ api: NativeAPI, library: String, path: String, refreshing: Bool = false,
                              at revision: String? = nil) async throws {
        let result: KnowledgeOutcome
        do { result = try await api.knowledge(.read(library: library, path: path, commit: revision)) }
        catch APIError.rejected(.missing, _) {
            knowledge.cache?.remove("file:\(library):\(path)")
            throw APIError.rejected(.missing, "This file does not exist at the current version.")
        }
        guard case .file(let id, let read, let commit, _, let text, let download, let references) = result,
              id == library, read == path, revision == nil || revision == commit else { throw APIError.incompatible }
        let body: String
        if let text { body = text }
        else if let download { body = try await api.knowledgeText(download: download) }
        else { throw APIError.incompatible }
        if let root = knowledge.listing, root.library == library && root.commit != commit {
            knowledge.clearTree()
        }
        knowledge.cache?.write("file:\(library):\(path)", KnowledgeCache.File(commit: commit, text: body))
        if refreshing {
            guard knowledge.route == .file, knowledge.editor?.library == library, knowledge.editor?.originalPath == path else { return }
        }
        if !refreshing || (!knowledge.editing && knowledge.editor?.isDirty == false && knowledge.editor?.awaitingReceipt == false) {
            knowledge.openEditor(.init(library: library, path: path, commit: commit, text: body))
        }
        knowledge.links = .init(commit: commit, references: references)
    }

    func refreshKnowledgeDocument(_ api: NativeAPI) async throws {
        guard knowledgeAvailable else { return }
        // refreshWorkspace has already checked the head on the folder and document routes.
        switch knowledge.route {
        case .browse, .file, .libraries: break
        default: try await loadLibraries(api)
        }
    }

    func openKnowledgeFile(library: String, path: String) async {
        let fromTree = knowledge.route == .browse(library: library)
        if offline {
            guard let file = knowledge.cache?.read("file:\(library):\(path)", as: KnowledgeCache.File.self) else {
                knowledge.notice = "This file is not cached on this device."
                return
            }
            knowledge.openEditor(.init(library: library, path: path, commit: file.commit, text: file.text))
            knowledge.links = nil
            if knowledge.route != .file { knowledge.push(.file) }
        } else {
            await use { api in
                try await loadDocument(api, library: library, path: path)
                if knowledge.route != .file { knowledge.push(.file) }
            }
        }
        if fromTree && knowledge.route == .file { knowledge.selectedPath = path }
    }

    func showKnowledgeHistory() async {
        knowledge.commitDiff = nil
        await use { try await loadFileHistory($0) }
    }

    func newKnowledgeFile(library: String, directory: String = "") {
        let base = knowledge.library(library)?.head
        knowledge.openEditor(.init(library: library, directory: directory, base: base))
        knowledge.links = nil
        knowledge.history = []
        knowledge.commitDiff = nil
        if knowledge.route != .file { knowledge.push(.file) }
    }

    func refreshKnowledgeLinks() async {
        guard let editor = knowledge.editor, let path = editor.originalPath else { return }
        await use { try await loadDocument($0, library: editor.library, path: path, refreshing: true) }
    }

    private func loadFileHistory(_ api: NativeAPI) async throws {
        guard let editor = knowledge.editor, editor.isPublishedFile else { knowledge.history = []; return }
        guard case .log(_, let items, _) = try await api.knowledge(.log(library: editor.library, path: editor.originalPath, after: nil)) else {
            throw APIError.incompatible
        }
        knowledge.history = Array(items.prefix(5))
    }

    func showCommitDiff(_ commit: KnowledgeCommit) async {
        guard let editor = knowledge.editor else { return }
        guard let parent = commit.parents.first else {
            knowledge.commitDiff = (commit, [])
            return
        }
        await use { api in
            guard case .diff(_, _, _, _, let hunks) = try await api.knowledge(
                .diff(library: editor.library, base: parent, head: commit.id, path: editor.originalPath ?? editor.normalizedPath)) else { throw APIError.incompatible }
            knowledge.commitDiff = (commit, hunks)
        }
    }

    /// One explicit Save is one `knowledge_save`; after a lost receipt it resends the same request.
    func saveKnowledge(delete: Bool = false) async {
        await use { api in
            guard let original = knowledge.editor, var call = knowledge.editor?.beginSave(delete: delete) else { return }
            let library = original.library
            let deleting = knowledge.editor?.deleting == true
            do {
                call = try await stageTexts(call, library: library, api: api)
                knowledge.editor?.sent(call)
                let outcome = try await api.knowledge(call)
                knowledge.editor?.finish(outcome)
            } catch APIError.rejected(.limit, let detail) {
                knowledge.editor?.rejected(limit: detail)
                return
            } catch APIError.rejected(let code, let detail) where code != .storage {
                knowledge.editor?.rejected()
                throw APIError.rejected(code, detail)
            } catch {
                knowledge.editor?.lostReceipt()
                throw error
            }
            if case .needsResolution? = knowledge.editor?.publish { knowledge.editing = false }
            guard let saved = knowledge.editor, let commit = saved.publishedCommit else { return }
            knowledge.links = nil
            knowledge.editing = false
            knowledge.history = []
            knowledge.cache?.remove(original.draftKey)
            if let path = original.originalPath { knowledge.cache?.remove("file:\(library):\(path)") }
            if knowledge.listing?.library == library { knowledge.clearTree() }
            if deleting {
                knowledge.editor = nil
                knowledge.routes = [.libraries, .browse(library: library)]
                knowledge.notice = "File deleted. One commit was published."
            } else {
                // A clean three-way merge can differ from the submitted text. Never label our input as the Git result.
                knowledge.publishedReadPending = true
                try await loadDocument(api, library: library, path: saved.normalizedPath, at: commit)
            }
            try await loadLibraries(api)
            try await prepareTree(api, library: library, selected: deleting ? nil : saved.normalizedPath)
        }
    }

    /// Uploads a file for the open library and inserts its `mimir://attachment/<id>` reference at
    /// `range`. Returns the cursor after the reference. The file is linked when the text is saved.
    func attachToKnowledgeFile(_ url: URL, at range: NSRange) async -> NSRange? {
        guard let editor = knowledge.editor, !editor.awaitingReceipt else { return nil }
        var cursor: NSRange?
        await use(transfer: true) { api in
            let access = url.startAccessingSecurityScopedResource()
            defer { if access { url.stopAccessingSecurityScopedResource() } }
            knowledge.editor?.attachmentError = nil
            do {
                let input = try AttachmentInput(url: url, limit: Self.knowledgeAttachmentLimit, oversized: KnowledgeLimits.attachment)
                defer { try? input.handle.close() }
                let item = try await api.knowledgeUpload(.upload(library: editor.library, purpose: .attachment, filename: input.filename,
                                                                 size: input.size, mime: nil), source: .file(input))
                guard knowledge.editor?.library == editor.library else { return }
                cursor = knowledge.editor?.insert(knowledgeAttachmentMarkdown(filename: item.filename, id: item.id, kind: item.kind), at: range)
            } catch APIError.rejected(.limit, let detail) {
                knowledge.editor?.attachmentError = detail
            }
        }
        return cursor
    }

    /// Replaces inline texts that do not fit one record with staged `text` uploads.
    private func stageTexts(_ call: KnowledgeCall, library: String, api: NativeAPI) async throws -> KnowledgeCall {
        switch call {
        case .save(_, _, _, let changes):
            for case .write(let path, .inline(let text)) in changes { try KnowledgeLimits.checkText(text, path: path) }
        case .resolveFile(_, let path, _, .content(.inline(let text))):
            try KnowledgeLimits.checkText(text, path: path)
        default: break
        }
        let indexes = Set(knowledgeStaging(call: call).map(Int.init))
        guard !indexes.isEmpty else { return call }
        func stage(_ content: KnowledgeContentInput, path: String) async throws -> KnowledgeContentInput {
            guard case .inline(let text) = content else { return content }
            let data = Data(text.utf8)
            let name = path.split(separator: "/").last.map(String.init) ?? "text.md"
            let item = try await api.knowledgeUpload(.upload(library: library, purpose: .text, filename: name, size: UInt64(data.count),
                                                             mime: "text/plain; charset=utf-8"), source: .bytes(data))
            return .staged(upload: item.id)
        }
        switch call {
        case .save(let request, let library, let base, var changes):
            for index in indexes.sorted() {
                guard case .write(let path, let content) = changes[index] else { continue }
                changes[index] = .write(path: path, content: try await stage(content, path: path))
            }
            return .save(request: request, library: library, base: base, changes: changes)
        case .resolveFile(let id, let path, let current, .content(let content)):
            return .resolveFile(id: id, path: path, current: current, resolution: .content(content: try await stage(content, path: path)))
        default:
            return call
        }
    }

    // Qualify only the mutation receipt, never a failed read after a successful publish.
    private func publishKnowledge(_ call: KnowledgeCall, api: NativeAPI) async throws -> KnowledgeOutcome {
        knowledge.notice = nil
        do { return try await api.knowledge(call) }
        catch APIError.rejected(.limit, let detail) {
            throw APIError.rejected(.limit, "\(detail) Nothing was published.")
        }
    }

    // MARK: Import

    func importArchive(_ url: URL, library: String) async {
        await use(transfer: true) { api in
            let access = url.startAccessingSecurityScopedResource()
            defer { if access { url.stopAccessingSecurityScopedResource() } }
            if knowledge.importing != nil {
                if knowledge.route != .importPreview { knowledge.push(.importPreview) }
                return
            }
            knowledge.importError = nil
            knowledge.notice = nil
            do {
                let input = try AttachmentInput(url: url, limit: Self.importLimit, oversized: KnowledgeLimits.archive)
                defer { try? input.handle.close() }
                let item = try await api.knowledgeUpload(.upload(library: library, purpose: .import, filename: input.filename, size: input.size,
                                                                 mime: "application/zip"), source: .file(input))
                guard case .importPreview(let preview, let target, let base, let files, let skipped, let items, let next) =
                        try await api.knowledge(.importPreview(library: library, upload: item.id)), target == library else {
                    throw APIError.incompatible
                }
                knowledge.importing = .init(filename: input.filename, preview: preview, library: library, base: base, files: files,
                                            skipped: skipped, entries: items, next: next)
                knowledge.push(.importPreview)
            } catch APIError.rejected(.limit, let detail) {
                knowledge.importError = detail == "Workspace limit exceeded" ? KnowledgeLimits.preview : detail
            }
        }
    }

    func loadMoreImportEntries() async {
        guard let state = knowledge.importing, let after = state.next else { return }
        await use { api in
            guard case .importEntries(let preview, let items, let next) =
                    try await api.knowledge(.importEntries(preview: state.preview, after: after)), preview == state.preview else {
                throw APIError.incompatible
            }
            knowledge.importing?.entries += items
            knowledge.importing?.next = next
        }
    }

    /// Confirms the shown preview once; a retry after a lost receipt reuses the request ID.
    func confirmImport() async {
        guard !offline, !busy, let state = knowledge.importing else { return }
        let request = state.request ?? newRequestID()
        knowledge.importing?.request = request
        await use { api in
            do {
                let outcome = try await publishKnowledge(.importConfirm(request: request, preview: state.preview), api: api)
                let notice: String
                switch outcome {
                case .saved(let library, let commit) where library == state.library:
                    notice = "Imported \(state.files) files in one commit \(shortCommit(commit))."
                case .needsResolution(let library, _) where library == state.library:
                    notice = "The library changed during import. The import waits in Pending for resolution."
                case .ok: notice = "Import confirmed."
                default: throw APIError.incompatible
                }
                knowledge.importing = nil
                knowledge.pop()
                knowledge.notice = notice
                try await refreshKnowledge(api)
            } catch APIError.rejected(let code, let detail) {
                knowledge.importing?.request = nil
                throw APIError.rejected(code, detail)
            }
        }
    }

    func cancelImport() async {
        guard let state = knowledge.importing, state.request == nil else { return }
        await use { api in
            _ = try await api.knowledge(.importCancel(preview: state.preview))
            knowledge.importing = nil
            knowledge.pop()
            knowledge.notice = "Import canceled. Nothing was written."
        }
    }

    // MARK: Pending proposals and conflicts

    func openPending() async {
        await use { api in
            try await loadPending(api, append: false)
            if knowledge.route != .pending { knowledge.push(.pending) }
        }
    }

    func loadMorePending() async { await use { try await loadPending($0, append: true) } }

    private func loadPending(_ api: NativeAPI, append: Bool) async throws {
        let after = append ? knowledge.pendingNext : nil
        if append && after == nil { return }
        guard case .pending(let items, let next) = try await api.knowledge(.pending(library: nil, after: after)) else {
            throw APIError.incompatible
        }
        knowledge.pending = append ? knowledge.pending + items : items
        knowledge.pendingNext = next
    }

    func openProposal(_ id: String) async {
        await use { api in
            try await loadProposal(id, api: api)
            if knowledge.route != .proposal(id) { knowledge.push(.proposal(id)) }
        }
    }

    private func loadProposal(_ id: String, api: NativeAPI) async throws {
        guard case .proposal(let got, let library, let origin, let proposal, let current, let result, let changed, let created) =
                try await api.knowledge(.proposal(id: id)), got == id else { throw APIError.incompatible }
        var review = KnowledgeBase.Proposal(id: id, library: library, origin: origin, proposal: proposal, current: current, result: result,
                                            baselineChanged: changed, createdAt: created)
        var after: String?
        repeat {
            guard case .changes(_, _, _, let items, let next) =
                    try await api.knowledge(.changes(library: library, base: current, head: review.reviewed, after: after)) else {
                throw APIError.incompatible
            }
            review.changes += items
            after = next
        } while after != nil && review.changes.count < 1000
        knowledge.proposal = review
    }

    func loadProposalDiff(path: String) async {
        guard let review = knowledge.proposal, review.diffs[path] == nil else { return }
        await use { api in
            guard case .diff(_, _, _, _, let hunks) = try await api.knowledge(
                .diff(library: review.library, base: review.current, head: review.reviewed, path: path)) else { throw APIError.incompatible }
            knowledge.proposal?.diffs[path] = hunks
        }
    }

    /// Approves or rejects exactly the proposal and formal commits on screen. A moved baseline
    /// reloads the review; the user must approve the new diff again.
    func decideProposal(approve: Bool) async {
        guard !offline, !busy, let review = knowledge.proposal else { return }
        let decision = KnowledgeProposalDecision.next(id: review.id, proposal: review.proposal, current: review.current, approve: approve,
                                                      previous: knowledge.decisionLost ? knowledge.decision : nil)
        knowledge.decision = decision
        knowledge.decisionLost = false
        await use { api in
            do {
                let outcome = try await publishKnowledge(decision.call, api: api)
                let notice: String
                switch (approve, outcome) {
                case (true, .saved(let library, let commit)) where library == review.library:
                    notice = "Proposal approved and published as \(shortCommit(commit))."
                case (false, .ok): notice = "Proposal rejected. Nothing changed."
                default: throw APIError.incompatible
                }
                knowledge.decision = nil
                knowledge.proposal = nil
                knowledge.pop()
                knowledge.notice = notice
            } catch APIError.rejected(.conflict, _) {
                knowledge.decision = nil
                try await loadProposal(review.id, api: api)
                knowledge.notice = "The library or proposal changed. Review the new diff before deciding."
            } catch APIError.rejected(let code, let detail) {
                knowledge.decision = nil
                throw APIError.rejected(code, detail)
            } catch {
                knowledge.decisionLost = true
                throw error
            }
            if knowledge.proposal == nil {
                try await loadPending(api, append: false)
                if approve { try await loadLibraries(api) }
            }
        }
    }

    func openConflict(_ id: String) async {
        await use { api in
            try await loadConflict(id, api: api)
            knowledge.conflictFile = nil
            knowledge.resolutionPreview = nil
            if knowledge.route != .conflict(id) { knowledge.push(.conflict(id)) }
        }
    }

    private func loadConflict(_ id: String, api: NativeAPI) async throws {
        guard case .conflict(let got, let library, let base, let current, let candidate, let files) =
                try await api.knowledge(.conflict(id: id)), got == id else { throw APIError.incompatible }
        if let previous = knowledge.conflict, previous.id == id, previous.current != current { knowledge.publishRequest = nil }
        knowledge.conflict = .init(id: id, library: library, base: base, current: current, candidate: candidate, files: files)
    }

    func openConflictFile(_ path: String) async {
        guard let conflict = knowledge.conflict else { return }
        await use { api in
            knowledge.conflictFile = try await conflictFile(conflict, path: path, api: api)
        }
    }

    private func conflictFile(_ conflict: KnowledgeBase.Conflict, path: String, api: NativeAPI) async throws -> KnowledgeBase.ConflictFile {
        guard case .conflictFile(let id, let got, let kind, let current, let regions, let draft) =
                try await api.knowledge(.conflictFile(id: conflict.id, path: path)), id == conflict.id, got == path else {
            throw APIError.incompatible
        }
        var file = KnowledgeBase.ConflictFile(path: path, kind: kind, current: current, regions: regions, draft: draft,
                                              choices: Array(repeating: nil, count: regions.count))
        if kind == .content || kind == .addAdd {
            if kind == .content { file.baseText = try await knowledgeFileText(conflict.library, path: path, commit: conflict.base, api: api) }
            file.currentText = try await knowledgeFileText(conflict.library, path: path, commit: current, api: api)
            file.candidateText = try await knowledgeFileText(conflict.library, path: path, commit: conflict.candidate, api: api)
        }
        switch draft {
        case .regions(let choices, _, let text, let download)?:
            if choices.count == regions.count { file.choices = choices.map(Optional.some) }
            file.draftText = try await draftText(text, download, api: api)
        case .content(_, let text, let download)?:
            file.draftText = try await draftText(text, download, api: api)
        default: break
        }
        return file
    }

    /// Reloads the open file of the reloaded conflict, or closes it when it no longer conflicts.
    private func reloadConflictFile(_ api: NativeAPI) async throws {
        guard let conflict = knowledge.conflict, let open = knowledge.conflictFile?.path else { return }
        knowledge.conflictFile = conflict.files.contains { $0.path == open } ? try await conflictFile(conflict, path: open, api: api) : nil
    }

    private func draftText(_ text: String?, _ download: String?, api: NativeAPI) async throws -> String {
        if let text { return text }
        guard let download else { throw APIError.incompatible }
        return try await api.knowledgeText(download: download)
    }

    private func knowledgeFileText(_ library: String, path: String, commit: String, api: NativeAPI) async throws -> String {
        guard case .file(_, _, _, _, let text, let download, _) = try await api.knowledge(.read(library: library, path: path, commit: commit)) else {
            throw APIError.incompatible
        }
        if let text { return text }
        guard let download else { throw APIError.incompatible }
        return try await api.knowledgeText(download: download)
    }

    /// Saves one file's resolution in the server-side draft, bound to the formal commit of the file
    /// on screen, then shows the draft the server stored. When main moved, the file is reloaded and
    /// the user must review it again.
    func resolveConflictFile(_ resolution: KnowledgeResolutionInput) async {
        guard let conflict = knowledge.conflict, let file = knowledge.conflictFile else { return }
        await use { api in
            knowledge.notice = nil
            let call = try await stageTexts(.resolveFile(id: conflict.id, path: file.path, current: file.current, resolution: resolution),
                                            library: conflict.library, api: api)
            var notice = "Draft saved. Nothing was published."
            do { _ = try await api.knowledge(call) }
            catch APIError.rejected(.conflict, _) { notice = "The library changed. Nothing was saved. Review this file again." }
            try await loadConflict(conflict.id, api: api)
            try await reloadConflictFile(api)
            knowledge.resolutionPreview = nil
            knowledge.notice = notice
        }
    }

    /// Sends one choice per region; the server merges the rest of the file and builds its text.
    func resolveConflictRegions() async {
        guard let choices = knowledge.conflictFile?.regionChoices else { return }
        await resolveConflictFile(.regions(choices: choices))
    }

    /// Asks the server for the merge commit publishing would make, and lists every changed file
    /// from the formal commit to it, including files merged without conflict.
    func previewResolution() async {
        guard let conflict = knowledge.conflict, conflict.ready else { return }
        await use { api in
            knowledge.notice = nil
            do { try await loadResolutionPreview(conflict.id, api: api) }
            catch APIError.rejected(.limit, let detail) {
                throw APIError.rejected(.limit, "\(detail) Nothing was published.")
            } catch APIError.rejected(.conflict, _) {
                // main moved: choices made on the older main expired; show what to resolve again.
                try await loadConflict(conflict.id, api: api)
                try await reloadConflictFile(api)
                knowledge.notice = "The library changed. Nothing was published. Review the files again, then preview the merge."
            }
        }
    }

    private func loadResolutionPreview(_ id: String, api: NativeAPI) async throws {
        knowledge.resolutionPreview = nil
        guard case .conflictPreview(let got, let library, let current, let candidate, let preview) =
                try await api.knowledge(.conflictPreview(id: id)), got == id else { throw APIError.incompatible }
        if knowledge.conflict?.current != current || knowledge.conflict?.candidate != candidate { try await loadConflict(id, api: api) }
        guard let conflict = knowledge.conflict, conflict.library == library, conflict.current == current else { throw APIError.incompatible }
        var review = KnowledgeBase.ResolutionPreview(id: id, library: library, current: current, candidate: candidate, preview: preview,
                                                      conflicted: Set(conflict.files.map(\.path)))
        var after: String?
        repeat {
            guard case .changes(_, let base, let head, let items, let next) =
                    try await api.knowledge(.changes(library: library, base: current, head: preview, after: after)),
                  base == current, head == preview else { throw APIError.incompatible }
            review.changes += items
            after = next
        } while after != nil
        knowledge.resolutionPreview = review
    }

    func loadResolutionDiff(path: String) async {
        guard let review = knowledge.resolutionPreview, review.diffs[path] == nil else { return }
        await use { api in
            guard case .diff(_, _, _, _, let hunks) = try await api.knowledge(
                .diff(library: review.library, base: review.current, head: review.preview, path: path)) else { throw APIError.incompatible }
            if knowledge.resolutionPreview?.preview == review.preview { knowledge.resolutionPreview?.diffs[path] = hunks }
        }
    }

    /// Publishes exactly the previewed merge. The same request is reused after a lost receipt for
    /// that preview. When the library or the draft changed, a new preview is loaded and the user
    /// must publish again.
    func publishResolution() async {
        guard !offline, !busy, let conflict = knowledge.conflict, conflict.ready, let review = knowledge.resolutionPreview,
              review.id == conflict.id, review.current == conflict.current else { return }
        let request = knowledge.publishRequest.flatMap { $0.current == review.current && $0.preview == review.preview ? $0.request : nil }
            ?? newRequestID()
        knowledge.publishRequest = (review.current, review.preview, request)
        await use { api in
            do {
                let outcome = try await publishKnowledge(.publishResolution(request: request, id: conflict.id, current: review.current,
                                                                            preview: review.preview), api: api)
                knowledge.publishRequest = nil
                switch outcome {
                case .saved(_, let commit):
                    knowledge.conflict = nil
                    knowledge.conflictFile = nil
                    knowledge.resolutionPreview = nil
                    knowledge.pop()
                    knowledge.notice = "Resolution published as \(shortCommit(commit))."
                    try await loadPending(api, append: false)
                    try await loadLibraries(api)
                case .needsResolution, .ok:
                    try await reviewAgain(conflict.id, api: api)
                default: throw APIError.incompatible
                }
            } catch APIError.rejected(.conflict, _) {
                knowledge.publishRequest = nil
                try await reviewAgain(conflict.id, api: api)
            } catch APIError.rejected(let code, let detail) {
                knowledge.publishRequest = nil
                throw APIError.rejected(code, detail)
            }
        }
    }

    /// The publish was refused because the formal commit or the draft changed: reload the drafts
    /// and, when every file is still resolved, a new preview that the user must confirm again.
    private func reviewAgain(_ id: String, api: NativeAPI) async throws {
        knowledge.resolutionPreview = nil
        try await loadConflict(id, api: api)
        try await reloadConflictFile(api)
        if knowledge.conflict?.ready == true {
            try await loadResolutionPreview(id, api: api)
            knowledge.notice = "The library or the draft changed since your preview. Nothing was published. Review the new merge, then publish again."
        } else {
            knowledge.notice = "The library changed. Nothing was published. Resolve the files again, then preview the merge."
        }
    }

    func dismissPending(_ id: String) async {
        await use { api in
            _ = try await api.knowledge(.dismiss(id: id))
            knowledge.conflict = nil
            knowledge.conflictFile = nil
            knowledge.pop()
            knowledge.notice = "Dismissed. The library did not change."
            try await loadPending(api, append: false)
        }
    }

    // MARK: Settings 10: personal Git keys

    func loadGitKeys(_ api: NativeAPI) async throws {
        guard knowledgeAvailable else { return }
        guard case .keys(let keys, let hostKeys) = try await api.knowledge(.keys) else { throw APIError.incompatible }
        knowledge.keys = keys
        knowledge.hostKeys = hostKeys
        knowledge.keysLoaded = true
    }

    /// Sends only a public key. Private key input is rejected before any request.
    func addGitKey(_ input: String) async -> Bool {
        let key = input.trimmingCharacters(in: .whitespacesAndNewlines)
        if let problem = GitKeyInput.problem(input) {
            knowledge.keyNotice = problem
            return false
        }
        guard knowledge.keys.count < KnowledgeLimits.keyCount else {
            knowledge.keyNotice = KnowledgeLimits.keys
            return false
        }
        let request = knowledge.keyRequest.flatMap { $0.key == key ? $0.request : nil } ?? newRequestID()
        knowledge.keyRequest = (key, request)
        knowledge.keyNotice = nil
        var added = false
        await use { api in
            do {
                guard case .keyAdded = try await api.knowledge(.addKey(request: request, publicKey: key)) else { throw APIError.incompatible }
                knowledge.keyRequest = nil
                added = true
            } catch APIError.rejected(.limit, _) {
                knowledge.keyRequest = nil
                knowledge.keyNotice = KnowledgeLimits.keys
            } catch APIError.rejected(let code, let detail) {
                if code != .storage { knowledge.keyRequest = nil }
                throw APIError.rejected(code, detail)
            }
            try await loadGitKeys(api)
        }
        return added
    }

    func removeGitKey(_ id: String) async {
        await use { api in
            _ = try await api.knowledge(.removeKey(id: id))
            knowledge.keyNotice = nil
            try await loadGitKeys(api)
        }
    }

    // MARK: Agent knowledge access and key

    func loadAgentKnowledge(_ api: NativeAPI) async throws {
        guard knowledgeAvailable else { return }
        do {
            guard case .agent(let generation, let access, let library, let key, let updated) = try await api.knowledge(.agent) else {
                throw APIError.incompatible
            }
            knowledge.agent = .init(generation: generation, access: access, library: library, key: key, updatedAt: updated)
        } catch APIError.rejected(let code, _) where code != .unauthorized {
            knowledge.agent = nil
        }
    }

    func setAgentKnowledgeAccess(_ enabled: Bool) async {
        guard let agent = knowledge.agent else { return }
        knowledge.agentNotice = nil
        do {
            try await agentCall { api in
                _ = try await api.knowledge(.setAgentAccess(generation: agent.generation, enabled: enabled))
                try await loadAgentKnowledge(api)
            }
        } catch {
            knowledge.agentNotice = "The access change was not confirmed. Check the connection before trying again."
        }
    }

    /// Revokes the agent's Git key now; the agent registers a new public key when it next checks in.
    func regenerateAgentKey() async {
        guard let agent = knowledge.agent else { return }
        knowledge.agentNotice = nil
        do {
            try await agentCall { api in
                _ = try await api.knowledge(.regenerateAgentKey(generation: agent.generation))
                try await loadAgentKnowledge(api)
            }
        } catch {
            knowledge.agentNotice = "Regeneration was not confirmed. Check the key state before trying again."
            await use(quiet: true) { try await loadAgentKnowledge($0) }
        }
    }
}
