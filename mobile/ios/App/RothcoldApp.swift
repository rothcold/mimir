import SwiftUI
import UIKit
#if DEBUG && targetEnvironment(simulator)
import CoreFoundation
#endif

@main
struct RothcoldApp: App {
    @State private var workspace = Workspace()
    @AppStorage("appearance") private var appearance = "System"

    var body: some Scene {
        WindowGroup {
            WorkspaceView(workspace: workspace)
                .preferredColorScheme(appearance == "Light" ? .light : appearance == "Dark" ? .dark : nil)
#if DEBUG && targetEnvironment(simulator)
                .modifier(WorkspacePrivacyTestPhase())
#endif
        }
    }
}

#if DEBUG && targetEnvironment(simulator)
// XCUITest cannot query the app's presentation while iOS suspends it.
private struct WorkspacePrivacyTestPhase: ViewModifier {
    @Environment(\.scenePhase) private var scenePhase
    @State private var inactive = false
    @State private var observer = NSObject()
    private static let toggle = Notification.Name("org.rothcold.agent.ios.test.togglePrivacy")
    private var enabled: Bool { ProcessInfo.processInfo.environment["ROTHCOLD_TEST_PRIVACY_PHASE"] == "1" }

    func body(content: Content) -> some View {
        if enabled {
            let center = CFNotificationCenterGetDarwinNotifyCenter()
            let key = Unmanaged.passUnretained(observer).toOpaque()
            content
                .environment(\.scenePhase, inactive && scenePhase == .active ? .inactive : scenePhase)
                .onAppear {
                    CFNotificationCenterAddObserver(center, key, { _, _, name, _, _ in
                        guard let name else { return }
                        NotificationCenter.default.post(name: Notification.Name(name.rawValue as String), object: nil)
                    }, Self.toggle.rawValue as CFString, nil, .deliverImmediately)
                }
                .onDisappear { CFNotificationCenterRemoveEveryObserver(center, key) }
                .onReceive(NotificationCenter.default.publisher(for: Self.toggle)) { _ in inactive.toggle() }
        } else {
            content
        }
    }
}
#endif

enum WorkspaceBackGesture {
    case drag(CGFloat), cancel, commit
}

struct WorkspaceEdgeBack: ViewModifier {
    @Environment(\.scenePhase) private var scenePhase
    @Environment(\.isEnabled) private var isEnabled
    let workspace: Workspace
    let panel: Workspace.Panel
    let blocked: Bool
    let gesture: (WorkspaceBackGesture) -> Void

    private var canGoBack: Bool {
        isEnabled && scenePhase == .active && !blocked && !workspace.busy && workspace.file == nil &&
            workspace.screen == .workspace && workspace.panel == panel
    }

    func body(content: Content) -> some View {
        content.background {
            EdgeBackAttachment(enabled: canGoBack, gesture: gesture)
            .allowsHitTesting(false)
            .accessibilityHidden(true)
        }
        .onChange(of: canGoBack) { _, enabled in
            if !enabled { gesture(.cancel) }
        }
    }
}

private struct EdgeBackAttachment: UIViewRepresentable {
    let enabled: Bool
    let gesture: (WorkspaceBackGesture) -> Void

    func makeUIView(context: Context) -> AttachmentView { AttachmentView() }

    func updateUIView(_ view: AttachmentView, context: Context) {
        view.gesture = enabled ? gesture : nil
        view.pan.isEnabled = enabled
    }

    static func dismantleUIView(_ view: AttachmentView, coordinator: ()) { view.detach() }

    final class AttachmentView: UIView, UIGestureRecognizerDelegate {
        var gesture: ((WorkspaceBackGesture) -> Void)?
        lazy var pan: UIScreenEdgePanGestureRecognizer = {
            let pan = UIScreenEdgePanGestureRecognizer(target: self, action: #selector(handle(_:)))
            pan.edges = .left
            pan.maximumNumberOfTouches = 1
            pan.cancelsTouchesInView = false
            pan.delegate = self
            return pan
        }()

        override func didMoveToWindow() {
            super.didMoveToWindow()
            detach()
            guard window != nil else { return }
            // Attach to the hosting view; the background marker never receives touches.
            var responder = next
            while let current = responder {
                if let controller = current as? UIViewController {
                    controller.view.addGestureRecognizer(pan)
                    break
                }
                responder = current.next
            }
        }

        func detach() { pan.view?.removeGestureRecognizer(pan) }

        @objc private func handle(_ pan: UIScreenEdgePanGestureRecognizer) {
            let distance = pan.translation(in: window)
            let rightward = distance.x > 1.5 * abs(distance.y)
            switch pan.state {
            case .began, .changed: gesture?(.drag(rightward ? distance.x : 0))
            case .ended: gesture?(rightward && distance.x >= 60 ? .commit : .cancel)
            case .cancelled, .failed: gesture?(.cancel)
            default: break
            }
        }

        func gestureRecognizer(_ gestureRecognizer: UIGestureRecognizer,
                               shouldRecognizeSimultaneouslyWith other: UIGestureRecognizer) -> Bool {
            // A vertical scroll beginning at the edge must still reach the scroll view.
            (other.view as? UIScrollView)?.panGestureRecognizer === other
        }
    }
}

private struct WorkspacePaneHost<Pane: View>: UIViewControllerRepresentable {
    let acceptsInput: Bool
    let accessibilityVisible: Bool
    let pane: Pane

    func makeUIViewController(context: Context) -> Controller { Controller(pane) }

    func updateUIViewController(_ controller: Controller, context: Context) {
        // Keep native controls in the live preview out of the accessibility tree.
        controller.view.accessibilityElementsHidden = !accessibilityVisible
        controller.view.accessibilityElements = accessibilityVisible ? nil : []
        controller.view.isUserInteractionEnabled = acceptsInput
        controller.host.rootView = pane
    }

    final class Controller: UIViewController {
        let host: UIHostingController<Pane>

        init(_ pane: Pane) {
            host = UIHostingController(rootView: pane)
            super.init(nibName: nil, bundle: nil)
        }

        required init?(coder: NSCoder) { return nil }

        override func viewDidLoad() {
            super.viewDidLoad()
            view.backgroundColor = .clear
            addChild(host)
            host.safeAreaRegions = []
            host.view.backgroundColor = .clear
            host.view.translatesAutoresizingMaskIntoConstraints = false
            view.addSubview(host.view)
            NSLayoutConstraint.activate([
                host.view.topAnchor.constraint(equalTo: view.topAnchor),
                host.view.bottomAnchor.constraint(equalTo: view.bottomAnchor),
                host.view.leadingAnchor.constraint(equalTo: view.leadingAnchor),
                host.view.trailingAnchor.constraint(equalTo: view.trailingAnchor),
            ])
            host.didMove(toParent: self)
        }
    }
}

private struct WorkspaceView: View {
    let workspace: Workspace
    @Environment(\.colorScheme) private var colorScheme
    @Environment(\.scenePhase) private var scenePhase
    @Environment(\.accessibilityReduceMotion) private var reduceMotion
    @State private var address = ""
    @State private var pin = ""
    @State private var owner = ""
    @State private var username = ""
    @State private var password = ""
    @State private var deviceName = "iPhone"
    @State private var creatingAccount = false
    @State private var categoryReturns: [String: CategoryViewPosition] = [:]
    @State private var backDrag: (panel: Workspace.Panel, distance: CGFloat)?
    @State private var settlingBack = false
    @State private var departure: Departure?
    @State private var settledPanel: Workspace.Panel?
    @FocusState private var focus: Field?
    private enum Field: Hashable { case address, pin, owner, username, password, label }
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
                workspacePanes
            } else {
                scrollingPane {
                    if workspace.screen != .reconnect { feedback }
                    switch workspace.screen {
                    case .connect: connectForm
                    case .signIn: signInForm
                    case .workspace: EmptyView()
                    case .reconnect: reconnectForm
                    }
                }
            }
        }
        .onChange(of: workspace.screen) { _, screen in
            resetBackMotion()
            creatingAccount = false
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
        .background(palette.canvas.ignoresSafeArea())
        .modifier(WorkspacePrivacyCover(palette: palette, protects: workspace.screen == .workspace))
        .tint(palette.accent)
        .task {
            address = workspace.lastAddress
            pin = workspace.lastPin
            await workspace.restoreSelection()
        }
        .task(id: scenePhase) {
            guard scenePhase == .active else {
                if scenePhase == .background {
                    clearSignIn()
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
                    Text("Rothcold Agent").font(.headline).foregroundStyle(palette.title)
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
                Text("Rothcold Agent").font(.headline).foregroundStyle(palette.title)
                    .accessibilityAddTraits(.isHeader)
                Spacer(minLength: 0)
            }
        }
        .padding(.horizontal, 16)
        .frame(minHeight: 52)
        .background(alignment: .top) { palette.navigation.ignoresSafeArea(edges: .top) }
        .overlay(alignment: .bottom) { palette.navigationDivider.frame(height: 1) }
    }

    private func topButton(_ label: String, icon: String, panel: Workspace.Panel) -> some View {
        Button { Task { await workspace.navigate(panel) } } label: {
            Image(systemName: icon).font(.title3).frame(minWidth: 44, minHeight: 44)
        }
        .foregroundStyle(workspace.panel == panel ? palette.accent : palette.title)
        .accessibilityLabel(label)
        .accessibilityAddTraits(workspace.panel == panel ? .isSelected : [])
        .disabled(workspace.busy)
    }

    private var connectForm: some View {
        Group {
            WorkspaceHeading("Connect to a server", palette: palette, section: "01 / Trusted server")
            OrbitalPlate(palette: palette, label: "Meridian / Endpoint", count: 3)
            if workspace.officialSelection != nil {
                Button("Open official workspace") {
                    focus = nil
                    clearSignIn()
                    Task { await workspace.connectOfficial() }
                }
                .buttonStyle(ActionStyle(palette: palette, primary: true))
            }
            Text("Use a private LAN or VPN address. Get the Noise public pin from your operator through a separate, trusted channel.")
                .foregroundStyle(palette.secondary)
            fieldLabel("Server address")
            TextField("Server address", text: $address, prompt: Text("192.168.1.10:8768").foregroundStyle(palette.secondary))
                .keyboardType(.URL)
                .textInputAutocapitalization(.never)
                .autocorrectionDisabled()
                .focused($focus, equals: .address)
                .modifier(InputStyle(palette: palette, focused: focus == .address))
                .accessibilityIdentifier("serverAddress")
            HStack {
                fieldLabel("Trusted server pin")
                Spacer(minLength: 0)
                if !pin.isEmpty {
                    Button("Clear pin") { pin = "" }
                        .font(.callout)
                        .frame(minHeight: 44)
                }
            }
            .frame(minHeight: 44)
            TextField("Trusted server pin", text: $pin, prompt: Text("64 hexadecimal characters").foregroundStyle(palette.secondary),
                      axis: .vertical)
                .font(.callout.monospaced())
                .lineLimit(2...3)
                .textInputAutocapitalization(.never)
                .autocorrectionDisabled()
                .focused($focus, equals: .pin)
                .modifier(InputStyle(palette: palette, focused: focus == .pin))
                .accessibilityIdentifier("serverPin")
            Button("Verify and connect", systemImage: "checkmark.shield") {
                focus = nil
                Task { await workspace.connect(address: address, pin: pin) }
            }
            .buttonStyle(ActionStyle(palette: palette))
            .disabled(address.isEmpty || pin.isEmpty)
        }
        .disabled(workspace.busy)
    }

    private var signInForm: some View {
        Group {
            WorkspaceHeading(creatingAccount ? "Create an account" : "Sign in", palette: palette,
                             section: workspace.isOfficialSession ? "02 / Official account" : "02 / Verified server")
            selectionLabel(verified: true)
            if !workspace.isOfficialSession { selfHostedSignIn }
            else if let expiry = workspace.onboarding.usernameDeadline { GitHubUsernameForm(workspace: workspace, palette: palette, expiresAt: expiry) }
            else if creatingAccount { HostedSignup(workspace: workspace, palette: palette) { creatingAccount = false } }
            else {
                officialSignIn
                if workspace.supports(.hostedRegistrationV1) {
                    Button("Create an account") { clearSignIn(); creatingAccount = true }.buttonStyle(ActionStyle(palette: palette))
                    if let host = Bundle.main.object(forInfoDictionaryKey: "RothcoldGitHubCallbackHost") as? String, !host.isEmpty {
                        GitHubSignIn(workspace: workspace, host: host, deviceName: deviceName, palette: palette)
                    }
                }
            }
            changeServer
        }
        .disabled(workspace.busy)
    }

    private var officialSignIn: some View {
        Group {
            fieldLabel("Username")
            TextField("Username", text: $username, prompt: Text("Username").foregroundStyle(palette.secondary))
                .textInputAutocapitalization(.never)
                .autocorrectionDisabled()
                .textContentType(.username)
                .focused($focus, equals: .username)
                .modifier(InputStyle(palette: palette, focused: focus == .username))
                .accessibilityIdentifier("accountUsername")
            fieldLabel("Password")
            SecureField("Password", text: $password, prompt: Text("Password").foregroundStyle(palette.secondary))
                .textInputAutocapitalization(.never)
                .autocorrectionDisabled()
                .focused($focus, equals: .password)
                .modifier(InputStyle(palette: palette, focused: focus == .password))
                .accessibilityIdentifier("accountPassword")
            deviceNameField
            Button("Sign in") {
                focus = nil
                let submitted = password
                password = ""
                Task { await workspace.signInPassword(username: username, password: submitted, name: deviceName) }
            }
            .buttonStyle(ActionStyle(palette: palette, primary: true))
            .disabled(username.trimmingCharacters(in: .whitespacesAndNewlines).isEmpty || password.isEmpty ||
                      deviceName.trimmingCharacters(in: .whitespacesAndNewlines).isEmpty)
        }
    }

    private var selfHostedSignIn: some View {
        Group {
            deviceNameField
            fieldLabel("Owner token")
            SecureField("Owner token", text: $owner, prompt: Text("Owner token").foregroundStyle(palette.secondary))
                .textInputAutocapitalization(.never)
                .autocorrectionDisabled()
                .focused($focus, equals: .owner)
                .modifier(InputStyle(palette: palette, focused: focus == .owner))
            Button("Sign in") {
                focus = nil
                let token = owner.trimmingCharacters(in: .whitespacesAndNewlines)
                owner = ""
                Task { await workspace.signIn(owner: token, name: deviceName) }
            }
            .buttonStyle(ActionStyle(palette: palette, primary: true))
            .disabled(owner.trimmingCharacters(in: .whitespacesAndNewlines).isEmpty || deviceName.isEmpty)
        }
    }

    private var deviceNameField: some View {
        Group {
            fieldLabel("Device name")
            TextField("Device name", text: $deviceName)
                .focused($focus, equals: .label)
                .modifier(InputStyle(palette: palette, focused: focus == .label))
        }
    }

    private var reconnectForm: some View {
        Group {
            WorkspaceHeading("Reconnect", palette: palette, section: "Device / Session")
            feedback
            selectionLabel(verified: false)
            Text("Reconnect with the same trusted pin. An interrupted send is never retried automatically.")
                .foregroundStyle(palette.secondary)
            Button("Verify and reconnect", systemImage: "checkmark.shield") { Task { await workspace.reconnect() } }
                .buttonStyle(ActionStyle(palette: palette, primary: true))
            changeServer
        }
        .disabled(workspace.busy)
    }

    private var changeServer: some View {
        Button(workspace.isOfficialSession ? "Use self-hosted server" : "Change server") {
            focus = nil
            clearSignIn()
            address = workspace.lastAddress
            pin = workspace.lastPin
            Task {
                if workspace.isOfficialSession { await workspace.useSelfHostedServer() }
                else { await workspace.changeServer() }
            }
        }
        .buttonStyle(ActionStyle(palette: palette))
    }

    private func clearSignIn() {
        username = ""
        password = ""
        owner = ""
    }

    @ViewBuilder private var feedback: some View {
        if workspace.transferring {
            ProgressView("Transferring over Noise…")
            Button("Cancel transfer", role: .destructive) { Task { await workspace.cancelTransfer() } }
                .buttonStyle(ActionStyle(palette: palette))
        } else if workspace.busy && workspace.screen != .workspace {
            ProgressView("Working…").foregroundStyle(palette.secondary)
        }
        if let message = workspace.message {
            Label(message, systemImage: "info.circle")
                .foregroundStyle(workspace.screen == .reconnect ? palette.warning : palette.error)
                .padding(12)
                .frame(maxWidth: .infinity, alignment: .leading)
                .background(workspace.screen == .reconnect ? palette.warningSurface : palette.errorSurface,
                            in: RoundedRectangle(cornerRadius: 8))
                .accessibilityIdentifier("workspaceMessage")
        }
    }

    private func fieldLabel(_ value: String) -> some View {
        Text(value).font(.headline).accessibilityHidden(true)
    }

    @ViewBuilder private func selectionLabel(verified: Bool) -> some View {
        if let selection = workspace.selection {
            Label(selection.address, systemImage: verified ? "checkmark.shield" : "network")
                .font(.callout.monospaced()).foregroundStyle(palette.secondary)
        }
        if verified { Text("Noise server identity verified.").foregroundStyle(palette.secondary) }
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
                                        .tint(palette.accent))
                        .background(palette.canvas)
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
        case .directory, .inbox, .settings:
            scrollingPane {
                feedback
                switch panel {
                case .directory: DirectoryView(workspace: workspace, palette: palette, isCurrent: isCurrent)
                case .inbox: InboxView(workspace: workspace, palette: palette)
                case .settings: SettingsView(workspace: workspace, palette: palette, changeServer: changeServer)
                default: EmptyView()
                }
            }
        }
    }

    private func scrollingPane<Content: View>(@ViewBuilder _ content: () -> Content) -> some View {
        ScrollView {
            VStack(alignment: .leading, spacing: 16, content: content)
                .padding()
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

struct WorkspaceHeading: View {
    let title: String
    let palette: Palette
    let section: String?
    init(_ title: String, palette: Palette, section: String? = nil) {
        self.title = title; self.palette = palette; self.section = section
    }
    var body: some View {
        VStack(alignment: .leading, spacing: 6) {
            if let section { InstrumentLabel(text: section, palette: palette) }
            Text(title).font(.title.bold()).foregroundStyle(palette.title)
                .accessibilityAddTraits(.isHeader).accessibilityIdentifier("workspaceHeading")
        }
    }
}
struct Palette {
    let dark: Bool
    var navigation: Color { pair(light: 0xD7F3FF, dark: 0x0C202D) }
    var directory: Color { pair(light: 0xC6EBFF, dark: 0x0D202C) }
    var navigationDivider: Color { pair(light: 0xA4CADF, dark: 0x437081) }
    var mapLabel: Color { pair(light: 0x52617A, dark: 0xBDDCE8) }
    var canvas: Color { pair(light: 0xF3FBFF, dark: 0x0B1822) }
    var thread: Color { canvas }
    var panel: Color { pair(light: 0xE3F4FF, dark: 0x112634) }
    var line: Color { pair(light: 0xBDD7E6, dark: 0x294553) }
    var active: Color { pair(light: 0xD8EFFF, dark: 0x153E50) }
    var input: Color { pair(light: 0xFCFDFF, dark: 0x173241) }
    var border: Color { pair(light: 0x758298, dark: 0x678B9E) }
    var title: Color { pair(light: 0x152238, dark: 0xDEE9F0) }
    var body: Color { pair(light: 0x283548, dark: 0xC2D3DF) }
    var secondary: Color { pair(light: 0x495971, dark: 0x94B0C1) }
    var accent: Color { pair(light: 0x005EAE, dark: 0x68DCFF) }
    var actionText: Color { pair(light: 0xF7FAFF, dark: 0x052332) }
    var action: Color { pair(light: 0x005FAF, dark: 0x66DAFF) }
    var actionPressed: Color { pair(light: 0x004784, dark: 0x55C6ED) }
    var error: Color { pair(light: 0x97394C, dark: 0xF2AAB8) }
    var errorSurface: Color { pair(light: 0xFBE7ED, dark: 0x39232D) }
    var warning: Color { pair(light: 0x775018, dark: 0xF2C378) }
    var warningSurface: Color { pair(light: 0xF6F0E4, dark: 0x342B1F) }
    var map: Color { pair(light: 0xEAF8FF, dark: 0x0A2231) }
    var grid: Color { pair(light: 0xD0E7F4, dark: 0x193847) }
    var orbit: Color { pair(light: 0xACCBDE, dark: 0x2B5060) }
    var route: Color { pair(light: 0x7589A4, dark: 0x54B8D8) }
    var waypoint: Color { pair(light: 0x0060AD, dark: 0xEFBE72) }

    private func pair(light: Int, dark: Int) -> Color {
        let rgb = self.dark ? dark : light
        return Color(red: Double((rgb >> 16) & 255) / 255,
                     green: Double((rgb >> 8) & 255) / 255,
                     blue: Double(rgb & 255) / 255)
    }
}

struct ActionStyle: ButtonStyle {
    @Environment(\.isEnabled) private var enabled
    let palette: Palette
    var primary = false
    var compact = false

    func makeBody(configuration: Configuration) -> some View {
        let active = primary && enabled
        let destructive = enabled && configuration.role == .destructive
        let foreground = active ? palette.actionText : destructive ? palette.error : enabled ? palette.body : palette.secondary
        let surface = active ? (configuration.isPressed ? palette.actionPressed : palette.action)
            : destructive ? palette.errorSurface : (primary && !enabled ? palette.panel : palette.input)
        let outline = active ? Color.clear : configuration.isPressed ? palette.accent : palette.border
        return configuration.label
            .font(compact ? .callout.weight(.semibold) : .headline)
            .padding(.horizontal, compact ? 8 : 14)
            .padding(.vertical, 10)
            .frame(minWidth: 44, minHeight: 44)
            .frame(maxWidth: .infinity)
            .foregroundStyle(foreground)
            .background(surface, in: RoundedRectangle(cornerRadius: 8))
            .overlay {
                RoundedRectangle(cornerRadius: 8).strokeBorder(outline, lineWidth: 1)
            }
            .contentShape(RoundedRectangle(cornerRadius: 8))
    }
}

struct InputStyle: ViewModifier {
    let palette: Palette
    let focused: Bool

    func body(content: Content) -> some View {
        content
            .padding(12)
            .frame(minHeight: 44)
            .background(palette.input, in: RoundedRectangle(cornerRadius: 8))
            .overlay {
                RoundedRectangle(cornerRadius: 8)
                    .strokeBorder(focused ? palette.accent : palette.border, lineWidth: focused ? 2 : 1)
                    .allowsHitTesting(false)
            }
    }
}
