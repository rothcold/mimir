import Foundation
import Observation

/// Client state for Mimir knowledge. Operations live in `Workspace+Knowledge.swift`.
@MainActor @Observable
final class KnowledgeBase {
    enum Route: Hashable {
        case libraries
        case browse(library: String, path: String)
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
        var items: [KnowledgeEntry]
        var next: String?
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
        var ready: Bool { !files.isEmpty && files.allSatisfy(\.resolved) }
    }

    struct ConflictFile: Equatable {
        let path: String
        let kind: KnowledgeConflictKind
        let regions: [KnowledgeConflictRegion]
        let draft: KnowledgeDraft?
        var baseText: String?
        var currentText: String?
        var candidateText: String?
        var choices: [KnowledgeRegionChoice?]
        var composed: String? {
            guard let currentText, let candidateText, !regions.isEmpty else { return nil }
            let chosen = choices.compactMap { $0 }
            guard chosen.count == regions.count else { return nil }
            return try? knowledgeComposeResolution(current: currentText, candidate: candidateText, regions: regions, choices: chosen)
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
    var listing: Listing?
    var query = ""
    var searchLibrary: String?
    var hits: [KnowledgeHit] = []
    var hitsNext: String?
    var searched: String?
    var editor: KnowledgeEditSession?
    var history: [KnowledgeCommit] = []
    var commitDiff: (commit: KnowledgeCommit, hunks: [KnowledgeHunk])?
    var importing: ImportState?
    var importTarget: String?
    var pending: [KnowledgePendingItem] = []
    var pendingNext: String?
    var proposal: Proposal?
    var decision: KnowledgeProposalDecision?
    var decisionLost = false
    var conflict: Conflict?
    var conflictFile: ConflictFile?
    var publishRequest: (current: String, request: String)?
    var resolutionPreview: [(path: String, hunks: [KnowledgeHunk])]?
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
        listing = nil
        query = ""
        searchLibrary = nil
        hits = []
        hitsNext = nil
        searched = nil
        editor = nil
        history = []
        commitDiff = nil
        importing = nil
        importTarget = nil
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
