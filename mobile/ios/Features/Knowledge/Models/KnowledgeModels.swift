import Foundation

extension KnowledgeLibrary: Identifiable {
    var label: String { kind == .global ? "Global" : name }
}
extension KnowledgeEntry: Identifiable {
    public var id: String { path }
    var name: String { path.split(separator: "/").last.map(String.init) ?? path }
}
extension KnowledgeHit: Identifiable { public var id: String { "\(library):\(path):\(line.map(String.init) ?? "")" } }
extension KnowledgeCommit: Identifiable {}
extension KnowledgePendingItem: Identifiable {}
extension KnowledgeKey: Identifiable {}
extension KnowledgeImportEntry: Identifiable { public var id: String { path } }
extension KnowledgeConflictPath: Identifiable { public var id: String { path } }
extension KnowledgeChange: Identifiable { public var id: String { path } }

/// Seven characters of a commit, as Git shows it; an absent or empty commit is the empty library.
func shortCommit(_ commit: String?) -> String { commit.flatMap { $0.isEmpty ? nil : String($0.prefix(7)) } ?? "empty" }

extension KnowledgeOrigin {
    var label: String {
        switch kind {
        case .user: "You"
        case .agent: name.map { "Hermes · \($0)" } ?? "Agent"
        }
    }
}

extension KnowledgeRule {
    /// Matches the server's rule wording; never echoes content.
    var label: String {
        switch self {
        case .binary: "Binary file; only text enters a library"
        case .encoding: "Not UTF-8 text"
        case .mode: "Executable mode"
        case .symlink: "Symbolic link"
        case .submodule: "Submodule"
        case .path: "Name that does not work on every device"
        case .caseCollision: "Another name differs only by letter case"
        case .collision: "A file or folder with that name already exists"
        case .tooLarge: "File too large"
        case .emptyDirectory: "Empty folders cannot be stored"
        case .unresolvedLink: "Relative link without a target"
        }
    }
}

extension KnowledgeConflictKind {
    var label: String {
        switch self {
        case .content: "Text"
        case .deleteModify: "Deleted on main, modified here"
        case .modifyDelete: "Modified on main, deleted here"
        case .addAdd: "Both added with the same name"
        }
    }
}

extension KnowledgeKeyState {
    var title: String {
        switch self {
        case .notRequested: "No agent key yet"
        case .waiting: "Old key revoked, waiting for the Agent"
        case .registered: "Registered"
        case .failed: "Key registration failed"
        }
    }

    var detail: String {
        switch self {
        case .notRequested: "The agent registers its own public key after it connects."
        case .waiting: "The agent creates a new keypair when it next checks in. Until then it cannot fetch or push. Chat continues."
        case .registered: "Git access uses this key with the same Agent library."
        case .failed: "The new key was not registered. The old key stays revoked; the agent has no Git access."
        }
    }
}

enum KnowledgeLimits {
    static let keyCount = 10
    static let keys = "You can add up to \(keyCount) keys. Remove one first."
    static let archive = "The ZIP archive is larger than 32 MiB."
    static let attachment = "File exceeds the transfer limit."
    static let preview = "Workspace limit exceeded. Check the ZIP limits: 64 MiB expanded, 5,000 entries and 100:1 compression. Nothing was written."

    static func search(_ code: Rejection) -> String? {
        switch code {
        case .rateLimited: "Too many searches. Wait a moment and try again."
        case .limit: "The search took too long. Use more specific words."
        default: nil
        }
    }

    static func checkText(_ text: String, path: String) throws {
        if text.utf8.count > 512 * 1024 {
            throw APIError.rejected(.limit, "\(path) is larger than 512 KiB.")
        }
    }
}

/// The publish state of one file in the editor, and the request ID reused after a lost receipt.
struct KnowledgeEditSession: Equatable, Codable {
    enum Publish: Equatable, Codable {
        case unpublished
        case published(commit: String)
        case needsResolution(pending: String)
    }

    let library: String
    /// Path at the base commit; `nil` for a file that is not published yet.
    private(set) var originalPath: String?
    private(set) var newDirectory: String?
    private(set) var base: String?
    private(set) var savedText: String
    var path: String
    var text: String
    private(set) var publish: Publish
    /// Set while a save is unanswered; a retry sends the same ID with the same changes.
    private(set) var request: String?
    private(set) var receiptLost = false
    private(set) var deleting = false
    private(set) var rejection: String?
    var attachmentError: String?
    // Retain the exact staged upload IDs for an explicit retry after a restart.
    private enum SavedEdit: Codable, Equatable {
        case text(String, String), upload(String, String), delete(String), move(String, String)

        init(_ edit: KnowledgeEditInput) {
            switch edit {
            case .write(let path, .inline(let text)): self = .text(path, text)
            case .write(let path, .staged(let id)): self = .upload(path, id)
            case .delete(let path): self = .delete(path)
            case .move(let from, let to): self = .move(from, to)
            }
        }

        var value: KnowledgeEditInput {
            switch self {
            case .text(let path, let text): .write(path: path, content: .inline(text: text))
            case .upload(let path, let id): .write(path: path, content: .staged(upload: id))
            case .delete(let path): .delete(path: path)
            case .move(let from, let to): .move(from: from, to: to)
            }
        }
    }
    private var sentChanges: [SavedEdit]?
    var draftKey: String { "draft:\(library):" + (originalPath.map { "file:\($0)" } ?? "new:\(newDirectory ?? "")") }

    init(library: String, path: String, commit: String, text: String) {
        self.library = library
        originalPath = path
        base = commit
        savedText = text
        self.path = path
        self.text = text
        publish = .published(commit: commit)
    }

    /// A new file in `directory`; `base` is the formal commit it starts from (absent for an empty library).
    init(library: String, directory: String, base: String?) {
        self.library = library
        self.base = base
        newDirectory = directory
        savedText = ""
        path = directory.isEmpty ? "untitled.md" : "\(directory)/untitled.md"
        text = ""
        publish = .unpublished
    }

    var normalizedPath: String { path.trimmingCharacters(in: .whitespacesAndNewlines) }
    var isDirty: Bool { text != savedText || normalizedPath != originalPath }
    var isPublishedFile: Bool { originalPath != nil }
    var needsResolution: Bool { if case .needsResolution = publish { true } else { false } }
    var awaitingReceipt: Bool { request != nil }

    /// The one logical change an explicit Save publishes. Empty when nothing changed.
    var changes: [KnowledgeEditInput] {
        let target = normalizedPath
        guard !target.isEmpty else { return [] }
        if deleting, let originalPath { return [.delete(path: originalPath)] }
        var edits: [KnowledgeEditInput] = []
        if let originalPath, originalPath != target { edits.append(.move(from: originalPath, to: target)) }
        if originalPath == nil || text != savedText { edits.append(.write(path: target, content: .inline(text: text))) }
        return edits
    }

    mutating func edit(text: String? = nil, path: String? = nil) {
        guard request == nil else { return }
        rejection = nil
        if let text { self.text = text }
        if let path { self.path = path }
        if needsResolution { return }
        publish = isDirty ? .unpublished : base.map { .published(commit: $0) } ?? .unpublished
    }

    /// Inserts `snippet` in place of `range` (UTF-16, clamped to the text) and returns the cursor
    /// after it. Nothing changes while a save is unanswered.
    mutating func insert(_ snippet: String, at range: NSRange) -> NSRange? {
        guard request == nil else { return nil }
        let current = text as NSString
        let location = min(max(range.location, 0), current.length)
        let replaced = NSRange(location: location, length: min(max(range.length, 0), current.length - location))
        edit(text: current.replacingCharacters(in: replaced, with: snippet))
        return NSRange(location: location + (snippet as NSString).length, length: 0)
    }

    mutating func discard() {
        guard request == nil else { return }
        rejection = nil
        attachmentError = nil
        text = savedText
        path = originalPath ?? path
        publish = base.map { originalPath == nil ? .unpublished : .published(commit: $0) } ?? .unpublished
    }

    /// Returns the save to send: the same request and changes after a lost receipt, otherwise a new one.
    mutating func beginSave(delete: Bool = false, newID: () -> String = { UUID().uuidString.lowercased() }) -> KnowledgeCall? {
        if let request, let sentChanges, receiptLost {
            receiptLost = false
            return .save(request: request, library: library, base: base, changes: sentChanges.map(\.value))
        }
        guard request == nil else { return nil }
        if needsResolution { return nil }
        deleting = delete && originalPath != nil
        let edits = changes
        guard !edits.isEmpty else { deleting = false; return nil }
        rejection = nil
        attachmentError = nil
        let id = newID()
        request = id
        sentChanges = edits.map(SavedEdit.init)
        return .save(request: id, library: library, base: base, changes: edits)
    }

    /// Keeps the changes as sent (with staged upload IDs) so a retry repeats them exactly.
    mutating func sent(_ call: KnowledgeCall) {
        guard case .save(let id, _, _, let changes) = call, id == request else { return }
        sentChanges = changes.map(SavedEdit.init)
    }

    /// Records the server's answer to the save that is in flight.
    mutating func finish(_ outcome: KnowledgeOutcome) {
        guard request != nil else { return }
        switch outcome {
        case .saved(let library, let commit) where library == self.library:
            base = commit
            if deleting {
                originalPath = nil
            } else {
                savedText = text
                originalPath = normalizedPath
                newDirectory = nil
            }
            publish = .published(commit: commit)
        case .needsResolution(let library, let pending) where library == self.library:
            publish = .needsResolution(pending: pending)
        default:
            receiptLost = true
            return
        }
        request = nil
        sentChanges = nil
        receiptLost = false
        deleting = false
    }

    /// The server refused the save, so nothing was recorded under this ID.
    mutating func rejected(limit: String? = nil) {
        if let limit {
            rejection = "\(limit) Nothing was published."
            publish = .unpublished
        }
        request = nil
        sentChanges = nil
        receiptLost = false
        deleting = false
    }

    /// The connection failed after sending: the save may or may not be published.
    mutating func lostReceipt() {
        if request != nil { receiptLost = true }
    }

    var publishedCommit: String? { if case .published(let commit) = publish { commit } else { nil } }
}

/// Groups one import preview for display. Paths are kept exactly as the server lists them.
struct KnowledgeImportSummary: Equatable {
    var added: [KnowledgeImportEntry] = []
    var collisions: [KnowledgeImportEntry] = []
    var unresolvedLinks: [KnowledgeImportEntry] = []
    var skipped: [KnowledgeImportEntry] = []

    init(_ entries: [KnowledgeImportEntry]) {
        for entry in entries {
            switch (entry.action, entry.rule) {
            case (_, .collision), (_, .caseCollision): collisions.append(entry)
            case (_, .unresolvedLink): unresolvedLinks.append(entry)
            case (.add, _): added.append(entry)
            case (.skip, _): skipped.append(entry)
            }
        }
    }
}

/// One proposal decision, bound to the proposal and formal commits the user reviewed.
struct KnowledgeProposalDecision: Equatable {
    let id: String
    let proposal: String
    let current: String
    let approve: Bool
    let request: String

    /// Reuses the request only for the same reviewed commits and decision.
    static func next(id: String, proposal: String, current: String, approve: Bool, previous: Self?,
                     newID: () -> String = { UUID().uuidString.lowercased() }) -> Self {
        if let previous, previous.id == id, previous.proposal == proposal, previous.current == current, previous.approve == approve {
            return previous
        }
        return Self(id: id, proposal: proposal, current: current, approve: approve, request: newID())
    }

    var call: KnowledgeCall { .decideProposal(request: request, id: id, proposal: proposal, current: current, approve: approve) }
}

enum GitKeyInput {
    /// The message for a rejected key input, or `nil` when it may be sent.
    static func problem(_ input: String) -> String? {
        switch knowledgePublicKeyProblem(input: input) {
        case .privateKey: "This is a private key. Upload only the .pub public key."
        case .empty: "Paste a public key or choose a .pub file."
        case nil: nil
        }
    }
}
