import SwiftUI
import UIKit

/// Unified diff hunks, as returned by `knowledge_diff` or computed for a local preview.
struct KnowledgeDiffView: View {
    let hunks: [KnowledgeHunk]
    let palette: Palette

    var body: some View {
        VStack(alignment: .leading, spacing: 0) {
            if hunks.isEmpty {
                Text("No text changes.").font(.callout).foregroundStyle(palette.mutedForeground)
                    .padding(MeridianSize.space3)
            }
            ForEach(Array(hunks.enumerated()), id: \.offset) { index, hunk in
                if index > 0 { palette.border.frame(height: 1) }
                Text(verbatim: "@@ −\(hunk.base.start),\(hunk.base.count) +\(hunk.head.start),\(hunk.head.count) @@")
                    .font(.caption.monospaced()).foregroundStyle(palette.mutedForeground)
                    .padding(.horizontal, MeridianSize.space3).padding(.vertical, MeridianSize.space1)
                ForEach(Array(hunk.lines.enumerated()), id: \.offset) { _, line in
                    Text(verbatim: "\(line.kind.marker) \(line.text)")
                        .font(.caption.monospaced())
                        .foregroundStyle(line.kind == .context ? palette.body : line.kind == .added ? palette.success : palette.destructive)
                        .frame(maxWidth: .infinity, alignment: .leading)
                        .padding(.horizontal, MeridianSize.space3).padding(.vertical, 2)
                        .background(line.kind == .added ? palette.successSurface : line.kind == .removed ? palette.destructiveSurface : .clear)
                        .accessibilityLabel("\(line.kind.spoken) \(line.text)")
                }
            }
        }
        .textSelection(.enabled)
        .frame(maxWidth: .infinity, alignment: .leading)
        .background(palette.code, in: RoundedRectangle(cornerRadius: MeridianSize.radiusControl))
        .clipShape(RoundedRectangle(cornerRadius: MeridianSize.radiusControl))
    }
}

extension KnowledgeLineKind {
    var marker: String { self == .added ? "+" : self == .removed ? "−" : " " }
    var spoken: String { self == .added ? "Added:" : self == .removed ? "Removed:" : "" }
}

extension Array where Element == KnowledgeHunk {
    var summary: String {
        let lines = flatMap(\.lines)
        return "+\(lines.filter { $0.kind == .added }.count) −\(lines.filter { $0.kind == .removed }.count)"
    }
}

/// A one-line monospaced value with a copy button, for clone addresses and fingerprints.
struct KnowledgeCopyRow: View {
    let label: String
    let value: String
    let palette: Palette
    @State private var copied = false

    var body: some View {
        HStack(alignment: .top, spacing: MeridianSize.space2) {
            Text(verbatim: value).font(.caption.monospaced()).foregroundStyle(palette.codeForeground)
                .textSelection(.enabled)
                .frame(maxWidth: .infinity, alignment: .leading)
            Button {
                UIPasteboard.general.string = value
                copied = true
            } label: {
                MeridianIcon(systemName: copied ? "checkmark" : "doc.on.doc")
            }
            .accessibilityLabel(copied ? "\(label) copied" : "Copy \(label)")
        }
        .padding(MeridianSize.space2)
        .background(palette.code, in: RoundedRectangle(cornerRadius: MeridianSize.radiusControl))
    }
}
