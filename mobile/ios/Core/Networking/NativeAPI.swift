import Foundation

actor NativeAPI {
    nonisolated let selection: ServerSelection
    private var socket: NoiseSocket?
    private var link: WireLink?
    private var occupied = false
    private var authenticated = false
    private(set) var capabilities: Set<Capability> = []

    var advertisedCapabilities: Set<Capability> { capabilities }
    func supports(_ capability: Capability) -> Bool { capability != .unknown && capabilities.contains(capability) }

    init(selection: ServerSelection) { self.selection = selection }

    var isConnected: Bool { link != nil }

    func connect() async throws {
        guard !occupied, socket == nil else { throw APIError.connectionInUse }
        occupied = true
        defer { occupied = false }
        let socket = try NoiseSocket(endpoint: selection.endpoint())
        self.socket = socket
        do {
            let start = try startNativeHandshake(pin: selection.pin)
            try await socket.write(start.first, timeout: 5)
            let reply = try await socket.read(timeout: 5)
            let link = WireLink(socket: socket, codec: try start.handshake.verify(reply: reply))
            let status: ServiceStatus = try await link.call(.status, .status)
            guard status.service == "rothcold-agent", status.version == 1 else { throw APIError.incompatible }
            let advertised = Set(status.capabilities)
            if selection.official && !advertised.contains(.hostedAccountV1) { throw APIError.unsupportedOfficialAccount }
            if !selection.official && advertised.contains(.hostedAccountV1) { throw APIError.hostedServerRequiresOfficialMode }
            try Task.checkCancellation()
            guard self.socket === socket else { throw APIError.disconnected }
            capabilities = advertised
            self.link = link
        } catch {
            close()
            throw error
        }
    }

    func close() {
        socket?.close()
        socket = nil
        link = nil
        authenticated = false
        capabilities = []
    }

    func login(owner: String, name: String) async throws -> LoginReceipt {
        guard !selection.official else { throw APIError.hostedServerRequiresOfficialMode }
        return try await enroll(.login(owner: owner, name: name), keepVerifiedOnDenial: false)
    }

    func loginPassword(username: String, password: String, name: String) async throws -> LoginReceipt {
        guard selection.official, supports(.hostedAccountV1) else { throw APIError.unsupportedOfficialAccount }
        return try await enroll(.loginPassword(pin: selection.pin, username: username, password: password, name: name),
                                keepVerifiedOnDenial: true)
    }

    func registration<T: Decodable & Sendable>(_ request: NativeRequest, _ kind: OutcomeKind, signedIn: Bool = false) async throws -> T {
        if request.isRecovery {
            guard selection.official, !authenticated, !signedIn, !occupied, supports(.passwordRecoveryV1) else { throw APIError.unsupportedCapability }
            // The user can spend longer in Mail than the transport idle deadline. Reverify before sending, never replay after sending.
            close()
            try await connect()
            guard supports(.passwordRecoveryV1) else { throw APIError.unsupportedCapability }
        }
        guard selection.official, supports(.hostedRegistrationV1), authenticated == signedIn else { throw APIError.unsupportedCapability }
        return try await transaction(keepVerifiedOnDenial: !signedIn) { try await $0.call(request, kind) }
    }

    func accountEmail() async throws -> AccountEmail {
        guard selection.official, supports(.hostedAccountMetadataV1), authenticated else { throw APIError.unsupportedCapability }
        return try await call(.accountEmail, .accountEmail)
    }

    func enrollGitHub(_ request: NativeRequest) async throws -> LoginReceipt {
        guard selection.official, supports(.hostedRegistrationV1), !authenticated else { throw APIError.unsupportedCapability }
        return try await enroll(request, keepVerifiedOnDenial: true)
    }

    private func enroll(_ request: NativeRequest, keepVerifiedOnDenial: Bool) async throws -> LoginReceipt {
        try await transaction(keepVerifiedOnDenial: keepVerifiedOnDenial) { link in
            let receipt: LoginReceipt = try await link.call(request, .nativeLogin)
            guard Data(receipt.pin) == selection.pin, receipt.credential.count == 32 else { throw APIError.incompatible }
            guard socket === link.socket else { throw APIError.disconnected }
            authenticated = true
            return receipt
        }
    }

    func restore(_ credential: Data) async throws -> Device {
        guard credential.count == 32 else { throw APIError.incompatible }
        return try await transaction { link in
            let receipt: DeviceReceipt = try await link.call(.resume(pin: selection.pin, credential: credential), .device)
            guard socket === link.socket else { throw APIError.disconnected }
            authenticated = true
            return receipt.device
        }
    }

    func changePassword(currentPassword: String, newPassword: String) async throws {
        guard selection.official, supports(.changePasswordV1) else { throw APIError.unsupportedCapability }
        guard authenticated else { throw APIError.rejected(.unauthorized, "Sign in again to change your password.") }
        guard !currentPassword.isEmpty, currentPassword.utf8.count <= 512, newPassword.utf8.count <= 512 else {
            throw APIError.rejected(.invalid, "Enter a current password; passwords must be at most 512 UTF-8 bytes.")
        }
        try await transaction { link in
            do {
                let _: EmptyResult = try await link.call(.changePassword(currentPassword: currentPassword, newPassword: newPassword),
                                                         .passwordChanged)
                close()
            } catch APIError.rejected(.storage, let detail) {
                close()
                throw APIError.rejected(.storage, detail)
            }
        }
    }

    /// First password for an account without one. The device stays signed in.
    func setPassword(newPassword: String) async throws {
        guard selection.official, supports(.setPasswordV1) else { throw APIError.unsupportedCapability }
        guard authenticated else { throw APIError.rejected(.unauthorized, "Sign in again to set a password.") }
        guard newPassword.utf8.count <= 512 else {
            throw APIError.rejected(.invalid, "Passwords must be at most 512 UTF-8 bytes.")
        }
        let _: EmptyResult = try await call(.setPassword(newPassword: newPassword), .passwordSet)
    }

    /// Deletes the account and its workspace. Closes this connection on success.
    func deleteAccount(password: String) async throws {
        guard selection.official, supports(.deleteAccountV1) else { throw APIError.unsupportedCapability }
        guard authenticated else { throw APIError.rejected(.unauthorized, "Sign in again to delete your account.") }
        guard !password.isEmpty, password.utf8.count <= 512 else {
            throw APIError.rejected(.invalid, "Enter your password; passwords must be at most 512 UTF-8 bytes.")
        }
        try await transaction { link in
            do {
                let _: EmptyResult = try await link.call(.deleteAccount(password: password), .accountDeleted)
                close()
            } catch APIError.rejected(.storage, let detail) {
                close()
                throw APIError.rejected(.storage, detail)
            }
        }
    }

    /// New accounts need an invite; signed-in accounts manage their own.
    var invitesRequired: Bool { selection.official && supports(.hostedRegistrationV1) && supports(.hostedInvitesV1) }

    func invites() async throws -> InviteList {
        guard invitesRequired, authenticated else { throw APIError.unsupportedCapability }
        return try await call(.invites, .invites)
    }

    func createInvite() async throws -> CreatedInvite {
        guard invitesRequired, authenticated else { throw APIError.unsupportedCapability }
        return try await call(.inviteCreate, .inviteCreated)
    }

    func revokeInvite(id: String) async throws -> InviteList {
        guard invitesRequired, authenticated else { throw APIError.unsupportedCapability }
        return try await call(.inviteRevoke(id: id), .invites)
    }

    func integrationStatus() async throws -> IntegrationStatus {
        guard supports(.hermesIntegrationV1) else { throw APIError.unsupportedCapability }
        return try await call(.integrationStatus, .integrationStatus)
    }

    func issueIntegration() async throws -> String {
        guard supports(.hermesIntegrationV1) else { throw APIError.unsupportedCapability }
        let result: IntegrationIssued = try await call(.issueIntegration, .integrationIssued)
        return result.token
    }

    func revokeIntegration() async throws {
        guard supports(.hermesIntegrationV1) else { throw APIError.unsupportedCapability }
        try await perform(.revokeIntegration)
    }

    func agentConnection() async throws -> AgentConnection {
        guard supports(.agentPairingV1) else { throw APIError.unsupportedCapability }
        let connection: AgentConnection = try await call(.agentConnection, .agentConnection)
        guard !connection.generation.isEmpty else { throw APIError.incompatible }
        return connection
    }

    func agentDisconnect(generation: String) async throws {
        guard supports(.agentPairingV1) else { throw APIError.unsupportedCapability }
        try await perform(.agentDisconnect(generation: generation))
    }

    func agentPairPreview(code: String) async throws -> AgentPairPreview {
        guard supports(.agentPairingV1) else { throw APIError.unsupportedCapability }
        let preview: AgentPairPreview = try await call(.agentPairPreview(code: code), .agentPairPreview)
        guard preview.userCode == code, preview.platform == "hermes", !preview.generation.isEmpty else {
            throw APIError.incompatible
        }
        return preview
    }

    func agentPairDecide(code: String, generation: String, decision: AgentPairDecision) async throws {
        guard supports(.agentPairingV1) else { throw APIError.unsupportedCapability }
        try await perform(.agentPairDecide(code: code, generation: generation, decision: decision))
    }

    func agentPairProgress(code: String) async throws -> AgentPairStatus {
        guard supports(.agentPairingV1) else { throw APIError.unsupportedCapability }
        let reply: AgentPairProgressReply = try await call(.agentPairProgress(code: code), .agentPairProgress)
        return reply.status
    }

    func agentPairCancel(code: String) async throws {
        guard supports(.agentPairingV1) else { throw APIError.unsupportedCapability }
        try await perform(.agentPairCancel(code: code))
    }

    /// Mimir knowledge is official Hosted only.
    var knowledgeAvailable: Bool { selection.official && supports(.knowledgeBaseV1) }

    func knowledge(_ call: KnowledgeCall) async throws -> KnowledgeOutcome {
        guard knowledgeAvailable else { throw APIError.unsupportedCapability }
        let json = try knowledgeJSON(call)
        return try await transaction { try await $0.knowledge(json) }
    }

    /// Stages bytes with `knowledge_upload`; the returned ID is valid only for this account and library.
    func knowledgeUpload(_ call: KnowledgeCall, source: UploadSource) async throws -> NativeAttachment {
        guard knowledgeAvailable, case .upload(_, _, _, let size, _) = call, size == source.size else {
            throw APIError.unsupportedCapability
        }
        let json = try knowledgeJSON(call)
        return try await transaction { try await $0.upload(start: json, source: source) }
    }

    /// Reads a text file served through the chunked `Download` when it does not fit one result.
    func knowledgeText(download id: String) async throws -> String {
        guard knowledgeAvailable else { throw APIError.unsupportedCapability }
        let file = try await transaction { try await $0.download(id: id) }
        defer { file.discard() }
        guard let text = String(data: try Data(contentsOf: file.url), encoding: .utf8) else { throw APIError.incompatible }
        return text
    }

    private func knowledgeJSON(_ call: KnowledgeCall) throws -> Data {
        do { return try knowledgeRequest(call: call) }
        catch { throw APIError.rejected(.limit, "This change is too large to send at once.") }
    }

    func call<T: Decodable & Sendable>(_ request: NativeRequest, _ kind: OutcomeKind) async throws -> T {
        try await transaction { try await $0.call(request, kind) }
    }

    func perform(_ request: NativeRequest, _ kind: OutcomeKind = .ok) async throws {
        let _: EmptyResult = try await call(request, kind)
        if request.isLogout { authenticated = false }
    }

    func validateMediaAccess() async throws {
        let _: DeviceReceipt = try await transaction { try await $0.call(.me, .device, timeout: 3) }
    }

    private func requireMultiAgent() throws {
        guard authenticated, supports(.multiAgentV1) else { throw APIError.unsupportedCapability }
    }

    func agentCall<T: Decodable & Sendable>(_ command: AgentCommand, _ operation: AgentOperation) async throws -> T {
        try requireMultiAgent()
        return try await transaction { try await $0.agentCall(command, operation) }
    }

    func agentPerform(_ command: AgentCommand) async throws {
        let _: EmptyResult = try await agentCall(command, .ok)
    }

    func agentPages<T: Decodable & Sendable>(_ operation: AgentOperation, _ command: @Sendable (String?) -> AgentCommand) async throws -> [T] {
        try requireMultiAgent()
        return try await transaction { link in
            try await link.collect { try await link.agentCall(command($0), operation) }
        }
    }

    func agentCategories() async throws -> [DirectoryCategory] {
        try requireMultiAgent()
        return try await transaction { try await $0.pages(NativeRequest.categories, .categories) }
    }

    func directory() async throws -> WorkspaceDirectory {
        try await transaction { link in
            let categories: [DirectoryCategory] = try await link.pages(NativeRequest.categories, .categories)
            let rows: [DirectoryThreadRow] = try await link.pages(NativeRequest.threads, .threads)
            return WorkspaceDirectory(categories: categories, rows: rows)
        }
    }

    func history(chat: String) async throws -> [Turn] {
        try await transaction { try await $0.pages({ .history(chat: chat, after: $0) }, .history) }
    }

    func latestHistory(chat: String, older: String? = nil) async throws -> LatestHistoryPage {
        guard supports(.historyWindowV1) else { throw APIError.unsupportedCapability }
        let result: LatestHistoryResult = try await call(.latestHistory(chat: chat, older: older), .latestHistory)
        return result.page
    }

    func historyChanges(chat: String, since: String) async throws -> HistoryChangesResult {
        guard supports(.historyWindowV1) else { throw APIError.unsupportedCapability }
        return try await transaction {
            try await $0.call(.historyChanges(chat: chat, since: since), accepting: [.historyChanges, .historyReset])
        }
    }

    func updates(chat: String, turn: String) async throws -> [TurnUpdate] {
        try await transaction { try await $0.pages({ .turnUpdates(chat: chat, turn: turn, after: $0) }, .turnUpdates) }
    }

    func inbox() async throws -> [InboxEntry] {
        try await transaction { try await $0.pages(NativeRequest.inbox, .inbox) }
    }

    func devices() async throws -> [Device] {
        try await transaction { link in
            try await link.collect { after in
                let result: DevicePage = try await link.call(.devices(after: after), .devices)
                return result.page
            }
        }
    }

    func backends() async throws -> [BackendProfile] {
        try await transaction { try await $0.pages(NativeRequest.profileBackends, .profileBackends) }
    }

    func upload(_ url: URL, purpose: UploadPurpose, mime: String?) async throws -> NativeAttachment {
        let access = url.startAccessingSecurityScopedResource()
        defer { if access { url.stopAccessingSecurityScopedResource() } }
        let input = try AttachmentInput(url: url, purpose: purpose)
        defer { try? input.handle.close() }
        return try await transaction { try await $0.upload(start: .upload(purpose: purpose, filename: input.filename, size: input.size, mime: mime),
                                                          source: .file(input)) }
    }

    func download(id: String) async throws -> DownloadedFile {
        try await transaction { try await $0.download(id: id) }
    }

    func downloadAvatar(id: String, isCurrent: @escaping @Sendable () async -> Bool) async throws -> (NativeAttachment, Data)? {
        try await transaction { try await $0.downloadAvatar(id: id, isCurrent: isCurrent) }
    }

    private func transaction<T: Sendable>(keepVerifiedOnDenial: Bool = false,
                                           _ run: (WireLink) async throws -> T) async throws -> T {
        guard !occupied else { throw APIError.connectionInUse }
        guard let link else { throw APIError.disconnected }
        occupied = true
        defer { occupied = false }
        do {
            try Task.checkCancellation()
            return try await run(link)
        } catch APIError.rejected(let code, let message) where code != .unauthorized || keepVerifiedOnDenial {
            throw APIError.rejected(code, message)
        } catch {
            close()
            throw error
        }
    }
}

struct WorkspaceDirectory: Sendable {
    let categories: [DirectoryCategory]
    let threads: [DirectoryThread]
    let active: [ActiveCategory]

    init(categories: [DirectoryCategory], rows: [DirectoryThreadRow]) {
        self.categories = categories
        // Pages follow the immutable cursor, not activity. Stable sorting also preserves legacy server order.
        threads = rows.sorted { $0.activitySeq > $1.activitySeq }.map(\.thread)
        active = activeDirectory(categories: categories, threads: threads)
    }

    init(categories: [DirectoryCategory], conversations: [AgentConversation]) {
        self.categories = categories
        threads = conversations.compactMap { row in
            guard let channel = row.channel, row.dm == nil else { return nil }
            return DirectoryThread(id: row.id, title: row.title, channel: channel, archived: row.archived)
        }
        active = activeDirectory(categories: categories, threads: threads)
    }

    func isArchived(_ thread: DirectoryThread) -> Bool {
        thread.archived || categories.contains { $0.id == thread.channel && $0.archived }
    }
}

struct WireLink: Sendable {
    let socket: NoiseSocket
    let codec: NativeCodec

    func send(_ request: NativeRequest, timeout: TimeInterval = 30) async throws {
        let encoder = JSONEncoder()
        encoder.keyEncodingStrategy = .convertToSnakeCase
        var json = try encoder.encode(request)
        defer { json.resetBytes(in: json.startIndex..<json.endIndex) }
        try await send(json: json, timeout: timeout)
    }

    /// Sends JSON already built from a shared v1 request; the codec still rejects anything else.
    func send(json: Data, timeout: TimeInterval = 30) async throws {
        try await socket.write(codec.request(json: json), timeout: timeout)
    }

    func agentCall<T: Decodable & Sendable>(_ command: AgentCommand, _ operation: AgentOperation) async throws -> T {
        try await send(json: AgentRequest(command: command).encoded())
        while true {
            switch try await receive() {
            case .resultPending: continue
            case .outcome(let json): return try AgentResult<T>.decode(json, expecting: operation)
            default: throw APIError.incompatible
            }
        }
    }

    func knowledge(_ json: Data, timeout: TimeInterval = 30) async throws -> KnowledgeOutcome {
        try await send(json: json, timeout: timeout)
        while true {
            switch try await receive(timeout: timeout) {
            case .resultPending: continue
            case .outcome(let outcome):
                do { return try knowledgeOutcome(json: outcome) }
                catch { throw APIError.incompatible }
            default: throw APIError.incompatible
            }
        }
    }

    func receive(timeout: TimeInterval = 30) async throws -> NativeReply {
        let reply = try codec.response(packet: await socket.read(timeout: timeout))
        if case .rejected(let code, let message) = reply { throw APIError.rejected(code, message) }
        return reply
    }

    func call<T: Decodable & Sendable>(_ request: NativeRequest, _ kind: OutcomeKind,
                                      timeout: TimeInterval = 30) async throws -> T {
        try await call(request, accepting: [kind], timeout: timeout)
    }

    func call<T: Decodable & Sendable>(_ request: NativeRequest, accepting kinds: [OutcomeKind],
                                      timeout: TimeInterval = 30) async throws -> T {
        try await send(request, timeout: timeout)
        while true {
            switch try await receive(timeout: timeout) {
            case .resultPending: continue
            case .outcome(let json):
                let decoder = JSONDecoder()
                decoder.keyDecodingStrategy = .convertFromSnakeCase
                let result = try decoder.decode(Outcome<T>.self, from: json)
                guard kinds.contains(result.type) else { throw APIError.incompatible }
                return result.payload
            default: throw APIError.incompatible
            }
        }
    }

    func pages<T: Decodable & Sendable>(_ request: (String?) -> NativeRequest, _ kind: OutcomeKind) async throws -> [T] {
        try await collect { after in
            let result: Paged<T> = try await call(request(after), kind)
            return result.page
        }
    }

    func collect<T: Decodable & Sendable>(_ fetch: (String?) async throws -> Page<T>) async throws -> [T] {
        var after: String?
        var visited = Set<String>()
        var items: [T] = []
        repeat {
            let page = try await fetch(after)
            items += page.items
            after = page.next
            if let after, !visited.insert(after).inserted { throw APIError.incompatible }
        } while after != nil
        return items
    }
}
