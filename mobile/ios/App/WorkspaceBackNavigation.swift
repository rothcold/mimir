import SwiftUI
import UIKit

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

struct WorkspacePaneHost<Pane: View>: UIViewControllerRepresentable {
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
