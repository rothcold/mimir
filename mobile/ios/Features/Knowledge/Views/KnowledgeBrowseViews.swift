import SwiftUI

struct KnowledgeBrowseView: View {
    let workspace: Workspace
    let palette: Palette
    let library: String
    let path: String
    private var knowledge: KnowledgeBase { workspace.knowledge }

    var body: some View {
        let name = knowledge.libraryName(library)
        WorkspaceHeading(path.isEmpty ? name : (path.split(separator: "/").last.map(String.init) ?? path), palette: palette,
                         section: (["Knowledge", name] + path.split(separator: "/").map(String.init)).joined(separator: " / "))
        KnowledgeSearchField(workspace: workspace, palette: palette, library: library)
        if let listing = knowledge.listing, listing.library == library, listing.path == path {
            WorkspaceCard(palette: palette) {
                HStack {
                    Text(verbatim: name).font(.headline).foregroundStyle(palette.foreground)
                    Text(verbatim: listing.commit.map { "main @ \(shortCommit($0))" } ?? "Empty library")
                        .font(.caption.monospaced()).foregroundStyle(palette.mutedForeground)
                    Spacer(minLength: 0)
                    Button { workspace.newKnowledgeFile(library: library, directory: path) } label: {
                        MeridianIcon(systemName: "doc.badge.plus")
                    }
                    .accessibilityLabel("New text file here")
                }
                if listing.items.isEmpty {
                    Text(listing.commit == nil ? "This library is empty." : "This folder is empty.")
                        .font(.callout).foregroundStyle(palette.mutedForeground)
                }
                ForEach(listing.items) { entry in
                    Button {
                        Task {
                            if entry.kind == .directory { await workspace.browse(library: library, path: entry.path) }
                            else { await workspace.openKnowledgeFile(library: library, path: entry.path) }
                        }
                    } label: {
                        HStack(spacing: MeridianSize.space2) {
                            Image(systemName: entry.kind == .directory ? "folder" : "doc.text")
                                .foregroundStyle(palette.mutedForeground).accessibilityHidden(true)
                            Text(verbatim: entry.kind == .directory ? "\(entry.name)/" : entry.name)
                                .font(.callout.monospaced()).foregroundStyle(palette.foreground)
                            Spacer(minLength: 0)
                            if let size = entry.size {
                                Text(Int64(size), format: .byteCount(style: .file)).font(.caption).foregroundStyle(palette.mutedForeground)
                            }
                        }
                        .frame(minHeight: MeridianSize.touch).contentShape(Rectangle())
                    }
                    .buttonStyle(.plain)
                    .accessibilityLabel(entry.kind == .directory ? "Folder \(entry.name)" : "File \(entry.name)")
                }
                if listing.next != nil {
                    Button("Show more") { Task { await workspace.loadMoreEntries() } }
                        .buttonStyle(ActionStyle(palette: palette, variant: .ghost))
                }
            }
            .disabled(workspace.busy)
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
            }
        }
        .disabled(workspace.busy)
    }
}
