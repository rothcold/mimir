import SwiftUI

struct WorkspaceView: View {
    let workspace: Workspace
    @Environment(\.colorScheme) private var colorScheme
    @Environment(\.scenePhase) private var scenePhase
    @Environment(\.accessibilityReduceMotion) private var reduceMotion
    @State private var access = ServerAccessForm()
    @State private var categoryReturns: [String: CategoryViewPosition] = [:]
    @State private var backDrag: (panel: Workspace.Panel, distance: CGFloat)?
    @State private var settlingBack = false
    @State private var departure: Departure?
    @State private var settledPanel: Workspace.Panel?
    private struct Departure: Equatable {
        let panel: Workspace.Panel
        let id = UUID()
    }
    private var palette: Palette { Palette(dark: colorScheme == .dark) }
    private static let paneDuration = 0.24
    private var paneMotion: Animation { .easeOut(duration: Self.paneDuration) }
    private var slidesPanes: Bool { !reduceMotion && scenePhase == .active && workspace.file == nil }
    private var previewPanel: Workspace.Panel? {
        // Settings may contain a one-time grant and is never a motion underlay.
        guard let parent = workspace.parentPanel, parent != .settings else { return nil }
        return parent
    }

    var body: some View {
        VStack(spacing: 0) {
            topBar.disabled(departure != nil || backDrag != nil)
            if workspace.screen == .workspace {
                if workspace.showOfflineNotice {
                    HStack {
                        Text("Offline. Reconnecting automatically…").font(.callout)
                        Spacer()
                        Button("Dismiss") { workspace.showOfflineNotice = false }
                            .frame(minHeight: MeridianSize.touch)
                    }
                    .padding(.horizontal, MeridianSize.space4)
                    .background(palette.card)
                }
                workspacePanes
            } else {
                scrollingPane {
                    ServerAccessView(workspace: workspace, palette: palette, form: $access) { feedback }
                }
            }
        }
        .onChange(of: workspace.screen) { _, screen in
            resetBackMotion()
            access.creatingAccount = false
            if screen == .connect || screen == .signIn { categoryReturns = [:] }
        }
        .onChange(of: workspace.panel) { resetBackMotion() }
        .onChange(of: slidesPanes) { if !slidesPanes { resetBackMotion() } }
        .task(id: workspace.panel) {
            let current = workspace.panel
            if let parent = previewPanel, settledPanel == parent, slidesPanes {
                do { try await Task.sleep(for: .seconds(Self.paneDuration)) } catch { return }
            }
            settledPanel = current
        }
        .foregroundStyle(palette.body)
        .background(palette.background.ignoresSafeArea())
        .modifier(WorkspacePrivacyCover(palette: palette, protects: workspace.screen == .workspace))
        .tint(palette.accentForeground)
        .task {
            access.address = workspace.lastAddress
            access.pin = workspace.lastPin
            await workspace.restoreSelection()
        }
        .task(id: scenePhase) {
            guard scenePhase == .active else {
                if scenePhase == .background {
                    access.clearSignIn()
                    workspace.suspendForBackground()
                }
                else { workspace.suspendReadReceipts() }
                return
            }
            await workspace.refreshForeground()
            while !Task.isCancelled {
                do { try await Task.sleep(for: .milliseconds(500)) } catch { break }
                await workspace.tick()
            }
        }
        .sheet(item: Binding(get: { workspace.file }, set: { if $0 == nil { workspace.dismissFile() } })) { file in
            FilePreview(file: file, palette: palette, authorizeExport: { await workspace.authorizeFileExport(file) })
        }
    }

    private var topBar: some View {
        HStack(spacing: 8) {
            MeridianMark()
            if workspace.screen == .workspace {
                Button { Task { await workspace.navigate(.directory) } } label: {
                    Text("Mimir").font(.headline).foregroundStyle(palette.foreground)
                        .lineLimit(2).minimumScaleFactor(0.75)
                        .frame(minHeight: 44)
                        .contentShape(Rectangle())
                }
                .accessibilityLabel("Workspace directory")
                .accessibilityIdentifier("workspaceHome")
                .disabled(workspace.busy)
                Spacer(minLength: 0)
                if workspace.busy && !workspace.transferring { ProgressView().accessibilityLabel("Working") }
                topButton("Inbox", icon: "tray", panel: .inbox)
                topButton("Settings", icon: "gearshape", panel: .settings)
            } else {
                Text("Mimir").font(.headline).foregroundStyle(palette.foreground)
                    .accessibilityAddTraits(.isHeader)
                Spacer(minLength: 0)
            }
        }
        .padding(.horizontal, 16)
        .frame(minHeight: 52)
        .background(alignment: .top) { palette.masthead.ignoresSafeArea(edges: .top) }
        .overlay(alignment: .bottom) { palette.border.frame(height: 1) }
    }

    private func topButton(_ label: String, icon: String, panel: Workspace.Panel) -> some View {
        Button { Task { await workspace.navigate(panel) } } label: {
            MeridianIcon(systemName: icon, font: .title3)
        }
        .foregroundStyle(workspace.panel == panel ? palette.accentForeground : palette.foreground)
        .background(workspace.panel == panel ? palette.accent : Color.clear,
                    in: RoundedRectangle(cornerRadius: MeridianSize.radiusControl))
        .accessibilityLabel(label)
        .accessibilityAddTraits(workspace.panel == panel ? .isSelected : [])
        .disabled(workspace.busy)
    }

    @ViewBuilder private var feedback: some View {
        if workspace.transferring {
            ProgressView("Transferring over Noise…")
            Button("Cancel transfer", role: .destructive) { Task { await workspace.cancelTransfer() } }
                .buttonStyle(ActionStyle(palette: palette))
        } else if workspace.busy && workspace.screen != .workspace {
            ProgressView("Working…").foregroundStyle(palette.mutedForeground)
        }
        if let message = workspace.message {
            MeridianAlert(text: message, tone: workspace.screen == .reconnect ? .warning : .error, palette: palette)
                .accessibilityIdentifier("workspaceMessage")
        }
    }

}

private extension WorkspaceView {
    private var workspacePanes: some View {
        GeometryReader { geometry in
            let current = workspace.panel
            let width = geometry.size.width
            let revealsParent = slidesPanes && (settledPanel != current || backDrag != nil || settlingBack || departure != nil)
            let underlay = revealsParent ? previewPanel : nil
            ZStack(alignment: .top) {
                ForEach(underlay.map { [$0, current] } ?? [current], id: \.self) { panel in
                    let isCurrent = panel == current
                    let leaving = departure?.panel == panel
                    let drag = backDrag?.panel == panel ? backDrag?.distance ?? 0 : 0
                    let interactive = isCurrent && !leaving && drag == 0 && !settlingBack
                    WorkspacePaneHost(acceptsInput: isCurrent && scenePhase == .active,
                                      accessibilityVisible: interactive && scenePhase == .active,
                                      pane: workspacePane(panel, isCurrent: isCurrent, interactive: interactive)
                                        .frame(maxWidth: .infinity, maxHeight: .infinity, alignment: .top)
                                        .environment(\.scenePhase, scenePhase)
                                        .environment(\.colorScheme, colorScheme)
                                        .foregroundStyle(palette.body)
                                        .tint(palette.accentForeground))
                        .background(palette.background)
                        .allowsHitTesting(isCurrent && !leaving)
                        .accessibilityHidden(!interactive)
                        .offset(x: slidesPanes ? (leaving ? width : min(drag, width)) : 0)
                        .zIndex(isCurrent ? 1 : 0)
                        .transition(.asymmetric(
                            insertion: slidesPanes && isCurrent && previewPanel != nil ? .offset(x: width) : .identity,
                            removal: .identity
                        ))
                }
            }
            .animation(slidesPanes && departure == nil ? paneMotion : nil, value: current)
        }
    }

    @ViewBuilder private func workspacePane(_ panel: Workspace.Panel, isCurrent: Bool, interactive: Bool) -> some View {
        switch panel {
        case .thread(let chat):
            ConversationView(workspace: workspace, palette: palette, chat: chat,
                             foreground: interactive && scenePhase == .active && workspace.file == nil,
                             back: { goBack(from: panel) }, edgeBack: { trackBack($0, from: panel) }) { feedback }
        case .category(let id):
            CategoryView(workspace: workspace, palette: palette, id: id, isCurrent: isCurrent,
                         returnPosition: categoryReturns[id], rememberPosition: { categoryReturns[id] = $0 },
                         back: { goBack(from: panel) }, edgeBack: { trackBack($0, from: panel) }) { feedback }
        case .agents:
            AgentsPane(workspace: workspace, palette: palette,
                       back: { goBack(from: panel) }, edgeBack: { trackBack($0, from: panel) }) { feedback }
        case .agent(let id):
            AgentDetailPane(workspace: workspace, palette: palette, id: id,
                            back: { goBack(from: panel) }, edgeBack: { trackBack($0, from: panel) }) { feedback }
        case .settings:
            ScrollViewReader { proxy in
                scrollingPane {
                    feedback
                    SettingsView(workspace: workspace, palette: palette,
                                 changeServer: ChangeServerButton(workspace: workspace, palette: palette, form: $access)) {
                        proxy.scrollTo($0, anchor: .top)
                    }
                }
            }
        case .knowledge:
            KnowledgeView(workspace: workspace, palette: palette) { feedback }
        case .directory, .inbox:
            scrollingPane {
                feedback
                if panel == .directory { DirectoryView(workspace: workspace, palette: palette, isCurrent: isCurrent) }
                else { InboxView(workspace: workspace, palette: palette) }
            }
        }
    }

    private func scrollingPane<Content: View>(@ViewBuilder _ content: () -> Content) -> some View {
        ScrollView {
            VStack(alignment: .leading, spacing: MeridianSize.space4, content: content)
                .padding(MeridianSize.space4)
                .frame(maxWidth: 560)
                .frame(maxWidth: .infinity)
        }
        .scrollDismissesKeyboard(.interactively)
    }

    private func trackBack(_ gesture: WorkspaceBackGesture, from panel: Workspace.Panel) {
        switch gesture {
        case .drag(let distance):
            guard workspace.panel == panel, slidesPanes, departure == nil, previewPanel != nil else { return }
            backDrag = distance > 0 ? (panel, distance) : nil
        case .cancel:
            guard backDrag?.panel == panel else { return }
            guard slidesPanes else { resetBackMotion(); return }
            settlingBack = true
            withAnimation(paneMotion) { backDrag = nil } completion: { settlingBack = false }
        case .commit:
            goBack(from: panel)
        }
    }

    private func goBack(from panel: Workspace.Panel) {
        guard scenePhase == .active, workspace.screen == .workspace, workspace.panel == panel,
              !workspace.busy, workspace.file == nil, departure == nil, let parent = workspace.parentPanel else { return }
        guard slidesPanes, previewPanel != nil else {
            Task { await workspace.navigate(parent) }
            return
        }
        let exiting = Departure(panel: panel)
        withAnimation(paneMotion) {
            departure = exiting
            backDrag = nil
        } completion: {
            Task { @MainActor in
                guard departure == exiting, scenePhase == .active, workspace.screen == .workspace,
                      workspace.panel == panel, workspace.file == nil else { return }
                await workspace.navigate(parent)
                if departure == exiting { resetBackMotion() }
            }
        }
    }

    private func resetBackMotion() {
        departure = nil
        backDrag = nil
        settlingBack = false
    }
}
