import Foundation
import ImageIO
import Observation
import UniformTypeIdentifiers

@MainActor @Observable
final class Workspace {
    enum Screen { case connect, signIn, workspace, reconnect }
    enum Panel: Hashable { case directory, category(String), thread(String), inbox, settings }
    enum DraftScope: Hashable { case category(String), thread(String) }
    enum IdentityRole: String, Identifiable {
        case owner, agent
        var id: Self { self }
        var defaultName: String { self == .owner ? "You" : "Agent" }
    }

    private enum ProfileAvatar {
        case image(CGImage)
        case unavailable(until: ContinuousClock.Instant)
    }

    struct Draft {
        var text = ""
        var attachments: [NativeAttachment] = []
        var approval: String?
        var hasContent: Bool { !text.trimmingCharacters(in: .whitespacesAndNewlines).isEmpty || !attachments.isEmpty }
    }

    private(set) var screen = Screen.connect
    private(set) var selection: ServerSelection?
    private(set) var panel = Panel.directory
    private(set) var busy = false
    private(set) var transferring = false
    private(set) var message: String?
    private(set) var directory: WorkspaceDirectory?
    private(set) var device: Device?
    private(set) var devices: [Device] = []
    private(set) var profile: Profile?
    private var profileAvatars: [String: ProfileAvatar] = [:]
    private var profileAvatarGeneration = 0
    private var foregroundAvatars = false
    private(set) var backends: [BackendProfile] = []
    private(set) var catalog: SlashCatalog?
    private(set) var inbox: [InboxEntry] = []
    private var inboxGeneration = 0
    private(set) var turns: [Turn] = []
    private(set) var threadHistoryLoaded = false
    private(set) var loadingEarlierHistory = false
    private(set) var historyVerified = false
    private(set) var openedActivityTurns: Set<String> = []
    private(set) var integrationStatus: IntegrationStatus?
    private(set) var revealedIntegrationToken: String?
    private(set) var passwordChangeError: String?
    private(set) var capabilities: Set<Capability> = []
    let officialSelection: ServerSelection?
    let officialConfigError: String?
    private(set) var updates: [String: [TurnUpdate]] = [:]
    private(set) var file: DownloadedFile?
    private(set) var replyTarget: String?
    private let store: any SessionStore
    private let preferences: UserDefaults
    private var api: NativeAPI?
    private var polling = false
    private var catalogExpiresAt: ContinuousClock.Instant?
    private var drafts: [DraftScope: Draft] = [:]
    private var pending: [DraftScope: WireMessage] = [:]
    private var threadBack = Panel.directory
    private var seen: Set<String> = []
    private var marked: Set<String> = []
    private var lastRefresh = ContinuousClock.now
    private var hadInitialSelection = false
    private var fileGeneration = 0
    private var nextFileAuthorization = ContinuousClock.now
    private var historyCache = HistorySessionCache()
    private var historyWindow: HistoryWindowState?
    private var historyGeneration = 0
    private var historySuspended = false
    private var integrationRevealGeneration = 0

    init(store: any SessionStore = SessionKeychain(), preferences: UserDefaults = .standard,
         officialConfig: OfficialServerConfig = OfficialServerConfig()) {
        self.store = store
        self.preferences = preferences
        switch officialConfig.state {
        case .configured(let selection): officialSelection = selection; officialConfigError = nil
        case .invalid(let error): officialSelection = nil; officialConfigError = error
        case .unconfigured: officialSelection = nil; officialConfigError = nil
        }
    }

    var isOfficialSession: Bool { selection?.official == true }
    func supports(_ capability: Capability) -> Bool { capability != .unknown && capabilities.contains(capability) }
    var usesHistoryWindow: Bool { supports(.historyWindowV1) }
    var hasEarlierHistory: Bool { historyWindow?.older != nil }
    var historyIncludesLatest: Bool { historyWindow?.includesLatest ?? true }
    func hasActivity(turnID: String) -> Bool {
        if usesHistoryWindow { return historyWindow?.rows.contains { $0.id == turnID && $0.hasUpdates } == true }
        return updates[turnID]?.isEmpty == false
    }

    var lastAddress: String { preferences.string(forKey: "lastNoiseEndpoint") ?? "" }
    var lastPin: String { preferences.string(forKey: "lastNoisePublicPin") ?? "" }

    func restoreSelection() async {
        guard !hadInitialSelection else { return }
        hadInitialSelection = true
        DownloadedFile.discardPreviousDownloads()
        if !lastAddress.isEmpty && !lastPin.isEmpty { await connect(address: lastAddress, pin: lastPin) }
        else if let officialSelection { await establish(officialSelection) }
        else if let officialConfigError { message = officialConfigError }
    }

    func connect(address: String, pin: String) async {
        guard screen == .connect, !busy else { return }
        do { await establish(try ServerSelection(address: address, pin: pin)) }
        catch { report(error) }
    }

    func reconnect() async {
        guard screen == .reconnect, !busy, let selection else { return }
        await establish(selection)
    }

    private func establish(_ selection: ServerSelection) async {
        busy = true
        message = nil
        defer { busy = false }
        let api = NativeAPI(selection: selection)
        self.api = api
        self.selection = selection
        do {
            try await verify(api)
            if !selection.official {
                preferences.set(selection.address, forKey: "lastNoiseEndpoint")
                preferences.set(selection.pinHex, forKey: "lastNoisePublicPin")
            }
            guard let credential = try store.read(for: selection) else {
                clearWorkspace(keepDrafts: false)
                screen = .signIn
                return
            }
            do { device = try await api.restore(credential) }
            catch APIError.rejected(.unauthorized, _) {
                await clearAuthorization(api, next: .signIn)
                if message == nil { message = "This device session is no longer valid. Sign in again." }
                return
            }
            screen = .workspace
            try await refreshWorkspace(api)
        } catch { await handle(error, api: api) }
    }

    private func verify(_ api: NativeAPI) async throws {
        if !(await api.isConnected) { try await api.connect() }
        capabilities = await api.advertisedCapabilities
    }

    func signIn(owner: String, name: String) async {
        guard !isOfficialSession else { return }
        await signIn { try await $0.login(owner: owner, name: name) }
    }

    func signInPassword(username: String, password: String, name: String) async {
        guard isOfficialSession else { return }
        await signIn { api in
            try await api.loginPassword(username: username.trimmingCharacters(in: .whitespacesAndNewlines),
                                        password: password, name: name.trimmingCharacters(in: .whitespacesAndNewlines))
        }
    }

    private func signIn(_ login: (NativeAPI) async throws -> LoginReceipt) async {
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
            device = receipt.device
            screen = .workspace
            try await refreshWorkspace(api)
        } catch APIError.rejected(.unauthorized, _) where isOfficialSession && screen == .signIn {
            message = "Sign-in denied. Check your username and password."
        } catch APIError.rejected(.rateLimited, let detail) where isOfficialSession && screen == .signIn {
            message = detail
        } catch { await handle(error, api: api) }
    }

    func signOut() async {
        hideIntegrationToken()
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
        await use { api in
            setPanel(next, reply: reply)
            try await refreshPanel(api)
        }
    }

    var parentPanel: Panel? {
        switch panel {
        case .category: .directory
        case .thread: threadBack
        default: nil
        }
    }

    private func setPanel(_ next: Panel, reply: String? = nil) {
        if case .thread = next {
            if case .thread = panel {} else { threadBack = panel }
        }
        if panel == .settings && next != .settings { hideIntegrationToken(); passwordChangeError = nil }
        panel = next
        seen.removeAll()
        clearThreadHistory()
        catalog = nil
        replyTarget = reply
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
        await use(quiet: true) { api in
            if file != nil { try await checkFileAuthorization(api) }
            else { try await refreshWorkspace(api) }
        }
    }

    func tick() async {
        guard !busy, !polling, !historySuspended, screen == .workspace else { return }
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
        switch panel {
        case .thread, .inbox:
            await use(quiet: true) { try await refreshWorkspace($0) }
        case .settings where supports(.hermesIntegrationV1):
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
        foregroundAvatars = false
        historySuspended = true
        inboxGeneration += 1
        inbox = []
        clearThreadHistory()
        historyCache.clear()
        hideIntegrationToken()
        discardProfileAvatars()
        suspendReadReceipts()
        dismissFile()
    }

    private func sendSeen(_ api: NativeAPI) async throws {
        guard case .thread(let chat) = panel else { return }
        for id in Array(seen) where seen.contains(id) {
            try await api.perform(.readReply(chat: chat, id: id))
            marked.insert(id)
            seen.remove(id)
        }
    }

    private func refreshWorkspace(_ api: NativeAPI) async throws {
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
        switch panel {
        case .thread(let chat):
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
            backends = try await api.backends()
            devices = try await api.devices()
            if supports(.hermesIntegrationV1) { try await loadIntegrationStatus(api) }
            try await loadProfileAvatars(api)
        case .directory, .category: break
        }
    }

    private func loadThread(_ chat: String, api: NativeAPI) async throws {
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

    private func use(quiet: Bool = false, transfer: Bool = false, _ run: (NativeAPI) async throws -> Void) async {
        guard screen == .workspace, !busy else { return }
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
            guard screen == .workspace, let api else { return }
            transferring = transfer
            message = nil
            try await run(api)
        } catch {
            if let api { await handle(error, api: api) }
        }
    }

    private func handle(_ error: any Error, api: NativeAPI) async {
        report(error)
        if case APIError.rejected(.unauthorized, _) = error, screen != .signIn || device != nil {
            await clearAuthorization(api)
        } else if !(await api.isConnected) {
            await api.close()
            capabilities = []
            clearWorkspace(keepDrafts: true)
            screen = .reconnect
        }
    }

    private func clearAuthorization(_ api: NativeAPI, next: Screen = .reconnect) async {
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

    private func clearWorkspace(keepDrafts: Bool) {
        device = nil
        directory = nil
        historyCache.clear()
        clearThreadHistory()
        hideIntegrationToken()
        integrationStatus = nil
        passwordChangeError = nil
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
        if !keepDrafts {
            panel = .directory
            threadBack = .directory
            replyTarget = nil
            drafts = [:]
            pending = [:]
        }
    }

    private func isSlash(_ text: String) -> Bool { text.trimmingCharacters(in: .whitespacesAndNewlines).hasPrefix("/") }

    private func approvalCommand(_ text: String) -> ApprovalChoice? {
        let words = text.lowercased().split(whereSeparator: \.isWhitespace)
        return switch words {
        case ["/approve"], ["/approve", "once"]: .once
        case ["/approve", "session"]: .session
        case ["/deny"]: .deny
        default: nil
        }
    }
}

extension Workspace {
    private func clearThreadHistory() {
        historyGeneration += 1
        historyWindow = nil
        turns = []
        updates = [:]
        threadHistoryLoaded = false
        historyVerified = false
        loadingEarlierHistory = false
        openedActivityTurns = []
        if usesHistoryWindow, case .thread(let chat) = panel { drafts[.thread(chat)]?.approval = nil }
    }

    private func currentHistory(_ chat: String, _ generation: Int) -> Bool {
        !historySuspended && generation == historyGeneration && panel == .thread(chat)
    }

    private func projectHistory(_ chat: String) {
        let items = historyWindow?.rows ?? []
        let ids = Set(items.map(\.id))
        var projected = items.map(\.turn)
        if historyIncludesLatest {
            projected += historyCache.receipts(chat: chat).filter { !ids.contains($0.id) }.map(\.turn)
        }
        turns = projected
        threadHistoryLoaded = historyWindow != nil || !turns.isEmpty
        openedActivityTurns.formIntersection(ids)
        updates = updates.filter { ids.contains($0.key) }
    }

    private func refreshHistory(_ chat: String, api: NativeAPI, generation: Int) async throws {
        if var window = historyWindow {
            var cursors = Set<String>()
            delta: while true {
                guard cursors.insert(window.since).inserted else { throw APIError.incompatible }
                let result = try await api.historyChanges(chat: chat, since: window.since)
                guard currentHistory(chat, generation) else { return }
                switch result {
                case .reset:
                    historyCache.invalidate(chat: chat)
                    historyWindow = nil
                    historyVerified = false
                    updates = [:]
                    openedActivityTurns = []
                    seen.removeAll()
                    drafts[.thread(chat)]?.approval = nil
                    projectHistory(chat)
                    break delta
                case .changes(let items, let since, let more):
                    window = try applyHistoryChanges(window: window, items: items, since: since, more: more)
                    try historyCache.advance(chat: chat, since: since, items: items, more: more)
                    reconcileHistory(chat, items: items)
                    historyWindow = window
                    projectHistory(chat)
                    if !more { break delta }
                }
            }
        }
        if historyWindow == nil { try await fetchLatestHistory(chat, api: api, generation: generation) }
        guard currentHistory(chat, generation) else { return }
        if let replyTarget {
            var cursors = Set<String>()
            while !turns.contains(where: { $0.id == replyTarget }), let older = historyWindow?.older {
                guard cursors.insert(older).inserted else { throw APIError.incompatible }
                try await fetchEarlierHistory(chat, api: api, generation: generation)
                guard currentHistory(chat, generation) else { return }
            }
        }
        historyVerified = true
        try await loadWindowActivity(chat, api: api, generation: generation)
    }

    private func reconcileHistory(_ chat: String, items: [WindowTurn]) {
        historyCache.reconcile(chat: chat, items: items)
        let scope = DraftScope.thread(chat)
        if let request = pending[scope], items.contains(where: { $0.id == request.id }) {
            pending[scope] = nil
            drafts[scope] = nil
        }
    }

    private func fetchLatestHistory(_ chat: String, api: NativeAPI, generation: Int) async throws {
        let page = try await api.latestHistory(chat: chat)
        guard currentHistory(chat, generation) else { return }
        historyWindow = try historyCache.put(chat: chat, page: page)
        reconcileHistory(chat, items: page.items)
        projectHistory(chat)
    }

    private func fetchEarlierHistory(_ chat: String, api: NativeAPI, generation: Int) async throws {
        guard let window = historyWindow, let older = window.older else { return }
        loadingEarlierHistory = true
        defer { if currentHistory(chat, generation) { loadingEarlierHistory = false } }
        let page = try await api.latestHistory(chat: chat, older: older)
        guard currentHistory(chat, generation) else { return }
        historyWindow = try prependHistory(window: window, page: page)
        reconcileHistory(chat, items: page.items)
        projectHistory(chat)
    }

    func loadEarlierHistory() async {
        guard usesHistoryWindow, hasEarlierHistory, case .thread(let chat) = panel else { return }
        await use { api in
            let generation = historyGeneration
            guard currentHistory(chat, generation) else { return }
            try await fetchEarlierHistory(chat, api: api, generation: generation)
            try await loadWindowActivity(chat, api: api, generation: generation)
        }
    }

    func jumpToLatestHistory() async {
        guard usesHistoryWindow, !historyIncludesLatest, case .thread(let chat) = panel else { return }
        await use { api in
            guard !historySuspended else { return }
            clearThreadHistory()
            replyTarget = nil
            seen.removeAll()
            try await loadThread(chat, api: api)
        }
    }

    func toggleActivity(turnID: String) async {
        guard usesHistoryWindow, historyVerified, case .thread(let chat) = panel else { return }
        await use { api in
            let generation = historyGeneration
            guard currentHistory(chat, generation), let row = historyWindow?.rows.first(where: { $0.id == turnID }),
                  row.hasUpdates else { return }
            if openedActivityTurns.remove(turnID) != nil {
                if !isLiveActivity(row) { updates[turnID] = nil }
            } else {
                openedActivityTurns.insert(turnID)
                let activity = try await api.updates(chat: chat, turn: turnID)
                guard currentHistory(chat, generation) else { return }
                updates[turnID] = activity
            }
        }
    }

    private func isLiveActivity(_ row: WindowTurn) -> Bool {
        switch row.turn.state {
        case .accepted, .reserved, .unknown, .queued: row.hasUpdates
        case .released, .answered: false
        }
    }

    private func loadWindowActivity(_ chat: String, api: NativeAPI, generation: Int) async throws {
        guard currentHistory(chat, generation) else { return }
        let rows = (historyWindow?.rows ?? []).filter { $0.hasUpdates && (isLiveActivity($0) || openedActivityTurns.contains($0.id)) }
        var activity: [String: [TurnUpdate]] = [:]
        for row in rows {
            activity[row.id] = try await api.updates(chat: chat, turn: row.id)
            guard currentHistory(chat, generation) else { return }
        }
        updates = activity
    }
}

extension Workspace {
    func hideIntegrationToken() {
        integrationRevealGeneration += 1
        revealedIntegrationToken = nil
    }

    func refreshIntegration() async {
        guard supports(.hermesIntegrationV1) else { return }
        await use { try await loadIntegrationStatus($0) }
    }

    private func loadIntegrationStatus(_ api: NativeAPI) async throws {
        let status = try await api.integrationStatus()
        integrationStatus = status
        if !status.bound { hideIntegrationToken() }
    }

    func issueIntegration() async {
        guard supports(.hermesIntegrationV1), panel == .settings, !busy else { return }
        hideIntegrationToken()
        await use { api in
            let generation = integrationRevealGeneration
            guard !historySuspended else { return }
            let token = try await api.issueIntegration()
            integrationStatus = IntegrationStatus(bound: true, lastSeen: nil)
            if generation == integrationRevealGeneration, panel == .settings { revealedIntegrationToken = token }
        }
    }

    func revokeIntegration() async {
        guard supports(.hermesIntegrationV1), !busy else { return }
        hideIntegrationToken()
        await use { api in
            try await api.revokeIntegration()
            integrationStatus = IntegrationStatus(bound: false, lastSeen: nil)
        }
    }

    func changePassword(currentPassword: String, newPassword: String, confirmPassword: String) async {
        guard screen == .workspace, isOfficialSession, supports(.changePasswordV1), !busy else { return }
        passwordChangeError = nil
        guard !currentPassword.isEmpty else { passwordChangeError = "Enter your current password."; return }
        guard newPassword.utf8.elementsEqual(confirmPassword.utf8) else {
            passwordChangeError = "The new passwords do not match."
            return
        }
        guard currentPassword.utf8.count <= 512, newPassword.utf8.count <= 512 else {
            passwordChangeError = "Passwords must be at most 512 UTF-8 bytes."
            return
        }
        await use { api in
            do {
                try await api.changePassword(currentPassword: currentPassword, newPassword: newPassword)
                message = "Password changed. Sign in with your new password."
                await clearAuthorization(api, next: .signIn)
            } catch APIError.rejected(.invalid, let detail) {
                passwordChangeError = detail
            } catch APIError.rejected(.rateLimited, let detail) {
                passwordChangeError = detail
            } catch APIError.rejected(.unauthorized, _) {
                message = "This device session is no longer valid. Sign in again."
                await clearAuthorization(api, next: .signIn)
            } catch {
                if await api.isConnected { passwordChangeError = error.localizedDescription; return }
                message = "The password change was not confirmed and was not retried. Try your new password first. If sign-in denies it, try your previous password."
                await clearAuthorization(api, next: .signIn)
            }
        }
    }
}

extension Workspace {
    func download(_ id: String) async {
        await use(transfer: true) { api in
            let generation = fileGeneration
            let result = try await api.download(id: id)
            try await checkFileAuthorization(api)
            guard generation == fileGeneration else { result.discard(); return }
            file = result
        }
    }

    func authorizeFileExport(_ presented: DownloadedFile) async -> Bool {
        var allowed = false
        await use { api in
            guard file === presented else { return }
            try await checkFileAuthorization(api)
            allowed = file === presented
        }
        return allowed
    }

    private func checkFileAuthorization(_ api: NativeAPI) async throws {
        do {
            try await api.validateMediaAccess()
            nextFileAuthorization = .now.advanced(by: .seconds(1))
        } catch {
            dismissFile()
            throw error
        }
    }

    func dismissFile() {
        fileGeneration += 1
        file?.discard()
        file = nil
    }

    func cancelTransfer() async {
        guard transferring else { return }
        await api?.close()
    }
}

extension Workspace {
    func draft(_ scope: DraftScope) -> Draft { drafts[scope] ?? Draft() }
    func awaitingReceipt(_ scope: DraftScope) -> Bool { pending[scope] != nil }
    func discardPending(_ scope: DraftScope) { if !busy { pending[scope] = nil } }

    func setText(_ text: String, scope: DraftScope) {
        guard pending[scope] == nil else { return }
        var draft = draft(scope)
        if !isSlash(text) { draft.approval = nil }
        else if !isSlash(draft.text), case .thread = scope {
            let cards = updates.values.flatMap { $0 }.filter { !$0.choices.isEmpty }
            draft.approval = cards.count == 1 ? cards.first?.id : nil
        }
        draft.text = text
        drafts[scope] = draft
    }

    func removeAttachment(_ id: String, scope: DraftScope) {
        guard !busy, pending[scope] == nil else { return }
        drafts[scope]?.attachments.removeAll { $0.id == id }
    }

    func attach(_ files: [URL], scope: DraftScope) async {
        guard pending[scope] == nil else { return }
        guard draft(scope).attachments.count + files.count <= 8 else { message = "A message can have up to eight files."; return }
        await use(transfer: true) { api in
            for file in files {
                let attachment = try await api.upload(file, purpose: .turn, mime: nil)
                var updated = draft(scope)
                updated.attachments.append(attachment)
                drafts[scope] = updated
            }
        }
    }

    func send(_ scope: DraftScope) async {
        let draft = draft(scope)
        guard draft.hasContent else { return }
        if let choice = approvalCommand(draft.text) {
            guard case .thread(let chat) = scope, let id = draft.approval, draft.attachments.isEmpty,
                  updates.values.flatMap({ $0 }).contains(where: { $0.id == id && $0.choices.contains(choice) }) else {
                message = "Use a currently displayed approval card for this decision. It was not sent."
                return
            }
            await decide(chat: chat, id: id, choice: choice, clearDraft: true)
            return
        }
        await use { api in
            let value = pending[scope] ?? WireMessage(id: UUID().uuidString.lowercased(), text: draft.text,
                                                     attachments: draft.attachments.map(\.id))
            pending[scope] = value
            do { try await enqueue(value, in: scope, attachments: draft.attachments, api: api) }
            catch APIError.rejected(let code, let detail) {
                if code != .unauthorized { pending[scope] = nil }
                throw APIError.rejected(code, detail)
            }
            pending[scope] = nil
            drafts[scope] = nil
            try await refreshWorkspace(api)
        }
    }

    private func enqueue(_ value: WireMessage, in scope: DraftScope, attachments: [NativeAttachment], api: NativeAPI) async throws {
        let chat: String
        let sentAt: Int64?
        let fresh: Bool
        switch scope {
        case .category(let category):
            let receipt: CreatedThread = try await api.call(.startThread(channel: category, message: value), .threadStarted)
            guard receipt.id == value.id else { throw APIError.incompatible }
            chat = receipt.id
            sentAt = receipt.sentAt
            fresh = receipt.fresh
            setPanel(.thread(chat))
        case .thread(let thread):
            let receipt: QueuedTurn = try await api.call(.sendTurn(chat: thread, message: value), .turnSent)
            guard receipt.id == value.id else { throw APIError.incompatible }
            chat = thread
            sentAt = receipt.sentAt
            fresh = receipt.fresh
        }
        if fresh, usesHistoryWindow, !historySuspended {
            if panel == .thread(chat), !historyIncludesLatest {
                clearThreadHistory()
                replyTarget = nil
                seen.removeAll()
            }
            historyCache.recordReceipt(chat: chat, receipt: ReceiptedTurn(id: value.id, text: value.text, attachments: attachments,
                                                                         sentAt: sentAt))
            if panel == .thread(chat) { projectHistory(chat) }
        }
    }
}

extension Workspace {
    func identity(_ role: IdentityRole) -> Profile.Identity? {
        role == .owner ? profile?.owner : profile?.agent
    }

    func identityName(_ role: IdentityRole) -> String {
        guard let name = identity(role)?.name, !name.isEmpty else { return role.defaultName }
        return name
    }

    func identityAvatar(_ role: IdentityRole) -> CGImage? {
        guard let id = identity(role)?.avatar, case .image(let image) = profileAvatars[id] else { return nil }
        return image
    }

    private func discardProfileAvatars() {
        profileAvatarGeneration += 1
        profileAvatars.removeAll()
    }

    private func acceptProfile(_ next: Profile) {
        profile = next
        profileAvatars = profileAvatars.filter { $0.key == next.owner.avatar || $0.key == next.agent.avatar }
    }

    private func refreshProfile(_ api: NativeAPI) async throws {
        let receipt: ProfileReceipt = try await api.call(.profile, .profile)
        acceptProfile(receipt.profile)
    }

    private func loadProfileAvatars(_ api: NativeAPI) async throws {
        guard foregroundAvatars, let profile else { return }
        let generation = profileAvatarGeneration
        for id in Set([profile.owner.avatar, profile.agent.avatar].compactMap { $0 }) {
            guard profileAvatarGeneration == generation else { return }
            switch profileAvatars[id] {
            case .image: continue
            case .unavailable(let until) where .now < until: continue
            default: break
            }
            let result: (NativeAttachment, Data)?
            do {
                result = try await api.downloadAvatar(id: id) { [weak self] in
                    await self?.profileAvatarGeneration == generation
                }
            } catch APIError.rejected(let code, _) where code != .unauthorized {
                result = nil
            }
            guard profileAvatarGeneration == generation else { return }
            if let (attachment, data) = result, let image = Self.avatarThumbnail(attachment, data: data) {
                profileAvatars[id] = .image(image)
            } else {
                profileAvatars[id] = .unavailable(until: .now.advanced(by: .seconds(60)))
            }
        }
    }

    private static func avatarThumbnail(_ attachment: NativeAttachment, data: Data) -> CGImage? {
        guard let expected = UTType(mimeType: attachment.mime),
              let source = CGImageSourceCreateWithData(data as CFData, [kCGImageSourceShouldCache: false] as CFDictionary),
              CGImageSourceGetType(source) as String? == expected.identifier,
              CGImageSourceGetStatus(source) == .statusComplete,
              let properties = CGImageSourceCopyPropertiesAtIndex(source, 0, nil) as? [CFString: Any],
              let width = properties[kCGImagePropertyPixelWidth] as? Int,
              let height = properties[kCGImagePropertyPixelHeight] as? Int,
              (1...8192).contains(width), (1...8192).contains(height), width * height <= 32 * 1024 * 1024 else { return nil }
        return CGImageSourceCreateThumbnailAtIndex(source, 0, [
            kCGImageSourceCreateThumbnailFromImageAlways: true,
            kCGImageSourceCreateThumbnailWithTransform: true,
            kCGImageSourceThumbnailMaxPixelSize: 128,
            kCGImageSourceShouldCacheImmediately: true,
        ] as CFDictionary)
    }

    func settingsProfile(_ role: IdentityRole, patch: IdentityPatch) async {
        await use { api in try await patchProfile(api, role: role, patch: patch) }
    }

    func updateAvatar(_ role: IdentityRole, url: URL) async {
        await use(transfer: true) { api in
            let item = try await api.upload(url, purpose: .avatar, mime: nil)
            try await patchProfile(api, role: role, patch: IdentityPatch(avatar: .set(item.id)))
        }
    }

    private func patchProfile(_ api: NativeAPI, role: IdentityRole, patch: IdentityPatch) async throws {
        let request = NativeRequest.updateProfile(owner: role == .owner ? patch : nil, agent: role == .agent ? patch : nil)
        let receipt: ProfileReceipt = try await api.call(request, .profile)
        acceptProfile(receipt.profile)
        try await loadProfileAvatars(api)
    }

    func syncProfile(_ backend: String?) async {
        await use { api in
            let receipt: ProfileReceipt = try await api.call(.syncProfile(backend: backend), .profile)
            acceptProfile(receipt.profile)
            try await loadProfileAvatars(api)
            switch receipt.profile.sync?.refresh {
            case .refreshed: message = "Agent profile refreshed."
            case .timedOut: message = "The backend didn’t respond before the refresh deadline."
            case .offline: message = "The backend is offline."
            case nil: break
            }
            backends = try await api.backends()
        }
    }

    func revoke(_ id: String) async {
        await use { api in
            let result: Revocation = try await api.call(.revokeDevice(id: id), .revoked)
            if result.current { await clearAuthorization(api) }
            else { devices = try await api.devices() }
        }
    }
}
