import SwiftUI
import UIKit

/// Connects Hermes with a one-time code. Mirrors the Web Connect Hermes dialog.
struct HermesConnectSheet: View {
    let workspace: Workspace
    let palette: Palette
    let close: () -> Void
    @State private var pairing: HermesPairing?
    @State private var managing = false

    private var title: String { pairing?.heading ?? (managing ? "Agent connection" : "Connect Hermes") }

    var body: some View {
        WorkspaceSheet(title: title, section: "Settings / Connect agent", palette: palette, done: close) {
            if let pairing {
                HermesPairingReview(pairing: pairing, palette: palette,
                                    manage: { self.pairing = nil; managing = true },
                                    newCode: { self.pairing = nil; managing = false },
                                    firstTask: {
                                        close()
                                        Task { await workspace.navigate(.category("general")) }
                                    })
            } else if managing {
                HermesConnectionManagement(workspace: workspace, palette: palette) { code in
                    pairing = HermesPairing(workspace: workspace, code: code)
                    managing = false
                }
            } else {
                HermesConnectSteps(workspace: workspace, palette: palette) { code in
                    pairing = HermesPairing(workspace: workspace, code: code)
                }
            }
        }
        .onChange(of: title) { _, heading in AccessibilityNotification.Announcement(heading).post() }
    }
}

private struct HermesConnectSteps: View {
    let workspace: Workspace
    let palette: Palette
    let begin: (String) -> Void
    @State private var code = ""
    @State private var notice: String?
    @State private var copied = false
    @FocusState private var codeFocused: Bool
    private let command = "/mimir-connect"

    var body: some View {
        VStack(alignment: .leading, spacing: MeridianSize.space3) {
            step("1. Install Hermes Plugin")
            Text("Install the Hermes plugin package for this environment.").font(.callout)
            if let reference = workspace.agentSetupReference {
                Link("Setup reference for your agent", destination: reference).font(.callout.weight(.semibold))
                    .foregroundStyle(palette.accentForeground)
            }
            step("2. Send this to your Hermes")
            Text(verbatim: command).font(.callout.monospaced()).foregroundStyle(palette.codeForeground)
                .padding(MeridianSize.space3).frame(maxWidth: .infinity, alignment: .leading)
                .background(palette.code, in: RoundedRectangle(cornerRadius: MeridianSize.radiusControl))
                .textSelection(.enabled)
                .accessibilityIdentifier("hermesConnectCommand")
            Button(copied ? "Command copied" : "Copy command") {
                UIPasteboard.general.string = command
                copied = true
            }
            .buttonStyle(ActionStyle(palette: palette, variant: .ghost))
            step("3. Hermes connection code")
            PairingCodeField(code: $code, focused: $codeFocused, invalid: notice != nil, palette: palette, submit: submit)
                .onChange(of: code) { notice = nil }
            if let notice {
                Text(notice).font(.callout).foregroundStyle(palette.destructive).accessibilityIdentifier("pairingCodeError")
            }
            Button("Connect", action: submit).buttonStyle(ActionStyle(palette: palette, variant: .primary))
        }
    }

    private func step(_ text: String) -> some View {
        Text(text).font(.headline).foregroundStyle(palette.foreground).accessibilityAddTraits(.isHeader)
    }

    private func submit() {
        let compact = PairingCode.normalize(code)
        guard PairingCode.isValid(compact) else {
            notice = "Enter the 8-character code shown by Hermes."
            return
        }
        code = ""
        notice = nil
        begin(compact)
    }
}

private struct HermesConnectionManagement: View {
    let workspace: Workspace
    let palette: Palette
    let begin: (String) -> Void
    @State private var code = ""
    @State private var notice: String?
    @FocusState private var codeFocused: Bool

    var body: some View {
        AgentConnectionPanel(workspace: workspace, palette: palette, showEmpty: true) { _, busy in
            VStack(alignment: .leading, spacing: MeridianSize.space3) {
                PairingCodeField(code: $code, focused: $codeFocused, invalid: false, palette: palette, submit: submit)
                Text("Enter the one-time code displayed by the verified Hermes plugin. Check the workspace and agent before approving.")
                    .font(.callout).foregroundStyle(palette.mutedForeground)
                Button("Continue", action: submit).buttonStyle(ActionStyle(palette: palette)).disabled(busy)
                if let notice { Text(notice).font(.callout).foregroundStyle(palette.destructive) }
            }
        }
    }

    private func submit() {
        let compact = PairingCode.normalize(code)
        guard PairingCode.isValid(compact) else {
            notice = "Enter the 8-character code shown by Hermes."
            return
        }
        code = ""
        notice = nil
        begin(compact)
    }
}

private struct PairingCodeField: View {
    @Binding var code: String
    var focused: FocusState<Bool>.Binding
    let invalid: Bool
    let palette: Palette
    let submit: () -> Void

    var body: some View {
        TextField("Hermes connection code", text: $code,
                  prompt: Text(verbatim: "XXXX-XXXX").foregroundStyle(palette.mutedForeground))
            .font(.body.monospaced())
            .textInputAutocapitalization(.characters)
            .autocorrectionDisabled()
            .textContentType(.oneTimeCode)
            .submitLabel(.go)
            .focused(focused)
            .onSubmit(submit)
            .modifier(InputStyle(palette: palette, focused: focused.wrappedValue))
            .accessibilityLabel("Hermes connection code")
            .accessibilityValue(invalid ? "Invalid" : "")
            .accessibilityIdentifier("hermesConnectionCode")
    }
}

private struct HermesPairingReview: View {
    let pairing: HermesPairing
    let palette: Palette
    let manage: () -> Void
    let newCode: () -> Void
    let firstTask: () -> Void

    var body: some View {
        let status = pairing.status
        let connecting = status == .connecting
        VStack(alignment: .leading, spacing: MeridianSize.space3) {
            if pairing.phase == .loading || pairing.phase == .checking {
                Text("Checking pairing request…").font(.callout).foregroundStyle(palette.mutedForeground)
            }
            if pairing.phase == .unavailable {
                Text(pairing.notice ?? "This workspace cannot open this request. For a new code, send /mimir-connect in Hermes, then choose Enter another code in the intended workspace. If Hermes is already connected, disconnect it in the original workspace first.")
                    .font(.callout)
                Button(pairing.submitted ? "Check pairing result" : "Review pairing request") { pairing.retry() }
                    .buttonStyle(ActionStyle(palette: palette, variant: .ghost))
            }
            if let preview = pairing.preview { review(preview) }
            if status == .waiting {
                if !pairing.approvalAcknowledged {
                    Text("Checking whether Hermes can connect. Nothing was retried.").font(.callout)
                }
                Button("Cancel pairing") { Task { await pairing.act(.cancel) } }
                    .buttonStyle(ActionStyle(palette: palette, variant: .ghost))
                    .disabled(pairing.busy)
            }
            if connecting {
                Text("Hermes is authorized for this workspace but has not confirmed it is ready to receive tasks.").font(.callout)
                if let notice = pairing.notice { Text(notice).font(.callout).foregroundStyle(palette.mutedForeground) }
            }
            if status == .connected {
                Button("Send your first task", action: firstTask).buttonStyle(ActionStyle(palette: palette, variant: .primary))
            }
            if let status, status != .connected, !pairing.polling {
                Text("If you still want to connect, enter a newly displayed one-time code.").font(.callout)
            }
            if status != .waiting && !pairing.busy {
                let managed = connecting || status == .connected
                Button(managed ? "Manage agent connection" : "Enter another code", action: managed ? manage : newCode)
                    .buttonStyle(ActionStyle(palette: palette, variant: .ghost))
            }
        }
        .task(id: ObjectIdentifier(pairing)) { await pairing.run() }
    }

    private func review(_ preview: AgentPairPreview) -> some View {
        VStack(alignment: .leading, spacing: MeridianSize.space3) {
            Text("Connect \(Text(verbatim: "Hermes · \(preview.instanceName)").bold()) to the signed-in workspace \(Text(verbatim: preview.workspace).bold())?")
            Text("The agent supplies its own name. Make sure the pairing code \(Text(verbatim: pairing.code).bold().monospaced()) matches the code shown by your agent.")
            Text("Hermes can receive tasks and attached files, and send back progress, replies and files.")
            if preview.replacing {
                MeridianAlert(text: "The current agent keeps working until the new agent connects. Only then will it be replaced.",
                              tone: .warning, palette: palette)
            }
            if pairing.needsLibraryChoice {
                PairLibraryChoice(pairing: pairing, agentName: "Hermes · \(preview.instanceName)", palette: palette)
            }
            Button(allowTitle(preview)) { Task { await pairing.act(.allow) } }
                .buttonStyle(ActionStyle(palette: palette, variant: .primary))
                .disabled(!pairing.canAllow)
            Button("Cancel") { Task { await pairing.act(.deny) } }
                .buttonStyle(ActionStyle(palette: palette, variant: .ghost))
        }
        .font(.callout)
        .disabled(pairing.busy)
    }

    private func allowTitle(_ preview: AgentPairPreview) -> String {
        if case .existing(_, true)? = pairing.libraryChoice { return "Replace binding and connect" }
        return preview.replacing ? "Replace and connect" : "Allow connection"
    }
}
