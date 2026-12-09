import Foundation
import Observation

/// Reviews one Hermes connection code. Mirrors the Web pairing approval: nothing is retried after an
/// uncertain decision, and only progress reads poll.
@MainActor @Observable
final class HermesPairing {
    enum Phase: Equatable {
        case loading, checking, unavailable
        case review(AgentPairPreview)
        case result(AgentPairStatus)
    }
    enum Action { case allow, deny, cancel }

    let code: String
    let expires: Int64
    private(set) var phase = Phase.loading
    private(set) var busy = false
    private(set) var notice: String?
    private(set) var submitted = false
    private(set) var approvalAcknowledged = false
    /// Agent libraries the user may link; `nil` until loaded or when knowledge is not advertised.
    private(set) var libraries: [KnowledgeLibrary]?
    private(set) var librariesFailed = false
    /// Required to allow when knowledge is advertised. Replacing a bound library carries `replace: true`.
    var libraryChoice: KnowledgePairChoiceInput?
    private let workspace: Workspace
    private var nextPoll = ContinuousClock.now
    /// Changes with every owner action, so a read that started earlier cannot overwrite its result.
    private var epoch = 0

    init(workspace: Workspace, code: String, expires: Int64 = Int64(Date().timeIntervalSince1970) + 600) {
        self.workspace = workspace
        self.code = code
        self.expires = expires
    }

    var preview: AgentPairPreview? { if case .review(let preview) = phase { preview } else { nil } }
    var status: AgentPairStatus? { if case .result(let status) = phase { status } else { nil } }
    var polling: Bool { status == .waiting || status == .connecting }

    var heading: String {
        guard let status else { return "Connect Hermes" }
        return status == .waiting && !approvalAcknowledged ? "Connection not yet confirmed" : status.result
    }

    /// Runs while the review is on screen. Each pass does at most one request.
    func run() async {
        while !Task.isCancelled {
            await advance()
            try? await Task.sleep(for: .milliseconds(250))
        }
    }

    func advance() async {
        guard !busy else { return }
        let started = epoch
        switch phase {
        case .loading:
            guard expires > Self.now else { phase = .result(.expired); return }
            do {
                let preview = try await workspace.agentCall { [code] in try await $0.agentPairPreview(code: code) }
                if workspace.knowledgeAvailable { await loadLibraries() }
                if started == epoch, phase == .loading { phase = .review(preview) }
            } catch {
                if started == epoch, phase == .loading { phase = .unavailable }
            }
        case .review(let preview):
            if min(expires, preview.expiresAt) <= Self.now { phase = .result(.expired) }
        case .checking, .result(.waiting), .result(.connecting):
            guard ContinuousClock.now >= nextPoll else { return }
            await poll(started)
        case .unavailable, .result:
            return
        }
    }

    var needsLibraryChoice: Bool { workspace.knowledgeAvailable }
    var canAllow: Bool { !needsLibraryChoice || libraryChoice != nil }

    private func loadLibraries() async {
        do {
            let outcome = try await workspace.agentCall { [code] in try await $0.knowledge(.pairLibraries(userCode: code)) }
            guard case .pairLibraries(let echoed, let items) = outcome, echoed == code else { throw APIError.incompatible }
            libraries = items.filter { $0.kind == .agent }
            librariesFailed = false
        } catch {
            libraries = nil
            librariesFailed = true
        }
    }

    func retry() {
        epoch += 1
        notice = nil
        nextPoll = .now
        phase = submitted ? .checking : .loading
    }

    func act(_ action: Action) async {
        guard !busy else { return }
        let preview = preview
        if action == .cancel ? status != .waiting : preview == nil { return }
        if action == .allow && !canAllow { return }
        if let preview, min(expires, preview.expiresAt) <= Self.now {
            phase = .result(.expired)
            return
        }
        epoch += 1
        notice = nil
        busy = true
        submitted = true
        defer { busy = false; nextPoll = .now }
        do {
            if action == .cancel {
                try await workspace.agentCall { [code] in try await $0.agentPairCancel(code: code) }
            } else if let preview, action == .allow, needsLibraryChoice {
                guard let choice = libraryChoice else { throw APIError.rejected(.invalid, "Choose an Agent library.") }
                let outcome = try await workspace.agentCall { [code] in
                    try await $0.knowledge(.pairDecide(userCode: code, generation: preview.generation, allow: true, library: choice))
                }
                guard case .ok = outcome else { throw APIError.incompatible }
            } else if let preview {
                let decision: AgentPairDecision = action == .allow ? .allow : .deny
                try await workspace.agentCall { [code] in
                    try await $0.agentPairDecide(code: code, generation: preview.generation, decision: decision)
                }
            }
            if action == .allow { approvalAcknowledged = true }
            phase = action == .allow ? .checking : .result(.denied)
        } catch APIError.rejected(.conflict, _) where action == .cancel {
            // The grant may have activated since the last progress receipt.
            phase = .checking
        } catch APIError.rejected(let code, _) where code != .storage {
            if action != .cancel { submitted = false }
            notice = "The workspace did not accept this change. Review the current request before trying again."
            phase = .unavailable
        } catch {
            phase = .checking
        }
    }

    private func poll(_ started: Int) async {
        let current = status
        do {
            let progress = try await workspace.agentCall { [code] in try await $0.agentPairProgress(code: code) }
            guard started == epoch, status == current else { return }
            nextPoll = .now + .seconds(5)
            notice = nil
            if progress != current || !polling { phase = .result(progress) }
        } catch {
            guard started == epoch, status == current else { return }
            nextPoll = .now + .seconds(5)
            guard current == .connecting else {
                notice = "The pairing result could not be confirmed. Nothing was retried."
                phase = .unavailable
                return
            }
            notice = "Could not check whether Hermes is ready. Still checking…"
        }
    }

    private static var now: Int64 { Int64(Date().timeIntervalSince1970) }
}
