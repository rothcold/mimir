import SwiftUI
import UniformTypeIdentifiers

struct MessageComposer: View {
    let workspace: Workspace
    let palette: Palette
    let scope: Workspace.DraftScope
    var isCurrent = true
    var focusChanged: (Bool) -> Void = { _ in }
    var presentationChanged: (Bool) -> Void = { _ in }
    @Environment(\.scenePhase) private var scenePhase
    @State private var picker = false
    @State private var commands = false
    @State private var agentPrompt: Workspace.AgentPrompt?
    @State private var unlock = false
    @State private var editorContentHeight: CGFloat = 0
    @FocusState private var focused: Bool
    @ScaledMetric(relativeTo: .body) private var lineHeight: CGFloat = 22

    private var startsThread: Bool { if case .category = scope { true } else { false } }
    private var sendTitle: LocalizedStringKey { startsThread ? "Start thread" : "Send reply" }
    private var draft: Workspace.Draft { workspace.draft(scope) }
    private var pending: Bool { workspace.awaitingReceipt(scope) }
    private var editable: Bool { !pending && !workspace.busy }
    private var canSend: Bool { !workspace.busy && draft.hasContent }

    var body: some View {
        VStack(spacing: MeridianSize.space2) {
            if workspace.multiAgent {
                AgentCandidateOverlay(workspace: workspace, palette: palette, scope: scope, prompt: $agentPrompt)
            }
            VStack(spacing: 0) {
                if pending {
                    InstrumentLabel(text: "Draft recovery", palette: palette, foreground: palette.warning)
                        .frame(maxWidth: .infinity, alignment: .leading)
                        .padding(.horizontal, 8)
                        .padding(.top, 6)
                }
                if workspace.multiAgent {
                    AgentAddressBar(workspace: workspace, palette: palette, scope: scope, prompt: $agentPrompt)
                }
                editor
                if pending {
                    HStack {
                        Text("No send receipt. Retry the same message or unlock after checking whether it was queued.")
                            .font(.footnote).foregroundStyle(palette.mutedForeground)
                            .frame(maxWidth: .infinity, alignment: .leading)
                        if scenePhase == .active && !draft.attachments.isEmpty { attachmentMenu }
                    }
                    .padding(.horizontal, 8)
                    retryControls
                } else {
                    controls
                }
            }
            .padding(6)
            .background(pending ? palette.warningSurface : palette.field, in: RoundedRectangle(cornerRadius: MeridianSize.radiusPanel))
            .overlay {
                RoundedRectangle(cornerRadius: MeridianSize.radiusPanel)
                    .strokeBorder(focused ? palette.accentForeground : palette.input, lineWidth: focused ? 2 : 1)
                    .allowsHitTesting(false)
            }
            .overlay(alignment: .topLeading) {
                (pending ? palette.warning : palette.accentForeground).frame(width: 40, height: 2)
                    .padding(.leading, 12).allowsHitTesting(false)
            }
        }
        .onChange(of: isCurrent) { if !isCurrent { focused = false } }
        .onChange(of: focused) { _, editing in focusChanged(editing) }
        .confirmationDialog("Unlock the draft?", isPresented: $unlock, titleVisibility: .visible) {
            Button("Unlock draft", role: .destructive) { workspace.discardPending(scope) }
        } message: {
            Text("A previous attempt may already be queued. A new send can create a duplicate.")
        }
        .fileImporter(isPresented: $picker, allowedContentTypes: [.item], allowsMultipleSelection: true) { result in
            switch result {
            case .success(let urls): Task { await workspace.attach(urls, scope: scope) }
            case .failure(let error): workspace.report(error)
            }
        }
        .sheet(isPresented: $commands) { commandDirectory }
        .onChange(of: picker || commands || unlock) { _, presented in presentationChanged(presented) }
        .onDisappear {
            focusChanged(false)
            presentationChanged(false)
        }
        .padding(.horizontal, MeridianSize.space4)
        .padding(.top, MeridianSize.space1)
        .padding(.bottom, 6)
    }

    private var editor: some View {
        TextEditor(text: Binding(get: { draft.text }, set: { workspace.setText($0, scope: scope) }))
            .font(.body)
            .scrollContentBackground(.hidden)
            .padding(.horizontal, 4)
            .frame(height: max(44, min(editorContentHeight + 16, max(100, lineHeight + 16))))
            .background(alignment: .topLeading) {
                Text(verbatim: draft.text + "\u{200B}").font(.body)
                    .fixedSize(horizontal: false, vertical: true)
                    .padding(.horizontal, 9)
                    .hidden()
                    .accessibilityHidden(true)
                    .onGeometryChange(for: CGFloat.self, of: { $0.size.height }) { editorContentHeight = $0 }
            }
            .overlay(alignment: .topLeading) {
                if draft.text.isEmpty {
                    Text(startsThread ? "Write the first message…" : "Write a reply…").foregroundStyle(palette.mutedForeground)
                        .padding(.leading, 9).padding(.top, 8)
                        .allowsHitTesting(false).accessibilityHidden(true)
                }
            }
            .focused($focused)
            .accessibilityLabel(startsThread ? "First message" : "Reply")
            .accessibilityIdentifier("messageEditor")
            .disabled(!editable)
    }

    private var controls: some View {
        ViewThatFits(in: .horizontal) {
            HStack(spacing: 0) {
                composerTools
                Spacer(minLength: 4)
                keyboardDismiss
                sendButton(singleLine: true)
            }
            VStack(alignment: .trailing, spacing: 4) {
                HStack(spacing: 0) {
                    composerTools
                    Spacer(minLength: 0)
                    keyboardDismiss
                }
                sendButton(singleLine: false)
            }
        }
    }

    private var composerTools: some View {
        HStack(spacing: 0) {
            Button { focused = false; picker = true } label: { MeridianIcon(systemName: "paperclip") }
                .accessibilityLabel("Attach files")
                .disabled(!editable || draft.attachments.count >= 8)
            Button {
                if workspace.multiAgent { agentPrompt = agentPrompt == .commands ? nil : .commands }
                else { focused = false; commands = true }
            } label: { MeridianIcon(systemName: "command") }
                .accessibilityLabel("Slash commands")
                .disabled(!editable)
            if scenePhase == .active && !draft.attachments.isEmpty { attachmentMenu }
        }
        .foregroundStyle(palette.accentForeground)
    }

    @ViewBuilder private var keyboardDismiss: some View {
        if focused {
            Button { focused = false } label: { MeridianIcon(systemName: "keyboard.chevron.compact.down") }
                .foregroundStyle(palette.accentForeground)
                .accessibilityLabel("Dismiss keyboard")
        }
    }

    private func sendButton(singleLine: Bool) -> some View {
        Button(action: send) {
            Text(sendTitle).fixedSize(horizontal: singleLine, vertical: true)
        }
        .buttonStyle(ActionStyle(palette: palette, variant: .primary, compact: true, fillsWidth: false))
        .disabled(!canSend)
    }

    private var retryControls: some View {
        ViewThatFits(in: .horizontal) {
            HStack { unlockButton; retryButton }
            VStack { unlockButton; retryButton }
        }
    }

    private var unlockButton: some View {
        Button("Unlock draft") { unlock = true }
            .buttonStyle(ActionStyle(palette: palette))
            .disabled(workspace.busy)
    }

    private var retryButton: some View {
        Button("Retry same send", action: send)
            .buttonStyle(ActionStyle(palette: palette, variant: .primary))
            .disabled(!canSend)
    }

    private var attachmentMenu: some View {
        Menu {
            ForEach(draft.attachments) { file in
                if pending {
                    Text(file.filename)
                } else {
                    Button("Remove \(file.filename)", systemImage: "xmark.circle", role: .destructive) {
                        workspace.removeAttachment(file.id, scope: scope)
                    }
                }
            }
        } label: {
            Label("\(draft.attachments.count)", systemImage: "doc.on.doc")
                .font(.callout)
                .padding(.horizontal, 4)
                .frame(minWidth: 44, minHeight: 44)
                .contentShape(Rectangle())
        }
        .accessibilityLabel("Attached files: \(draft.attachments.count)")
        .accessibilityIdentifier("draftAttachments")
        .disabled(workspace.busy)
    }

    private var commandDirectory: some View {
        WorkspaceSheet(title: "Commands", section: "Draft / Suggestions", palette: palette, done: { commands = false }) {
            if let catalog = workspace.catalog {
                let commands = ordinaryCommands(catalog.commands)
                let skills = ordinaryCommands(catalog.skills)
                if commands.isEmpty && skills.isEmpty { Text("No commands in this catalog.") }
                commandSection("Commands", kind: "Command", items: commands)
                commandSection("Skills", kind: "Skill", items: skills, startingAt: commands.count)
            } else if workspace.busy {
                ProgressView("Loading commands…")
            } else {
                Text("No live slash directory. You can still type a command.")
            }
            Text("Selecting a command replaces the draft text without sending it.")
                .font(.footnote).foregroundStyle(palette.mutedForeground)
        }
        .buttonStyle(SheetRowStyle(palette: palette))
        .presentationDetents([.medium, .large])
        .task { await workspace.fetchCatalog() }
    }

    private func ordinaryCommands(_ items: [String]) -> [String] {
        items.filter { !["approve", "deny"].contains($0.lowercased()) }
    }

    @ViewBuilder private func commandSection(_ title: String, kind: String, items: [String], startingAt: Int = 0) -> some View {
        if !items.isEmpty {
            InstrumentLabel(text: title, palette: palette).accessibilityAddTraits(.isHeader)
            ForEach(Array(items.enumerated()), id: \.element) { index, item in
                Button {
                    workspace.setText("/\(item) ", scope: scope)
                    commands = false
                } label: {
                    MeridianListRow(index: startingAt + index, title: "/\(item)", detail: kind, palette: palette, command: true)
                }
                .accessibilityLabel("/\(item)")
                .accessibilityValue(kind)
                .disabled(!editable)
            }
        }
    }

    private func send() {
        if workspace.multiAgent {
            if let prompt = workspace.routingPrompt(scope) { agentPrompt = prompt; return }
            if !workspace.canSendAgentDraft(scope) { return }
        }
        agentPrompt = nil
        focused = false
        Task { await workspace.send(scope) }
    }
}
