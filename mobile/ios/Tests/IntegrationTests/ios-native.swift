import CryptoKit
import Foundation
import Network

struct CheckFailed: Error, CustomStringConvertible { let description: String }

@main struct IOSNoiseHarness {
    static func main() async throws {
        if CommandLine.arguments.dropFirst() == ["--multi-agent"] {
            try multiAgentVectors()
            return
        }
        if CommandLine.arguments.dropFirst() == ["--multi-agent-live"] {
            let env = ProcessInfo.processInfo.environment
            guard let address = env["IOS_NOISE_TEST_ADDRESS"], let pin = env["IOS_NOISE_TEST_PIN"],
                  let owner = env["IOS_NOISE_TEST_OWNER"] else {
                throw CheckFailed(description: "Run --multi-agent-live against the disposable multi-agent fixture.")
            }
            try await runMultiAgentLive(try ServerSelection(address: address, pin: pin), owner: owner)
            return
        }
        if CommandLine.arguments.count == 3, CommandLine.arguments[1] == "--onboarding" {
            try await runOnboarding(root: URL(filePath: CommandLine.arguments[2]))
            return
        }
        if CommandLine.arguments.count == 3, CommandLine.arguments[1] == "--hosted" {
            try onboardingVectors()
            try multiAgentVectors()
            try await knowledgeUnitTests()
            try await runHosted(executable: CommandLine.arguments[2])
            return
        }
        let env = ProcessInfo.processInfo.environment
        guard let address = env["IOS_NOISE_TEST_ADDRESS"], let pin = env["IOS_NOISE_TEST_PIN"],
              let owner = env["IOS_NOISE_TEST_OWNER"], let root = env["IOS_NOISE_TEST_ARTIFACTS"] else {
            throw CheckFailed(description: "Run against the disposable iOS fixture.")
        }
        let selection = try ServerSelection(address: address, pin: pin)
        let artifacts = URL(fileURLWithPath: root, isDirectory: true)
        if CommandLine.arguments.count == 3, CommandLine.arguments[1] == "download" {
            let api = try await connected(selection)
            _ = try await api.login(owner: owner, name: "Disposable cross-client verifier")
            let file = try await api.download(id: CommandLine.arguments[2])
            print("\(file.attachment.size) \(try sha(Data(contentsOf: file.url)))")
            try await api.perform(.logout)
            await api.close()
            return
        }
        if CommandLine.arguments.count == 4 {
            let api = try await connected(selection)
            _ = try await api.login(owner: owner, name: "Disposable business verifier")
            let chat = CommandLine.arguments[2], turn = CommandLine.arguments[3]
            switch CommandLine.arguments[1] {
            case "approve": try await approve(api, chat: chat, turn: turn)
            case "recover": try await recover(api, chat: chat, turn: turn)
            case "unread": try await unreadDeliveries(api, chat: chat, turn: turn)
            default: throw CheckFailed(description: "Unknown harness mode")
            }
            try await api.perform(.logout)
            await api.close()
            return
        }
        try await run(selection, owner: owner, artifacts: artifacts)
    }

    private static func run(_ selection: ServerSelection, owner: String, artifacts: URL) async throws {
        try noiseSocketConfiguration(selection)
        try await identity(selection, owner: owner)
        let primary = try await connected(selection)
        let receipt = try await primary.login(owner: owner, name: "Native harness")
        try await workspace(primary, selection: selection, credential: Data(receipt.credential))
        let test = try await files(primary, artifacts: artifacts)
        try await cancel(selection, credential: Data(receipt.credential), artifacts: artifacts)
        let reader = try await connected(selection)
        let second = try await reader.login(owner: owner, name: "Second native device")
        let file = try await reader.download(id: test.attachment)
        try verify(try Data(contentsOf: file.url) == Data(contentsOf: artifacts.appending(path: test.filename)), "independent device byte equality")
        file.discard()
        let revoked: Revocation = try await primary.call(.revokeDevice(id: second.device.id), .revoked)
        try verify(!revoked.current, "revoking second device is not current")
        try await denied { _ = try await reader.download(id: test.attachment) }
        let revokedReader = try await connected(selection)
        try await denied { _ = try await revokedReader.restore(Data(second.credential)) }
        try await primary.perform(.logout)
        await primary.close()
        let loggedOut = try await connected(selection)
        try await denied { _ = try await loggedOut.restore(Data(receipt.credential)) }
        try JSONEncoder().encode(test).write(to: artifacts.appending(path: "cross-client-file.json"))
        print("Production Swift/UniFFI Noise: pin, unauthenticated denial, login, restore, revocation, directory, idempotency, paging, files/avatar, cancellation passed.")
    }

    private static func noiseSocketConfiguration(_ selection: ServerSelection) throws {
        let socket = try NoiseSocket(endpoint: selection.endpoint())
        defer { socket.close() }
        let stack = socket.configuredProtocolStack
        try verify((stack.transportProtocol as? NWProtocolTCP.Options)?.noDelay == true, "NoiseSocket TCP must disable Nagle")
        try verify(stack.applicationProtocols.isEmpty, "NoiseSocket must use raw TCP without TLS")
        print("NoiseSocket uses TCP with noDelay and no application protocol layer.")
    }

    private static func identity(_ selection: ServerSelection, owner: String) async throws {
        for input in ["https://127.0.0.1", "localhost", "8.8.8.8", "192.168.1.2:0", "[2001::1]", "127.0.0.1:8768/path"] {
            try verify((try? ServerSelection(address: input, pin: selection.pinHex)) == nil, "reject non-private endpoint: \(input)")
        }
        try verify(try ServerSelection(address: "[::1]", pin: selection.pinHex).address == "[::1]:8768", "canonical IPv6 loopback")
        try verify(try ServerSelection(address: "192.168.20.2", pin: selection.pinHex.uppercased()).address == "192.168.20.2:8768", "canonical private address")
        let wrong = try ServerSelection(address: selection.address, pin: String(repeating: "5a", count: 32))
        try verify(wrong.keychainAccount != selection.keychainAccount, "pin-separated keychain scope")
        let wrongAPI = NativeAPI(selection: wrong)
        do { try await wrongAPI.connect(); throw CheckFailed(description: "wrong pin accepted") }
        catch APIError.disconnected {} catch NoiseFailure.Identity {}
        do { _ = try await wrongAPI.login(owner: owner, name: "Do not enroll"); throw CheckFailed(description: "login after failed identity") }
        catch APIError.disconnected {}
        let unauthenticated = try await connected(selection)
        try await denied { _ = try await unauthenticated.directory() }
    }

    private static func workspace(_ primary: NativeAPI, selection: ServerSelection, credential: Data) async throws {
        let fresh = try await connected(selection)
        let device = try await fresh.restore(credential)
        try verify(device.name == "Native harness", "restore uses same device")
        await fresh.close()
        try directoryActivityOrdering()
        let general = try await primary.directory()
        try verify(general.active.first?.id == "general", "Rust directory read")
        for index in 0..<18 {
            try await primary.perform(.createCategory(name: "Paging \(index)"), .categoryCreated)
        }
        let directory = try await primary.directory()
        try verify(directory.active.count == 19, "category pagination")
        guard let category = directory.categories.first(where: { $0.name == "Paging 17" }) else {
            throw CheckFailed(description: "created category missing")
        }
        let opening = WireMessage(id: uuid(), text: "hello from the native harness", attachments: [])
        let thread: CreatedThread = try await primary.call(.startThread(channel: category.id, message: opening), .threadStarted)
        let retry: CreatedThread = try await primary.call(.startThread(channel: category.id, message: opening), .threadStarted)
        try verify(thread.fresh && !retry.fresh && thread.id == retry.id, "stable start receipt retry")
        try verify(thread.sentAt != nil && thread.sentAt == retry.sentAt, "SQLite v8 start time survives retry")
        // The original thread now falls outside the first creation-order page.
        for index in 0..<16 {
            let newer = WireMessage(id: uuid(), text: "Newer thread \(index)", attachments: [])
            let _: CreatedThread = try await primary.call(.startThread(channel: category.id, message: newer), .threadStarted)
        }
        let reply = WireMessage(id: uuid(), text: "queued after original", attachments: [])
        let result: QueuedTurn = try await primary.call(.sendTurn(chat: thread.id, message: reply), .turnSent)
        try verify(result.id == reply.id && result.fresh, "reply enqueued")
        let resultRetry: QueuedTurn = try await primary.call(.sendTurn(chat: thread.id, message: reply), .turnSent)
        try verify(!resultRetry.fresh && result.sentAt != nil && result.sentAt == resultRetry.sentAt, "SQLite v8 send time survives retry")
        let reordered = try await primary.directory()
        let active = reordered.active.first { $0.id == category.id }
        try verify(reordered.threads.count == 17 && Set(reordered.threads.map(\.id)).count == 17 &&
                   reordered.threads.first?.id == thread.id && active?.threads.first?.id == thread.id,
                   "latest message promotes a later-page thread in both directory projections")
        try await primary.perform(.renameThread(id: thread.id, title: "Keep stable thread ID"), .threadRenamed)
        try await primary.perform(.archiveCategory(id: category.id, archived: true), .archived)
        let archived = try await primary.directory()
        try verify(!archived.active.flatMap(\.threads).contains { $0.id == thread.id }, "effective archive filtering")
        let history = try await primary.history(chat: thread.id)
        try verify(history.map(\.id) == [opening.id, reply.id] && history.allSatisfy { $0.state == .queued }, "archived history and FIFO order")
        try verify(history.map(\.sentAt) == [thread.sentAt, result.sentAt] && history.allSatisfy { $0.answeredAt == nil },
                   "SQLite v8 history records only actual sent times")
        try await primary.perform(.archiveCategory(id: category.id, archived: false), .archived)
        try await primary.perform(.moveThread(id: thread.id, channel: "general"), .threadMoved)
        let moved = try await primary.directory()
        try verify(moved.active.first?.threads.contains { $0.id == thread.id && $0.title == "Keep stable thread ID" } == true, "stable move and rename")
    }

    private static func directoryActivityOrdering() throws {
        let decoder = JSONDecoder()
        decoder.keyDecodingStrategy = .convertFromSnakeCase
        let rows = try decoder.decode([DirectoryThreadRow].self, from: Data("""
        [
          {"id":"legacy-a","title":"A","channel":"general","archived":false},
          {"id":"nine","title":"B","channel":"general","archived":false,"activity_seq":"9"},
          {"id":"ten","title":"C","channel":"general","archived":false,"activity_seq":"10"},
          {"id":"legacy-b","title":"D","channel":"general","archived":false},
          {"id":"tie","title":"E","channel":"general","archived":false,"activity_seq":"10"}
        ]
        """.utf8))
        let directory = WorkspaceDirectory(categories: [], rows: rows)
        try verify(directory.threads.map(\.id) == ["ten", "tie", "nine", "legacy-a", "legacy-b"],
                   "numeric ordering is stable for ties and absent activity sequences")
    }

    private struct CrossClientFile: Encodable {
        let filename: String
        let attachment: String
        let thread: String
        let size: Int
        let sha256: String
    }

    private static func files(_ api: NativeAPI, artifacts: URL) async throws -> CrossClientFile {
        let payload = Data((0..<98_345).map { UInt8(truncatingIfNeeded: $0 * 73 + 19) })
        let source = artifacts.appending(path: "ios-cross-client.bin")
        try payload.write(to: source)
        let attachment = try await api.upload(source, purpose: .turn, mime: nil)
        try verify(attachment.size == payload.count && attachment.kind == "file", "four-record upload")
        let svg = artifacts.appending(path: "download-only.svg")
        try Data("<svg xmlns=\"http://www.w3.org/2000/svg\"><circle r=\"1\"/></svg>".utf8).write(to: svg)
        let unsafe = try await api.upload(svg, purpose: .turn, mime: "image/svg+xml")
        try verify(unsafe.kind == "file", "SVG not classified inline")
        let opening = WireMessage(id: uuid(), text: "", attachments: [attachment.id, unsafe.id])
        let thread: CreatedThread = try await api.call(.startThread(channel: "general", message: opening), .threadStarted)
        let history = try await api.history(chat: thread.id)
        try verify(history.first?.attachments.map(\.id) == opening.attachments, "attachment-only thread, exact IDs")
        let file = try await api.download(id: attachment.id)
        try verify(try Data(contentsOf: file.url) == payload, "complete download bytes")
        file.discard()
        try verify(!FileManager.default.fileExists(atPath: file.url.path), "temporary download discarded")
        try await avatar(api, artifacts: artifacts, nonImage: unsafe.id)
        return CrossClientFile(filename: source.lastPathComponent, attachment: attachment.id, thread: thread.id,
                               size: payload.count, sha256: sha(payload))
    }

    private static func avatar(_ api: NativeAPI, artifacts: URL, nonImage: String) async throws {
        let url = artifacts.appending(path: "fixture-avatar.png")
        let png = Data(base64Encoded: "iVBORw0KGgoAAAANSUhEUgAAAAEAAAABCAQAAAC1HAwCAAAAC0lEQVR42mNk+A8AAQUBAScY42YAAAAASUVORK5CYII=")!
        try png.write(to: url)
        let uploaded = try await api.upload(url, purpose: .avatar, mime: "image/png")
        let receipt: ProfileReceipt = try await api.call(
            .updateProfile(owner: IdentityPatch(name: "Fixture Owner", avatar: .set(uploaded.id)), agent: nil), .profile
        )
        try verify(receipt.profile.owner.avatar == uploaded.id && uploaded.kind == "image", "profile avatar assigned")
        let unsupported = try await api.downloadAvatar(id: nonImage) { true }
        try verify(unsupported == nil, "avatar transfer cancels a non-raster attachment")
        let downloaded = try await api.downloadAvatar(id: uploaded.id) { true }
        try verify(downloaded?.0.id == uploaded.id && downloaded?.1 == png, "authenticated avatar exact bytes, in memory")
    }

    private static func cancel(_ selection: ServerSelection, credential: Data, artifacts: URL) async throws {
        let api = try await connected(selection)
        _ = try await api.restore(credential)
        let source = artifacts.appending(path: "cancelled.bin")
        FileManager.default.createFile(atPath: source.path, contents: nil)
        let handle = try FileHandle(forWritingTo: source)
        try handle.truncate(atOffset: UploadPurpose.turn.limit)
        try handle.close()
        defer { try? FileManager.default.removeItem(at: source) }
        let task = Task { try await api.upload(source, purpose: .turn, mime: nil) }
        try await Task.sleep(for: .milliseconds(40))
        task.cancel()
        do { _ = try await task.value; throw CheckFailed(description: "canceled upload reported success") }
        catch is CancellationError {} catch APIError.disconnected {}
        try verify(await !api.isConnected, "cancel closes connection")
        let other = try await connected(selection)
        _ = try await other.restore(credential)
        _ = try await other.directory()
        await other.close()
    }

    private static func approve(_ api: NativeAPI, chat: String, turn: String) async throws {
        let updates = try await api.updates(chat: chat, turn: turn)
        try verify(updates.first { $0.id == "approval-a" }?.choices == [.once], "first prompt choice")
        try verify(updates.first { $0.id == "approval-b" }?.choices == [.deny], "second prompt choice")
        try await conflict { try await api.perform(.decideApproval(chat: chat, id: "approval-a", choice: .deny)) }
        try await api.perform(.decideApproval(chat: chat, id: "approval-b", choice: .deny))
        try await conflict { try await api.perform(.decideApproval(chat: chat, id: "approval-b", choice: .deny)) }
    }

    private static func recover(_ api: NativeAPI, chat: String, turn: String) async throws {
        let catalog: CatalogReceipt = try await api.call(.slashCatalog, .slashCatalog)
        try verify(catalog.catalog?.skills == ["synthetic-skill"], "typed isolated slash catalog")
        let history = try await api.history(chat: chat)
        try verify(history.map(\.state) == [.unknown, .queued], "interrupted turn blocks its queued reply")
        try await api.perform(.releaseTurn(chat: chat, id: turn))
        let released = try await api.history(chat: chat)
        try verify(released.map(\.state) == [.released, .queued], "explicit original-ID release")
    }

    @MainActor private static func unreadDeliveries(_ api: NativeAPI, chat: String, turn: String) async throws {
        let suite = "org.rothcold.agent.ios-fixture-\(uuid())"
        guard let preferences = UserDefaults(suiteName: suite) else { throw CheckFailed(description: "Disposable preferences") }
        defer { preferences.removePersistentDomain(forName: suite) }
        let workspace = Workspace(store: FixtureCredentialStore(), preferences: preferences,
                                  officialConfig: OfficialServerConfig(info: [:], environment: [:]))
        workspace.api = api
        workspace.screen = .workspace
        await workspace.navigate(.thread(chat))
        guard let delivery = workspace.turns.last, delivery.text.isEmpty, delivery.answer == "Proactive delivery" else {
            throw CheckFailed(description: "Expected a delivery without an owner message")
        }
        try verify(workspace.entryUnread == [turn, delivery.id], "unread snapshot includes a late reply and a proactive delivery")
        await workspace.jumpToFirstUnread()
        try verify(workspace.replyTarget == .firstUnread(turn), "a newer notification does not outrank the earlier timeline reply")
        await workspace.navigate(.inbox)
        try verify(workspace.inboxThreads.count == 1 && workspace.inboxThreads.first?.unreadCount == 2 &&
                   workspace.inboxThreads.first?.latest.request == delivery.id, "one group uses the newest notification and counts both unread")
        try await api.perform(.readReply(chat: chat, id: delivery.id))
        try await api.perform(.archiveThread(id: chat, archived: true), .archived)
        await workspace.refresh()
        let archived = workspace.inboxThreads.first
        try verify(archived?.id == chat && archived?.category == "General" && archived?.unreadCount == 1 &&
                   archived?.latest.preview == "Proactive delivery" && archived?.latest.unread == false,
                   "archived groups keep the latest preview when only an older reply is unread")
    }

    private static func conflict(_ run: () async throws -> Void) async throws {
        do { try await run(); throw CheckFailed(description: "expected an application conflict") }
        catch APIError.rejected(.conflict, _) {}
    }

    private static func denied(_ run: @Sendable () async throws -> Void) async throws {
        do { try await run(); throw CheckFailed(description: "request authenticated unexpectedly") }
        catch APIError.rejected(.unauthorized, _) {}
    }

    private static func connected(_ selection: ServerSelection) async throws -> NativeAPI {
        let api = NativeAPI(selection: selection)
        try await api.connect()
        return api
    }

    static func verify(_ truth: Bool, _ detail: String) throws {
        if !truth { throw CheckFailed(description: detail) }
    }

    private static func sha(_ data: Data) -> String { SHA256.hash(data: data).map { String(format: "%02x", $0) }.joined() }
    private static func uuid() -> String { UUID().uuidString.lowercased() }
}

final class FixtureCredentialStore: SessionStore {
    private var entries: [String: Data] = [:]
    func read(for selection: ServerSelection) throws -> Data? { entries[selection.keychainAccount] }
    func save(_ session: Data, for selection: ServerSelection) throws {
        guard session.count == 32 else { throw CheckFailed(description: "Only device credentials may be stored") }
        entries[selection.keychainAccount] = session
    }
    func remove(for selection: ServerSelection) throws { entries[selection.keychainAccount] = nil }
}

private struct HostedPeer: Decodable, Sendable {
    let address: String
    let pin: String
    let control: String

    func request<T: Decodable & Sendable>(_ path: String, method: String = "POST") async throws -> T {
        guard let url = URL(string: "http://\(control)/\(path)"), url.host == "127.0.0.1" else {
            throw CheckFailed(description: "Fixture control must stay on loopback")
        }
        var request = URLRequest(url: url, timeoutInterval: 5)
        request.httpMethod = method
        let (data, response) = try await URLSession.shared.data(for: request)
        guard let response = response as? HTTPURLResponse, response.statusCode == 200 else {
            throw CheckFailed(description: "Fixture control failed")
        }
        return try JSONDecoder().decode(T.self, from: data)
    }

    func command(_ path: String) async throws { let _: EmptyResult = try await request(path) }
    func stats() async throws -> [String: Int] { try await request("stats", method: "GET") }
    func seed(_ count: Int) async throws -> String {
        struct Seed: Decodable, Sendable { let chat: String }
        let result: Seed = try await request("seed/\(count)")
        return result.chat
    }
}

extension IOSNoiseHarness {
    @MainActor private static func runHosted(executable: String) async throws {
        let process = Process(), output = Pipe()
        process.executableURL = URL(fileURLWithPath: executable)
        process.standardOutput = output
        try process.run()
        defer { if process.isRunning { process.terminate() }; process.waitUntilExit() }
        var line = Data()
        while let byte = try output.fileHandleForReading.read(upToCount: 1), !byte.isEmpty, byte.first != 10 {
            line.append(byte)
            try verify(line.count < 1024, "bounded fixture startup record")
        }
        let peer = try JSONDecoder().decode(HostedPeer.self, from: line)
        let selection = try ServerSelection(address: peer.address, pin: peer.pin, official: true)
        try verify(peer.address.hasPrefix("127.0.0.1:"), "hosted fixture is on loopback")
        try officialAddresses(peer)
        try await hostedHandshake(peer, selection: selection)

        let suite = "org.rothcold.agent.ios-fixture-\(uuid())"
        guard let preferences = UserDefaults(suiteName: suite) else { throw CheckFailed(description: "Disposable preferences") }
        defer { preferences.removePersistentDomain(forName: suite) }
        let store = FixtureCredentialStore()
        let info = ["RothcoldOfficialEndpoint": peer.address, "RothcoldOfficialPin": peer.pin]
        let config = OfficialServerConfig(info: info, environment: [:])
        try await hostedSelectionSwitch(peer, config: config, store: store, preferences: preferences)
        let workspace = Workspace(store: store, preferences: preferences, officialConfig: config)
        let original = " fixture password "
        try await hostedSignIn(peer, workspace: workspace, password: original)
        let credential = try store.read(for: selection)
        guard let credential else { throw CheckFailed(description: "No scoped credential stored") }
        let selfHosted = try ServerSelection(address: peer.address, pin: peer.pin)
        try verify(credential.count == 32 && store.read(for: selfHosted) == nil && workspace.lastAddress.isEmpty,
                   "only scoped 32-byte device credential; no manual selection saved")
        let observer = try await connected(selection)
        try verify(try await observer.restore(credential).id == workspace.device?.id, "restore original device")
        let revoked = try await connected(selection)
        let revokedReceipt = try await revoked.loginPassword(username: "fixture-owner", password: original, name: "Revoke me")
        await workspace.revoke(revokedReceipt.device.id)
        try await denied { _ = try await revoked.devices() }
        try verify(try await observer.devices().count == 1, "second-device revocation leaves original device live")

        try historyWindowRevisionPages()
        try await hostedHistory(peer, workspace: workspace, api: observer)
        try await hostedHistoryRevisionPages(peer, workspace: workspace, api: observer)
        try await hostedInboxSuspension(workspace)
        try await hostedAgentConnection(peer, workspace: workspace)
        try await hostedKnowledge(command: { try await peer.command($0) }, workspace: workspace)
        try await hostedPasswordChanges(peer, workspace: workspace, selection: selection, store: store,
                                        old: original, observer: observer)
        print("Hosted iOS Noise checks passed: verified account, devices, Hermes pairing, history/cache/timestamps and password receipts")
    }

    private static func officialAddresses(_ peer: HostedPeer) throws {
        let examples = ["Host.Fixture.Invalid:8768": "host.fixture.invalid:8768", "localhost:8768": "localhost:8768",
                        "app.example.com": "app.example.com:8768", "192.0.2.10:8768": "192.0.2.10:8768",
                        "8.8.8.8": "8.8.8.8:8768", "[2001:db8::1]": "[2001:db8::1]:8768"]
        for (input, expected) in examples {
            let selection = try ServerSelection(address: input, pin: peer.pin, official: true)
            try verify(selection.address == expected && selection.official, "official address normalization: \(input)")
        }
        for invalid in ["https://app.example.com", "app.example.com/path", "user@app.example.com", "app.example.com?x",
                        "app.example.com#x", "app..example.com", ".example.com", "app.example.com.", "-app.example.com",
                        "app-.example.com", "app.example.com:0", "app.example.com:65536", "0.0.0.0", "255.255.255.255",
                        "224.0.0.1", "::", "ff02::1", "[::ffff:0.0.0.0]", "[::ffff:224.0.0.1]", "[::ffff:255.255.255.255]"] {
            try verify((try? ServerSelection(address: invalid, pin: peer.pin, official: true)) == nil, "reject official address: \(invalid)")
        }
        let manual = try ServerSelection(address: peer.address, pin: peer.pin)
        let hosted = try ServerSelection(address: peer.address, pin: peer.pin, official: true)
        try verify(hosted.keychainAccount == "official|\(manual.keychainAccount)", "official Keychain namespace")
        if case .unconfigured = OfficialServerConfig(info: [:], environment: [:]).state {} else {
            throw CheckFailed(description: "Unconfigured official build")
        }
        if case .invalid = OfficialServerConfig(info: ["RothcoldOfficialEndpoint": peer.address], environment: [:]).state {} else {
            throw CheckFailed(description: "Partial official build fails closed")
        }
        #if DEBUG
        let injection = ["ROTHCOLD_IOS_TEST_OFFICIAL_ENDPOINT": peer.address, "ROTHCOLD_IOS_TEST_OFFICIAL_PIN": peer.pin]
        guard case .configured(let injected) = OfficialServerConfig(info: [:], environment: injection).state else {
            throw CheckFailed(description: "Disposable DEBUG override is not configured")
        }
        try verify(injected == hosted, "DEBUG endpoint/pin scope")
        #endif
    }

    private static func hostedHandshake(_ peer: HostedPeer, selection: ServerSelection) async throws {
        let wrongHex = (selection.pinHex.hasPrefix("0") ? "1" : "0") + selection.pinHex.dropFirst()
        let wrong = NativeAPI(selection: try ServerSelection(address: selection.address, pin: String(wrongHex), official: true))
        do {
            try await wrong.connect()
            _ = try await wrong.loginPassword(username: "fixture-owner", password: "wrong pin must not send", name: "Wrong pin")
            throw CheckFailed(description: "Wrong pin unexpectedly connected")
        } catch APIError.disconnected {} catch NoiseFailure.Identity {}
        try verify(!(await wrong.isConnected), "Wrong pin closes connection")
        var stats = try await peer.stats()
        for _ in 0..<50 where stats["bad_handshakes"] != 1 {
            try await Task.sleep(for: .milliseconds(20))
            stats = try await peer.stats()
        }
        try verify(stats["bad_handshakes"] == 1 && stats["unverified_application_bytes"] == 0 && stats["password_logins"] == 0,
                   "wrong-pin peer received no application or password bytes")
        try await peer.command("capabilities/legacy")
        let missing = NativeAPI(selection: selection)
        do { try await missing.connect(); throw CheckFailed(description: "Official connect accepted a legacy server") }
        catch APIError.unsupportedOfficialAccount {}
        try verify(await missing.advertisedCapabilities.isEmpty, "failed capability negotiation leaves no capability state")
        try await peer.command("capabilities/hosted")
        let manual = NativeAPI(selection: try ServerSelection(address: peer.address, pin: peer.pin))
        do { try await manual.connect(); throw CheckFailed(description: "Manual connect accepted a hosted server") }
        catch APIError.hostedServerRequiresOfficialMode {}
        stats = try await peer.stats()
        try verify(stats["password_logins"] == 0 && stats["owner_logins"] == 0, "capability negotiation sends no enrollment")
    }

    @MainActor private static func hostedSelectionSwitch(_ peer: HostedPeer, config: OfficialServerConfig,
                                                        store: FixtureCredentialStore, preferences: UserDefaults) async throws {
        let invalid = Workspace(store: store, preferences: preferences,
                                officialConfig: OfficialServerConfig(info: ["RothcoldOfficialPin": peer.pin], environment: [:]))
        await invalid.restoreSelection()
        try verify(invalid.screen == .connect && invalid.message == invalid.officialConfigError && invalid.message != nil,
                   "invalid official configuration shows an error without starting a connection")
        preferences.set(peer.address, forKey: "lastNoiseEndpoint")
        preferences.set(peer.pin, forKey: "lastNoisePublicPin")
        let switching = Workspace(store: store, preferences: preferences, officialConfig: config)
        await switching.restoreSelection()
        try verify(!switching.isOfficialSession && switching.screen == .reconnect && switching.selection?.address == peer.address,
                   "remembered manual selection is tried first; no hosted fallback")
        await switching.connectOfficial()
        try verify(switching.isOfficialSession && switching.screen == .signIn && switching.lastAddress.isEmpty && switching.lastPin.isEmpty,
                   "explicit official switch forgets remembered manual selection")
        await switching.useSelfHostedServer()
        try verify(switching.screen == .connect && switching.selection == nil && !switching.isOfficialSession && switching.capabilities.isEmpty,
                   "explicit manual switch returns to a cleared Connect screen")
    }

    @MainActor private static func hostedSignIn(_ peer: HostedPeer, workspace: Workspace, password: String) async throws {
        await workspace.restoreSelection()
        try verify(workspace.screen == .signIn && workspace.isOfficialSession, "auto-select trusted official build configuration")
        for index in 0..<8 {
            await workspace.signInPassword(username: " fixture-owner ", password: "denied", name: " Test device ")
            try verify(workspace.screen == .signIn && workspace.message == "Sign-in denied. Check your username and password.",
                       "attempt \(index + 1): denied sign-in keeps verified selection")
        }
        await workspace.signInPassword(username: "fixture-owner", password: password, name: "Test device")
        try verify(workspace.screen == .signIn && workspace.message == "Too many failed sign-ins", "shared sign-in rate limit")
        try await peer.command("reset-attempts")
        await workspace.signInPassword(username: " fixture-owner ", password: password, name: " Test device ")
        try verify(workspace.screen == .workspace && workspace.device?.name == "Test device", "hosted sign-in preserves password bytes")
    }
}

extension IOSNoiseHarness {
    @MainActor private static func hostedHistory(_ peer: HostedPeer, workspace: Workspace, api: NativeAPI) async throws {
        let chat = try await peer.seed(48)
        let long = try await peer.seed(128)
        let beforeCold = try await peer.stats()
        await workspace.navigate(.thread(chat))
        let cold = try await peer.stats()
        try verify(workspace.usesHistoryWindow && workspace.historyVerified && workspace.turns.count == 20 && workspace.hasEarlierHistory,
                   "cold hosted window contains only the latest 20 turns")
        try verify(cold["latest_history", default: 0] == beforeCold["latest_history", default: 0] + 1 &&
                   cold["turn_updates"] == beforeCold["turn_updates"], "one cold page with no eager activity requests")
        let latest = try await api.latestHistory(chat: chat)
        let head = try latestWindow(from: latest)
        let firstID = hostedRowID(48_001)
        try verify(head.rows.first?.orderSeq == 9_007_199_254_741_021, "precise high order sequence")
        try await peer.command("final/\(chat)/\(firstID)")
        guard case .changes(let changes, let since, let more) = try await api.historyChanges(chat: chat, since: head.since) else {
            throw CheckFailed(description: "Late final must appear in history_changes")
        }
        try verify(changes.first?.id == firstID && changes.first?.turn.sentAt == nil && changes.first?.turn.answeredAt != nil,
                   "late final has answered_at and retains unknown sent_at")
        let merged = try applyHistoryChanges(window: head, items: changes, since: since, more: more)
        try verify(merged.rows.map(\.id) == head.rows.map(\.id), "late final on unloaded older turn does not append")
        let earlier = try await api.latestHistory(chat: chat, older: head.older)
        let prepended = try prependHistory(window: head, page: earlier)
        try verify(earlier.since != head.since && prepended.since == head.since && prepended.rows.count == 40,
                   "older page does not replace the change watermark")
        try verify(prepended.deltaCutoff == head.deltaCutoff, "older page does not move the delta cutoff")
        await workspace.refresh()
        try verify(!workspace.turns.contains { $0.id == firstID }, "Workspace does not append unloaded final")
        await workspace.loadEarlierHistory()
        await workspace.loadEarlierHistory()
        try verify(workspace.turns.count == 48 && !workspace.hasEarlierHistory && workspace.turns.first?.answer == "Fixture late final",
                   "Workspace paging keeps order and final on original row")

        try await peer.command("reset-history/\(chat)")
        guard case .reset = try await api.historyChanges(chat: chat, since: since) else {
            throw CheckFailed(description: "Expired history watermark must decode as history_reset")
        }
        await workspace.refresh()
        try verify(workspace.turns.count == 20 && workspace.hasEarlierHistory && workspace.historyVerified, "reset discards window and reloads latest")

        let inactive = hostedRowID(48_047), live = hostedRowID(48_048)
        try await peer.command("activity/\(chat)/\(inactive)")
        let activityBefore = try await peer.stats()
        await workspace.refresh()
        try verify(try await peer.stats()["turn_updates"] == activityBefore["turn_updates"], "answered turn activity remains lazy")
        await workspace.toggleActivity(turnID: inactive)
        try verify(workspace.openedActivityTurns.contains(inactive) && workspace.updates[inactive]?.first?.recordedAt != nil,
                   "expanded activity exposes independently recorded time")
        try await peer.command("live-approval/\(chat)/\(live)")
        await workspace.refresh()
        try verify(workspace.updates[live]?.first?.choices == [.once, .deny], "live pending activity is loaded from server")

        await workspace.navigate(.inbox)
        let target = hostedRowID(128_001)
        await workspace.navigate(.thread(long), reply: target)
        try verify(workspace.turns.count == 128 && workspace.turns.first?.id == target && workspace.replyTarget == .inbox(target) && !workspace.hasEarlierHistory,
                   "bounded automatic paging locates an older Inbox reply")
        try verify(try await peer.stats()["reads"] == 0, "paging never sends read receipts by itself")
        let beforeCache = try await peer.stats()
        await workspace.navigate(.thread(chat))
        let afterCache = try await peer.stats()
        try verify(afterCache["latest_history"] == beforeCache["latest_history"] &&
                   afterCache["history_changes", default: 0] == beforeCache["history_changes", default: 0] + 1,
                   "reopening serves session cache while rechecking deltas")
        workspace.suspendForBackground()
        try verify(workspace.turns.isEmpty && workspace.updates.isEmpty && workspace.openedActivityTurns.isEmpty && !workspace.historyVerified,
                   "background drops projections and live approval choices")
        await workspace.refreshForeground()
        try verify(try await peer.stats()["latest_history", default: 0] == afterCache["latest_history", default: 0] + 1,
                   "foreground reads latest again after discarding cache")

        try hostedHistoryCache(latest, earlier: earlier, changes: changes, since: since)
        try await hostedReleaseRequiresVerifiedHistory(peer, workspace: workspace, chat: chat, turn: inactive)
        let scope = Workspace.DraftScope.thread(chat)
        workspace.setText("Receipted on the verified connection", scope: scope)
        let beforeSend = try await peer.stats()
        await workspace.send(scope)
        let afterSend = try await peer.stats()
        let inserted = workspace.turns.filter { $0.text == "Receipted on the verified connection" }
        try verify(inserted.count == 1 && inserted.first?.sentAt != nil && inserted.first?.state == .queued && !workspace.awaitingReceipt(scope),
                   "receipted turn reconciles once by its UUID and keeps sent_at")
        try verify(afterSend["latest_history"] == beforeSend["latest_history"] &&
                   afterSend["history_changes", default: 0] == beforeSend["history_changes", default: 0] + 1,
                   "send reconciles incrementally without a full latest reload")
        let retry = WireMessage(id: inserted[0].id, text: inserted[0].text, attachments: [])
        let idempotent: QueuedTurn = try await api.call(.sendTurn(chat: chat, message: retry), .turnSent)
        try verify(!idempotent.fresh && idempotent.sentAt == inserted[0].sentAt, "hosted send retry retains original sent_at")
        let push = uuid()
        try await peer.command("push/\(chat)/\(push)")
        await workspace.refresh()
        try verify(workspace.turns.last?.id == push && workspace.turns.last?.sentAt == nil && workspace.turns.last?.answeredAt != nil,
                   "proactive push has answered_at but no sent_at")

        workspace.setText("Committed with no receipt", scope: scope)
        try await peer.command("drop-send")
        let beforeLoss = try await peer.stats()
        await workspace.send(scope)
        try verify(workspace.screen == .workspace && workspace.offline && workspace.awaitingReceipt(scope) && !workspace.turns.isEmpty,
                   "lost send keeps the displayed thread and pending UUID")
        workspace.nextReconnect = .now
        await workspace.tick()
        try verify(workspace.screen == .workspace && !workspace.awaitingReceipt(scope) && workspace.turns.last?.text == "Committed with no receipt",
                   "reconnect reconciles committed send by UUID without replay")
        try verify(try await peer.stats()["sends", default: 0] == beforeLoss["sends", default: 0] + 1, "unconfirmed send was never retried")
        try await hostedIdempotentReceiptOutsideWindow(peer, workspace: workspace, api: api, chat: chat)
    }

    @MainActor private static func hostedInboxSuspension(_ workspace: Workspace) async throws {
        await workspace.navigate(.inbox)
        let id = hostedRowID(48_001)
        try verify(workspace.inbox.contains { $0.request == id && $0.preview == "Fixture late final" }, "Inbox includes final preview")
        workspace.suspendForBackground()
        try verify(workspace.inbox.isEmpty, "background drops Inbox previews")
        await workspace.refreshForeground()
        try verify(workspace.inbox.contains { $0.request == id }, "foreground refreshes Inbox")
    }

    @MainActor private static func hostedReleaseRequiresVerifiedHistory(_ peer: HostedPeer, workspace: Workspace,
                                                                     chat: String, turn: String) async throws {
        try await peer.command("unknown/\(chat)/\(turn)")
        await workspace.refresh()
        await workspace.navigate(.inbox)
        try await peer.command("storage-history-changes")
        await workspace.navigate(.thread(chat))
        try verify(!workspace.historyVerified && workspace.turns.contains { $0.id == turn && $0.state == .unknown },
                   "storage rejection leaves an unverified cached unknown turn")
        let before = try await peer.stats()["releases"]
        await workspace.releaseTurn(chat: chat, id: turn)
        try verify(try await peer.stats()["releases"] == before, "unverified release never reaches the peer")
        await workspace.refresh()
        await workspace.releaseTurn(chat: chat, id: turn)
        try verify(workspace.historyVerified && workspace.turns.contains { $0.id == turn && $0.state == .released },
                   "verified unknown turn can be released")
    }

    @MainActor private static func hostedIdempotentReceiptOutsideWindow(_ peer: HostedPeer, workspace: Workspace,
                                                                       api: NativeAPI, chat: String) async throws {
        let scope = Workspace.DraftScope.thread(chat)
        let text = "Finalized outside the latest page after a lost receipt"
        workspace.setText(text, scope: scope)
        try await peer.command("drop-send")
        await workspace.send(scope)
        try verify(workspace.screen == .workspace && workspace.offline && workspace.awaitingReceipt(scope), "lost send retains its pending UUID")
        let committed = try await api.latestHistory(chat: chat)
        guard let turn = committed.items.last, turn.turn.text == text else { throw CheckFailed(description: "Retry turn was not committed") }
        try await peer.command("unknown/\(chat)/\(turn.id)")
        try await peer.command("final/\(chat)/\(turn.id)")
        let newer = try await sendHostedTurns(20, api: api, chat: chat)
        await workspace.reconnect()
        try verify(workspace.historyVerified && workspace.awaitingReceipt(scope) && workspace.turns.map(\.id) == newer,
                   "latest page excludes the already-finalized turn")
        let before = try await peer.stats()["idempotent_sends", default: 0]
        await workspace.send(scope)
        try verify(try await peer.stats()["idempotent_sends", default: 0] == before + 1 && !workspace.awaitingReceipt(scope),
                   "explicit retry received fresh=false and cleared the pending request")
        try verify(workspace.turns.map(\.id) == newer, "idempotent receipt must not project a phantom queued turn")
        await workspace.loadEarlierHistory()
        try verify(workspace.turns.filter { $0.id == turn.id }.map(\.answer) == ["Fixture recovered final"],
                   "earlier history preserves the single authoritative final")
    }

    @MainActor private static func hostedHistoryRevisionPages(_ peer: HostedPeer, workspace: Workspace, api: NativeAPI) async throws {
        let chat = hostedRowID(128_000) // Seeded by hostedHistory; its first turn is still outside the latest page.
        await workspace.navigate(.thread(chat))
        let initial = try await api.latestHistory(chat: chat)
        let early = try await sendHostedTurns(1, api: api, chat: chat)[0]
        try await peer.command("unknown/\(chat)/\(early)")
        let later = try await sendHostedTurns(20, api: api, chat: chat)
        try await peer.command("final/\(chat)/\(early)")
        guard case .changes(let pageOne, let since, true) = try await api.historyChanges(chat: chat, since: initial.since),
              case .changes(let pageTwo, _, false) = try await api.historyChanges(chat: chat, since: since) else {
            throw CheckFailed(description: "Expected exactly two revision pages")
        }
        try verify(pageOne.map(\.id) == later && pageTwo.map(\.id) == [early], "final revision puts the earlier new turn on page two")
        let before = try await peer.stats()["history_changes", default: 0]
        await workspace.refresh()
        let expected = initial.items.map(\.id) + [early] + later
        try verify(try await peer.stats()["history_changes", default: 0] == before + 2 && workspace.turns.map(\.id) == expected &&
                   workspace.turns[initial.items.count].answer == "Fixture recovered final", "both revision pages merge in insertion order with the final")
        try await peer.command("final/\(chat)/\(hostedRowID(128_001))")
        await workspace.refresh()
        try verify(workspace.turns.map(\.id) == expected, "a late final on a still-unloaded older turn is not appended")
        try verify(workspace.entryUnread == [], "later finals are not entry unread, even after a refresh")

        let first = hostedRowID(128_001), newest = later[19]
        await workspace.navigate(.thread(hostedRowID(48_000)))
        try verify(workspace.entryUnread?.contains(hostedRowID(48_001)) == true, "another thread has its own snapshot")
        try await peer.command("unknown/\(chat)/\(newest)")
        try await peer.command("final/\(chat)/\(newest)")
        _ = try await sendHostedTurns(20, api: api, chat: chat) // Force the 160-turn window to trim its tail on the jump.
        await workspace.navigate(.thread(chat), reply: early)
        let unread: Set<String> = [first, early, newest]
        try verify(workspace.entryUnread == unread && workspace.replyTarget == .inbox(early) && workspace.hasEarlierHistory,
                   "cached A/B/A visit captures fresh unread without overriding the explicit Inbox target")
        workspace.consumeReplyTarget()
        let reads = try await peer.stats()["reads"]
        workspace.historyCache.recordReceipt(chat: chat, receipt: ReceiptedTurn(id: first, text: "Turn 1", attachments: [], sentAt: nil))
        workspace.projectHistory(chat)
        try verify(workspace.turns.last?.id == first && workspace.turns.last?.answer == nil,
                   "a queued receipt alone cannot locate the final on an unloaded older row")
        await workspace.jumpToFirstUnread()
        try verify(workspace.replyTarget == .firstUnread(first) && workspace.turns.first?.id == first && !workspace.historyIncludesLatest,
                   "First unread pages to the earliest timeline reply, not either end of Inbox order")
        try verify(try await peer.stats()["reads"] == reads, "searching older pages never marks them read")
        workspace.consumeReplyTarget()
        workspace.markVisible(chat: chat, turn: first, visible: true)
        await workspace.tick()
        try verify(workspace.entryUnread == unread && workspace.marked.contains(first), "per-reply receipt preserves markers")
        await workspace.jumpToLatestHistory()
        try verify(workspace.entryUnread == unread && workspace.historyIncludesLatest && workspace.replyTarget == nil,
                   "Jump to latest keeps markers without reapplying a jump")
        await workspace.mutate(.readThread(chat: chat), .ok)
        try verify(workspace.entryUnread == unread, "explicit whole-thread receipt preserves markers during this visit")
        workspace.suspendForBackground()
        await workspace.refreshForeground()
        try verify(workspace.entryUnread == unread, "reloading history in the same visit preserves a completed snapshot")
        await workspace.navigate(.directory)
        try verify(workspace.entryUnread == nil, "leaving clears entry unread")
        await workspace.navigate(.thread(chat))
        try verify(workspace.entryUnread == [], "previous markers do not leak into a cached revisit")
    }

    private static func sendHostedTurns(_ count: Int, api: NativeAPI, chat: String) async throws -> [String] {
        var ids: [String] = []
        for index in 0..<count {
            let value = WireMessage(id: uuid(), text: "New fixture turn \(index + 1)", attachments: [])
            let receipt: QueuedTurn = try await api.call(.sendTurn(chat: chat, message: value), .turnSent)
            try verify(receipt.fresh && receipt.id == value.id, "fixture inserted the requested new turn")
            ids.append(value.id)
        }
        return ids
    }

    private static func historyWindowRevisionPages() throws {
        let decoder = JSONDecoder()
        decoder.keyDecodingStrategy = .convertFromSnakeCase
        func rows(_ orders: Range<Int>, answered: Bool = false, text: String = "Turn") throws -> [WindowTurn] {
            let data = orders.map { order in
                var row: [String: Any] = ["id": String(format: "00000000-0000-4000-8000-%012d", order), "text": text,
                                          "state": answered ? "answered" : "queued", "attachments": [],
                                          "order_seq": String(order), "has_updates": false]
                if answered { row["answer"] = "Final \(order)" }
                return row
            }
            return try decoder.decode([WindowTurn].self, from: JSONSerialization.data(withJSONObject: data))
        }
        let initial = try latestWindow(from: LatestHistoryPage(items: rows(6..<11), older: "older-6", since: "initial"))
        let first = try applyHistoryChanges(window: initial, items: rows(12..<32), since: "first", more: true)
        try verify(first.deltaCutoff == 10 && first.rows.map(\.orderSeq) == Array(6...10) + Array(12...31),
                   "first revision page keeps the initial insertion cutoff")
        let second = try applyHistoryChanges(window: first, items: rows(11..<12, answered: true), since: "second", more: false)
        try verify(second.rows.map(\.orderSeq) == Array(6...31) && second.rows[5].turn.answer == "Final 11" && second.deltaCutoff == 31,
                   "last revision page inserts finalized turn 11 exactly once before turns 12 through 31")
        let olderFinal = try applyHistoryChanges(window: second, items: rows(5..<6, answered: true), since: "older-final", more: false)
        try verify(olderFinal.rows.map(\.orderSeq) == second.rows.map(\.orderSeq), "unloaded turn 5 below the initial older boundary is not appended")

        var full = try latestWindow(from: LatestHistoryPage(items: rows(141..<151), older: "before-141", since: "row-start"))
        for head in stride(from: 121, through: 1, by: -20) {
            full = try prependHistory(window: full, page: LatestHistoryPage(items: rows(head..<(head + 20)),
                                                                          older: "before-\(head)", since: "not-a-revision"))
        }
        try verify(full.includesLatest && full.rows.map(\.orderSeq) == Array(1...150), "150-row window starts at latest")
        let rowFirst = try applyHistoryChanges(window: full, items: rows(152..<172), since: "row-first", more: true)
        try verify(!rowFirst.includesLatest && rowFirst.rows.map(\.orderSeq) == Array(1...150) + Array(152...161)
                   && rowFirst.deltaCutoff == 150 && rowFirst.since == "row-first", "row cap applies before the batch ends")
        let rowSecond = try applyHistoryChanges(window: rowFirst, items: rows(151..<152, answered: true), since: "row-second", more: false)
        try verify(!rowSecond.includesLatest && rowSecond.rows.map(\.orderSeq) == Array(1...160)
                   && rowSecond.rows[150].turn.answer == "Final 151" && rowSecond.since == "row-second"
                   && rowSecond.older == full.older, "row cap retains the missing final and drops 161 on the last page")
        let rowLate = try applyHistoryChanges(window: rowSecond, items: rows(161..<162, answered: true), since: "row-late", more: false)
        try verify(rowLate.rows.map(\.orderSeq) == Array(1...160) && rowLate.since == "row-late", "late final outside the row window stays excluded")

        let large = String(repeating: "a", count: 80 * 1024)
        var byteStart = try latestWindow(from: LatestHistoryPage(items: rows(46..<51, text: large), older: "before-46", since: "byte-start"))
        for head in stride(from: 41, through: 1, by: -5) {
            byteStart = try prependHistory(window: byteStart, page: LatestHistoryPage(items: rows(head..<(head + 5), text: large),
                                                                                    older: "before-\(head)", since: "not-a-revision"))
        }
        let byteFirst = try applyHistoryChanges(window: byteStart, items: rows(52..<54, text: large), since: "byte-first", more: true)
        try verify(!byteFirst.includesLatest && byteFirst.rows.map(\.orderSeq) == Array(1...50) + [52]
                   && byteFirst.deltaCutoff == 50 && byteFirst.since == "byte-first", "byte cap applies before the batch ends")
        let smaller = String(large.prefix(40 * 1024))
        let byteSecond = try applyHistoryChanges(window: byteFirst, items: rows(51..<52, answered: true, text: smaller), since: "byte-second", more: false)
        try verify(!byteSecond.includesLatest && byteSecond.rows.map(\.orderSeq) == Array(1...51)
                   && byteSecond.rows[50].turn.answer == "Final 51" && byteSecond.since == "byte-second",
                   "byte cap retains the missing final and drops 52 on the last page")
        let laterFirst = try applyHistoryChanges(window: byteSecond, items: rows(1..<2, answered: true, text: large) + rows(54..<55),
                                                 since: "later-first", more: true)
        let laterSecond = try applyHistoryChanges(window: laterFirst, items: rows(52..<53, answered: true, text: large) + rows(55..<56),
                                                  since: "later-second", more: false)
        try verify(!laterSecond.includesLatest && laterFirst.rows.map(\.orderSeq) == Array(1...51)
                   && laterSecond.rows.map(\.orderSeq) == Array(1...51) && laterSecond.rows[0].turn.answer == "Final 1"
                   && laterSecond.since == "later-second", "later historical batch merges loaded UUIDs but admits no unseen rows even with room")
        print("History revision batch regressions passed at the row and byte caps.")
    }

    private static func hostedHistoryCache(_ latest: LatestHistoryPage, earlier: LatestHistoryPage, changes: [WindowTurn], since: String) throws {
        var cache = HistorySessionCache()
        for index in 0..<6 { try cache.put(chat: String(index), page: latest) }
        try verify(cache.get(chat: "0") != nil, "cache touch promotes least recent entry")
        try cache.put(chat: "6", page: latest)
        try verify(cache.get(chat: "1") == nil && cache.get(chat: "0") != nil, "six-thread LRU eviction")
        try cache.advance(chat: "0", since: since, items: changes, more: false)
        try verify(cache.get(chat: "0")?.since == since && cache.get(chat: "0")?.rows.count == 20, "cache advances even when change is outside its rows")
        cache.invalidate(chat: "0")
        try verify(cache.get(chat: "0") == nil, "invalidate discards the stale watermark")
        guard let item = latest.items.first else { throw CheckFailed(description: "Missing fixture item") }
        let receipt = ReceiptedTurn(id: item.id, text: item.turn.text, attachments: [], sentAt: item.turn.sentAt)
        cache.recordReceipt(chat: "0", receipt: receipt)
        try verify(cache.receipts(chat: "0").first?.turn.sentAt == item.turn.sentAt && cache.receipts(chat: "9").isEmpty,
                   "transient receipt is projected and chat-scoped")
        cache.reconcile(chat: "0", items: latest.items)
        try verify(cache.receipts(chat: "0").isEmpty, "authoritative UUID reconciles out receipt")
        for index in 0...20 {
            cache.recordReceipt(chat: "0", receipt: ReceiptedTurn(id: String(index), text: "receipt", attachments: [], sentAt: nil))
        }
        try verify(cache.receipts(chat: "0").count == 20 && cache.receipts(chat: "0").first?.id == "1", "receipt count budget")
        cache.recordReceipt(chat: "0", receipt: ReceiptedTurn(id: "large", text: String(repeating: "a", count: 512 * 1024),
                                                              attachments: [], sentAt: nil))
        try verify(cache.receipts(chat: "0").isEmpty, "receipt byte budget")
        cache.clear()
        try verify(cache.get(chat: "6") == nil && cache.receipts(chat: "0").isEmpty, "clear discards all cache data")
        let window = try latestWindow(from: latest)
        do {
            _ = try applyHistoryChanges(window: window, items: [], since: window.since, more: true)
            throw CheckFailed(description: "Nonadvancing change cursor was accepted")
        } catch APIError.incompatible {}
        do {
            _ = try prependHistory(window: window, page: LatestHistoryPage(items: earlier.items, older: window.older, since: earlier.since))
            throw CheckFailed(description: "Nonadvancing earlier cursor was accepted")
        } catch APIError.incompatible {}

        let decoder = JSONDecoder()
        decoder.keyDecodingStrategy = .convertFromSnakeCase
        for bad in ["0", "01", "+1", "1.0", "-9", "9223372036854775808"] {
            let data = Data("""
            {"id":"fixture","text":"test","state":"queued","attachments":[],"order_seq":"\(bad)","has_updates":false}
            """.utf8)
            try verify((try? decoder.decode(WindowTurn.self, from: data)) == nil, "reject noncanonical order sequence \(bad)")
        }
        let status = try decoder.decode(ServiceStatus.self, from: Data("""
        {"service":"rothcold-agent","version":1,"capabilities":["history_window_v1","future_v2","change_password_v1"]}
        """.utf8))
        try verify(status.capabilities == [.historyWindowV1, .unknown, .changePasswordV1], "unknown capabilities decode without enabling them")
        try hostedHistoryBudgets(decoder)
    }

    private static func hostedHistoryBudgets(_ decoder: JSONDecoder) throws {
        func page(_ orders: Range<Int>, text: String = "sample") throws -> LatestHistoryPage {
            let rows: [[String: Any]] = orders.map { ["id": String($0), "text": text, "state": "queued", "attachments": [],
                                                     "order_seq": String($0), "has_updates": false] }
            let data = try JSONSerialization.data(withJSONObject: rows)
            let items = try decoder.decode([WindowTurn].self, from: data)
            return LatestHistoryPage(items: items, older: orders.lowerBound > 1 ? String(orders.lowerBound) : nil, since: "watermark")
        }
        var window = try latestWindow(from: page(161..<181))
        for index in stride(from: 141, through: 1, by: -20) {
            window = try prependHistory(window: window, page: page(index..<(index + 20)))
        }
        try verify(window.rows.count == 160 && !window.includesLatest && window.rows.last?.orderSeq == 160, "view count budget drops newest tail")
        let newer = try page(181..<182).items
        let delta = try applyHistoryChanges(window: window, items: newer, since: "after", more: false)
        try verify(delta.rows.count == 160 && delta.rows.last?.orderSeq == 160, "new delta does not append to trimmed earlier view")

        let text = String(repeating: "a", count: 400 * 1024)
        var cache = HistorySessionCache()
        let large = try page(11..<12, text: text)
        for index in 0..<6 { try cache.put(chat: String(index), page: large) }
        try verify(cache.get(chat: "0") == nil && cache.get(chat: "1") != nil, "2 MiB cache budget limits latest pages")
        var largeWindow = try latestWindow(from: large)
        for index in (1...10).reversed() {
            largeWindow = try prependHistory(window: largeWindow, page: page(index..<(index + 1), text: text))
        }
        try verify(largeWindow.rows.count == 10 && !largeWindow.includesLatest && largeWindow.rows.last?.orderSeq == 10,
                   "4 MiB view budget bounds the projected range")
    }

    private static func hostedRowID(_ value: Int) -> String {
        "00000000-0000-4000-a000-" + String(format: "%012llx", Int64(value))
    }
}

extension IOSNoiseHarness {
    @MainActor private static func hostedAgentConnection(_ peer: HostedPeer, workspace: Workspace) async throws {
        await workspace.navigate(.settings)
        try verify(workspace.agentPairingAvailable, "official session advertises agent pairing")
        try verify(workspace.agentConnection?.bound == false && workspace.agentConnection?.presence == .disconnected,
                   "unbound agent connection")
        try verify(PairingCode.normalize(" qrst6789 ") == "QRST-6789" && !PairingCode.isValid("QRST-678O"),
                   "connection codes normalize and reject ambiguous characters")

        let unknown = HermesPairing(workspace: workspace, code: "ABCD-EFGH")
        try await settle(unknown) { $0.phase == .unavailable }
        try verify(unknown.phase == .unavailable && unknown.heading == "Connect Hermes", "unknown code cannot be reviewed")

        try await peer.command("pair-code/WXYZ-2345/fixture-host")
        let denied = HermesPairing(workspace: workspace, code: "WXYZ-2345")
        try await settle(denied) { $0.preview != nil }
        guard let first = denied.preview else { throw CheckFailed(description: "No pairing preview") }
        try verify(first.instanceName == "Hermes · fixture-host" && first.workspace == "Fixture workspace" && !first.replacing,
                   "preview names the agent and workspace")
        await denied.act(.deny)
        try verify(denied.status == .denied && denied.heading == "Pairing cancelled", "deny settles the request")

        try await peer.command("pair-code/QRST-6789/fixture-host")
        let pairing = HermesPairing(workspace: workspace, code: "QRST-6789")
        try await settle(pairing) { $0.preview != nil }
        await pairing.act(.allow)
        try verify(pairing.phase == .checking && pairing.approvalAcknowledged, "allow waits for a progress receipt")
        try await settle(pairing) { $0.status != nil }
        try verify(pairing.status == .waiting && pairing.heading == "Allowed. Waiting for Hermes to connect…",
                   "allowed request waits for Hermes")
        await workspace.refresh()
        try verify(workspace.agentConnection?.presence == .waiting && workspace.agentConnection?.bound == false,
                   "workspace reports a waiting agent")
        try await peer.command("pair-activate")
        try await settle(pairing) { $0.status == .connected }
        try verify(pairing.status == .connected && pairing.heading == "Hermes connected", "activated grant reports connected")

        await workspace.refresh()
        guard let bound = workspace.agentConnection, bound.bound else { throw CheckFailed(description: "No bound agent") }
        try verify(bound.presence == .connecting && bound.lastSeen == nil && bound.reportedHostname == "fixture-host",
                   "a new grant does not imply contact")
        try await peer.command("contact")
        await workspace.refresh()
        try verify(workspace.agentConnection?.presence == .connected && workspace.agentConnection?.lastSeen != nil &&
                   workspace.agentConnection?.sourceIp == "127.0.0.1", "verified contact updates presence and source")

        await workspace.disconnectAgent(generation: "stale")
        try verify(workspace.agentConnection?.bound == true && workspace.agentNotice == nil, "stale generation is not sent")
        try await peer.command("pair-code/JKLM-NPQR/second-host")
        let replacing = HermesPairing(workspace: workspace, code: "JKLM-NPQR")
        try await settle(replacing) { $0.preview != nil }
        try verify(replacing.preview?.replacing == true, "a second agent is shown as a replacement")
        await replacing.act(.deny)

        await workspace.disconnectAgent(generation: bound.generation)
        try verify(workspace.agentNotice == "Agent disconnected." && workspace.agentConnection?.bound == false,
                   "confirmed disconnect clears the agent")
        await workspace.navigate(.directory)
        try verify(workspace.agentConnection == nil && workspace.agentNotice == nil, "leaving Settings resets the panel")

        await workspace.navigate(.settings)
        try await peer.command("pair-code/HJKL-MNPQ/fixture-host")
        let again = HermesPairing(workspace: workspace, code: "HJKL-MNPQ")
        try await settle(again) { $0.preview != nil }
        await again.act(.allow)
        try await settle(again) { $0.status == .waiting }
        try await peer.command("pair-activate")
        try await peer.command("contact")
        await workspace.refresh()
        try verify(workspace.agentConnection?.bound == true, "agent reconnects for the password-change check")
    }

    /// Drives the pairing loop the way the sheet does, until the condition holds.
    @MainActor static func settle(_ pairing: HermesPairing, _ done: (HermesPairing) -> Bool) async throws {
        for _ in 0..<60 {
            await pairing.advance()
            if done(pairing) { return }
            try await Task.sleep(for: .milliseconds(250))
        }
        throw CheckFailed(description: "Pairing did not reach the expected state: \(pairing.phase)")
    }

    @MainActor private static func hostedPasswordChanges(_ peer: HostedPeer, workspace: Workspace, selection: ServerSelection,
                                                       store: FixtureCredentialStore, old: String, observer: NativeAPI) async throws {
        let initial = try await peer.stats()["password_changes", default: 0]
        let next = " new fixture пароль ", final = " after a missing receipt ", last = " after storage uncertainty "
        try await peer.command("capabilities/account-only")
        let unsupported = try await connected(selection)
        do {
            try await unsupported.changePassword(currentPassword: old, newPassword: next)
            throw CheckFailed(description: "Unadvertised password operation was attempted")
        } catch APIError.unsupportedCapability {}
        await unsupported.close()
        try await peer.command("capabilities/hosted")
        await workspace.changePassword(currentPassword: old, newPassword: "precomposed café", confirmPassword: "precomposed cafe\u{301}")
        try verify(workspace.passwordChangeError == "The new passwords do not match.", "confirmation compares exact UTF-8 bytes")
        let oversized = String(repeating: "ê", count: 257)
        await workspace.changePassword(currentPassword: oversized, newPassword: next, confirmPassword: next)
        let afterValidation = try await peer.stats()["password_changes", default: 0]
        try verify(workspace.passwordChangeError != nil && workspace.screen == .workspace && afterValidation == initial, "oversized or unadvertised change sends nothing")

        await workspace.changePassword(currentPassword: old, newPassword: "short", confirmPassword: "short")
        try verify(workspace.passwordChangeError?.contains("at least 12") == true && workspace.screen == .workspace,
                   "invalid server policy leaves live device signed in")
        for _ in 0..<8 {
            await workspace.changePassword(currentPassword: "incorrect", newPassword: next, confirmPassword: next)
            try verify(workspace.passwordChangeError == "Current password did not match" && workspace.screen == .workspace,
                       "wrong current password leaves live device signed in")
        }
        await workspace.changePassword(currentPassword: old, newPassword: next, confirmPassword: next)
        try verify(workspace.passwordChangeError == "Too many failed sign-ins" && workspace.screen == .workspace && workspace.device != nil,
                   "rate-limited change leaves authenticated device signed in")
        try await peer.command("reset-attempts")
        let other = try await connected(selection)
        let independent = try await other.loginPassword(username: "fixture-owner", password: old, name: "Independent device")
        let authorizedDevices = try await observer.devices()
        try verify(independent.device.id != workspace.device?.id && authorizedDevices.count == 2, "two active device credentials before change")
        await workspace.changePassword(currentPassword: old, newPassword: next, confirmPassword: next)
        try verify(workspace.screen == .signIn && workspace.message == "Password changed. Sign in with your new password." &&
                   workspace.device == nil && workspace.turns.isEmpty && workspace.agentConnection == nil &&
                   store.read(for: selection) == nil, "confirmed change clears Keychain, private state and agent connection")
        try await denied { _ = try await observer.devices() }
        try await denied { _ = try await other.devices() }
        await workspace.signInPassword(username: "fixture-owner", password: old, name: "Denied old")
        try verify(workspace.screen == .signIn, "old password denied after change")
        await workspace.signInPassword(username: "fixture-owner", password: next, name: "New credential")
        try verify(workspace.screen == .workspace && store.read(for: selection)?.count == 32, "new password enrolls a fresh device")
        try await peer.command("contact")
        await workspace.navigate(.settings)
        await workspace.refresh()
        try verify(workspace.agentConnection?.bound == true && workspace.agentConnection?.lastSeen != nil,
                   "password change preserved the Hermes connection")

        try await peer.command("drop-password")
        let beforeLost = try await peer.stats()["password_changes", default: 0]
        await workspace.changePassword(currentPassword: next, newPassword: final, confirmPassword: final)
        let unconfirmed = "The password change was not confirmed and was not retried. Try your new password first. If sign-in denies it, try your previous password."
        try verify(workspace.screen == .signIn && workspace.message == unconfirmed && store.read(for: selection) == nil,
                   "lost change receipt signs out with unconfirmed guidance")
        await workspace.signInPassword(username: "fixture-owner", password: final, name: "Changed despite lost receipt")
        let afterLost = try await peer.stats()["password_changes", default: 0]
        try verify(workspace.screen == .workspace && afterLost == beforeLost + 1,
                   "lost receipt committed exactly once; no automatic password retry")
        try await peer.command("storage-password")
        let beforeStorage = try await peer.stats()["password_changes", default: 0]
        await workspace.changePassword(currentPassword: final, newPassword: last, confirmPassword: last)
        try verify(workspace.screen == .signIn && workspace.message == unconfirmed && store.read(for: selection) == nil,
                   "storage error handled as unconfirmed, not retried")
        await workspace.signInPassword(username: "fixture-owner", password: last, name: "Changed despite storage receipt")
        let afterStorage = try await peer.stats()["password_changes", default: 0]
        try verify(workspace.screen == .workspace && afterStorage == beforeStorage + 1,
                   "storage receipt did not cause a retry")
        let revoker = try await connected(selection)
        _ = try await revoker.loginPassword(username: "fixture-owner", password: last, name: "Revoker")
        guard let current = workspace.device?.id else { throw CheckFailed(description: "No device to revoke") }
        let _: Revocation = try await revoker.call(.revokeDevice(id: current), .revoked)
        let beforeRevoked = try await peer.stats()["password_changes", default: 0]
        await workspace.changePassword(currentPassword: last, newPassword: old, confirmPassword: old)
        let afterRevoked = try await peer.stats()["password_changes", default: 0]
        try verify(workspace.screen == .signIn && store.read(for: selection) == nil && afterRevoked == beforeRevoked,
                   "revoked device cannot change password or restore old credential")
        try await revoker.perform(.logout)
        await revoker.close()
    }

    private static func runMultiAgentLive(_ selection: ServerSelection, owner: String) async throws {
        let api = try await connected(selection)
        guard await api.supports(.multiAgentV1) else { throw CheckFailed(description: "Expected multi_agent_v1 capability") }
        _ = try await api.login(owner: owner, name: "MA Live Verifier")
        let roster: AgentRoster = try await api.agentCall(.roster(nil), .roster)
        try verify(roster.supported?.contains(.hermes) == true, "MA live supported backends")
        guard let atlas = roster.items.first(where: { $0.username == "atlas" }),
              let brook = roster.items.first(where: { $0.username == "brook" }) else {
            throw CheckFailed(description: "Expected atlas and brook in live roster")
        }
        try verify(atlas.routable && brook.routable && atlas.online && brook.online, "MA live peers online and routable")
        // Default agent set and clear
        try await api.agentPerform(.defaultAgent(atlas.id, revision: roster.revision))
        let afterDefault: AgentRoster = try await api.agentCall(.roster(nil), .roster)
        try verify(afterDefault.defaultAgent == atlas.id, "MA live default agent set")
        try await api.agentPerform(.defaultAgent(nil, revision: afterDefault.revision))
        // DM idempotency and preferences
        let dm1: AgentDM = try await api.agentCall(.dm(atlas.id), .dm)
        let dm2: AgentDM = try await api.agentCall(.dm(atlas.id), .dm)
        try verify(dm1.chat == dm2.chat, "MA live DM idempotency")
        try await api.agentPerform(.dmPreferences(chat: dm1.chat, pinned: true, hidden: false))
        // Multi-agent thread start, queued work cancellation, member removal to zero-member read-only, and re-add
        let roundID = UUID().uuidString.lowercased()
        let started: AgentSent = try await api.agentCall(
            .start(channel: "general", members: [atlas.id, brook.id],
                   message: WireMessage(id: roundID, text: "@brook Live integration check", attachments: []),
                   intent: .mention([brook.id])), .sent)
        try verify(started.round == roundID && started.fresh, "MA live start thread")
        let workRows: [AgentWork] = try await api.agentPages(.work) { .work(chat: started.chat, agent: brook.id, after: $0) }
        guard let queued = workRows.first(where: { $0.round == roundID && $0.state == .queued }) else {
            throw CheckFailed(description: "Expected queued delivery for brook")
        }
        try await api.agentPerform(.resolve(queued))
        let afterResolve: [AgentWork] = try await api.agentPages(.work) { .work(chat: started.chat, agent: brook.id, after: $0) }
        try verify(afterResolve.filter { $0.resolution != nil }.isEmpty, "MA live resolve cleared queued delivery")
        let chats1: [AgentConversation] = try await api.agentPages(.conversations, AgentCommand.conversations)
        guard let liveChat = chats1.first(where: { $0.id == started.chat }) else {
            throw CheckFailed(description: "Missing started conversation")
        }
        try await api.agentPerform(.members(liveChat, []))
        let chats2: [AgentConversation] = try await api.agentPages(.conversations, AgentCommand.conversations)
        guard let zeroChat = chats2.first(where: { $0.id == started.chat }), zeroChat.members.isEmpty else {
            throw CheckFailed(description: "Expected zero-member thread")
        }
        do {
            let _: AgentSent = try await api.agentCall(
                .send(chat: zeroChat.id, revision: zeroChat.revision,
                      message: WireMessage(id: UUID().uuidString.lowercased(), text: "Blocked", attachments: []),
                      intent: .auto), .sent)
            throw CheckFailed(description: "Zero-member thread unexpectedly accepted send")
        } catch APIError.rejected(.conflict, _) {}
        try await api.agentPerform(.members(zeroChat, [atlas.id]))
        // Profile edit sets manual protection; archive and restore preserve identity
        let latestRoster: AgentRoster = try await api.agentCall(.roster(nil), .roster)
        guard let freshAtlas = latestRoster.items.first(where: { $0.id == atlas.id }) else {
            throw CheckFailed(description: "Missing atlas")
        }
        let edited = AgentProfile(username: freshAtlas.username, displayName: "Atlas Live", avatar: freshAtlas.avatar, about: "Manual bio")
        try await api.agentPerform(.edit(freshAtlas, edited, suggestion: nil))
        let afterEditRoster: AgentRoster = try await api.agentCall(.roster(nil), .roster)
        guard let editedAtlas = afterEditRoster.items.first(where: { $0.id == atlas.id }) else {
            throw CheckFailed(description: "Missing edited atlas")
        }
        try verify(editedAtlas.manual && editedAtlas.about == "Manual bio" && editedAtlas.displayName == "Atlas Live", "MA live profile edit")
        try await api.agentPerform(.manage(editedAtlas, .archive))
        let afterArchiveRoster: AgentRoster = try await api.agentCall(.roster(nil), .roster)
        guard let archivedAtlas = afterArchiveRoster.items.first(where: { $0.id == atlas.id }), archivedAtlas.status == .archived else {
            throw CheckFailed(description: "Expected archived atlas")
        }
        try await api.agentPerform(.manage(archivedAtlas, .restore))
        let restoredRoster: AgentRoster = try await api.agentCall(.roster(nil), .roster)
        guard let restoredAtlas = restoredRoster.items.first(where: { $0.id == atlas.id }), restoredAtlas.active else {
            throw CheckFailed(description: "Expected restored atlas")
        }
        // Restore original display name for subsequent UI runs
        try await api.agentPerform(.edit(restoredAtlas, AgentProfile(username: "atlas", displayName: "Atlas", avatar: nil, about: ""), suggestion: nil))
        try await api.perform(.logout)
        await api.close()
        print("Live Swift/UniFFI multi_agent_v1 integration passed.")
    }
}
