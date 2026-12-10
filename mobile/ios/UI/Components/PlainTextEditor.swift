import SwiftUI
import UIKit

/// A text editor that keeps the typed bytes: no smart quotes or dashes, autocorrection or
/// capitalization, so Markdown and keys are not rewritten.
struct PlainTextEditor: UIViewRepresentable {
    @Binding var text: String
    let palette: Palette
    var font: UIFont = .monospacedSystemFont(ofSize: UIFont.preferredFont(forTextStyle: .callout).pointSize, weight: .regular)
    var accessibilityLabel: String
    var accessibilityIdentifier: String?
    /// The cursor or selection in UTF-16 units, kept in sync both ways when given.
    var selection: Binding<NSRange>?

    func makeUIView(context: Context) -> UITextView {
        let view = UITextView()
        view.delegate = context.coordinator
        view.backgroundColor = .clear
        view.adjustsFontForContentSizeCategory = true
        view.autocorrectionType = .no
        view.autocapitalizationType = .none
        view.spellCheckingType = .no
        view.smartQuotesType = .no
        view.smartDashesType = .no
        view.smartInsertDeleteType = .no
        view.textContainerInset = .zero
        view.textContainer.lineFragmentPadding = 0
        return view
    }

    func updateUIView(_ view: UITextView, context: Context) {
        context.coordinator.text = $text
        context.coordinator.selection = selection
        context.coordinator.updating = true
        defer { context.coordinator.updating = false }
        if view.text != text { view.text = text }
        if let range = selection?.wrappedValue, range != view.selectedRange, NSMaxRange(range) <= (view.text as NSString).length {
            view.selectedRange = range
        }
        view.font = UIFontMetrics(forTextStyle: .callout).scaledFont(for: font)
        view.textColor = UIColor(palette.foreground)
        view.tintColor = UIColor(palette.accentForeground)
        view.accessibilityLabel = accessibilityLabel
        view.accessibilityIdentifier = accessibilityIdentifier
    }

    /// Fill the offered frame so a tap anywhere in an empty field focuses it.
    func sizeThatFits(_ proposal: ProposedViewSize, uiView: UITextView, context: Context) -> CGSize? {
        guard let width = proposal.width, let height = proposal.height else { return nil }
        return CGSize(width: width, height: height)
    }

    func makeCoordinator() -> Coordinator { Coordinator(text: $text) }

    @MainActor final class Coordinator: NSObject, UITextViewDelegate {
        var text: Binding<String>
        var selection: Binding<NSRange>?
        /// Set while SwiftUI pushes state into the view, so that push is not echoed back.
        var updating = false
        init(text: Binding<String>) { self.text = text }
        func textViewDidChange(_ view: UITextView) { text.wrappedValue = view.text }
        func textViewDidChangeSelection(_ view: UITextView) {
            guard !updating, let selection, selection.wrappedValue != view.selectedRange else { return }
            selection.wrappedValue = view.selectedRange
        }
    }
}
