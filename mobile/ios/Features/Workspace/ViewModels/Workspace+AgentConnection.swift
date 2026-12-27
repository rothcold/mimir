import Foundation

extension Workspace {
    var agentPairingAvailable: Bool { !multiAgent && isOfficialSession && supports(.agentPairingV1) }

    /// The official Web origin that serves the agent setup reference, when this build has one.
    var agentSetupReference: URL? {
        guard let host = Bundle.main.object(forInfoDictionaryKey: "RothcoldGitHubCallbackHost") as? String,
              !host.isEmpty else { return nil }
        return URL(string: "https://\(host)/connect.md")
    }

    func resetAgentConnection() {
        agentConnection = nil
        agentConnectionFailed = false
        agentNotice = nil
    }

    /// A failed check stops polling until the owner asks to check again. Session and transport failures still propagate.
    func loadAgentConnection(_ api: NativeAPI) async throws {
        guard !agentDisconnecting else { return }
        do {
            let next = try await api.agentConnection()
            guard panel == .settings, !agentDisconnecting, !agentConnectionFailed else { return }
            agentConnection = next
        } catch APIError.rejected(let code, _) where code != .unauthorized {
            agentCheckFailed()
        } catch APIError.incompatible {
            agentCheckFailed()
        }
    }

    func recheckAgentConnection() async {
        agentNotice = nil
        agentConnectionFailed = false
        await use(quiet: true) { try await loadAgentConnection($0) }
    }

    func disconnectAgent(generation: String) async {
        guard let connection = agentConnection, connection.bound, connection.generation == generation,
              !agentDisconnecting else { return }
        agentDisconnecting = true
        agentNotice = nil
        do {
            try await agentCall { try await $0.agentDisconnect(generation: generation) }
            agentNotice = "Agent disconnected."
        } catch {
            agentNotice = "Disconnection was not confirmed. Check the connection before trying again."
            agentConnectionFailed = true
        }
        agentConnection = nil
        agentDisconnecting = false
        if !agentConnectionFailed { await use(quiet: true) { try await loadAgentConnection($0) } }
    }

    /// Runs one pairing request between polls. Request rejections stay with the caller; session and transport
    /// failures also take the normal workspace path.
    func agentCall<T: Sendable>(_ run: (NativeAPI) async throws -> T) async throws -> T {
        while busy || polling { try await Task.sleep(for: .milliseconds(30)) }
        guard screen == .workspace, let api else { throw APIError.disconnected }
        polling = true
        defer { polling = false }
        do {
            return try await run(api)
        } catch APIError.rejected(let code, let detail) where code != .unauthorized {
            throw APIError.rejected(code, detail)
        } catch APIError.incompatible {
            // An invalid reply on a live link belongs to this request, not to the workspace session.
            if !(await api.isConnected) { await handle(APIError.incompatible, api: api) }
            throw APIError.incompatible
        } catch {
            await handle(error, api: api)
            throw error
        }
    }

    private func agentCheckFailed() {
        agentConnection = nil
        agentNotice = "Could not check this workspace’s agent connection."
        agentConnectionFailed = true
    }
}
