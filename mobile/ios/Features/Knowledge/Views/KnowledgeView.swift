import SwiftUI
import UniformTypeIdentifiers

/// The Mimir knowledge panel: libraries, browsing, editing, import and pending items.
struct KnowledgeView: View {
    let workspace: Workspace
    let palette: Palette
    private var knowledge: KnowledgeBase { workspace.knowledge }

    var body: some View {
        if knowledge.routes.count > 1 {
            Button { Task {
                if knowledge.route == .file { await workspace.openKnowledgeHome() }
                else { await workspace.knowledgeBack() }
            } } label: {
                Label(knowledge.route == .file ? "All libraries" : "Back", systemImage: "chevron.left").font(.callout.weight(.semibold))
                    .frame(minHeight: MeridianSize.touch).contentShape(Rectangle())
            }
            .foregroundStyle(palette.accentForeground)
            .disabled(workspace.busy || knowledge.editor?.awaitingReceipt == true && knowledge.route == .file)
            .accessibilityIdentifier("knowledgeBack")
        }
        if let notice = knowledge.notice {
            Text(notice).font(.callout).foregroundStyle(palette.body).accessibilityIdentifier("knowledgeNotice")
        }
        switch knowledge.route {
        case .libraries: KnowledgeLibrariesView(workspace: workspace, palette: palette)
        case .browse(let library, let path): KnowledgeBrowseView(workspace: workspace, palette: palette, library: library, path: path)
        case .search: KnowledgeSearchView(workspace: workspace, palette: palette)
        case .file: KnowledgeEditorView(workspace: workspace, palette: palette)
        case .importPreview: KnowledgeImportView(workspace: workspace, palette: palette)
        case .pending: KnowledgePendingView(workspace: workspace, palette: palette)
        case .proposal: KnowledgeProposalView(workspace: workspace, palette: palette)
        case .conflict: KnowledgeConflictView(workspace: workspace, palette: palette)
        }
    }
}

struct KnowledgeLibrariesView: View {
    let workspace: Workspace
    let palette: Palette
    @State private var choosingImport = false
    private var knowledge: KnowledgeBase { workspace.knowledge }

    var body: some View {
        let groups = knowledge.groups
        WorkspaceHeading("Knowledge", palette: palette, section: "Workspace / Knowledge")
        KnowledgeSearchField(workspace: workspace, palette: palette, library: nil)
        if let error = knowledge.importError {
            MeridianAlert(text: error, tone: .error, palette: palette).accessibilityIdentifier("knowledgeImportError")
        }
        if !knowledge.pending.isEmpty || knowledge.pendingNext != nil {
            Button { Task { await workspace.openPending() } } label: {
                MeridianListRow(index: nil, title: "Pending", detail: pendingDetail, palette: palette)
            }
            .buttonStyle(.plain)
            .accessibilityIdentifier("knowledgePending")
        }
        if !knowledge.librariesLoaded {
            Text("Loading libraries…").font(.callout).foregroundStyle(palette.mutedForeground)
        }
        ForEach(groups.global) { library in
            card("Global library", library, badge: "Yours")
        }
        if knowledge.librariesLoaded && groups.current.isEmpty {
            WorkspaceCard(palette: palette) {
                InstrumentLabel(text: "Current agent library", palette: palette)
                Text("No agent library is bound. Connect an agent in Settings › 04 Connect agent to choose one.")
                    .font(.callout).foregroundStyle(palette.mutedForeground)
            }
        }
        ForEach(groups.current) { library in
            card("Current agent library", library, badge: "Bound")
        }
        if !groups.unbound.isEmpty {
            WorkspaceCard(palette: palette) {
                InstrumentLabel(text: "Unbound agent libraries", palette: palette).accessibilityAddTraits(.isHeader)
                ForEach(groups.unbound) { library in
                    Button { Task { await workspace.browse(library: library.id) } } label: {
                        MeridianListRow(index: nil, title: library.label, detail: "Unbound · \(versionDetail(library))", palette: palette)
                    }
                    .buttonStyle(.plain)
                }
            }
        }
        Text("Libraries are private Git repositories. Clone addresses contain no credentials; add your public key in Settings › 10 Git keys.")
            .font(.caption).foregroundStyle(palette.mutedForeground)
            .fileImporter(isPresented: $choosingImport, allowedContentTypes: [.zip]) { result in
                guard let target = knowledge.importTarget else { return }
                knowledge.importTarget = nil
                switch result {
                case .success(let url): Task { await workspace.importArchive(url, library: target) }
                case .failure(let error): workspace.report(error)
                }
            }
    }

    private var pendingDetail: String {
        let count = knowledge.pending.count
        return knowledge.pendingNext == nil ? "\(count) waiting for review" : "\(count)+ waiting for review"
    }

    private func versionDetail(_ library: KnowledgeLibrary) -> String {
        guard let head = library.head else { return "Empty" }
        let date = library.updatedAt.map { Date(timeIntervalSince1970: Double($0)).formatted(.dateTime.month(.abbreviated).day()) }
        return ["main @ \(shortCommit(head))", date].compactMap { $0 }.joined(separator: " · ")
    }

    private func card(_ title: String, _ library: KnowledgeLibrary, badge: String) -> some View {
        let pending = knowledge.pending.filter { $0.library == library.id }.count
        return WorkspaceCard(palette: palette) {
            InstrumentLabel(text: title, palette: palette).accessibilityAddTraits(.isHeader)
            Button { Task { await workspace.browse(library: library.id) } } label: {
                HStack(spacing: MeridianSize.space2) {
                    Text(verbatim: library.label).font(.title3.bold()).foregroundStyle(palette.foreground)
                    MeridianBadge(text: badge, emphasized: false, palette: palette, success: badge == "Bound")
                    if pending > 0 { MeridianBadge(text: "\(pending) pending", emphasized: true, palette: palette) }
                    Spacer(minLength: 0)
                    Image(systemName: "chevron.right").foregroundStyle(palette.mutedForeground).accessibilityHidden(true)
                }
                .frame(minHeight: MeridianSize.touch).contentShape(Rectangle())
            }
            .buttonStyle(.plain)
            .accessibilityLabel("Browse \(library.label)")
            Text(verbatim: versionDetail(library)).font(.caption.monospaced()).foregroundStyle(palette.mutedForeground)
            if library.head == nil {
                Text("This library is empty. Start with a text file, import a ZIP archive, or clone it with your own Git key.")
                    .font(.callout).foregroundStyle(palette.body)
            }
            HStack(spacing: MeridianSize.space2) {
                Button("New text") { workspace.newKnowledgeFile(library: library.id) }
                    .buttonStyle(ActionStyle(palette: palette, variant: library.head == nil ? .primary : .outline))
                Button("Import") {
                    knowledge.importTarget = library.id
                    choosingImport = true
                }
                    .buttonStyle(ActionStyle(palette: palette))
                    .disabled(workspace.offline)
            }
            InstrumentLabel(text: "Clone address", palette: palette)
            KnowledgeCopyRow(label: "clone address", value: library.cloneUrl, palette: palette)
        }
        .disabled(workspace.busy)
    }
}

struct KnowledgeSearchField: View {
    let workspace: Workspace
    let palette: Palette
    let library: String?
    @FocusState private var focused: Bool

    var body: some View {
        @Bindable var knowledge = workspace.knowledge
        HStack(spacing: MeridianSize.space2) {
            Image(systemName: "magnifyingglass").foregroundStyle(palette.mutedForeground).accessibilityHidden(true)
            TextField("Search", text: $knowledge.query, prompt: Text(library == nil ? "Search all libraries" : "Search this library")
                .foregroundStyle(palette.mutedForeground))
                .textInputAutocapitalization(.never)
                .autocorrectionDisabled()
                .submitLabel(.search)
                .focused($focused)
                .onSubmit { Task { await workspace.search(knowledge.query, library: library) } }
                .accessibilityIdentifier("knowledgeSearch")
        }
        .modifier(InputStyle(palette: palette, focused: focused))
        .disabled(workspace.busy || workspace.offline)
    }
}
