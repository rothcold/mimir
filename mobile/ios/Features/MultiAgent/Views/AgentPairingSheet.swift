import SwiftUI

struct PairingProgress: View {
    let workspace: Workspace
    let palette: Palette
    let code: String
    var body: some View {
        WorkspaceCard(palette: palette) {
            Text("\(code) · \(workspace.agents.pairProgress?.rawValue ?? "Checking approval…")")
                .font(.callout.monospaced())
            Text("Lost the one-time poll credential? Start a new pairing. If the connection receipt was lost, reconnect with the credential already saved on the host.")
                .font(.footnote)
            Button("Check progress") {
                Task {
                    await workspace.use { api in
                        let result: AgentPairProgressReply = try await api.agentCall(.pairProgress(code), .pairProgress)
                        workspace.agents.pairProgress = result.status
                    }
                }
            }
            Button("Dismiss progress") {
                workspace.agents.pairCode = nil
                workspace.agents.pairTarget = nil
                workspace.agents.pairProgress = nil
            }
        }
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
    @State private var approvedCode: String?

    private var title: String { target == nil ? "Add agent" : (target?.backend == nil ? "Reconnect agent" : "Replace backend") }
    private var tasksClear: Bool {
        guard let target else { return true }
        return workspace.agents.checkedTasks == .init(agent: target.id, chat: nil) && workspace.agents.tasks.isEmpty
    }
    private var canApprove: Bool {
        guard let preview, !preview.isExpired, !workspace.busy, tasksClear else { return false }
        return target != nil || profile.valid
    }

    var body: some View {
        WorkspaceSheet(title: title, section: "Agents / Pairing", palette: palette, done: done) {
            if let message = workspace.message { MeridianAlert(text: message, tone: .error, palette: palette) }
            if let approvedCode, workspace.agents.pairCode == approvedCode {
                WorkspaceCard(palette: palette) {
                    InstrumentLabel(text: "Pairing status", palette: palette)
                    Text("\(approvedCode) · \(workspace.agents.pairProgress?.rawValue ?? "waiting")")
                        .font(.callout.monospaced())
                    Text("Wait for the host to connect and poll. Only a connected backend with a recent poll shows as Online.")
                        .font(.footnote).foregroundStyle(palette.mutedForeground)
                    Button("Check progress") {
                        Task {
                            await workspace.use { api in
                                let result: AgentPairProgressReply = try await api.agentCall(.pairProgress(approvedCode), .pairProgress)
                                workspace.agents.pairProgress = result.status
                                try await workspace.refreshWorkspace(api)
                            }
                        }
                    }
                    Button("Done") { done() }.buttonStyle(ActionStyle(palette: palette, variant: .primary))
                }
            } else {
                if let target {
                    AgentLabel(workspace: workspace, palette: palette, agent: target)
                    Text("Only this agent’s connection changes. History, profile, DM and library stay here. Host memory, skills and credentials do not transfer.")
                        .font(.callout).foregroundStyle(palette.mutedForeground)
                    AgentTaskList(workspace: workspace, palette: palette, agent: target.id, chat: nil)
                } else {
                    WorkspaceCard(palette: palette) {
                        InstrumentLabel(text: "Supported connection methods", palette: palette)
                        ForEach(workspace.agents.supported, id: \.rawValue) { backend in
                            VStack(alignment: .leading, spacing: 2) {
                                Text(backend.title).font(.subheadline.weight(.semibold))
                                Text(backendSummary(backend)).font(.caption).foregroundStyle(palette.mutedForeground)
                            }
                        }
                    }
                }
                if let preview {
                    WorkspaceCard(palette: palette) {
                        Text("Compare this public code with your host before approving.").font(.callout)
                        Text(preview.code).font(.title2.monospaced())
                        if let target, let current = target.backend {
                            Text("Current: \(current.title)\(target.host.map { " · \($0)" } ?? "")").font(.caption).foregroundStyle(palette.mutedForeground)
                        }
                        Text("New: \(preview.backend.title) · \(preview.host)").font(.callout.weight(.semibold))
                        Text(preview.features.joined(separator: " · ")).font(.callout).foregroundStyle(palette.mutedForeground)
                        WorkspaceTimestamp(seconds: preview.expiresAt, palette: palette, id: "pairExpiry")
                        if preview.isExpired {
                            MeridianAlert(text: "This pairing code has expired. Start pairing again on the host.", tone: .error, palette: palette)
                        }
                    }
                    if target == nil {
                        AgentProfileFields(profile: $profile, palette: palette, includeBio: false)
                    }
                    if !tasksClear {
                        MeridianAlert(text: "Resolve all unfinished tasks for this agent before replacing the backend.", tone: .warning, palette: palette)
                    }
                    Button(title) { confirming = true }
                        .buttonStyle(ActionStyle(palette: palette, variant: .primary))
                        .disabled(!canApprove)
                    Button("Deny request", role: .destructive) { decide(preview, allow: false) }
                        .disabled(workspace.busy)
                } else {
                    Text("Start pairing on the host. Enter only the public code, never a token or password.")
                        .font(.callout).foregroundStyle(palette.mutedForeground)
                    TextField("Pairing code", text: $code).textInputAutocapitalization(.characters).autocorrectionDisabled()
                        .modifier(InputStyle(palette: palette, focused: false))
                    Button("Verify code") {
                        let submitted = PairingCode.normalize(code)
                        code = submitted
                        Task {
                            await workspace.use { api in
                                let result: AgentPairResult = try await api.agentCall(.pairPreview(submitted), .pairPreview)
                                guard result.preview.code == submitted, workspace.agents.supported.contains(result.preview.backend),
                                      result.preview.features.contains("chat") else { throw APIError.incompatible }
                                preview = result.preview
                            }
                        }
                    }
                    .buttonStyle(ActionStyle(palette: palette, variant: .primary))
                    .disabled(code.trimmingCharacters(in: .whitespacesAndNewlines).isEmpty || workspace.busy)
                }
            }
        }
        .buttonStyle(ActionStyle(palette: palette))
        .confirmationDialog(title, isPresented: $confirming, titleVisibility: .visible) {
            if let preview { Button("Approve \(preview.code)") { decide(preview, allow: true) } }
        } message: {
            Text(target.map { "Replace only \($0.label) after the new connection succeeds." } ?? "Add a separate agent. Existing connections will not change.")
        }
    }

    private func backendSummary(_ backend: AgentBackend) -> String {
        switch backend {
        case .hermes: "Native Hermes Gateway adapter with approvals, files, commands, and Hosted Knowledge."
        case .openClaw: "Native OpenClaw channel with isolated configuration and history."
        case .acp: "Connector CLI bridging a configured local ACP agent over stdio."
        case .openAICompatible: "Connector CLI talking directly to an OpenAI Compatible Chat Completions API."
        }
    }

    private func decide(_ value: AgentPreview, allow: Bool) {
        let submittedProfile = target == nil && allow ? profile.trimmed : nil
        Task {
            await workspace.use { api in
                if allow {
                    workspace.agents.pairCode = value.code
                    workspace.agents.pairTarget = target?.id
                    workspace.agents.pairProgress = .waiting
                }
                try await api.agentPerform(.pairDecide(value, allow: allow, target: target, profile: submittedProfile))
                if allow {
                    approvedCode = value.code
                } else {
                    if workspace.agents.pairCode == value.code {
                        workspace.agents.pairCode = nil
                        workspace.agents.pairTarget = nil
                        workspace.agents.pairProgress = nil
                    }
                    done()
                }
                try await workspace.refreshWorkspace(api)
            }
        }
    }
}
