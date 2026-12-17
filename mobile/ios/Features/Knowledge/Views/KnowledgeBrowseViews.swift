import SwiftUI

struct KnowledgeBrowseView: View {
    let workspace: Workspace
    let palette: Palette
    let library: String
    private var knowledge: KnowledgeBase { workspace.knowledge }

    var body: some View {
        HStack {
            Button { Task { await workspace.openKnowledgeHome() } } label: {
                Label("All libraries", systemImage: "chevron.left")
            }
            .buttonStyle(ActionStyle(palette: palette, variant: .ghost, compact: true, fillsWidth: false))
            .disabled(workspace.busy)
            .accessibilityIdentifier("knowledgeBack")
            Spacer(minLength: 0)
            KnowledgePendingButton(workspace: workspace, palette: palette)
        }
        HStack {
            Menu {
                ForEach(knowledge.libraries) { item in
                    Button { Task { await workspace.browse(library: item.id) } } label: {
                        if item.id == library { Label(item.label, systemImage: "checkmark") }
                        else { Text(verbatim: item.label) }
                    }
                }
            } label: {
                HStack(spacing: MeridianSize.space2) {
                    Text(verbatim: knowledge.libraryName(library)).font(.title2.bold()).foregroundStyle(palette.foreground)
                    Image(systemName: "chevron.down").font(.callout.weight(.semibold))
                }
                .frame(minHeight: MeridianSize.touch)
            }
            .disabled(workspace.busy)
            .accessibilityIdentifier("knowledgeLibrary")
            Spacer()
            Button { Task { await workspace.refresh() } } label: { Image(systemName: "arrow.clockwise") }
                .buttonStyle(ActionStyle(palette: palette, variant: .ghost, compact: true, fillsWidth: false))
                .accessibilityLabel("Refresh pages")
                .disabled(workspace.offline || workspace.busy)
        }
        KnowledgeSearchField(workspace: workspace, palette: palette, library: library)
        if let current = knowledge.library(library) {
            KnowledgeLibraryActions(workspace: workspace, palette: palette, library: current)
        }
        HStack {
            Text("Pages").font(.headline).foregroundStyle(palette.foreground).accessibilityAddTraits(.isHeader)
            Spacer()
            Text(verbatim: knowledge.listing?.commit.map { "main @ \(shortCommit($0))" } ?? "Empty library")
                .font(.caption.monospaced()).foregroundStyle(palette.mutedForeground)
        }
        .padding(.top, MeridianSize.space2)
        if knowledge.folders.values.contains(where: \.partial) {
            Text("Only some pages are cached. Reconnect to load the full directory.")
                .foregroundStyle(palette.mutedForeground).font(.callout)
        }
        if knowledge.listing?.items.isEmpty == true, knowledge.listing?.partial == false {
            Text("Create a text file, import a ZIP archive, or copy the clone address to use Git.")
                .font(.callout).foregroundStyle(palette.mutedForeground)
        }
        ForEach(knowledge.visiblePages) { entry in
            row(entry).id(entry.path)
        }
    }

    private func row(_ entry: KnowledgeEntry) -> some View {
        let directory = entry.kind == .directory
        let expanded = knowledge.expanded.contains(entry.path)
        let selected = knowledge.selectedPath == entry.path
        let depth = entry.path.split(separator: "/").count - 1
        return Button {
            Task {
                if directory { await workspace.toggleKnowledgeFolder(entry.path) }
                else { await workspace.openKnowledgeFile(library: library, path: entry.path) }
            }
        } label: {
            HStack(spacing: MeridianSize.space2) {
                if directory {
                    Image(systemName: expanded ? "chevron.down" : "chevron.right")
                        .font(.caption.weight(.semibold)).frame(width: 12)
                }
                Image(systemName: directory ? (expanded ? "folder.fill" : "folder") : "doc.text")
                    .frame(width: 20).foregroundStyle(selected ? palette.accentForeground : palette.mutedForeground)
                Text(verbatim: entry.name).font(.callout.weight(directory || selected ? .semibold : .regular))
                    .multilineTextAlignment(.leading)
                Spacer(minLength: 0)
                if selected { Image(systemName: "checkmark").font(.caption.bold()) }
                else if let size = entry.size {
                    Text(Int64(size), format: .byteCount(style: .file)).font(.caption).foregroundStyle(palette.mutedForeground)
                }
            }
            .padding(.leading, CGFloat(min(depth, 5)) * 18 + (directory ? 0 : 20))
            .padding(.horizontal, MeridianSize.space2)
            .frame(minHeight: MeridianSize.touch)
            .foregroundStyle(selected ? palette.accentForeground : palette.foreground)
            .background(selected ? palette.accent : .clear, in: RoundedRectangle(cornerRadius: MeridianSize.radiusControl))
            .contentShape(Rectangle())
        }
        .buttonStyle(.plain)
        .disabled(workspace.busy)
        .accessibilityLabel(directory ? "Folder \(entry.name)" : "File \(entry.name)")
        .accessibilityValue(directory ? (expanded ? "Expanded" : "Collapsed") : entry.path)
        .accessibilityIdentifier("knowledgePage:\(entry.path)")
        .accessibilityAddTraits(selected ? .isSelected : [])
        .contextMenu {
            if directory {
                Button("New text file here", systemImage: "doc.badge.plus") {
                    workspace.newKnowledgeFile(library: library, directory: entry.path)
                }
            }
        }
    }
}

struct KnowledgeSearchView: View {
    let workspace: Workspace
    let palette: Palette
    private var knowledge: KnowledgeBase { workspace.knowledge }

    var body: some View {
        WorkspaceHeading("Search", palette: palette, section: "Workspace / Knowledge / Search")
        KnowledgeSearchField(workspace: workspace, palette: palette, library: knowledge.searchLibrary)
        if let error = knowledge.searchError {
            MeridianAlert(text: error, tone: .error, palette: palette).accessibilityIdentifier("knowledgeSearchError")
        }
        if let query = knowledge.searched { results(query) }
    }

    @ViewBuilder private func results(_ query: String) -> some View {
        let scope = knowledge.searchLibrary.map { knowledge.libraryName($0) } ?? "All libraries"
        InstrumentLabel(text: "\(knowledge.hits.count)\(knowledge.hitsNext == nil ? "" : "+") results · \(scope)", palette: palette)
        if knowledge.hits.isEmpty {
            Text("No file name, path or text matches “\(query)” in the published version.")
                .font(.callout).foregroundStyle(palette.mutedForeground)
        }
        WorkspaceCard(palette: palette) {
            ForEach(knowledge.hits) { hit in
                Button { Task { await workspace.openKnowledgeFile(library: hit.library, path: hit.path) } } label: {
                    VStack(alignment: .leading, spacing: MeridianSize.space1) {
                        Text(verbatim: hit.path).font(.callout.monospaced().weight(.semibold)).foregroundStyle(palette.foreground)
                        HStack(spacing: MeridianSize.space2) {
                            MeridianBadge(text: knowledge.libraryName(hit.library), emphasized: false, palette: palette)
                            Text(verbatim: "\(hit.line.map { "L\($0)" } ?? "Name match") · \(shortCommit(hit.commit))")
                                .font(.caption.monospaced()).foregroundStyle(palette.mutedForeground)
                        }
                        if let snippet = hit.snippet {
                            Text(verbatim: snippet).font(.caption).foregroundStyle(palette.body).lineLimit(3)
                        }
                    }
                    .frame(maxWidth: .infinity, minHeight: MeridianSize.touch, alignment: .leading)
                    .contentShape(Rectangle())
                }
                .buttonStyle(.plain)
            }
            if knowledge.hitsNext != nil {
                Button("Show more results") { Task { await workspace.loadMoreHits() } }
                    .buttonStyle(ActionStyle(palette: palette, variant: .ghost))
                    .disabled(workspace.offline)
            }
        }
        .disabled(workspace.busy)
    }
}
