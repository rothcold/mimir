import SwiftUI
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
