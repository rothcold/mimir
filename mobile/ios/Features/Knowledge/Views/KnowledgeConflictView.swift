import SwiftUI

/// Resolves a conflict in the product: per region or per file, saved as a server draft.
/// Publish stays disabled until every file is resolved and the final diff was previewed.
struct KnowledgeConflictView: View {
    let workspace: Workspace
    let palette: Palette
    @State private var editingWhole: String?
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
            if let preview = knowledge.resolutionPreview {
                WorkspaceCard(palette: palette) {
                    Text("Final diff against main @ \(shortCommit(conflict.current))").font(.headline).foregroundStyle(palette.foreground)
                    ForEach(preview, id: \.path) { item in
                        Text(verbatim: item.path).font(.caption.monospaced().weight(.semibold)).foregroundStyle(palette.foreground)
                        KnowledgeDiffView(hunks: item.hunks, palette: palette)
                    }
                }
            }
            Text(conflict.ready ? "Every file is resolved. Preview the final diff, then publish." : "Drafts are saved on the server. Resolve every file to publish.")
                .font(.callout).foregroundStyle(palette.mutedForeground)
            HStack(spacing: MeridianSize.space2) {
                Button("Preview diff") { Task { await workspace.previewResolution() } }
                    .buttonStyle(ActionStyle(palette: palette))
                    .disabled(!conflict.ready)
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
        if let editingWhole {
            TextEditor(text: Binding(get: { editingWhole }, set: { self.editingWhole = $0 }))
                .font(.caption.monospaced()).scrollContentBackground(.hidden).frame(minHeight: 160)
                .modifier(InputStyle(palette: palette, focused: false))
                .accessibilityLabel("Resolved text")
            Button("Save draft") { Task { await workspace.resolveConflictFile(.content(content: .inline(text: editingWhole))) } }
                .buttonStyle(ActionStyle(palette: palette, variant: .primary))
        } else {
            Button("Edit") { editingWhole = file.currentText ?? "" }
                .buttonStyle(ActionStyle(palette: palette, compact: true))
        }
    }

    @ViewBuilder private func regions(_ file: KnowledgeBase.ConflictFile) -> some View {
        let resolved = file.choices.compactMap { $0 }.count
        Text("Text · \(resolved) of \(file.regions.count) regions chosen").font(.caption).foregroundStyle(palette.mutedForeground)
        ForEach(Array(file.regions.enumerated()), id: \.offset) { index, region in
            VStack(alignment: .leading, spacing: MeridianSize.space2) {
                InstrumentLabel(text: "Region \(index + 1) of \(file.regions.count)", palette: palette)
                side("Base", file.baseText, region.base)
                side("Current published", file.currentText, region.current)
                side("This change", file.candidateText, region.candidate)
                HStack(spacing: MeridianSize.space2) {
                    choice(index, "Published", .current, file)
                    choice(index, "This change", .candidate, file)
                    choice(index, "Edit", .edited(text: slice(file.currentText, region.current) ?? ""), file)
                }
                if case .edited(let text)? = file.choices[index] {
                    TextEditor(text: Binding(get: { text }, set: { knowledge.conflictFile?.choices[index] = .edited(text: $0) }))
                        .font(.caption.monospaced()).scrollContentBackground(.hidden).frame(minHeight: 96)
                        .modifier(InputStyle(palette: palette, focused: false))
                        .accessibilityLabel("Edited text for region \(index + 1)")
                }
            }
            .padding(.vertical, MeridianSize.space2)
            .overlay(alignment: .top) { palette.border.frame(height: 1) }
        }
        if file.currentText == nil || file.candidateText == nil {
            MeridianAlert(text: "Could not load both versions of this file, so its regions cannot be combined here.", tone: .warning, palette: palette)
        }
        Button("Save draft") {
            guard let text = file.composed else { return }
            Task { await workspace.resolveConflictFile(.content(content: .inline(text: text))) }
        }
        .buttonStyle(ActionStyle(palette: palette, variant: .primary))
        .disabled(file.composed == nil)
        .accessibilityIdentifier("knowledgeSaveDraft")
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
        let selected = switch (file.choices[index], value) {
        case (.current?, .current), (.candidate?, .candidate), (.edited?, .edited): true
        default: false
        }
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
        }
    }
}
