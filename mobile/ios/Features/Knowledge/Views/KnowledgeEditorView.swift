import SwiftUI
import UIKit
import UniformTypeIdentifiers

/// One document per route. The action bar stays above the keyboard and outside the reading scroll.
struct KnowledgeEditorView<Feedback: View>: View {
    let workspace: Workspace
    let palette: Palette
    @ViewBuilder let feedback: () -> Feedback
    @State private var changes: [KnowledgeHunk] = []
    @State private var confirmingDelete = false
    @State private var confirmingDiscard = false
    @State private var showingHistory = false
    @State private var moving = false
    @State private var attaching = false
    @State private var selection = NSRange(location: 0, length: 0)
    @FocusState private var pathFocused: Bool
    private var knowledge: KnowledgeBase { workspace.knowledge }

    var body: some View {
        if let editor = knowledge.editor {
            VStack(spacing: 0) {
                actions(editor)
                Divider()
                GeometryReader { viewport in
                    page(editor, height: viewport.size.height)
                }
            }
            .background(knowledge.editing ? palette.background : palette.card)
            .sheet(isPresented: $showingHistory) {
                NavigationStack {
                    ScrollView { historyPanel.padding() }
                        .navigationTitle("History")
                        .toolbar { Button("Close") { showingHistory = false } }
                        .task { await workspace.showKnowledgeHistory() }
                }
            }
            .confirmationDialog("Delete \(editor.originalPath ?? "this file")?", isPresented: $confirmingDelete, titleVisibility: .visible) {
                Button("Delete and publish", role: .destructive) { Task { await workspace.saveKnowledge(delete: true) } }
            } message: { Text("Deleting creates one commit on main. Earlier versions stay in the library history.") }
            .confirmationDialog("Discard unpublished changes?", isPresented: $confirmingDiscard, titleVisibility: .visible) {
                Button("Discard changes", role: .destructive) { cancel(editor) }
            }
        }
    }

    private func page(_ editor: KnowledgeEditSession, height: CGFloat) -> some View {
        ScrollViewReader { proxy in
            ScrollView {
                VStack(alignment: .leading, spacing: MeridianSize.space4) {
                    feedback()
                    heading(editor)
                    status(editor)
                    if !knowledge.publishedReadPending {
                        if knowledge.editing { editForm(editor, height: height) }
                        else { document(editor) }
                    }
                    if let links = knowledge.links, links.rebuilding || links.references?.isEmpty == false {
                        linkCard(links)
                    }
                }
                .padding(MeridianSize.space4)
                .frame(maxWidth: knowledge.editing ? .infinity : 959)
                .frame(maxWidth: .infinity, alignment: .center)
                .id("top")
            }
            .scrollDismissesKeyboard(.immediately)
            .onChange(of: editor.rejection) { _, error in
                if error != nil { proxy.scrollTo("top", anchor: .top) }
            }
            .onChange(of: knowledge.editing) { _, _ in proxy.scrollTo("top", anchor: .top) }
            .onChange(of: height) { old, new in
                if new < old && knowledge.editing && !pathFocused { proxy.scrollTo("source") }
            }
        }
    }

    private func actions(_ editor: KnowledgeEditSession) -> some View {
        HStack(spacing: MeridianSize.space1) {
            Button { Task { await workspace.showFileTree() } } label: {
                Label("File tree", systemImage: "folder")
            }
            .accessibilityIdentifier("knowledgeTree")
            Spacer(minLength: 0)
            if knowledge.editing || editor.receiptLost {
                if !editor.awaitingReceipt {
                    Button("Cancel") {
                        if editor.isDirty && (editor.isPublishedFile || !editor.text.isEmpty) { confirmingDiscard = true }
                        else { cancel(editor) }
                    }
                }
                Button(editor.receiptLost ? "Retry save" : "Save") {
                    dismissKeyboard()
                    Task { await workspace.saveKnowledge() }
                }
                .buttonStyle(ActionStyle(palette: palette, variant: .primary, compact: true, fillsWidth: false))
                .disabled(workspace.offline || (!editor.receiptLost && (editor.changes.isEmpty || editor.awaitingReceipt)))
                .accessibilityIdentifier("knowledgeSave")
            } else {
                Button("History") { showingHistory = true }
                    .disabled(workspace.offline || !editor.isPublishedFile)
                    .accessibilityIdentifier("knowledgeHistory")
                if !editor.needsResolution {
                    Button("Edit") { knowledge.editing = true }
                        .buttonStyle(ActionStyle(palette: palette, variant: .primary, compact: true, fillsWidth: false))
                        .disabled(editor.awaitingReceipt || knowledge.publishedReadPending)
                        .accessibilityIdentifier("knowledgeEdit")
                }
            }
            Menu {
                if knowledge.routes.dropLast().last == .search {
                    Button("Search results", systemImage: "magnifyingglass") { Task { await workspace.knowledgeBack() } }
                }
                Button("All libraries", systemImage: "books.vertical") { Task { await workspace.openKnowledgeHome() } }
                    .accessibilityIdentifier("knowledgeBack")
                if editor.isPublishedFile {
                    Button("Move", systemImage: "folder") {
                        knowledge.editing = true
                        moving = true
                        pathFocused = true
                    }
                    .disabled(editor.awaitingReceipt || knowledge.publishedReadPending || editor.isDirty)
                    Button("Delete file", systemImage: "trash", role: .destructive) { confirmingDelete = true }
                        .disabled(workspace.offline || editor.awaitingReceipt || knowledge.publishedReadPending || editor.isDirty)
                }
            } label: { Image(systemName: "ellipsis").frame(width: MeridianSize.touch, height: MeridianSize.touch) }
            .accessibilityLabel("Page actions")
            .accessibilityIdentifier("knowledgeActions")
        }
        .buttonStyle(ActionStyle(palette: palette, variant: .ghost, compact: true, fillsWidth: false))
        .padding(.horizontal, MeridianSize.space2)
        .padding(.vertical, MeridianSize.space1)
        .background(palette.card)
        .disabled(workspace.busy)
    }

    private func dismissKeyboard() {
        pathFocused = false
        UIApplication.shared.sendAction(#selector(UIResponder.resignFirstResponder), to: nil, from: nil, for: nil)
    }

    private func cancel(_ editor: KnowledgeEditSession) {
        dismissKeyboard()
        moving = false
        if editor.isPublishedFile {
            knowledge.editor?.discard()
            knowledge.editing = false
            if knowledge.links?.commit != editor.base {
                Task { await workspace.openKnowledgeFile(library: editor.library, path: editor.originalPath ?? editor.path) }
            }
        } else {
            knowledge.cache?.remove(editor.draftKey)
            knowledge.editor = nil
            Task { await workspace.knowledgeBack() }
        }
    }

    private func heading(_ editor: KnowledgeEditSession) -> some View {
        let path = editor.normalizedPath.split(separator: "/").map(String.init)
        let trail = ([knowledge.libraryName(editor.library)] + path.dropLast()).joined(separator: " / ")
        return VStack(alignment: .leading, spacing: MeridianSize.space2) {
            InstrumentLabel(text: trail, palette: palette)
            Text(verbatim: path.last ?? "New text").font(.title3.weight(.semibold)).foregroundStyle(palette.foreground)
                .accessibilityAddTraits(.isHeader)
            switch editor.publish {
            case .published(let commit):
                Label("main @ \(shortCommit(commit))", systemImage: "point.3.connected.trianglepath.dotted")
                    .font(.caption.monospaced()).foregroundStyle(palette.mutedForeground)
                    .accessibilityLabel("Published · commit \(shortCommit(commit))")
            case .unpublished:
                HStack {
                    MeridianBadge(text: editor.receiptLost ? "Not confirmed" : "Unpublished", emphasized: true, palette: palette)
                    if let base = editor.base {
                        Text(verbatim: "from \(shortCommit(base))").font(.caption.monospaced()).foregroundStyle(palette.mutedForeground)
                    }
                }
            case .needsResolution:
                MeridianBadge(text: "Needs conflict resolution", emphasized: false, palette: palette)
            }
        }
    }

    @ViewBuilder private func status(_ editor: KnowledgeEditSession) -> some View {
        if workspace.offline {
            Text("Offline · Changes stay on this device. Save when reconnected.")
                .font(.callout).foregroundStyle(palette.mutedForeground)
        }
        if knowledge.publishedReadPending {
            Text("Published. Reload the file to read the server’s version.").font(.callout)
            Button("Reload file") { Task { await workspace.refresh() } }
                .buttonStyle(ActionStyle(palette: palette)).disabled(workspace.offline || workspace.busy)
        } else if case .needsResolution(let pending) = editor.publish {
            MeridianAlert(text: "main changed while you edited. Your change is kept; nothing was published.", tone: .warning, palette: palette)
            Button("Resolve conflicts") { Task { await workspace.openConflict(pending) } }
                .buttonStyle(ActionStyle(palette: palette, variant: .primary)).disabled(workspace.offline || workspace.busy)
        } else if editor.receiptLost {
            MeridianAlert(text: "The save was not confirmed. Retry sends the same request; it cannot publish twice.", tone: .warning, palette: palette)
        } else {
            if knowledge.newerVersion {
                MeridianAlert(text: "The published version has changed. Your draft still uses its original base.", tone: .warning, palette: palette)
                    .accessibilityIdentifier("knowledgeVersionChanged")
            }
            if let problem = editor.rejection {
                MeridianAlert(text: problem, tone: .warning, palette: palette).accessibilityIdentifier("knowledgeSaveError")
            }
        }
    }

    private func document(_ editor: KnowledgeEditSession) -> some View {
        let markdown = ["md", "markdown"].contains((editor.normalizedPath as NSString).pathExtension.lowercased())
        let text = markdown && !editor.text.isEmpty ? markdownDocument(editor.text) : nil
        return Text(text ?? AttributedString(editor.text.isEmpty ? "Empty file" : editor.text))
            .font(markdown ? .body : .body.monospaced())
            .foregroundStyle(palette.foreground)
            .lineSpacing(MeridianSize.space1)
            .frame(maxWidth: .infinity, alignment: .leading)
            .textSelection(.enabled)
            .environment(\.openURL, OpenURLAction { url in
                ["http", "https"].contains(url.scheme?.lowercased() ?? "") ? .systemAction : .discarded
            })
            .accessibilityIdentifier("knowledgeDocument")
    }

    // SwiftUI Text renders inline attributes but not Markdown block boundaries or list markers.
    private func markdownDocument(_ source: String) -> AttributedString? {
        guard let parsed = try? AttributedString(markdown: source) else { return nil }
        var result = AttributedString()
        var previousItem: Int?
        for (intent, range) in parsed.runs[\.presentationIntent] {
            var block = AttributedString(parsed[range])
            let components = intent?.components ?? []
            if case .header(let level) = components.first?.kind {
                block.font = level == 1 ? .title2.bold() : level == 2 ? .title3.bold() : .headline
            } else if case .codeBlock = components.first?.kind {
                block.font = .callout.monospaced()
                block.backgroundColor = palette.code
            }
            if let item = components.dropFirst().first, case .listItem(let ordinal) = item.kind {
                if !result.characters.isEmpty { result.append(AttributedString("\n")) }
                let indent = String(repeating: "  ", count: max(0, (intent?.indentationLevel ?? 1) - 1))
                let marker = components.dropFirst(2).first?.kind == .orderedList ? "\(ordinal). " : "• "
                result.append(AttributedString(indent + (previousItem == item.identity ? "  " : marker)))
                previousItem = item.identity
            } else if !result.characters.isEmpty {
                result.append(AttributedString("\n\n"))
            }
            result.append(block)
        }
        return result
    }

    @ViewBuilder private func editForm(_ editor: KnowledgeEditSession, height: CGFloat) -> some View {
        if moving || editor.originalPath != editor.normalizedPath {
            TextField("Path", text: Binding(get: { editor.path }, set: { knowledge.editor?.edit(path: $0) }))
                .font(.callout.monospaced()).textInputAutocapitalization(.never).autocorrectionDisabled()
                .focused($pathFocused).modifier(InputStyle(palette: palette, focused: pathFocused))
                .disabled(editor.awaitingReceipt).accessibilityIdentifier("knowledgePath")
        }
        PlainTextEditor(text: Binding(get: { editor.text }, set: { knowledge.editor?.edit(text: $0) }), palette: palette,
                        accessibilityLabel: "File text", accessibilityIdentifier: "knowledgeText", selection: $selection)
            .frame(height: min(290, max(110, height * 0.55)))
            .modifier(InputStyle(palette: palette, focused: false))
            .id("source")
            .disabled(editor.awaitingReceipt)
        HStack {
            Button { dismissKeyboard(); attaching = true } label: { Label("Attach file", systemImage: "paperclip") }
                .buttonStyle(ActionStyle(palette: palette, compact: true, fillsWidth: false))
                .disabled(workspace.busy || workspace.offline || editor.awaitingReceipt)
                .accessibilityIdentifier("knowledgeAttach")
            Text("Up to 25 MiB").font(.caption).foregroundStyle(palette.mutedForeground)
        }
        .fileImporter(isPresented: $attaching, allowedContentTypes: [.item]) { result in
            switch result {
            case .success(let url): Task { if let cursor = await workspace.attachToKnowledgeFile(url, at: selection) { selection = cursor } }
            case .failure(let error): workspace.report(error)
            }
        }
        if let problem = editor.attachmentError {
            MeridianAlert(text: problem, tone: .error, palette: palette).accessibilityIdentifier("knowledgeAttachmentError")
        }
        if editor.isDirty {
            WorkspaceCard(palette: palette) {
                HStack {
                    Text("Changes").font(.headline).foregroundStyle(palette.foreground)
                    Spacer(minLength: 0)
                    Text(verbatim: changes.summary).font(.caption.monospaced()).foregroundStyle(palette.mutedForeground)
                }
                if editor.normalizedPath != editor.originalPath, let original = editor.originalPath {
                    Text(verbatim: "Move \(original) → \(editor.normalizedPath)").font(.caption.monospaced())
                }
                KnowledgeDiffView(hunks: changes, palette: palette)
            }
            .task(id: editor.text) {
                try? await Task.sleep(for: .milliseconds(250))
                guard !Task.isCancelled else { return }
                changes = knowledgeLineDiff(old: editor.savedText, new: editor.text)
            }
        }
    }

}

private extension KnowledgeEditorView {
    var historyPanel: some View {
        VStack(alignment: .leading, spacing: MeridianSize.space3) {
            if let editor = knowledge.editor {
                InstrumentLabel(text: knowledge.libraryName(editor.library) + " / " + (editor.originalPath ?? editor.path), palette: palette)
            }
            if workspace.busy { ProgressView() }
            if let message = workspace.message { Text(message) }
            if let shown = knowledge.commitDiff {
                WorkspaceCard(palette: palette) {
                    Text(verbatim: "\(shortCommit(shown.commit.id)) · \(shown.commit.message)").font(.headline).foregroundStyle(palette.foreground)
                    if shown.commit.parents.isEmpty {
                        Text("First commit of this library.").font(.callout).foregroundStyle(palette.mutedForeground)
                    } else {
                        KnowledgeDiffView(hunks: shown.hunks, palette: palette)
                    }
                }
            }
            if !knowledge.history.isEmpty {
                WorkspaceCard(palette: palette) {
                    Text("Recent commits").font(.headline).foregroundStyle(palette.foreground).accessibilityAddTraits(.isHeader)
                    ForEach(knowledge.history) { commit in
                        Button { Task { await workspace.showCommitDiff(commit) } } label: {
                            HStack(alignment: .firstTextBaseline, spacing: MeridianSize.space2) {
                                Text(verbatim: shortCommit(commit.id)).font(.caption.monospaced()).foregroundStyle(palette.accentForeground)
                                VStack(alignment: .leading, spacing: 2) {
                                    Text(verbatim: commit.message).font(.callout).foregroundStyle(palette.foreground).lineLimit(2)
                                    Text(verbatim: commitDetail(commit)).font(.caption).foregroundStyle(palette.mutedForeground)
                                }
                                Spacer(minLength: 0)
                            }
                            .frame(minHeight: MeridianSize.touch).contentShape(Rectangle())
                        }
                        .buttonStyle(.plain)
                        .disabled(workspace.busy || workspace.offline)
                        .accessibilityHint("Shows this commit's diff")
                    }
                }
            } else if !workspace.busy && workspace.message == nil { Text("No commits yet.") }
        }
    }

    func linkCard(_ links: KnowledgeBase.Links) -> some View {
        WorkspaceCard(palette: palette) {
            Text(verbatim: links.heading).font(.headline).foregroundStyle(palette.foreground).accessibilityAddTraits(.isHeader)
            if let references = links.references {
                ForEach(references, id: \.id) { reference in
                    HStack(alignment: .firstTextBaseline, spacing: MeridianSize.space2) {
                        Text(verbatim: String(reference.id.prefix(8))).font(.caption.monospaced()).foregroundStyle(palette.mutedForeground)
                        if let file = reference.attachment {
                            Text(verbatim: file.filename).font(.callout).foregroundStyle(palette.body)
                        } else {
                            MeridianBadge(text: "Invalid reference", emphasized: true, palette: palette)
                        }
                    }
                }
            } else {
                MeridianAlert(text: "Attachment links are being rebuilt. Reload later to check them.", tone: .warning, palette: palette)
                    .accessibilityIdentifier("knowledgeRebuilding")
            }
            Button("Refresh links") { Task { await workspace.refreshKnowledgeLinks() } }
                .buttonStyle(ActionStyle(palette: palette))
                .disabled(workspace.busy || workspace.offline)
                .accessibilityIdentifier("knowledgeRefreshLinks")
        }
    }

    func commitDetail(_ commit: KnowledgeCommit) -> String {
        let by = commit.pusher?.label ?? commit.author
        let date = Date(timeIntervalSince1970: Double(commit.committedAt)).formatted(.dateTime.month(.abbreviated).day())
        return "\(by) · \(date)"
    }
}
