import SwiftUI

@main
struct RothcoldApp: App {
    @State private var workspace = Workspace()
    @AppStorage("appearance") private var appearance = "System"

    var body: some Scene {
        WindowGroup {
            WorkspaceView(workspace: workspace)
                .preferredColorScheme(appearance == "Light" ? .light : appearance == "Dark" ? .dark : nil)
        }
    }
}

private struct WorkspaceView: View {
    let workspace: Workspace
    @Environment(\.colorScheme) private var colorScheme
    @Environment(\.scenePhase) private var scenePhase
    @State private var address = ""
    @State private var pin = ""
    @State private var owner = ""
    @State private var deviceName = "iPhone"
    @State private var categoryReturns: [String: CategoryViewPosition] = [:]
    @FocusState private var focus: Field?
    private enum Field: Hashable { case address, pin, owner, label }
    private var palette: Palette { Palette(dark: colorScheme == .dark) }

    var body: some View {
        VStack(spacing: 0) {
            topBar
            if workspace.screen == .workspace, case .thread(let chat) = workspace.panel {
                ConversationView(workspace: workspace, palette: palette, chat: chat,
                                 foreground: scenePhase == .active && workspace.file == nil) {
                    feedback
                }
                .id(chat)
            } else if workspace.screen == .workspace, case .category(let id) = workspace.panel {
                CategoryView(workspace: workspace, palette: palette, id: id,
                             returnPosition: categoryReturns[id], rememberPosition: { categoryReturns[id] = $0 }) {
                    feedback
                }
                .id(id)
            } else {
                ScrollView {
                    VStack(alignment: .leading, spacing: 16) {
                        if workspace.screen != .reconnect { feedback }
                        switch workspace.screen {
                        case .connect: connectForm
                        case .signIn: signInForm
                        case .workspace: workspacePanel
                        case .reconnect: reconnectForm
                        }
                    }
                    .padding()
                    .frame(maxWidth: 560)
                    .frame(maxWidth: .infinity)
                    .id(workspace.panel)
                }
                .scrollDismissesKeyboard(.interactively)
            }
        }
        .onChange(of: workspace.screen) { _, screen in
            if screen == .connect || screen == .signIn { categoryReturns = [:] }
        }
        .foregroundStyle(palette.body)
        .background(palette.canvas.ignoresSafeArea())
        .tint(palette.accent)
        .task {
            address = workspace.lastAddress
            pin = workspace.lastPin
            await workspace.restoreSelection()
        }
        .task(id: scenePhase) {
            guard scenePhase == .active else {
                if scenePhase == .background {
                    owner = ""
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
            WorkspaceHeading("Sign in", palette: palette, section: "02 / Verified server")
            selectionLabel(verified: true)
            fieldLabel("Device name")
            TextField("Device name", text: $deviceName)
                .focused($focus, equals: .label)
                .modifier(InputStyle(palette: palette, focused: focus == .label))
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
            changeServer
        }
        .disabled(workspace.busy)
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
        Button("Change server") {
            focus = nil
            owner = ""
            address = workspace.lastAddress
            pin = workspace.lastPin
            Task { await workspace.changeServer() }
        }
        .buttonStyle(ActionStyle(palette: palette))
    }

    @ViewBuilder private var workspacePanel: some View {
        switch workspace.panel {
        case .directory: DirectoryView(workspace: workspace, palette: palette)
        case .category, .thread: EmptyView() // These panels own their scroll viewports.
        case .inbox: InboxView(workspace: workspace, palette: palette)
        case .settings: SettingsView(workspace: workspace, palette: palette, changeServer: changeServer)
        }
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
