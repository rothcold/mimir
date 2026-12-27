import Foundation

enum APIError: LocalizedError {
    case invalidAddress, invalidPin, incompatible, disconnected, connectionInUse, localFile, keychainWrite
    case unsupportedOfficialAccount, hostedServerRequiresOfficialMode, unsupportedCapability
    case rejected(Rejection, String)

    var errorDescription: String? {
        switch self {
        case .invalidAddress: "Enter a private IP address, optionally followed by a port (default 8768). Use brackets for IPv6."
        case .invalidPin: "Enter the independently verified 64-character server pin."
        case .incompatible: "The server returned an invalid or incompatible Noise response."
        case .disconnected: "The connection closed. Check your private network, then reconnect."
        case .connectionInUse: "Wait for the current request to finish."
        case .localFile: "Couldn’t read or write the entire file locally."
        case .keychainWrite: "Couldn’t save the device credential. Check the device list from another device for any new enrollment."
        case .unsupportedOfficialAccount: "This server does not advertise official account sign-in."
        case .hostedServerRequiresOfficialMode: "This hosted server requires official sign-in. No owner token was sent."
        case .unsupportedCapability: "This server does not support the requested feature."
        case .rejected(let code, let message):
            code == .unauthorized ? "Sign-in was rejected or this device session is no longer valid." : message
        }
    }
}

struct WireMessage: Encodable, Sendable, Equatable {
    let id: String
    let text: String
    let attachments: [String]
}

enum AvatarPatch: Encodable, Sendable {
    case clear, set(String)

    func encode(to encoder: Encoder) throws {
        var box = encoder.container(keyedBy: Key.self)
        switch self {
        case .clear: try box.encode("clear", forKey: .type)
        case .set(let id):
            try box.encode("set", forKey: .type)
            try box.encode(id, forKey: .id)
        }
    }

    private enum Key: String, CodingKey { case type, id }
}

struct IdentityPatch: Encodable, Sendable {
    var name: String?
    var avatar: AvatarPatch?
}

enum UploadPurpose: String, Encodable, Sendable {
    case turn, avatar
    var limit: UInt64 { (self == .avatar ? 5 : 25) * 1024 * 1024 }
}

enum ApprovalChoice: String, Codable, Sendable, Identifiable {
    case once, session, deny
    var id: Self { self }
    var label: String {
        switch self {
        case .once: "Allow once"
        case .session: "Allow for session"
        case .deny: "Deny"
        }
    }
}

struct NativeRequest: Encodable, Sendable {
    private enum Kind: String, Encodable, Sendable {
        case status
        case login = "login_native"
        case loginPassword = "login_native_password"
        case signupBegin = "signup_begin", signupVerify = "signup_verify", signupResend = "signup_resend"
        case recoveryBegin = "recovery_begin", recoveryResend = "recovery_resend", recoveryFinish = "recovery_finish"
        case accountEmail = "account_email", emailBindBegin = "email_bind_begin"
        case emailBindVerify = "email_bind_verify", emailBindResend = "email_bind_resend"
        case githubBegin = "github_begin", githubExchange = "github_exchange", githubEnroll = "github_enroll"
        case resume = "resume_native"
        case changePassword = "change_password", setPassword = "set_password", deleteAccount = "delete_account"
        case invites, inviteCreate = "invite_create", inviteRevoke = "invite_revoke"
        case integrationStatus = "integration_status"
        case issueIntegration = "issue_integration"
        case revokeIntegration = "revoke_integration"
        case agentPairPreview = "agent_pair_preview", agentPairDecide = "agent_pair_decide"
        case agentPairProgress = "agent_pair_progress", agentPairCancel = "agent_pair_cancel"
        case agentConnection = "agent_connection", agentDisconnect = "agent_disconnect"
        case me, logout
        case devices
        case revokeDevice = "revoke_device"
        case profile
        case profileBackends = "profile_backends"
        case updateProfile = "update_profile"
        case syncProfile = "sync_profile"
        case slashCatalog = "slash_catalog"
        case categories
        case threads
        case createCategory = "create_category"
        case renameCategory = "rename_category"
        case archiveCategory = "archive_category"
        case startThread = "start_thread"
        case renameThread = "rename_thread"
        case moveThread = "move_thread"
        case archiveThread = "archive_thread"
        case history
        case latestHistory = "latest_history"
        case historyChanges = "history_changes"
        case turnUpdates = "turn_updates"
        case sendTurn = "send_turn"
        case releaseTurn = "release_turn"
        case decideApproval = "decide_approval"
        case inbox
        case readThread = "read_thread"
        case readReply = "read_reply"
        case upload
        case uploadFinish = "upload_finish"
        case download
        case downloadNext = "download_next"
        case downloadCancel = "download_cancel"
    }

    private let type: Kind
    private var ownerToken: String?
    private var name: String?
    private var pin: [UInt8]?
    // Enrollment distinguishes an explicit null (returning GitHub identity) from an absent field.
    private var username: String??
    private var password: String?
    private var email: String?
    private var challenge: String?
    private var code: String?
    private var clientNonce: [UInt8]?
    private var state: String?
    private var proof: String?
    private var invite: String?
    private struct NativeDevice: Encodable, Sendable { let type = "native"; let name: String }
    private var device: NativeDevice?
    private var currentPassword: String?
    private var newPassword: String?
    private var credential: [UInt8]?
    private var after: String?
    private var older: String?
    private var since: String?
    private var id: String?
    private var owner: IdentityPatch?
    private var agent: IdentityPatch?
    private var backend: String?
    private var includeArchived: Bool?
    private var archived: Bool?
    private var channel: String?
    private var message: WireMessage?
    private var title: String?
    private var chat: String?
    private var turn: String?
    private var choice: ApprovalChoice?
    private var purpose: UploadPurpose?
    private var filename: String?
    private var size: UInt64?
    private var mime: String?
    private var userCode: String?
    private var generation: String?
    private var decision: AgentPairDecision?

    static var status: Self { Self(type: .status) }
    static func login(owner: String, name: String) -> Self { Self(type: .login, ownerToken: owner, name: name) }
    static func loginPassword(pin: Data, username: String, password: String, name: String) -> Self {
        Self(type: .loginPassword, name: name, pin: Array(pin), username: username, password: password)
    }
    /// Send `invite` only when the server advertises `hosted_invites_v1`.
    static func signup(pin: Data, username: String, password: String, email: String, invite: String?) -> Self {
        Self(type: .signupBegin, pin: Array(pin), username: username, password: password, email: email, invite: invite)
    }
    static func verifyBinding(_ challenge: String, code: String) -> Self {
        Self(type: .emailBindVerify, challenge: challenge, code: code)
    }
    static func verifySignup(pin: Data, challenge: String, code: String) -> Self {
        Self(type: .signupVerify, pin: Array(pin), challenge: challenge, code: code)
    }
    static func resend(pin: Data?, challenge: String) -> Self {
        Self(type: pin == nil ? .emailBindResend : .signupResend, pin: pin.map(Array.init), challenge: challenge)
    }
    var isRecovery: Bool { type == .recoveryBegin || type == .recoveryResend || type == .recoveryFinish }
    static func recovery(pin: Data, email: String) -> Self { Self(type: .recoveryBegin, pin: Array(pin), email: email) }
    static func resendRecovery(pin: Data, challenge: String) -> Self { Self(type: .recoveryResend, pin: Array(pin), challenge: challenge) }
    static func finishRecovery(pin: Data, challenge: String, code: String, newPassword: String) -> Self {
        Self(type: .recoveryFinish, pin: Array(pin), challenge: challenge, code: code, newPassword: newPassword)
    }
    static var accountEmail: Self { Self(type: .accountEmail) }
    static func bindEmail(_ email: String) -> Self { Self(type: .emailBindBegin, email: email) }
    static func githubBegin(pin: Data, nonce: [UInt8]) -> Self {
        Self(type: .githubBegin, pin: Array(pin), clientNonce: nonce)
    }
    static func githubExchange(pin: Data, nonce: [UInt8], state: String, code: String) -> Self {
        Self(type: .githubExchange, pin: Array(pin), code: code, clientNonce: nonce, state: state)
    }
    static func githubEnroll(pin: Data, nonce: [UInt8], proof: String, username: String?, invite: String?, name: String) -> Self {
        Self(type: .githubEnroll, pin: Array(pin), username: .some(username), clientNonce: nonce,
             proof: proof, invite: invite, device: NativeDevice(name: name))
    }
    static func changePassword(currentPassword: String, newPassword: String) -> Self {
        Self(type: .changePassword, currentPassword: currentPassword, newPassword: newPassword)
    }
    static func setPassword(newPassword: String) -> Self { Self(type: .setPassword, newPassword: newPassword) }
    static func deleteAccount(password: String) -> Self { Self(type: .deleteAccount, password: password) }
    static var invites: Self { Self(type: .invites) }
    static var inviteCreate: Self { Self(type: .inviteCreate) }
    static func inviteRevoke(id: String) -> Self { Self(type: .inviteRevoke, id: id) }
    static var integrationStatus: Self { Self(type: .integrationStatus) }
    static var issueIntegration: Self { Self(type: .issueIntegration) }
    static var revokeIntegration: Self { Self(type: .revokeIntegration) }
    static func agentPairPreview(code: String) -> Self { Self(type: .agentPairPreview, userCode: code) }
    static func agentPairDecide(code: String, generation: String, decision: AgentPairDecision) -> Self {
        Self(type: .agentPairDecide, userCode: code, generation: generation, decision: decision)
    }
    static func agentPairProgress(code: String) -> Self { Self(type: .agentPairProgress, userCode: code) }
    static func agentPairCancel(code: String) -> Self { Self(type: .agentPairCancel, userCode: code) }
    static var agentConnection: Self { Self(type: .agentConnection) }
    static func agentDisconnect(generation: String) -> Self { Self(type: .agentDisconnect, generation: generation) }
    static func resume(pin: Data, credential: Data) -> Self {
        Self(type: .resume, pin: Array(pin), credential: Array(credential))
    }
    static var me: Self { Self(type: .me) }
    static var logout: Self { Self(type: .logout) }
    var isLogout: Bool { type == .logout }
    static func devices(after: String?) -> Self { Self(type: .devices, after: after) }
    static func revokeDevice(id: String) -> Self { Self(type: .revokeDevice, id: id) }
    static var profile: Self { Self(type: .profile) }
    static func profileBackends(after: String?) -> Self { Self(type: .profileBackends, after: after) }
    static func updateProfile(owner: IdentityPatch?, agent: IdentityPatch?) -> Self {
        Self(type: .updateProfile, owner: owner, agent: agent)
    }
    static func syncProfile(backend: String?) -> Self { Self(type: .syncProfile, backend: backend) }
    static var slashCatalog: Self { Self(type: .slashCatalog) }
    static func categories(after: String?) -> Self { Self(type: .categories, after: after, includeArchived: true) }
    static func threads(after: String?) -> Self { Self(type: .threads, after: after, includeArchived: true) }
    static func createCategory(name: String) -> Self { Self(type: .createCategory, name: name) }
    static func renameCategory(id: String, name: String) -> Self { Self(type: .renameCategory, name: name, id: id) }
    static func archiveCategory(id: String, archived: Bool) -> Self { Self(type: .archiveCategory, id: id, archived: archived) }
    static func startThread(channel: String, message: WireMessage) -> Self {
        Self(type: .startThread, channel: channel, message: message)
    }
    static func renameThread(id: String, title: String) -> Self { Self(type: .renameThread, id: id, title: title) }
    static func moveThread(id: String, channel: String) -> Self { Self(type: .moveThread, id: id, channel: channel) }
    static func archiveThread(id: String, archived: Bool) -> Self { Self(type: .archiveThread, id: id, archived: archived) }
    static func history(chat: String, after: String?) -> Self { Self(type: .history, after: after, chat: chat) }
    static func latestHistory(chat: String, older: String?) -> Self {
        Self(type: .latestHistory, older: older, chat: chat)
    }
    static func historyChanges(chat: String, since: String) -> Self {
        Self(type: .historyChanges, since: since, chat: chat)
    }
    static func turnUpdates(chat: String, turn: String, after: String?) -> Self {
        Self(type: .turnUpdates, after: after, chat: chat, turn: turn)
    }
    static func sendTurn(chat: String, message: WireMessage) -> Self { Self(type: .sendTurn, message: message, chat: chat) }
    static func releaseTurn(chat: String, id: String) -> Self { Self(type: .releaseTurn, id: id, chat: chat) }
    static func decideApproval(chat: String, id: String, choice: ApprovalChoice) -> Self {
        Self(type: .decideApproval, id: id, chat: chat, choice: choice)
    }
    static func inbox(after: String?) -> Self { Self(type: .inbox, after: after) }
    static func readThread(chat: String) -> Self { Self(type: .readThread, chat: chat) }
    static func readReply(chat: String, id: String) -> Self { Self(type: .readReply, id: id, chat: chat) }
    static func upload(purpose: UploadPurpose, filename: String, size: UInt64, mime: String?) -> Self {
        Self(type: .upload, purpose: purpose, filename: filename, size: size, mime: mime)
    }
    static var uploadFinish: Self { Self(type: .uploadFinish) }
    static func download(id: String) -> Self { Self(type: .download, id: id) }
    static var downloadNext: Self { Self(type: .downloadNext) }
    static var downloadCancel: Self { Self(type: .downloadCancel) }
}

enum OutcomeKind: String, Decodable, Sendable {
    case status, nativeLogin = "native_login", device, devices, revoked, profile
    case profileBackends = "profile_backends", slashCatalog = "slash_catalog", categories, threads
    case categoryCreated = "category_created", categoryRenamed = "category_renamed", archived
    case threadStarted = "thread_started", threadRenamed = "thread_renamed", threadMoved = "thread_moved"
    case history, turnUpdates = "turn_updates", turnSent = "turn_sent", inbox, ok
    case recoveryChallenge = "recovery_challenge", passwordRecovered = "password_recovered"
    case signupChallenge = "signup_challenge", signupVerified = "signup_verified", emailBindChallenge = "email_bind_challenge"
    case accountEmail = "account_email", githubAuthorize = "github_authorize", githubVerified = "github_verified"
    case passwordSet = "password_set", accountDeleted = "account_deleted"
    case invites, inviteCreated = "invite_created"
    case passwordChanged = "password_changed", integrationStatus = "integration_status", integrationIssued = "integration_issued"
    case latestHistory = "latest_history", historyChanges = "history_changes", historyReset = "history_reset"
    case agentPairPreview = "agent_pair_preview", agentPairProgress = "agent_pair_progress", agentConnection = "agent_connection"
}

struct Outcome<Payload: Decodable>: Decodable {
    let type: OutcomeKind
    let payload: Payload
    private enum Key: String, CodingKey { case type }

    init(from decoder: any Decoder) throws {
        type = try decoder.container(keyedBy: Key.self).decode(OutcomeKind.self, forKey: .type)
        payload = try Payload(from: decoder)
    }
}

struct EmptyResult: Decodable, Sendable {}
struct Page<T: Decodable & Sendable>: Decodable, Sendable {
    let items: [T]
    let next: String?
}
struct Paged<T: Decodable & Sendable>: Decodable, Sendable { let page: Page<T> }
enum Capability: String, Codable, Sendable, Hashable {
    case hostedAccountV1 = "hosted_account_v1"
    case hostedRegistrationV1 = "hosted_registration_v1", hostedAccountMetadataV1 = "hosted_account_metadata_v1"
    case hermesIntegrationV1 = "hermes_integration_v1"
    case agentPairingV1 = "agent_pairing_v1"
    case multiAgentV1 = "multi_agent_v1"
    case historyWindowV1 = "history_window_v1"
    case changePasswordV1 = "change_password_v1", passwordRecoveryV1 = "password_recovery_v1"
    case setPasswordV1 = "set_password_v1", deleteAccountV1 = "delete_account_v1"
    case hostedInvitesV1 = "hosted_invites_v1"
    case knowledgeBaseV1 = "knowledge_base_v1"
    case unknown

    init(from decoder: any Decoder) throws {
        self = Self(rawValue: try decoder.singleValueContainer().decode(String.self)) ?? .unknown
    }
}

struct ServiceStatus: Decodable, Sendable {
    let service: String
    let version: UInt16
    let capabilities: [Capability]

    private enum Key: String, CodingKey { case service, version, capabilities }
    init(from decoder: any Decoder) throws {
        let box = try decoder.container(keyedBy: Key.self)
        service = try box.decode(String.self, forKey: .service)
        version = try box.decode(UInt16.self, forKey: .version)
        capabilities = try box.decodeIfPresent([Capability].self, forKey: .capabilities) ?? []
    }
}
struct LoginReceipt: Decodable, Sendable { let pin: [UInt8]; let credential: [UInt8]; let device: Device }
struct DeviceReceipt: Decodable, Sendable { let device: Device }
struct DevicePage: Decodable, Sendable { let current: String; let page: Page<Device> }
struct Revocation: Decodable, Sendable { let current: Bool }
struct CreatedThread: Decodable, Sendable {
    let id: String; let title: String; let channel: String; let fresh: Bool; let sentAt: Int64?
}
struct QueuedTurn: Decodable, Sendable { let id: String; let fresh: Bool; let sentAt: Int64? }
struct IntegrationStatus: Decodable, Sendable { let bound: Bool; let lastSeen: Int64? }
struct IntegrationIssued: Decodable, Sendable { let token: String }

/// The code itself is returned only once, by `invite_create`.
struct Invite: Decodable, Sendable, Identifiable, Equatable {
    let id: String
    let hint: String
    let createdAt: Int64
    let expiresAt: Int64
    let redeemedAt: Int64?
}
struct InviteList: Decodable, Sendable, Equatable { let allowance: Int; let available: Int; let invites: [Invite] }
struct CreatedInvite: Decodable, Sendable { let code: String; let invite: Invite }

struct Device: Codable, Sendable, Identifiable {
    let id: String
    let name: String
    let createdAt: Int64
    let expiresAt: Int64
    let kind: String?
    let lastActiveAt: Int64?
}

extension DirectoryCategory: Decodable, Identifiable {
    private enum Key: String, CodingKey { case id, name, archived }
    public init(from decoder: any Decoder) throws {
        let box = try decoder.container(keyedBy: Key.self)
        self.init(id: try box.decode(String.self, forKey: .id), name: try box.decode(String.self, forKey: .name),
                  archived: try box.decode(Bool.self, forKey: .archived))
    }
}
extension DirectoryThread: Identifiable {}

struct DirectoryThreadRow: Decodable, Sendable {
    let thread: DirectoryThread
    let activitySeq: Int64

    private enum Key: String, CodingKey { case id, title, channel, archived, activitySeq }
    init(from decoder: any Decoder) throws {
        let box = try decoder.container(keyedBy: Key.self)
        thread = DirectoryThread(id: try box.decode(String.self, forKey: .id), title: try box.decode(String.self, forKey: .title),
                                 channel: try box.decode(String.self, forKey: .channel), archived: try box.decode(Bool.self, forKey: .archived))
        activitySeq = try box.decodeIfPresent(String.self, forKey: .activitySeq).flatMap(Int64.init) ?? 0
    }
}
extension NativeAttachment: Decodable, Identifiable {
    private enum Key: String, CodingKey { case id, filename, mime, kind, size }
    public init(from decoder: any Decoder) throws {
        let box = try decoder.container(keyedBy: Key.self)
        self.init(id: try box.decode(String.self, forKey: .id), filename: try box.decode(String.self, forKey: .filename),
                  mime: try box.decode(String.self, forKey: .mime), kind: try box.decode(String.self, forKey: .kind),
                  size: try box.decode(UInt64.self, forKey: .size))
    }
}

struct Turn: Decodable, Sendable, Identifiable {
    enum State: String, Decodable, Sendable { case queued, reserved, accepted, unknown, released, answered }
    let id: String
    let text: String
    let state: State
    let answer: String?
    let attachments: [NativeAttachment]
    let sentAt: Int64?
    let answeredAt: Int64?

    init(id: String, text: String, state: State, answer: String?, attachments: [NativeAttachment],
         sentAt: Int64? = nil, answeredAt: Int64? = nil) {
        self.id = id
        self.text = text
        self.state = state
        self.answer = answer
        self.attachments = attachments
        self.sentAt = sentAt
        self.answeredAt = answeredAt
    }
}

struct WindowTurn: Decodable, Sendable, Identifiable {
    let turn: Turn
    let orderSeq: Int64
    let hasUpdates: Bool
    var id: String { turn.id }

    private enum Key: String, CodingKey { case orderSeq, hasUpdates }
    init(from decoder: any Decoder) throws {
        let box = try decoder.container(keyedBy: Key.self)
        let raw = try box.decode(String.self, forKey: .orderSeq)
        guard let sequence = Int64(raw), sequence > 0, String(sequence) == raw else {
            throw DecodingError.dataCorruptedError(forKey: .orderSeq, in: box, debugDescription: "Invalid order sequence")
        }
        turn = try Turn(from: decoder)
        orderSeq = sequence
        hasUpdates = try box.decode(Bool.self, forKey: .hasUpdates)
    }
}

struct LatestHistoryPage: Decodable, Sendable {
    let items: [WindowTurn]
    let older: String?
    let since: String
}

struct LatestHistoryResult: Decodable, Sendable { let page: LatestHistoryPage }

enum HistoryChangesResult: Decodable, Sendable {
    case changes(items: [WindowTurn], since: String, more: Bool)
    case reset

    private enum Key: String, CodingKey { case type, items, since, more }
    init(from decoder: any Decoder) throws {
        let box = try decoder.container(keyedBy: Key.self)
        switch try box.decode(OutcomeKind.self, forKey: .type) {
        case .historyReset: self = .reset
        case .historyChanges:
            self = try .changes(items: box.decode([WindowTurn].self, forKey: .items),
                                since: box.decode(String.self, forKey: .since), more: box.decode(Bool.self, forKey: .more))
        default: throw APIError.incompatible
        }
    }
}

struct TurnUpdate: Decodable, Sendable, Identifiable {
    enum Kind: String, Decodable, Sendable { case progress, commentary }
    let id: String
    let kind: Kind
    let text: String
    let choices: [ApprovalChoice]
    let recordedAt: Int64?
}

struct InboxEntry: Decodable, Sendable, Identifiable {
    let request: String
    let chat: String
    let channel: String
    let unread: Bool
    let title: String
    let preview: String
    var id: String { "\(chat):\(request)" }
}

struct Profile: Decodable, Sendable {
    let owner: Identity
    let agent: Identity
    let sync: SyncResult?

    struct Identity: Decodable, Sendable { let name: String; let avatar: String? }
    struct SyncResult: Decodable, Sendable {
        enum Refresh: String, Decodable, Sendable { case refreshed, timedOut = "timed_out", offline }
        let backend: String
        let refresh: Refresh
        let name: Bool
        let avatar: Bool
    }
}
struct ProfileReceipt: Decodable, Sendable { let profile: Profile }
struct BackendProfile: Decodable, Identifiable, Sendable {
    let id: String
    let kind: String
    let name: String
    let avatar: String?
    let updatedAt: Int64
}
struct SlashCatalog: Decodable, Sendable { let commands: [String]; let skills: [String] }
struct CatalogReceipt: Decodable, Sendable { let catalog: SlashCatalog? }
