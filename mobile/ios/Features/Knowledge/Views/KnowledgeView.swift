import SwiftUI
import UniformTypeIdentifiers

struct KnowledgeView<Feedback: View>: View {
    let workspace: Workspace
    let palette: Palette
    @ViewBuilder let feedback: () -> Feedback
    private var knowledge: KnowledgeBase { workspace.knowledge }

    var body: some View {
        ZStack(alignment: .top) {
            // Switching documents must not recreate the directory's scroll view.
            if let tree = knowledge.listing, knowledge.routes.contains(.browse(library: tree.library)) {
                let visible = knowledge.route == .browse(library: tree.library)
                ScrollViewReader { proxy in
                    ScrollView {
                        LazyVStack(alignment: .leading, spacing: MeridianSize.space3) {
                            if visible { messages }
                            KnowledgeBrowseView(workspace: workspace, palette: palette, library: tree.library)
                        }
                        .padding(MeridianSize.space4)
                    }
                    .scrollDismissesKeyboard(.interactively)
                    .task(id: knowledge.revealPath) {
                        guard let path = knowledge.revealPath, visible else { return }
                        proxy.scrollTo(path, anchor: .center)
                        knowledge.revealPath = nil
                    }
                }
                .id(tree.library + ":" + (tree.commit ?? ""))
                .opacity(visible ? 1 : 0)
                .disabled(!visible)
                .allowsHitTesting(visible)
                .accessibilityHidden(!visible)
            }
            switch knowledge.route {
            case .file:
                KnowledgeEditorView(workspace: workspace, palette: palette, feedback: { messages })
                    .id(knowledge.editor?.draftKey)
            case .browse:
                if knowledge.listing == nil { pane { back; messages } }
            default:
                pane {
                    messages
                    if knowledge.routes.count > 1 { back }
                    switch knowledge.route {
                    case .libraries: KnowledgeLibrariesView(workspace: workspace, palette: palette)
                    case .search: KnowledgeSearchView(workspace: workspace, palette: palette)
                    case .importPreview: KnowledgeImportView(workspace: workspace, palette: palette)
                    case .pending: KnowledgePendingView(workspace: workspace, palette: palette)
                    case .proposal: KnowledgeProposalView(workspace: workspace, palette: palette)
                    case .conflict: KnowledgeConflictView(workspace: workspace, palette: palette)
                    case .file, .browse: EmptyView()
                    }
                }
                .id(knowledge.route)
            }
        }
    }

    private func pane<Content: View>(@ViewBuilder content: () -> Content) -> some View {
        ScrollView {
            VStack(alignment: .leading, spacing: MeridianSize.space4, content: content)
                .padding(MeridianSize.space4)
                .frame(maxWidth: 560)
                .frame(maxWidth: .infinity)
        }
        .scrollDismissesKeyboard(.interactively)
    }

    private var back: some View {
        Button { Task { await workspace.knowledgeBack() } } label: {
            Label("Back", systemImage: "chevron.left").font(.callout.weight(.semibold))
                .frame(minHeight: MeridianSize.touch).contentShape(Rectangle())
        }
        .foregroundStyle(palette.accentForeground)
        .disabled(workspace.busy)
        .accessibilityIdentifier("knowledgeBack")
    }

    @ViewBuilder private var messages: some View {
        feedback()
        if let notice = knowledge.notice {
            Text(notice).font(.callout).foregroundStyle(palette.body).accessibilityIdentifier("knowledgeNotice")
        }
        if let error = knowledge.importError {
            MeridianAlert(text: error, tone: .error, palette: palette).accessibilityIdentifier("knowledgeImportError")
        }
    }
}

struct KnowledgePendingButton: View {
    let workspace: Workspace
    let palette: Palette
    var body: some View {
        let count = workspace.knowledge.pending.count
        if count > 0 || workspace.knowledge.pendingNext != nil {
            Button { Task { await workspace.openPending() } } label: {
                Text("Pending (\(count)\(workspace.knowledge.pendingNext == nil ? "" : "+"))")
            }
            .buttonStyle(ActionStyle(palette: palette, variant: .ghost, compact: true, fillsWidth: false))
            .disabled(workspace.offline || workspace.busy)
            .accessibilityIdentifier("knowledgePending")
        }
    }
}

struct KnowledgeLibraryActions: View {
    let workspace: Workspace
    let palette: Palette
    let library: KnowledgeLibrary
    @State private var copied = false
    @State private var choosingImport = false

    var body: some View {
        HStack(spacing: MeridianSize.space2) {
            Button("New text") { workspace.newKnowledgeFile(library: library.id) }
                .buttonStyle(ActionStyle(palette: palette, variant: .primary, compact: true))
            Button("Import") { choosingImport = true }
                .buttonStyle(ActionStyle(palette: palette, compact: true))
                .disabled(workspace.offline)
                .fileImporter(isPresented: $choosingImport, allowedContentTypes: [.zip]) { result in
                    switch result {
                    case .success(let url): Task { await workspace.importArchive(url, library: library.id) }
                    case .failure(let error): workspace.report(error)
                    }
                }
            Button {
                UIPasteboard.general.string = library.cloneUrl
                copied = true
            } label: { Image(systemName: copied ? "checkmark" : "doc.on.doc") }
            .buttonStyle(ActionStyle(palette: palette, compact: true, fillsWidth: false))
            .accessibilityLabel(copied ? "Clone address copied" : "Copy clone address")
        }
        .disabled(workspace.busy)
        .onChange(of: library.id) { copied = false }
    }
}

struct KnowledgeLibrariesView: View {
    let workspace: Workspace
    let palette: Palette
    private var knowledge: KnowledgeBase { workspace.knowledge }

    var body: some View {
        let groups = knowledge.groups
        HStack {
            WorkspaceHeading("Knowledge", palette: palette)
            Spacer(minLength: 0)
            KnowledgePendingButton(workspace: workspace, palette: palette)
        }
        KnowledgeSearchField(workspace: workspace, palette: palette, library: nil)
        if !knowledge.librariesLoaded { ProgressView("Loading libraries…") }
        ForEach(groups.global) { card("Global library", $0) }
        ForEach(groups.current) { library in
            let owner = workspace.multiAgent ? workspace.agents.roster.first(where: { $0.library == library.id }) : nil
            let heading = owner.map { "Agent library · @\($0.username)" } ?? (workspace.multiAgent ? "Agent library" : "Current agent library")
            card(heading, library)
        }
        if knowledge.librariesLoaded && groups.current.isEmpty {
            Text(workspace.multiAgent
                 ? "No agent library is bound. Open Agents to connect an agent and enable library access."
                 : "No agent library is bound. Connect an agent in Settings › 04 Connect agent to choose one.")
                .font(.callout).foregroundStyle(palette.mutedForeground)
        }
        if !groups.unbound.isEmpty {
            WorkspaceCard(palette: palette) {
                InstrumentLabel(text: "Unbound agent libraries", palette: palette).accessibilityAddTraits(.isHeader)
                ForEach(groups.unbound) { library in
                    Button { Task { await workspace.browse(library: library.id) } } label: {
                        MeridianListRow(index: nil, title: library.label, detail: versionDetail(library), palette: palette)
                    }
                    .buttonStyle(.plain)
                }
            }
        }
        Label("Copy the clone address to use Git. Add your public key in Settings › 10 Git keys.", systemImage: "doc.on.doc")
            .font(.caption).foregroundStyle(palette.mutedForeground)
    }

    private func versionDetail(_ library: KnowledgeLibrary) -> String {
        guard let head = library.head else { return "Empty library" }
        let date = library.updatedAt.map { Date(timeIntervalSince1970: Double($0)).formatted(.dateTime.month(.abbreviated).day()) }
        return ["main @ \(shortCommit(head))", date].compactMap { $0 }.joined(separator: " · ")
    }

    private func card(_ title: String, _ library: KnowledgeLibrary) -> some View {
        WorkspaceCard(palette: palette) {
            InstrumentLabel(text: title, palette: palette).accessibilityAddTraits(.isHeader)
            Button { Task { await workspace.browse(library: library.id) } } label: {
                HStack(spacing: MeridianSize.space2) {
                    Image(systemName: library.kind == .global ? "books.vertical" : "person.crop.square")
                        .foregroundStyle(palette.accentForeground)
                    VStack(alignment: .leading, spacing: MeridianSize.space1) {
                        Text(verbatim: library.label).font(.title3.bold()).foregroundStyle(palette.foreground)
                        Text(verbatim: versionDetail(library)).font(.caption.monospaced()).foregroundStyle(palette.mutedForeground)
                    }
                    Spacer(minLength: 0)
                    MeridianIcon(systemName: "chevron.right")
                }
                .frame(minHeight: MeridianSize.touch).contentShape(Rectangle())
            }
            .buttonStyle(.plain)
            .accessibilityLabel("Browse \(library.label)")
            KnowledgeLibraryActions(workspace: workspace, palette: palette, library: library)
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
