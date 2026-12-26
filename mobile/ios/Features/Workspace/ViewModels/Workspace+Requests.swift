import Foundation

extension Workspace {
    func mutate(_ request: NativeRequest, _ outcome: OutcomeKind) async {
        await use { api in
            try await api.perform(request, outcome)
            try await refreshWorkspace(api)
        }
    }

    func releaseTurn(chat: String, id: String) async {
        await use { api in
            guard panel == .thread(chat), !usesHistoryWindow ||
                (historyVerified && turns.contains(where: { $0.id == id && $0.state == .unknown })) else { return }
            try await api.perform(.releaseTurn(chat: chat, id: id))
            try await refreshWorkspace(api)
        }
    }

    func decide(chat: String, id: String, choice: ApprovalChoice, clearDraft: Bool = false) async {
        await use { api in
            if clearDraft { drafts[.thread(chat)] = nil }
            try await api.perform(.decideApproval(chat: chat, id: id, choice: choice))
            try await loadThread(chat, api: api)
        }
    }

    func fetchCatalog() async {
        await use { api in
            let receipt: CatalogReceipt = try await api.call(.slashCatalog, .slashCatalog)
            catalog = receipt.catalog
            catalogExpiresAt = catalog == nil ? nil : .now.advanced(by: .seconds(15))
            if catalog == nil { message = "No live slash directory. You can still type a command." }
        }
    }

    func report(_ error: any Error) {
        switch error {
        case let error as APIError: message = error.errorDescription
        case let failure as SessionKeychain.Failure:
            message = "Couldn’t access Keychain (code \(failure.status)). Unlock this iPhone and try again."
        case NoiseFailure.Identity: message = "Server identity did not match the trusted pin. Check it out of band."
        case is NoiseFailure, is DecodingError: message = APIError.incompatible.errorDescription
        case is CancellationError: message = "The operation was canceled. Reconnect before continuing."
        default: message = "Couldn’t complete the operation. Check your file or private network and try again."
        }
    }

    func use(on expected: Screen = .workspace, quiet: Bool = false, transfer: Bool = false, _ run: (NativeAPI) async throws -> Void) async {
        guard screen == expected, !busy else { return }
        if offline {
            if !quiet { showOfflineNotice = true }
            return
        }
        if quiet {
            guard !polling, let api else { return }
            polling = true
            defer { polling = false }
            do { try await run(api) }
            catch { await handle(error, api: api) }
            return
        }
        busy = true
        defer { busy = false; transferring = false }
        do {
            while polling { try await Task.sleep(for: .milliseconds(30)) }
            guard screen == expected, let api else { return }
            transferring = transfer
            message = nil
            try await run(api)
        } catch {
            if let api { await handle(error, api: api) }
        }
    }

    func handle(_ error: any Error, api: NativeAPI) async {
        guard self.api === api else { return }
        report(error)
        if case APIError.rejected(.unauthorized, _) = error, screen != .signIn || device != nil {
            await clearAuthorization(api)
        } else if !(await api.isConnected) {
            await api.close()
            if screen == .workspace, device != nil {
                offline = true
                showOfflineNotice = true
                nextReconnect = .now.advanced(by: .seconds(1))
                if case APIError.disconnected = error { message = nil }
                seen.removeAll()
                historyVerified = false
                agents.timeline.work = []
                agents.checkedTasks = nil
                agents.commandDeadline = .now
                catalog = nil
                for scope in Array(drafts.keys) { drafts[scope]?.approval = nil }
                discardProfileAvatars()
                dismissFile()
                return
            }
            capabilities = []
            clearWorkspace(keepDrafts: true)
            screen = .reconnect
        }
    }

    func clearAuthorization(_ api: NativeAPI, next: Screen = .reconnect) async {
        if let credential = try? store.read(for: api.selection) {
            KnowledgeCache(selection: api.selection, credential: credential).clear()
        }
        clearWorkspace(keepDrafts: false)
        screen = next
        capabilities = []
        await api.close()
        do { try store.remove(for: api.selection) }
        catch {
            let outcome = message
            report(error)
            if let outcome, let cleanup = message { message = "\(outcome) \(cleanup)" }
        }
    }

    func clearWorkspace(keepDrafts: Bool) {
        offline = false
        reconnectDelay = 1
        showOfflineNotice = false
        onboarding.reset()
        device = nil
        directory = nil
        agents = AgentWorkspace()
        historyCache.clear()
        entryUnread = nil
        clearThreadHistory()
        resetAgentConnection()
        passwordChangeError = nil
        accountDeletionError = nil
        inboxGeneration += 1
        inbox = []
        devices = []
        profile = nil
        discardProfileAvatars()
        backends = []
        catalog = nil
        dismissFile()
        seen = []
        marked = []
        for scope in Array(drafts.keys) { drafts[scope]?.approval = nil }
        if keepDrafts {
            // Keep the unsent editor, import and decision state for an explicit retry after reconnecting.
            knowledge.libraries = []
            knowledge.keys = []
            knowledge.agent = nil
        } else {
            knowledge.reset()
        }
        if !keepDrafts {
            panel = .directory
            threadBack = .directory
            replyTarget = nil
            drafts = [:]
            pending = [:]
        }
    }

    func isSlash(_ text: String) -> Bool { text.trimmingCharacters(in: .whitespacesAndNewlines).hasPrefix("/") }

    func approvalCommand(_ text: String) -> ApprovalChoice? {
        let words = text.lowercased().split(whereSeparator: \.isWhitespace)
        return switch words {
        case ["/approve"], ["/approve", "once"]: .once
        case ["/approve", "session"]: .session
        case ["/deny"]: .deny
        default: nil
        }
    }
}
