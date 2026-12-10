import SwiftUI

/// Resolves a conflict in the product: per region or per file, saved as a server draft. The server
/// builds region drafts and the merge. Publish stays disabled until every file is resolved and the
/// server's merge preview is on screen; publishing sends exactly that preview.
struct KnowledgeConflictView: View {
    let workspace: Workspace
    let palette: Palette
    @State private var editingWhole: String?
    @State private var expanded: Set<String> = []
    @State private var confirmingDismiss = false
    private var knowledge: KnowledgeBase { workspace.knowledge }

    var body: some View {
        if let conflict = knowledge.conflict {
            WorkspaceHeading("Resolve conflicts", palette: palette, section: "Knowledge / Pending / Conflict")
            InstrumentLabel(text: "\(knowledge.libraryName(conflict.library)) · base \(shortCommit(conflict.base)) · published \(shortCommit(conflict.current)) · this change \(shortCommit(conflict.candidate))",
                            palette: palette)
            WorkspaceCard(palette: palette) {
                ForEach(conflict.files) { file in
                    Button { editingWhole = nil; Task { await workspace.openConflictFile(file.path) } } label: {
                        HStack(spacing: MeridianSize.space2) {
                            VStack(alignment: .leading, spacing: 2) {
                                Text(verbatim: file.path).font(.callout.monospaced().weight(.semibold)).foregroundStyle(palette.foreground)
                                Text(file.resolved ? "\(file.kind.label) · Resolved" : file.kind.label)
                                    .font(.caption).foregroundStyle(file.resolved ? palette.success : palette.mutedForeground)
                            }
                            Spacer(minLength: 0)
                            Image(systemName: "chevron.right").foregroundStyle(palette.mutedForeground).accessibilityHidden(true)
                        }
                        .frame(minHeight: MeridianSize.touch).contentShape(Rectangle())
                        .background(knowledge.conflictFile?.path == file.path ? palette.accent : .clear,
                                    in: RoundedRectangle(cornerRadius: MeridianSize.radiusControl))
                    }
                    .buttonStyle(.plain)
                    .accessibilityAddTraits(knowledge.conflictFile?.path == file.path ? .isSelected : [])
                }
            }
            .disabled(workspace.busy)
            if let file = knowledge.conflictFile { fileCard(file) }
            if let preview = knowledge.resolutionPreview { previewCard(preview) }
            Text(conflict.files.isEmpty ? "No file conflicts any more. Preview the merge, then publish it."
                 : conflict.ready ? "Every file is resolved. Preview the merge, then publish it." : "Drafts are saved on the server. Resolve every file to publish.")
                .font(.callout).foregroundStyle(palette.mutedForeground)
            HStack(spacing: MeridianSize.space2) {
                Button("Preview merge") { expanded = []; Task { await workspace.previewResolution() } }
                    .buttonStyle(ActionStyle(palette: palette))
                    .disabled(!conflict.ready)
                    .accessibilityIdentifier("knowledgePreviewResolution")
                Button("Publish") { Task { await workspace.publishResolution() } }
                    .buttonStyle(ActionStyle(palette: palette, variant: .primary))
                    .disabled(!conflict.ready || knowledge.resolutionPreview == nil)
                    .accessibilityIdentifier("knowledgePublishResolution")
            }
            .disabled(workspace.busy)
            Button("Discard this change", role: .destructive) { confirmingDismiss = true }
                .buttonStyle(ActionStyle(palette: palette))
                .disabled(workspace.busy)
                .confirmationDialog("Discard this change?", isPresented: $confirmingDismiss, titleVisibility: .visible) {
                    Button("Discard change", role: .destructive) { Task { await workspace.dismissPending(conflict.id) } }
                } message: {
                    Text("The published library does not change.")
                }
        }
    }

    @ViewBuilder private func fileCard(_ file: KnowledgeBase.ConflictFile) -> some View {
        WorkspaceCard(palette: palette) {
            Text(verbatim: file.path).font(.callout.monospaced().weight(.semibold)).foregroundStyle(palette.foreground)
            if let draft = file.draft {
                MeridianBadge(text: "Draft: \(draftLabel(draft))", emphasized: false, palette: palette, success: true)
            }
            switch file.kind {
            case .deleteModify:
                Text("Deleted on main, modified in this change.").font(.callout)
                choiceRow([("Keep deletion", .current), ("Keep modified", .candidate)])
            case .modifyDelete:
                Text("Modified on main, deleted in this change.").font(.callout)
                choiceRow([("Keep modified", .current), ("Keep deletion", .candidate)])
            case .content, .addAdd:
                if file.regions.isEmpty { wholeFile(file) } else { regions(file) }
            }
        }
        .disabled(workspace.busy)
    }

    private func choiceRow(_ options: [(String, KnowledgeResolutionInput)]) -> some View {
        HStack(spacing: MeridianSize.space2) {
            ForEach(options, id: \.0) { option in
                Button(option.0) { Task { await workspace.resolveConflictFile(option.1) } }
                    .buttonStyle(ActionStyle(palette: palette, compact: true))
            }
        }
    }

    @ViewBuilder private func wholeFile(_ file: KnowledgeBase.ConflictFile) -> some View {
        Text(file.kind == .addAdd ? "Both sides added this file." : "The file conflicts as a whole.").font(.callout)
        choiceRow([("Published", .current), ("This change", .candidate)])
        draftText(file)
        fullText(file)
    }

    @ViewBuilder private func regions(_ file: KnowledgeBase.ConflictFile) -> some View {
        let resolved = file.choices.compactMap { $0 }.count
        Text("Text · \(resolved) of \(file.regions.count) regions chosen. Changes outside the regions are merged by the server.")
            .font(.caption).foregroundStyle(palette.mutedForeground)
        ForEach(Array(file.regions.enumerated()), id: \.offset) { index, region in
            VStack(alignment: .leading, spacing: MeridianSize.space2) {
                InstrumentLabel(text: "Region \(index + 1) of \(file.regions.count)", palette: palette)
                side("Base", file.baseText, region.base)
                side("Current published", file.currentText, region.current)
                side("This change", file.candidateText, region.candidate)
                HStack(spacing: MeridianSize.space2) {
                    choice(index, "Published", .current, file)
                    choice(index, "This change", .candidate, file)
                }
            }
            .padding(.vertical, MeridianSize.space2)
            .overlay(alignment: .top) { palette.border.frame(height: 1) }
        }
        Button("Save choices") { Task { await workspace.resolveConflictRegions() } }
            .buttonStyle(ActionStyle(palette: palette, variant: .primary))
            .disabled(file.regionChoices == nil)
            .accessibilityIdentifier("knowledgeSaveDraft")
        draftText(file)
        fullText(file)
    }

    /// The saved draft's whole file as the server stored it.
    @ViewBuilder private func draftText(_ file: KnowledgeBase.ConflictFile) -> some View {
        if let text = file.draftText {
            VStack(alignment: .leading, spacing: 2) {
                InstrumentLabel(text: "Saved draft · whole file", palette: palette)
                Text(verbatim: text.isEmpty ? "(empty file)" : text)
                    .font(.caption.monospaced()).foregroundStyle(palette.codeForeground)
                    .textSelection(.enabled)
                    .frame(maxWidth: .infinity, alignment: .leading)
                    .padding(MeridianSize.space2)
                    .background(palette.code, in: RoundedRectangle(cornerRadius: MeridianSize.radiusControl))
            }
            .accessibilityIdentifier("knowledgeDraftText")
        }
    }

    /// Manual editing of the whole file, starting from the saved draft or the published text.
    @ViewBuilder private func fullText(_ file: KnowledgeBase.ConflictFile) -> some View {
        if let editingWhole {
            PlainTextEditor(text: Binding(get: { editingWhole }, set: { self.editingWhole = $0 }), palette: palette,
                            accessibilityLabel: "Resolved text")
                .frame(minHeight: 160)
                .modifier(InputStyle(palette: palette, focused: false))
            Button("Save edited text") { Task { await workspace.resolveConflictFile(.content(content: .inline(text: editingWhole))) } }
                .buttonStyle(ActionStyle(palette: palette, variant: .primary))
        } else {
            Button("Edit full text") { editingWhole = file.draftText ?? file.currentText ?? "" }
                .buttonStyle(ActionStyle(palette: palette, compact: true))
        }
    }

    @ViewBuilder private func previewCard(_ preview: KnowledgeBase.ResolutionPreview) -> some View {
        WorkspaceCard(palette: palette) {
            Text("Merge to publish").font(.headline).foregroundStyle(palette.foreground).accessibilityAddTraits(.isHeader)
            InstrumentLabel(text: "main \(shortCommit(preview.current)) → merge \(shortCommit(preview.preview))", palette: palette)
            if preview.changes.isEmpty { Text("No file changes.").font(.callout).foregroundStyle(palette.mutedForeground) }
            ForEach(preview.changes) { change in
                Button {
                    if expanded.insert(change.path).inserted { Task { await workspace.loadResolutionDiff(path: change.path) } }
                    else { expanded.remove(change.path) }
                } label: {
                    HStack(spacing: MeridianSize.space2) {
                        VStack(alignment: .leading, spacing: 2) {
                            Text(verbatim: change.previous.map { "\($0) → \(change.path)" } ?? change.path)
                                .font(.caption.monospaced()).foregroundStyle(palette.foreground)
                            HStack(spacing: MeridianSize.space1) {
                                MeridianBadge(text: change.change.label, emphasized: false, palette: palette)
                                MeridianBadge(text: preview.automatic(change) ? "Merged automatically" : "Resolved conflict",
                                              emphasized: !preview.automatic(change), palette: palette)
                            }
                        }
                        Spacer(minLength: 0)
                        Image(systemName: expanded.contains(change.path) ? "chevron.down" : "chevron.right").accessibilityHidden(true)
                    }
                    .frame(minHeight: MeridianSize.touch).contentShape(Rectangle())
                }
                .buttonStyle(.plain)
                if expanded.contains(change.path), let hunks = preview.diffs[change.path] {
                    KnowledgeDiffView(hunks: hunks, palette: palette)
                }
            }
        }
        .onChange(of: preview.preview) { expanded = [] }
    }

    private func slice(_ text: String?, _ lines: KnowledgeLines) -> String? {
        text.flatMap { try? knowledgeRegionText(text: $0, lines: lines) }
    }

    private func side(_ title: String, _ text: String?, _ lines: KnowledgeLines) -> some View {
        VStack(alignment: .leading, spacing: 2) {
            InstrumentLabel(text: title, palette: palette)
            Text(verbatim: slice(text, lines).map { $0.isEmpty ? "(no lines)" : $0 } ?? "Not available")
                .font(.caption.monospaced()).foregroundStyle(palette.codeForeground)
                .frame(maxWidth: .infinity, alignment: .leading)
                .padding(MeridianSize.space2)
                .background(palette.code, in: RoundedRectangle(cornerRadius: MeridianSize.radiusControl))
        }
        .accessibilityElement(children: .combine)
    }

    private func choice(_ index: Int, _ title: String, _ value: KnowledgeRegionChoice, _ file: KnowledgeBase.ConflictFile) -> some View {
        let selected = file.choices[index] == value
        return Button(title) {
            if !selected { knowledge.conflictFile?.choices[index] = value }
        }
        .buttonStyle(ActionStyle(palette: palette, variant: selected ? .primary : .outline, compact: true))
        .accessibilityAddTraits(selected ? .isSelected : [])
    }

    private func draftLabel(_ draft: KnowledgeDraft) -> String {
        switch draft {
        case .current: "keep published"
        case .candidate: "keep this change"
        case .delete: "delete"
        case .content: "edited text"
        case .regions: "region choices"
        }
    }
}
