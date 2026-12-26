import Foundation
import ImageIO
import Observation
import UniformTypeIdentifiers

@MainActor @Observable
final class Workspace {
    enum Screen { case connect, signIn, workspace, reconnect }
    enum Panel: Hashable { case directory, category(String), thread(String), agents, agent(String), inbox, settings, knowledge }
    enum ReplyTarget: Equatable {
        case inbox(String), firstUnread(String)

        var id: String {
            switch self { case .inbox(let id), .firstUnread(let id): id }
        }
    }
    enum DraftScope: Hashable { case category(String), thread(String) }
    enum IdentityRole: String, Identifiable {
        case owner, agent
        var id: Self { self }
        var defaultName: String { self == .owner ? "You" : "Agent" }
    }

    enum ProfileAvatar {
        case image(CGImage)
        case unavailable(until: ContinuousClock.Instant)
    }

    struct Draft {
        var text = ""
        var attachments: [NativeAttachment] = []
        var approval: String?
        var participants: [String]?
        var invitations = Set<String>()
        var intent = AgentIntent.auto
        var hasContent: Bool {
            if !text.trimmingCharacters(in: .whitespacesAndNewlines).isEmpty || !attachments.isEmpty { return true }
            switch intent {
            case .all: return true
            case .mention(let ids): return !ids.isEmpty
            case .auto, .command: return false
            }
        }
    }

    var screen = Screen.connect
    var selection: ServerSelection?
    var panel = Panel.directory {
        didSet { if panel != oldValue { entryUnread = nil } }
    }
    var busy = false
    var transferring = false
    var message: String?
    var agents = AgentWorkspace()
    var directory: WorkspaceDirectory?
    var device: Device?
    var devices: [Device] = []
    var profile: Profile?
    var profileAvatars: [String: ProfileAvatar] = [:]
    var profileAvatarGeneration = 0
    var foregroundAvatars = false
    var backends: [BackendProfile] = []
    var catalog: SlashCatalog?
    var inbox: [InboxEntry] = []
    var inboxGeneration = 0

    struct InboxThread: Identifiable {
        let latest: InboxEntry
        let title: String
        let category: String
        let unreadCount: Int
        var id: String { latest.chat }
    }

    var inboxThreads: [InboxThread] {
        var categories: [String: String] = [:]
        for category in directory?.categories ?? [] { categories[category.id] = category.name }
        var threads: [String: DirectoryThread] = [:]
        for thread in directory?.threads ?? [] { threads[thread.id] = thread }
        var unread: [String: Int] = [:]
        for entry in inbox where entry.unread { unread[entry.chat, default: 0] += 1 }
        // Notifications arrive newest first, including late finals and archived threads.
        var seen = Set<String>()
        return inbox.compactMap { entry in
            guard seen.insert(entry.chat).inserted else { return nil }
            let thread = threads[entry.chat]
            let channel = thread?.channel ?? entry.channel
            let title = multiAgent ? entry.title : (thread?.title ?? entry.title)
            let category = multiAgent ? entry.channel : (categories[channel] ?? channel)
            return InboxThread(latest: entry, title: title, category: category, unreadCount: unread[entry.chat, default: 0])
        }
    }

    var turns: [Turn] = []
    var threadHistoryLoaded = false
    var loadingEarlierHistory = false
    var historyVerified = false
    var openedActivityTurns: Set<String> = []
    var agentConnection: AgentConnection?
    var agentConnectionFailed = false
    var agentNotice: String?
    var agentDisconnecting = false
    var passwordChangeError: String?
    var accountDeletionError: String?
    var capabilities: Set<Capability> = []
    let onboarding = HostedOnboarding()
    let knowledge = KnowledgeBase()
    let officialSelection: ServerSelection?
    let officialConfigError: String?
    var updates: [String: [TurnUpdate]] = [:]
    var file: DownloadedFile?
    // Unlike the history window, this snapshot survives receipts, paging and backgrounding.
    var entryUnread: Set<String>?
    var replyTarget: ReplyTarget?
    let store: any SessionStore
    let preferences: UserDefaults
    var api: NativeAPI?
    var polling = false
    var offline = false
    var showOfflineNotice = false
    var nextReconnect = ContinuousClock.now
    var reconnectDelay = 1
    var reconnecting = false
    var catalogExpiresAt: ContinuousClock.Instant?
    var drafts: [DraftScope: Draft] = [:]
    var pending: [DraftScope: WireMessage] = [:]
    var threadBack = Panel.directory
    var seen: Set<String> = []
    var marked: Set<String> = []
    var lastRefresh = ContinuousClock.now
    private var hadInitialSelection = false
    var fileGeneration = 0
    var nextFileAuthorization = ContinuousClock.now
    var historyCache = HistorySessionCache()
    var historyWindow: HistoryWindowState?
    var historyGeneration = 0
    var historySuspended = false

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
    var usesHistoryWindow: Bool { !multiAgent && supports(.historyWindowV1) }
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
        guard !busy, !polling, !reconnecting, let selection else { return }
        if screen == .reconnect { await establish(selection); return }
        guard screen == .workspace, offline, let previous = api, let device else { return }
        reconnecting = true
        defer { reconnecting = false }
        let next = NativeAPI(selection: selection)
        do {
            guard let credential = try store.read(for: selection) else {
                await clearAuthorization(previous, next: .signIn)
                return
            }
            try await next.connect()
            let resumed = try await next.restore(credential)
            let advertised = await next.advertisedCapabilities
            guard api === previous, offline, !Task.isCancelled else { await next.close(); return }
            guard resumed.id == device.id else {
                await next.close()
                clearWorkspace(keepDrafts: false)
                screen = .reconnect
                return
            }
            api = next
            historyWindow = nil
            historyCache.clear()
            self.device = resumed
            if multiAgent != advertised.contains(.multiAgentV1) {
                agents = AgentWorkspace()
                drafts.removeAll()
                pending.removeAll()
                clearThreadHistory()
                inbox = []
                if case .thread = panel { panel = .directory }
            }
            capabilities = advertised
            offline = false
            showOfflineNotice = false
            reconnectDelay = 1
            configureCache(selection, credential: credential, device: resumed)
            await use(quiet: true) { api in
                try await refreshWorkspace(api)
                if panel == .knowledge { try await refreshKnowledgeDocument(api) }
            }
        } catch {
            await next.close()
            guard api === previous, offline else { return }
            if case APIError.rejected(.unauthorized, _) = error {
                await clearAuthorization(previous, next: .signIn)
                report(error)
            } else if device.expiresAt <= Int64(Date().timeIntervalSince1970) {
                await clearAuthorization(previous, next: .signIn)
                message = "This device session expired. Sign in again."
            } else {
                nextReconnect = .now.advanced(by: .seconds(reconnectDelay))
                reconnectDelay = min(30, reconnectDelay * 2)
                if case NoiseFailure.Identity = error { report(error) }
            }
        }
    }

    func configureCache(_ selection: ServerSelection, credential: Data, device: Device) {
        guard knowledgeAvailable else {
            if selection.official { KnowledgeCache(selection: selection, credential: credential).clear() }
            knowledge.reset()
            if panel == .knowledge { panel = .directory }
            return
        }
        let cache = KnowledgeCache(selection: selection, credential: credential)
        cache.write("device", device)
        knowledge.cache = cache
    }

    private func openCachedWorkspace(_ selection: ServerSelection) -> Bool {
        guard selection.official, let credential = try? store.read(for: selection) else { return false }
        let cache = KnowledgeCache(selection: selection, credential: credential)
        guard let saved = cache.read("device", as: Device.self), saved.expiresAt > Int64(Date().timeIntervalSince1970),
              let libraries = cache.read("libraries", as: [KnowledgeCache.Library].self) else { return false }
        knowledge.cache = cache
        knowledge.libraries = libraries.map(\.value)
        knowledge.librariesLoaded = true
        capabilities = [.knowledgeBaseV1]
        device = saved
        panel = .knowledge
        screen = .workspace
        offline = true
        showOfflineNotice = true
        return true
    }

    func establish(_ selection: ServerSelection) async {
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
            if let device { configureCache(selection, credential: credential, device: device) }
            screen = .workspace
            try await refreshWorkspace(api)
        } catch {
            if case APIError.disconnected = error, device == nil, openCachedWorkspace(selection) { return }
            await handle(error, api: api)
        }
    }

    func verify(_ api: NativeAPI) async throws {
        if !(await api.isConnected) { try await api.connect() }
        capabilities = await api.advertisedCapabilities
    }

}
