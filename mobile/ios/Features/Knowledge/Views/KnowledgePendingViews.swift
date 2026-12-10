import SwiftUI

struct KnowledgePendingView: View {
    let workspace: Workspace
    let palette: Palette
    private var knowledge: KnowledgeBase { workspace.knowledge }

    var body: some View {
        WorkspaceHeading("Pending", palette: palette, section: "Workspace / Knowledge / Pending")
        Text("Nothing here changes a library until you act.").font(.callout).foregroundStyle(palette.mutedForeground)
        group("Proposals", knowledge.pending.filter { $0.kind == .proposal })
        group("Conflicts", knowledge.pending.filter { $0.kind == .conflict })
        if knowledge.pending.isEmpty { Text("No pending items.").font(.callout).foregroundStyle(palette.mutedForeground) }
        if knowledge.pendingNext != nil {
            Button("Show more") { Task { await workspace.loadMorePending() } }
                .buttonStyle(ActionStyle(palette: palette, variant: .ghost)).disabled(workspace.busy)
        }
    }

    @ViewBuilder private func group(_ title: String, _ items: [KnowledgePendingItem]) -> some View {
        if !items.isEmpty {
            WorkspaceCard(palette: palette) {
                HStack {
                    Text(title).font(.headline).foregroundStyle(palette.foreground).accessibilityAddTraits(.isHeader)
                    MeridianBadge(text: "\(items.count)", emphasized: true, palette: palette)
                }
                ForEach(items) { item in
                    Button {
                        Task { item.kind == .proposal ? await workspace.openProposal(item.id) : await workspace.openConflict(item.id) }
                    } label: {
                        HStack(spacing: MeridianSize.space2) {
                            VStack(alignment: .leading, spacing: MeridianSize.space1) {
                                Text(item.kind == .proposal ? "Proposal from \(item.origin.label)" : "Change by \(item.origin.label)")
                                    .font(.callout.weight(.semibold)).foregroundStyle(palette.foreground)
                                HStack(spacing: MeridianSize.space1) {
                                    MeridianBadge(text: knowledge.libraryName(item.library), emphasized: false, palette: palette)
                                    if item.state == .baselineChanged { MeridianBadge(text: "Baseline changed", emphasized: true, palette: palette) }
                                    if item.state == .draft { MeridianBadge(text: "Draft saved", emphasized: true, palette: palette) }
                                }
                                Text(verbatim: "\(item.paths) \(item.paths == 1 ? "path" : "paths") · \(formattedWorkspaceTime(item.createdAt) ?? "")")
                                    .font(.caption).foregroundStyle(palette.mutedForeground)
                            }
                            Spacer(minLength: 0)
                            Image(systemName: "chevron.right").foregroundStyle(palette.mutedForeground).accessibilityHidden(true)
                        }
                        .frame(minHeight: MeridianSize.touch).contentShape(Rectangle())
                    }
                    .buttonStyle(.plain)
                }
            }
            .disabled(workspace.busy)
        }
    }
}

/// Reviews one proposal. Approval is bound to the proposal and formal commits shown here.
struct KnowledgeProposalView: View {
    let workspace: Workspace
    let palette: Palette
    @State private var expanded: Set<String> = []
    private var knowledge: KnowledgeBase { workspace.knowledge }

    var body: some View {
        if let review = knowledge.proposal {
            WorkspaceHeading("Proposal", palette: palette, section: "Knowledge / Pending / \(knowledge.libraryName(review.library))")
            if review.baselineChanged {
                MeridianAlert(text: "Baseline changed: main moved since this proposal was made. Review the diff against main @ \(shortCommit(review.current)), then approve again.",
                              tone: .warning, palette: palette)
            }
            if review.current.isEmpty {
                Text("This library has no published commit yet. Every file below is new; approving creates main from this proposal.")
                    .font(.callout).foregroundStyle(palette.mutedForeground)
            }
            if review.result == nil {
                MeridianAlert(text: "This proposal conflicts with main @ \(shortCommit(review.current)). It cannot be approved as shown; you can reject it.",
                              tone: .warning, palette: palette)
            }
            WorkspaceCard(palette: palette) {
                fact("Initiator", review.origin.label)
                fact("Target library", knowledge.libraryName(review.library))
                fact("Proposal commit", shortCommit(review.proposal))
                fact("Target baseline", review.current.isEmpty ? "No published commit" : "main @ \(shortCommit(review.current))")
                fact("Submitted", formattedWorkspaceTime(review.createdAt) ?? "")
            }
            WorkspaceCard(palette: palette) {
                InstrumentLabel(text: "main \(shortCommit(review.current)) → \(review.result == nil ? "proposal" : "result") \(shortCommit(review.reviewed))",
                                palette: palette)
                if review.changes.isEmpty { Text("No file changes.").font(.callout).foregroundStyle(palette.mutedForeground) }
                ForEach(review.changes) { change in
                    Button {
                        if expanded.insert(change.path).inserted { Task { await workspace.loadProposalDiff(path: change.path) } }
                        else { expanded.remove(change.path) }
                    } label: {
                        HStack(spacing: MeridianSize.space2) {
                            MeridianBadge(text: change.change.label, emphasized: false, palette: palette)
                            Text(verbatim: change.previous.map { "\($0) → \(change.path)" } ?? change.path)
                                .font(.caption.monospaced()).foregroundStyle(palette.foreground)
                            Spacer(minLength: 0)
                            Image(systemName: expanded.contains(change.path) ? "chevron.down" : "chevron.right").accessibilityHidden(true)
                        }
                        .frame(minHeight: MeridianSize.touch).contentShape(Rectangle())
                    }
                    .buttonStyle(.plain)
                    if expanded.contains(change.path), let hunks = review.diffs[change.path] {
                        KnowledgeDiffView(hunks: hunks, palette: palette)
                    }
                }
            }
            HStack(spacing: MeridianSize.space2) {
                Button("Reject", role: .destructive) { Task { await workspace.decideProposal(approve: false) } }
                    .buttonStyle(ActionStyle(palette: palette))
                Button(review.baselineChanged ? "Approve new diff" : "Approve") { Task { await workspace.decideProposal(approve: true) } }
                    .buttonStyle(ActionStyle(palette: palette, variant: .primary))
                    .disabled(review.result == nil)
                    .accessibilityIdentifier("knowledgeApprove")
            }
            .disabled(workspace.busy)
            if knowledge.decisionLost {
                Text("The decision was sent but its result was not received. Deciding again on the same review cannot apply twice.")
                    .font(.callout).foregroundStyle(palette.mutedForeground)
            }
        }
    }

    private func fact(_ title: String, _ value: String) -> some View {
        HStack(alignment: .firstTextBaseline) {
            Text(title).font(.caption).foregroundStyle(palette.mutedForeground)
            Spacer(minLength: MeridianSize.space2)
            Text(verbatim: value).font(.callout.monospaced()).foregroundStyle(palette.foreground).multilineTextAlignment(.trailing)
        }
        .accessibilityElement(children: .combine)
    }
}

extension KnowledgeChangeKind {
    var label: String {
        switch self {
        case .added: "Added"
        case .modified: "Modified"
        case .deleted: "Deleted"
        case .renamed: "Renamed"
        }
    }
}
