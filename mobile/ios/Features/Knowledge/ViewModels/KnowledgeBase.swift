import Foundation
import Observation

/// Client state for Mimir knowledge. Operations live in `Workspace+Knowledge.swift`.
@MainActor @Observable
final class KnowledgeBase {
    enum Route: Hashable {
        case libraries
        case browse(library: String)
        case file
        case search
        case importPreview
        case pending
        case proposal(String)
        case conflict(String)
    }

    struct Listing: Equatable {
        let library: String
        let path: String
        let commit: String?
        let items: [KnowledgeEntry]
        var partial = false
    }

    struct ImportState: Equatable {
        let filename: String
        let preview: String
        let library: String
        let base: String?
        let files: UInt32
        let skipped: UInt32
        var entries: [KnowledgeImportEntry]
        var next: String?
        var request: String?
        var summary: KnowledgeImportSummary { KnowledgeImportSummary(entries) }
    }

    struct Proposal: Equatable {
        let id: String
        let library: String
        let origin: KnowledgeOrigin
        let proposal: String
        let current: String
        let result: String?
        let baselineChanged: Bool
        let createdAt: Int64
        var changes: [KnowledgeChange] = []
        var diffs: [String: [KnowledgeHunk]] = [:]
        /// The head the review shows: the merge onto `current`, or the proposal when it conflicts.
        var reviewed: String { result ?? proposal }
    }

    struct Conflict: Equatable {
        let id: String
        let library: String
        let base: String
        let current: String
        let candidate: String
        var files: [KnowledgeConflictPath]
        /// No file is unresolved; with no conflicting files left, the merge can be previewed as is.
        var ready: Bool { files.allSatisfy(\.resolved) }
    }

    struct ConflictFile: Equatable {
        let path: String
        let kind: KnowledgeConflictKind
        /// The formal commit the regions were computed against; the sides are read at this commit.
        let current: String
        let regions: [KnowledgeConflictRegion]
        let draft: KnowledgeDraft?
        var baseText: String?
        var currentText: String?
        var candidateText: String?
        /// The saved draft's full text as the server built or stored it.
        var draftText: String?
        var choices: [KnowledgeRegionChoice?]
        /// One choice per region, in order, once every region has one.
        var regionChoices: [KnowledgeRegionChoice]? {
            let chosen = choices.compactMap { $0 }
            return !regions.isEmpty && chosen.count == regions.count ? chosen : nil
        }
    }

    /// The merge commit that publishing would make, and the whole tree diff the user reviews.
    struct ResolutionPreview: Equatable {
        let id: String
        let library: String
        let current: String
        let candidate: String
        let preview: String
        /// Paths that were in conflict; every other change merged without conflict.
        let conflicted: Set<String>
        var changes: [KnowledgeChange] = []
        var diffs: [String: [KnowledgeHunk]] = [:]
        func automatic(_ change: KnowledgeChange) -> Bool {
            !conflicted.contains(change.path) && !(change.previous.map(conflicted.contains) ?? false)
        }
    }

    struct Agent: Equatable {
        let generation: String
        let access: Bool
        let library: String?
        let key: KnowledgeKeyState
        let updatedAt: Int64?
    }

    var routes: [Route] = [.libraries]
    var route: Route { routes.last ?? .libraries }
    var libraries: [KnowledgeLibrary] = []
    var librariesLoaded = false
    var groups: KnowledgeLibraryGroups { knowledgeLibraryGroups(libraries: libraries) }
    // Only one library revision is mounted. Files and search results share its directory.
    private(set) var folders: [String: Listing] = [:]
    var listing: Listing? { folders[""] }
    var expanded: Set<String> = []
    var selectedPath: String?
    var revealPath: String?
    var publishedReadPending = false

    var newerVersion: Bool {
        guard let editor, editor.isDirty, editor.isPublishedFile, let links else { return false }
        return links.commit != editor.base
    }
    var query = ""
    var searchLibrary: String?
    var hits: [KnowledgeHit] = []
    var hitsNext: String?
    var searched: String?
    var searchError: String?
    var importError: String?
    var cache: KnowledgeCache?
    var editing = false
    private var draftWrite: Task<Void, Never>?
    var editor: KnowledgeEditSession? {
        didSet {
            draftWrite?.cancel()
            guard let editor, cache != nil else { return }
            if editor.awaitingReceipt || !editor.isDirty { flushDraft() }
            else {
                draftWrite = Task { [weak self] in
                    do { try await Task.sleep(for: .milliseconds(250)) } catch { return }
                    self?.flushDraft()
                }
            }
        }
    }

    func flushDraft() {
        draftWrite?.cancel()
        draftWrite = nil
        guard let editor, let cache else { return }
        if editor.awaitingReceipt || (editor.isDirty && editor.publishedCommit == nil) {
            if !cache.write(editor.draftKey, editor) { notice = "Could not save the draft on this device. Keep the app open." }
        } else { cache.remove(editor.draftKey) }
    }

    func clearTree() {
        folders.removeAll()
        expanded.removeAll()
        selectedPath = nil
        revealPath = nil
    }

    func storeFolder(_ folder: Listing) {
        if folder.path.isEmpty && (listing?.library != folder.library || listing?.commit != folder.commit) { clearTree() }
        folders[folder.path] = folder
        let saved = KnowledgeCache.Folder(commit: folder.commit, items: folder.items.map(KnowledgeCache.Entry.init), complete: !folder.partial)
        cache?.write("tree:\(folder.library):\(folder.path)", saved)
    }

    func restoreListing(library: String, path: String) -> Bool {
        guard let metadata = self.library(library), path.isEmpty || listing?.library == library,
              let saved = cache?.read("tree:\(library):\(path)", as: KnowledgeCache.Folder.self),
              saved.commit == (path.isEmpty ? metadata.head : listing?.commit) else { return false }
        if path.isEmpty { clearTree() }
        folders[path] = Listing(library: library, path: path, commit: saved.commit, items: saved.items.map(\.value),
                                partial: saved.complete != true)
        return true
    }

    var visiblePages: [KnowledgeEntry] {
        var rows: [KnowledgeEntry] = []
        func append(_ path: String) {
            guard let folder = folders[path] else { return }
            for entry in folder.items {
                rows.append(entry)
                if entry.kind == .directory && expanded.contains(entry.path) { append(entry.path) }
            }
        }
        append("")
        return rows
    }

    private struct DraftKey: Hashable {
        let library: String
        let path: String?
        let directory: String?

        init(_ editor: KnowledgeEditSession) {
            library = editor.library
            path = editor.originalPath
            directory = editor.newDirectory
        }
    }
    private var drafts: [DraftKey: KnowledgeEditSession] = [:]

    /// A local draft retains its original base even if main advances while offline.
    func openEditor(_ fresh: KnowledgeEditSession) {
        flushDraft()
        if let editor, editor.awaitingReceipt || (editor.publishedCommit == nil && editor.isDirty) {
            drafts[DraftKey(editor)] = editor
        }
        var restored = drafts.removeValue(forKey: DraftKey(fresh)) ?? cache?.read(fresh.draftKey, as: KnowledgeEditSession.self)
        restored?.lostReceipt()
        editor = restored ?? fresh
        publishedReadPending = false
        editing = !fresh.isPublishedFile
        history = []
        commitDiff = nil
    }

    struct Links: Equatable {
        let commit: String
        let references: [KnowledgeReference]?
        var rebuilding: Bool { references == nil }
        var heading: String { "Attachment references · \(shortCommit(commit))" }
    }
    var links: Links?
    var history: [KnowledgeCommit] = []
    var commitDiff: (commit: KnowledgeCommit, hunks: [KnowledgeHunk])?
    var importing: ImportState?
    var pending: [KnowledgePendingItem] = []
    var pendingNext: String?
    var proposal: Proposal?
    var decision: KnowledgeProposalDecision?
    var decisionLost = false
    var conflict: Conflict?
    var conflictFile: ConflictFile?
    var publishRequest: (current: String, preview: String, request: String)?
    var resolutionPreview: ResolutionPreview?
    var keys: [KnowledgeKey] = []
    var hostKeys: [KnowledgeHostKey] = []
    var keysLoaded = false
    var keyRequest: (key: String, request: String)?
    var keyNotice: String?
    var agent: Agent?
    var agentNotice: String?
    var notice: String?

    func library(_ id: String) -> KnowledgeLibrary? { libraries.first { $0.id == id } }
    func libraryName(_ id: String) -> String { library(id)?.label ?? "Library" }

    func push(_ next: Route) {
        importError = nil
        notice = nil
        routes.append(next)
    }

    func pop() {
        notice = nil
        if routes.count > 1 { routes.removeLast() }
        commitDiff = nil
        resolutionPreview = nil
    }

    /// Drops everything after sign-out or a server change.
    func reset() {
        routes = [.libraries]
        libraries = []
        librariesLoaded = false
        clearTree()
        publishedReadPending = false
        query = ""
        searchLibrary = nil
        hits = []
        hitsNext = nil
        searched = nil
        searchError = nil
        importError = nil
        drafts.removeAll()
        cache = nil
        editing = false
        links = nil
        editor = nil
        history = []
        commitDiff = nil
        importing = nil
        pending = []
        pendingNext = nil
        proposal = nil
        decision = nil
        decisionLost = false
        conflict = nil
        conflictFile = nil
        publishRequest = nil
        resolutionPreview = nil
        keys = []
        hostKeys = []
        keysLoaded = false
        keyRequest = nil
        keyNotice = nil
        agent = nil
        agentNotice = nil
        notice = nil
    }
}
