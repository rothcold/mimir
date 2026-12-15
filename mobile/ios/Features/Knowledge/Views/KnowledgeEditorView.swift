import SwiftUI
import UIKit
import UniformTypeIdentifiers

/// Edits one text file. Typing changes only the local draft; an explicit Save publishes one commit.
struct KnowledgeEditorView: View {
    let workspace: Workspace
    let palette: Palette
    @State private var changes: [KnowledgeHunk] = []
    @State private var confirmingDelete = false
    @State private var showingHistory = false
    @State private var attaching = false
    @State private var selection = NSRange(location: 0, length: 0)
    @FocusState private var focus: Field?
    private enum Field { case path }
    private var knowledge: KnowledgeBase { workspace.knowledge }

    var body: some View {
        if let editor = knowledge.editor {
            let name = knowledge.libraryName(editor.library)
            let segments = editor.normalizedPath.split(separator: "/").map(String.init)
            WorkspaceHeading(segments.last ?? "New file", palette: palette,
                             section: (["Knowledge", name] + segments.dropLast()).joined(separator: " / "))
            HStack {
                Button { Task { await workspace.showFileTree() } } label: {
                    Label("File tree", systemImage: "folder")
                }
                .accessibilityIdentifier("knowledgeTree")
                Spacer()
                if editor.isPublishedFile {
                    Button("History") { showingHistory = true }
                        .disabled(workspace.offline)
                        .accessibilityIdentifier("knowledgeHistory")
                }
                if !knowledge.editing {
                    Button("Edit") { knowledge.editing = true }
                        .disabled(editor.awaitingReceipt)
                        .accessibilityIdentifier("knowledgeEdit")
                } else if !editor.awaitingReceipt {
                    Button("Cancel") {
                        if editor.isPublishedFile {
                            if case .unpublished = editor.publish { knowledge.editor?.discard() }
                            knowledge.editing = false
                        } else {
                            knowledge.cache?.remove(editor.draftKey)
                            knowledge.editor = nil
                            Task { await workspace.knowledgeBack() }
                        }
                    }
                }
            }
            .buttonStyle(ActionStyle(palette: palette, compact: true, fillsWidth: false))
            .disabled(workspace.busy)
            .sheet(isPresented: $showingHistory) {
                NavigationStack {
                    ScrollView { historyPanel.padding() }
                        .navigationTitle("History")
                        .toolbar { Button("Close") { showingHistory = false } }
                        .task { await workspace.showKnowledgeHistory() }
                }
            }
            if workspace.offline {
                Text("Offline · Changes stay on this device. Save when reconnected.")
                    .font(.callout).foregroundStyle(palette.mutedForeground)
            }
            stateCard(editor)
            if !knowledge.editing {
                document(editor)
            }
            if let links = knowledge.links, links.rebuilding || links.references?.isEmpty == false {
                linkCard(links)
            }
            if knowledge.editing { editForm(editor, name: name) }
        }
    }

    @ViewBuilder private func document(_ editor: KnowledgeEditSession) -> some View {
        let markdown = ["md", "markdown"].contains((editor.normalizedPath as NSString).pathExtension.lowercased())
        let text = markdown && !editor.text.isEmpty ? markdownDocument(editor.text) : nil
        Text(text ?? AttributedString(editor.text.isEmpty ? "Empty file" : editor.text))
            .font(markdown ? .body : .body.monospaced())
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
                block.font = level == 1 ? .title2.bold() : .headline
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

    @ViewBuilder private func editForm(_ editor: KnowledgeEditSession, name: String) -> some View {
        Group {
            WorkspaceCard(palette: palette) {
                InstrumentLabel(text: "Path in \(name)", palette: palette)
                TextField("Path", text: Binding(get: { editor.path }, set: { knowledge.editor?.edit(path: $0) }))
                    .font(.callout.monospaced())
                    .textInputAutocapitalization(.never)
                    .autocorrectionDisabled()
                    .focused($focus, equals: .path)
                    .modifier(InputStyle(palette: palette, focused: focus == .path))
                    .accessibilityIdentifier("knowledgePath")
                PlainTextEditor(text: Binding(get: { editor.text }, set: { knowledge.editor?.edit(text: $0) }), palette: palette,
                                accessibilityLabel: "File text", accessibilityIdentifier: "knowledgeText", selection: $selection)
                    .frame(minHeight: 280)
                    .modifier(InputStyle(palette: palette, focused: false))
                Button { focus = nil; attaching = true } label: {
                    Label("Attach file", systemImage: "paperclip")
                }
                .buttonStyle(ActionStyle(palette: palette, compact: true, fillsWidth: false))
                .disabled(workspace.busy || workspace.offline)
                .accessibilityHint("Uploads a file and inserts its link at the cursor")
                .accessibilityIdentifier("knowledgeAttach")
                Text("Inserts a link at the cursor. Up to 25 MiB.").font(.caption).foregroundStyle(palette.mutedForeground)
                if let problem = editor.attachmentError {
                    MeridianAlert(text: problem, tone: .error, palette: palette).accessibilityIdentifier("knowledgeAttachmentError")
                }
            }
            .disabled(editor.awaitingReceipt)
            .fileImporter(isPresented: $attaching, allowedContentTypes: [.item]) { result in
                switch result {
                case .success(let url):
                    Task { if let cursor = await workspace.attachToKnowledgeFile(url, at: selection) { selection = cursor } }
                case .failure(let error): workspace.report(error)
                }
            }
            if editor.isDirty {
                WorkspaceCard(palette: palette) {
                    HStack {
                        Text("Changes").font(.headline).foregroundStyle(palette.foreground)
                        Spacer(minLength: 0)
                        Text(verbatim: "\(changes.summary) · from \(shortCommit(editor.base))")
                            .font(.caption.monospaced()).foregroundStyle(palette.mutedForeground)
                    }
                    if editor.normalizedPath != editor.originalPath, let original = editor.originalPath {
                        Text(verbatim: "Move \(original) → \(editor.normalizedPath)").font(.caption.monospaced())
                    }
                    KnowledgeDiffView(hunks: changes, palette: palette)
                }
                .task(id: editor.text) {
                    try? await Task.sleep(for: .milliseconds(250))
                    guard !Task.isCancelled, let current = knowledge.editor else { return }
                    changes = knowledgeLineDiff(old: current.savedText, new: current.text)
                }
            }
            if editor.isPublishedFile && !editor.awaitingReceipt {
                Button("Delete file", role: .destructive) { confirmingDelete = true }
                    .buttonStyle(ActionStyle(palette: palette))
                    .disabled(workspace.busy || workspace.offline || editor.isDirty)
                    .confirmationDialog("Delete \(editor.originalPath ?? "this file")?", isPresented: $confirmingDelete, titleVisibility: .visible) {
                        Button("Delete and publish", role: .destructive) { Task { await workspace.saveKnowledge(delete: true) } }
                    } message: {
                        Text("Deleting creates one commit on main. Earlier versions stay in the library history.")
                    }
            }
        }
    }

    private var historyPanel: some View {
        VStack(spacing: MeridianSize.space3) {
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
                        .accessibilityHint("Shows this commit's diff")
                    }
                }
            }
            if knowledge.history.isEmpty && !workspace.busy { Text("No commits yet.") }
        }
    }

    private func linkCard(_ links: KnowledgeBase.Links) -> some View {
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

    private func commitDetail(_ commit: KnowledgeCommit) -> String {
        let by = commit.pusher?.label ?? commit.author
        let date = Date(timeIntervalSince1970: Double(commit.committedAt)).formatted(.dateTime.month(.abbreviated).day())
        return "\(by) · \(date)"
    }

    @ViewBuilder private func stateCard(_ editor: KnowledgeEditSession) -> some View {
        WorkspaceCard(palette: palette) {
            HStack(spacing: MeridianSize.space2) {
                Text(verbatim: editor.normalizedPath).font(.caption.monospaced().weight(.semibold)).foregroundStyle(palette.foreground)
                    .lineLimit(2)
                Spacer(minLength: 0)
            }
            switch editor.publish {
            case .unpublished:
                MeridianBadge(text: editor.receiptLost ? "Not confirmed" : "Unpublished", emphasized: true, palette: palette)
                    .accessibilityIdentifier("knowledgePublishState")
                if let problem = editor.rejection {
                    MeridianAlert(text: problem, tone: .warning, palette: palette).accessibilityIdentifier("knowledgeSaveError")
                } else {
                    Text(editor.receiptLost
                         ? "The save was sent but its result was not received. Retry sends the same save; it cannot publish twice."
                         : "Changes are not saved. Save creates one commit on main.")
                        .font(.callout).foregroundStyle(palette.body)
                }
                HStack(spacing: MeridianSize.space2) {
                    if !editor.awaitingReceipt && editor.isPublishedFile {
                        Button("Discard") { knowledge.editor?.discard() }
                            .buttonStyle(ActionStyle(palette: palette))
                    }
                    Button(editor.receiptLost ? "Retry save" : "Save") {
                        focus = nil
                        UIApplication.shared.sendAction(#selector(UIResponder.resignFirstResponder), to: nil, from: nil, for: nil)
                        Task { await workspace.saveKnowledge() }
                    }
                        .buttonStyle(ActionStyle(palette: palette, variant: .primary))
                        .disabled(workspace.offline || (!editor.receiptLost && (editor.changes.isEmpty || editor.awaitingReceipt)))
                        .accessibilityIdentifier("knowledgeSave")
                }
            case .published(let commit):
                MeridianBadge(text: "Published · commit \(shortCommit(commit))", emphasized: false, palette: palette, success: true)
                    .accessibilityIdentifier("knowledgePublishState")
                Text(verbatim: "main @ \(shortCommit(commit)). Editing starts a new unpublished change.")
                    .font(.callout).foregroundStyle(palette.body)

            case .needsResolution(let pending):
                MeridianBadge(text: "Needs conflict resolution", emphasized: false, palette: palette)
                    .accessibilityIdentifier("knowledgePublishState")
                MeridianAlert(text: "main moved while you edited and the changes conflict. Your change is kept; nothing was published.",
                              tone: .warning, palette: palette)
                Button("Resolve conflicts") { Task { await workspace.openConflict(pending) } }
                    .buttonStyle(ActionStyle(palette: palette, variant: .primary))
            }
        }
        .disabled(workspace.busy)
    }
}
