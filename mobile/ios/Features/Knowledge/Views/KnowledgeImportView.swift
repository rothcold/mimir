import SwiftUI

/// Server preview of a ZIP import. Confirm creates one commit; Cancel writes nothing.
struct KnowledgeImportView: View {
    let workspace: Workspace
    let palette: Palette
    private var knowledge: KnowledgeBase { workspace.knowledge }

    var body: some View {
        if let state = knowledge.importing {
            let summary = state.summary
            let name = knowledge.libraryName(state.library)
            WorkspaceHeading("Import preview", palette: palette, section: "Knowledge / Import")
            Text(verbatim: "\(state.filename) from Files · \(state.files + state.skipped) entries")
                .font(.callout).foregroundStyle(palette.mutedForeground)
            WorkspaceCard(palette: palette) {
                InstrumentLabel(text: "Target library", palette: palette)
                HStack(spacing: MeridianSize.space2) {
                    Text(verbatim: name).font(.headline).foregroundStyle(palette.foreground)
                    Text(verbatim: state.base.map { "main @ \(shortCommit($0))" } ?? "Empty library")
                        .font(.caption.monospaced()).foregroundStyle(palette.mutedForeground)
                }
                fact("Files to import", Int(state.files))
                fact("Skipped", Int(state.skipped))
            }
            section("Files to import", summary.added, note: nil)
            section("Collisions", summary.collisions, note: "Nothing is overwritten. These entries are not imported.")
            section("Unresolved links", summary.unresolvedLinks, note: "These files are imported; their relative links have no target in the archive.")
            section("Skipped", summary.skipped, note: "Binary files and other unsupported entries never enter Git.")
            if state.next != nil {
                Button("Show more entries") { Task { await workspace.loadMoreImportEntries() } }
                    .buttonStyle(ActionStyle(palette: palette, variant: .ghost))
                    .disabled(workspace.busy)
            }
            Text(verbatim: "Confirm creates one commit on \(name) main. Cancel writes nothing.")
                .font(.callout).foregroundStyle(palette.body)
            HStack(spacing: MeridianSize.space2) {
                Button("Cancel") { Task { await workspace.cancelImport() } }
                    .buttonStyle(ActionStyle(palette: palette))
                    .disabled(state.request != nil)
                Button(state.request == nil ? "Confirm import" : "Retry confirm") { Task { await workspace.confirmImport() } }
                    .buttonStyle(ActionStyle(palette: palette, variant: .primary))
                    .disabled(state.files == 0)
                    .accessibilityIdentifier("knowledgeConfirmImport")
            }
            .disabled(workspace.busy)
        }
    }

    private func fact(_ title: String, _ count: Int) -> some View {
        HStack {
            Text(title).font(.callout).foregroundStyle(palette.body)
            Spacer(minLength: 0)
            Text("\(count)").font(.callout.monospaced()).foregroundStyle(palette.foreground)
        }
        .accessibilityElement(children: .combine)
    }

    @ViewBuilder private func section(_ title: String, _ entries: [KnowledgeImportEntry], note: String?) -> some View {
        if !entries.isEmpty {
            WorkspaceCard(palette: palette) {
                Text(verbatim: "\(title) (\(entries.count) shown)").font(.headline).foregroundStyle(palette.foreground)
                    .accessibilityAddTraits(.isHeader)
                if let note { Text(note).font(.caption).foregroundStyle(palette.mutedForeground) }
                ForEach(entries) { entry in
                    VStack(alignment: .leading, spacing: 2) {
                        Text(verbatim: entry.path).font(.caption.monospaced()).foregroundStyle(palette.foreground)
                        if let rule = entry.rule {
                            Text(rule.label).font(.caption).foregroundStyle(palette.mutedForeground)
                        }
                    }
                    .frame(maxWidth: .infinity, alignment: .leading)
                    .accessibilityElement(children: .combine)
                }
            }
        }
    }
}
