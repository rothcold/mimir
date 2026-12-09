import Foundation
import ImageIO
import Observation
import UniformTypeIdentifiers

@MainActor @Observable
final class Workspace {
    enum Screen { case connect, signIn, workspace, reconnect }
    enum Panel: Hashable { case directory, category(String), thread(String), inbox, settings, knowledge }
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
        var hasContent: Bool { !text.trimmingCharacters(in: .whitespacesAndNewlines).isEmpty || !attachments.isEmpty }
    }

    var screen = Screen.connect
    var selection: ServerSelection?
    var panel = Panel.directory
    var busy = false
    var transferring = false
    var message: String?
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
    var replyTarget: String?
    let store: any SessionStore
    let preferences: UserDefaults
    var api: NativeAPI?
    var polling = false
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
            screen = .workspace
            try await refreshWorkspace(api)
        } catch { await handle(error, api: api) }
    }

    func verify(_ api: NativeAPI) async throws {
        if !(await api.isConnected) { try await api.connect() }
        capabilities = await api.advertisedCapabilities
    }

}
