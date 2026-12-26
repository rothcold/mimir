import SwiftUI

struct PairingProgress: View {
    let workspace: Workspace
    let code: String
    var body: some View {
        Text("\(code) · \(workspace.agents.pairProgress?.rawValue ?? "Checking approval…")")
            .font(.callout.monospaced())
        Text("Lost the one-time poll credential? Start a new pairing. If the connection receipt was lost, reconnect with the credential already saved on the host.").font(.footnote)
        Button("Check progress") {
            Task {
                await workspace.use { api in
                    let result: AgentPairProgressReply = try await api.agentCall(.pairProgress(code), .pairProgress)
                    workspace.agents.pairProgress = result.status
                }
            }
        }
        Button("Dismiss progress") { workspace.agents.pairCode = nil; workspace.agents.pairProgress = nil }
    }
}

struct AgentPairingSheet: View {
    let workspace: Workspace
    let palette: Palette
    let target: WorkspaceAgent?
    let done: () -> Void
    @State private var code = ""
    @State private var preview: AgentPreview?
    @State private var profile = AgentProfile()
    @State private var confirming = false
    private var title: String { target == nil ? "Add agent" : "Replace backend" }
    var body: some View {
        WorkspaceSheet(title: title, section: "Agents / Pairing", palette: palette, done: done) {
            if let message = workspace.message { MeridianAlert(text: message, tone: .error, palette: palette) }
            if let target {
                AgentLabel(workspace: workspace, palette: palette, agent: target)
                Text("Only this agent’s connection changes. History, profile, DM and library stay here. Host memory, skills and credentials do not transfer.")
            } else {
                Text(workspace.agents.supported.map(\.title).joined(separator: " · ")).font(.headline)
                AgentProfileFields(profile: $profile, palette: palette)
            }
            if let preview {
                WorkspaceCard(palette: palette) {
                    Text("Compare this public code with your host before approving.")
                    Text(preview.code).font(.title2.monospaced())
                    Text("\(preview.backend.title) · \(preview.host)")
                    Text(preview.features.joined(separator: " · ")).font(.callout)
                    WorkspaceTimestamp(seconds: preview.expiresAt, palette: palette, id: "pairExpiry")
                }
                Button(title) { confirming = true }.disabled(workspace.busy || (target == nil && !profile.valid))
                Button("Deny request", role: .destructive) { decide(preview, allow: false) }
            } else {
                Text("Start pairing on the host. Enter only the public code, never a token or password.")
                TextField("Pairing code", text: $code).textInputAutocapitalization(.characters).autocorrectionDisabled()
                    .modifier(InputStyle(palette: palette, focused: false))
                Button("Verify code") {
                    let submitted = code.trimmingCharacters(in: .whitespacesAndNewlines)
                    Task {
                        await workspace.use { api in
                            let result: AgentPairResult = try await api.agentCall(.pairPreview(submitted), .pairPreview)
                            guard result.preview.code == submitted, workspace.agents.supported.contains(result.preview.backend),
                                  result.preview.features.contains("chat") else { throw APIError.incompatible }
                            preview = result.preview
                        }
                    }
                }.disabled(code.isEmpty || workspace.busy)
            }
        }
        .buttonStyle(ActionStyle(palette: palette))
        .confirmationDialog(title, isPresented: $confirming, titleVisibility: .visible) {
            if let preview { Button("Approve \(preview.code)") { decide(preview, allow: true) } }
        } message: { Text(target.map { "Replace only \($0.label) after the new connection succeeds." } ?? "Add a separate agent. Existing connections will not change.") }
    }
    private func decide(_ value: AgentPreview, allow: Bool) {
        Task {
            await workspace.use { api in
                workspace.agents.pairCode = value.code
                workspace.agents.pairProgress = nil
                try await api.agentPerform(.pairDecide(value, allow: allow, target: target, profile: target == nil && allow ? profile : nil))
                done()
                try await workspace.refreshWorkspace(api)
            }
        }
    }
}
