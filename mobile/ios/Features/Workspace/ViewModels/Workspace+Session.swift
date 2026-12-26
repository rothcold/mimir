import Foundation

extension Workspace {
    func signIn(owner: String, name: String) async {
        guard !isOfficialSession else { return }
        await signIn { try await $0.login(owner: owner, name: name) }
    }

    func signIn(passwordLogin: Bool = true, _ login: (NativeAPI) async throws -> LoginReceipt) async {
        guard screen == .signIn, !busy, let api else { return }
        busy = true
        message = nil
        defer { busy = false }
        do {
            try await verify(api)
            let receipt = try await login(api)
            do { try store.save(Data(receipt.credential), for: api.selection) }
            catch {
                try? await api.perform(.logout)
                await api.close()
                screen = .reconnect
                throw APIError.keychainWrite
            }
            onboarding.reset()
            device = receipt.device
            configureCache(api.selection, credential: Data(receipt.credential), device: receipt.device)
            screen = .workspace
            try await refreshWorkspace(api)
        } catch APIError.rejected(.unauthorized, _) where isOfficialSession && screen == .signIn {
            message = passwordLogin ? "Sign-in denied. Check your username and password." : "GitHub verification is no longer valid. Start again."
        } catch APIError.rejected(.rateLimited, let detail) where isOfficialSession && screen == .signIn {
            message = detail
        } catch { await handle(error, api: api) }
    }

    func signOut() async {
        await use { api in
            try await api.perform(.logout)
            await clearAuthorization(api)
            if message == nil { message = "This device was signed out and revoked." }
        }
    }

    func connectOfficial() async {
        guard !busy else { return }
        guard let officialSelection else { message = officialConfigError; return }
        guard await resetServer() else { return }
        preferences.removeObject(forKey: "lastNoiseEndpoint")
        preferences.removeObject(forKey: "lastNoisePublicPin")
        await establish(officialSelection)
    }

    func useSelfHostedServer() async { _ = await resetServer() }
    func changeServer() async { await useSelfHostedServer() }

    private func resetServer() async -> Bool {
        guard !busy else { return false }
        busy = true
        defer { busy = false }
        knowledge.flushDraft()
        discardProfileAvatars()
        await api?.close()
        // The old route must be discarded even if the task switching servers is canceled.
        while polling { await Task.yield() }
        api = nil
        selection = nil
        capabilities = []
        clearWorkspace(keepDrafts: false)
        message = nil
        screen = .connect
        return true
    }

    func navigate(_ next: Panel, reply: String? = nil) async {
        if offline { setPanel(next, reply: reply); return }
        await use { api in
            setPanel(next, reply: reply)
            try await refreshPanel(api)
        }
    }

    var parentPanel: Panel? {
        switch panel {
        case .category, .agents: .directory
        case .agent: .agents
        case .knowledge where knowledge.routes.count <= 1: .directory
        case .thread: threadBack
        default: nil
        }
    }

    func setPanel(_ next: Panel, reply: String? = nil) {
        if case .thread = next {
            if case .thread = panel {} else { threadBack = panel }
        }
        if panel == .settings && next != .settings { resetAgentConnection(); passwordChangeError = nil; accountDeletionError = nil; onboarding.bindingChallenge = nil }
        if panel != next { agents.uncertainHandoffs.removeAll() }
        panel = next
        if multiAgent, case .category(let id) = next { initializeParticipants(.category(id)) }
        seen.removeAll()
        clearThreadHistory()
        catalog = nil
        replyTarget = reply.map(ReplyTarget.inbox)
        if usesHistoryWindow, !historySuspended, case .thread(let chat) = next {
            historyWindow = historyCache.get(chat: chat)
            projectHistory(chat)
        }
    }

    func consumeReplyTarget() { replyTarget = nil }

    func refresh() async { await use { try await refreshWorkspace($0) } }

    func refreshForeground() async {
        foregroundAvatars = true
        historySuspended = false
        guard screen == .workspace else { return }
        if offline { await reconnect(); return }
        await use(quiet: true) { api in
            if file != nil { try await checkFileAuthorization(api) }
            else { try await refreshWorkspace(api) }
        }
    }

    func tick() async {
        guard !busy, !polling, !historySuspended, screen == .workspace else { return }
        if offline {
            if ContinuousClock.now >= nextReconnect { await reconnect() }
            return
        }
        if let catalogExpiresAt, ContinuousClock.now >= catalogExpiresAt {
            catalog = nil
            self.catalogExpiresAt = nil
        }
        if file != nil, ContinuousClock.now >= nextFileAuthorization {
            await use(quiet: true) { try await checkFileAuthorization($0) }
            return
        }
        if !seen.isEmpty {
            await use(quiet: true) { try await sendSeen($0) }
        }
        guard lastRefresh.duration(to: .now) >= .seconds(5) else { return }
        if multiAgent { await use(quiet: true) { try await refreshWorkspace($0) }; return }
        switch panel {
        case .thread, .inbox:
            await use(quiet: true) { try await refreshWorkspace($0) }
        case .settings where agentPairingAvailable && !agentConnectionFailed:
            await use(quiet: true) { try await refreshWorkspace($0) }
        default:
            guard lastRefresh.duration(to: .now) >= .seconds(18) else { return }
            await use(quiet: true) { try await refreshWorkspace($0) }
        }
    }

    func markVisible(chat: String, turn: String, visible: Bool) {
        guard panel == .thread(chat), !historySuspended, !usesHistoryWindow || historyVerified else { return }
        if visible, !marked.contains(turn) { seen.insert(turn) }
        if !visible { seen.remove(turn) }
    }

    func suspendReadReceipts() { seen.removeAll() }

    func suspendForBackground() {
        knowledge.flushDraft()
        foregroundAvatars = false
        historySuspended = true
        inboxGeneration += 1
        inbox = []
        clearThreadHistory()
        historyCache.clear()
        discardProfileAvatars()
        suspendReadReceipts()
        dismissFile()
    }

    private func sendSeen(_ api: NativeAPI) async throws {
        guard case .thread(let chat) = panel else { return }
        for id in Array(seen) where seen.contains(id) {
            if multiAgent {
                guard historyVerified, !historySuspended, agents.timeline.entries.contains(where: { $0.notifiable && $0.id == id }) else { continue }
                try await api.agentPerform(.read(chat: chat, delivery: id))
            } else { try await api.perform(.readReply(chat: chat, id: id)) }
            marked.insert(id)
            seen.remove(id)
        }
    }

    func refreshWorkspace(_ api: NativeAPI) async throws {
        if multiAgent { try await refreshPanel(api); return }
        if usesHistoryWindow, case .thread = panel {
            try await refreshPanel(api)
            directory = try await api.directory()
        } else {
            directory = try await api.directory()
            try await refreshPanel(api)
        }
    }

    private func refreshPanel(_ api: NativeAPI) async throws {
        defer { lastRefresh = .now }
        if multiAgent {
            try await refreshAgents(api)
            switch panel {
            case .thread, .inbox: try await refreshAgentPanel(api); return
            case .directory, .category, .agents, .agent:
                try await loadProfileAvatars(api)
                return
            default: break
            }
        }
        switch panel {
        case .thread(let chat):
            let generation = historyGeneration
            guard currentHistory(chat, generation) else { return }
            if entryUnread == nil {
                let entries = try await api.inbox()
                guard currentHistory(chat, generation) else { return }
                entryUnread = Set(entries.lazy.filter { $0.chat == chat && $0.unread }.map(\.request))
            }
            if usesHistoryWindow { try await loadThread(chat, api: api) }
            try await refreshProfile(api)
            if !usesHistoryWindow { try await loadThread(chat, api: api) }
            try await loadProfileAvatars(api)
        case .inbox:
            let generation = inboxGeneration
            let fetched = try await api.inbox()
            guard !historySuspended, generation == inboxGeneration, panel == .inbox else { return }
            inbox = fetched
        case .settings:
            try await refreshProfile(api)
            if !multiAgent { backends = try await api.backends() }
            devices = try await api.devices()
            if isOfficialSession && supports(.hostedAccountMetadataV1) { onboarding.accountEmail = try await api.accountEmail() }
            if invitesRequired { onboarding.invites = try await api.invites() }
            if agentPairingAvailable && !agentConnectionFailed { try await loadAgentConnection(api) }
            if knowledgeAvailable {
                try await loadGitKeys(api)
                if agentPairingAvailable, agentConnection?.bound == true { try await loadAgentKnowledge(api) } else { knowledge.agent = nil }
            }
            try await loadProfileAvatars(api)
        case .knowledge:
            try await refreshKnowledge(api)
        case .directory, .category, .agents, .agent: break
        }
    }

    func loadThread(_ chat: String, api: NativeAPI) async throws {
        let generation = historyGeneration
        guard currentHistory(chat, generation) else { return }
        if usesHistoryWindow {
            try await refreshHistory(chat, api: api, generation: generation)
            return
        }
        let items = try await api.history(chat: chat)
        var newUpdates: [String: [TurnUpdate]] = [:]
        for turn in items {
            guard currentHistory(chat, generation) else { return }
            newUpdates[turn.id] = try await api.updates(chat: chat, turn: turn.id)
        }
        guard currentHistory(chat, generation) else { return }
        turns = items
        updates = newUpdates
        threadHistoryLoaded = true
    }
}

