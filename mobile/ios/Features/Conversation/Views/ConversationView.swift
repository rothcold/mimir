import SwiftUI

struct ConversationView<Feedback: View>: View {
    let workspace: Workspace
    let palette: Palette
    let chat: String
    let foreground: Bool
    let back: () -> Void
    let edgeBack: (WorkspaceBackGesture) -> Void
    @ViewBuilder let feedback: Feedback
    @State private var rename: EditName?
    @State private var managesThread = false
    @State private var movingThread = false
    @State private var release: Turn?
    @State private var composerModal = false
    @State private var editingReply = false
    @State private var positioned = false
    @State private var followsLatest = true
    @State private var atLatest = true
    @State private var userScrolling = false
    @State private var scrollPosition = ScrollPosition()
    @State private var scrollOffsetY: CGFloat = 0
    @State private var visibleTurnFrames: [String: CGRect] = [:]
    @State private var prependAnchor: PrependAnchor?

    private struct PrependAnchor {
        let id: String
        let firstID: String
        let minY: CGFloat
        let offsetY: CGFloat
    }

    private struct TurnGeometry: Equatable {
        let frame: CGRect
        let visible: Bool
        let firstID: String?
    }

    private enum TimelineAnchor: Hashable { case turn(String), agent(String), reply(String), latest }

    private struct TimelineGeometry: Equatable {
        let content: CGFloat
        let viewport: CGFloat
        let offset: CGFloat
        let bottom: CGFloat

        init(_ geometry: ScrollGeometry) {
            content = geometry.contentSize.height
            viewport = geometry.containerSize.height
            offset = geometry.contentOffset.y
            bottom = geometry.contentSize.height + geometry.contentInsets.bottom - geometry.visibleRect.maxY
        }

        var atLatest: Bool { bottom <= 24 }
    }

    private var thread: DirectoryThread? { workspace.directory?.threads.first { $0.id == chat } }
    private var agentChat: AgentConversation? { workspace.multiAgent ? workspace.agents.chat(chat) : nil }
    private var presentsModal: Bool { rename != nil || release != nil || composerModal || managesThread }
    private var allowsRead: Bool { foreground && positioned && !presentsModal }
    private var archived: Bool { thread.map { workspace.directory?.isArchived($0) == true } ?? false }
    private var readyReplyTarget: Workspace.ReplyTarget? {
        guard workspace.threadHistoryLoaded, !workspace.usesHistoryWindow || workspace.historyVerified,
              let target = workspace.replyTarget,
              workspace.turns.contains(where: { $0.id == target.id && $0.answer != nil }) || !workspace.hasEarlierHistory else { return nil }
        return target
    }

    var body: some View {
        VStack(spacing: 0) {
            header
            VStack(alignment: .leading, spacing: 8) { feedback }
                .padding(.horizontal, MeridianSize.space4)
            if workspace.threadHistoryLoaded {
                if workspace.multiAgent {
                    AgentTimelineView(workspace: workspace, palette: palette, chat: chat, foreground: foreground && !presentsModal)
                } else { timeline }
            } else {
                Color.clear.overlay(alignment: .topLeading) {
                    if workspace.busy {
                        ProgressView("Loading conversation…").padding(12)
                    }
                }
            }
            if workspace.multiAgent { AgentWorkBar(workspace: workspace, palette: palette) }
            if archived {
                Label("Restore this thread and its category before sending a reply.", systemImage: "archivebox")
                    .font(.callout).foregroundStyle(palette.mutedForeground)
                    .frame(maxWidth: .infinity, alignment: .leading)
                    .padding(MeridianSize.space4)
                    .background(alignment: .top) { palette.border.frame(height: 1) }
            } else if let agentChat, workspace.agents.active(agentChat.members).isEmpty {
                VStack(alignment: .leading, spacing: MeridianSize.space2) {
                    if let dmID = agentChat.dm {
                        let peer = workspace.agents.agent(dmID)
                        let notice = peer?.status == .deleted
                            ? "\(peer?.displayName ?? "This agent") was deleted. You can still read this DM."
                            : "Read-only direct message. This agent is not currently active."
                        Text(notice).font(.callout).foregroundStyle(palette.mutedForeground)
                    } else {
                        Text("Read-only thread. Add an active agent to reply.")
                            .font(.callout).foregroundStyle(palette.mutedForeground)
                        Button("Add agent", systemImage: "person.badge.plus") { managesThread = true }
                            .buttonStyle(ActionStyle(palette: palette, variant: .primary))
                    }
                }
                .frame(maxWidth: .infinity, alignment: .leading)
                .padding(MeridianSize.space4)
                .background(alignment: .top) { palette.border.frame(height: 1) }
            } else if agentChat != nil || thread != nil {
                MessageComposer(workspace: workspace, palette: palette, scope: .thread(chat),
                                focusChanged: { editingReply = $0 }, presentationChanged: { composerModal = $0 })
            }
        }
        .frame(maxWidth: 560)
        .frame(maxWidth: .infinity)
        .background(palette.background.ignoresSafeArea(edges: .bottom))
        .modifier(WorkspaceEdgeBack(workspace: workspace, panel: .thread(chat),
                                    blocked: presentsModal || editingReply, gesture: edgeBack))
        .sheet(isPresented: $managesThread, onDismiss: {
            movingThread = false
            rename = nil
        }) {
            threadManagement
        }
        .onChange(of: allowsRead) { _, allowed in if !allowed { workspace.suspendReadReceipts() } }
    }

    private var header: some View {
        HStack(spacing: 4) {
            Button(action: back) { MeridianIcon(systemName: "chevron.left") }
                .accessibilityLabel("Back")
                .disabled(workspace.busy)
            VStack(alignment: .leading, spacing: 2) {
                if let thread, let category = workspace.directory?.categories.first(where: { $0.id == thread.channel }) {
                    InstrumentLabel(text: archived ? "\(category.name) / Archived" : category.name, palette: palette)
                        .lineLimit(1)
                        .accessibilityIdentifier("threadCategory")
                }
                if let dm = workspace.agents.agent(agentChat?.dm) {
                    InstrumentLabel(text: "Direct Message / \(dm.availability)", palette: palette)
                }
                Text(agentChat.map(workspace.agents.title) ?? thread?.title ?? "Thread")
                    .font(.headline).foregroundStyle(palette.foreground).lineLimit(2)
                    .accessibilityAddTraits(.isHeader)
                    .accessibilityIdentifier("threadHeading")
            }
            .frame(maxWidth: .infinity, alignment: .leading)
            if let agentChat, agentChat.dm == nil {
                let agents = workspace.agents.active(agentChat.members)
                Button { managesThread = true } label: {
                    HStack(spacing: -4) {
                        ForEach(agents.prefix(2)) { agent in
                            AgentLabel(workspace: workspace, palette: palette, agent: agent, compact: true, avatarOnly: true)
                        }
                        if agents.isEmpty { MeridianIcon(systemName: "person.badge.plus") }
                        if agents.count > 2 { Text("+\(agents.count - 2)").font(.caption.bold()).padding(.leading, 6) }
                    }.frame(minWidth: 44, minHeight: 44)
                }.accessibilityLabel("Members: " + agents.map(\.label).joined(separator: ", "))
            }
            if workspace.entryUnread?.isEmpty == false {
                Button("First unread") { Task { await workspace.jumpToFirstUnread() } }
                    .buttonStyle(ActionStyle(palette: palette, variant: .ghost, compact: true, fillsWidth: false))
                    .lineLimit(2)
                    .layoutPriority(1)
                    .accessibilityHint("Jumps to the first reply that was unread when you opened this thread")
                    .disabled(workspace.busy || !workspace.threadHistoryLoaded || (workspace.usesHistoryWindow && !workspace.historyVerified))
            }
            Button { managesThread = true } label: { MeridianIcon(systemName: "ellipsis") }
            .accessibilityLabel("Manage thread")
            .disabled(workspace.busy)
        }
        .padding(.horizontal, MeridianSize.space2)
        .padding(.vertical, MeridianSize.space1)
        .background(palette.sidebar)
        .overlay(alignment: .bottom) { palette.border.frame(height: 1) }
    }

    private var threadManagement: some View {
        WorkspaceSheet(title: movingThread ? "Move thread" : "Manage thread", section: "Thread / Options",
                       palette: palette, done: { managesThread = false }) {
            Group {
                if movingThread {
                    Button("Manage thread", systemImage: "chevron.left") { movingThread = false }
                    ForEach(moveTargets) { category in
                        Button(category.name, systemImage: "folder") {
                            managesThread = false
                            Task { await workspace.mutate(.moveThread(id: chat, channel: category.id), .threadMoved) }
                        }
                    }
                } else {
                    Button("Refresh conversation", systemImage: "arrow.clockwise") {
                        managesThread = false
                        Task { await workspace.refresh() }
                    }
                    if let agentChat {
                        if agentChat.dm != nil {
                            DMOptions(workspace: workspace, chat: agentChat) { managesThread = false }
                        } else {
                            AgentMembership(workspace: workspace, palette: palette, chat: agentChat) { managesThread = false }
                        }
                        if workspace.inbox.contains(where: { $0.chat == chat && $0.unread }) || workspace.entryUnread?.isEmpty == false {
                            Button("Mark whole thread read", systemImage: "checkmark.circle") {
                                managesThread = false
                                Task { await workspace.agentMutation(.readThread(chat)) }
                            }
                        }
                    }
                    if let thread { threadActions(thread) }
                }
            }
            .disabled(workspace.busy)
        }
        .buttonStyle(SheetRowStyle(palette: palette))
        .presentationDetents([.medium, .large])
    }

    private var moveTargets: [DirectoryCategory] {
        workspace.directory?.categories.filter { !$0.archived && $0.id != thread?.channel } ?? []
    }

    @ViewBuilder private func threadActions(_ thread: DirectoryThread) -> some View {
        Button("Rename thread", systemImage: "pencil") {
            rename = EditName(title: "Rename thread", value: thread.title) { title in
                await workspace.mutate(.renameThread(id: chat, title: title), .threadRenamed)
            }
        }
        .editName($rename)
        if !archived {
            Button("Move thread", systemImage: "folder") { movingThread = true }
                .disabled(moveTargets.isEmpty)
        }
        Button(thread.archived ? "Restore thread" : "Archive thread", systemImage: "archivebox") {
            managesThread = false
            Task { await workspace.mutate(.archiveThread(id: chat, archived: !thread.archived), .archived) }
        }
        if !workspace.multiAgent {
            Button("Mark whole thread read", systemImage: "checkmark.circle") {
                managesThread = false
                Task { await workspace.mutate(.readThread(chat: chat), .ok) }
            }
        }
    }

    private var timeline: some View {
        ScrollViewReader { proxy in
            ScrollView {
                VStack(alignment: .leading, spacing: 12) {
                    if workspace.usesHistoryWindow && workspace.hasEarlierHistory {
                        Button(workspace.loadingEarlierHistory ? "Loading earlier messages…" : "Load earlier messages") {
                            loadEarlierPreservingPosition()
                        }
                        .buttonStyle(ActionStyle(palette: palette))
                        .disabled(workspace.busy || workspace.loadingEarlierHistory)
                        .accessibilityIdentifier("loadEarlierHistory")
                    }
                    if workspace.turns.isEmpty {
                        Text("No messages yet.").font(.callout).foregroundStyle(palette.mutedForeground)
                    }
                    ForEach(workspace.turns) { turn in
                        timelineTurn(turn)
                            .id(TimelineAnchor.turn(turn.id))
                        if turn.id != workspace.turns.last?.id { Rectangle().fill(palette.border).frame(height: 1) }
                    }
                    Color.clear.frame(height: 1).accessibilityHidden(true).id(TimelineAnchor.latest)
                }
                .padding(.horizontal, 12)
                .padding(.top, 12)
                .padding(.bottom, 4)
                .frame(maxWidth: .infinity, alignment: .leading)
            }
            .accessibilityIdentifier("threadTimeline")
            .scrollDismissesKeyboard(.interactively)
            .scrollPosition($scrollPosition)
            .defaultScrollAnchor(.bottom, for: .initialOffset)
            .defaultScrollAnchor(.top, for: .alignment)
            .onScrollPhaseChange { _, phase, context in
                let moving = phase == .interacting || phase == .decelerating
                if moving || (userScrolling && phase == .idle) {
                    followsLatest = TimelineGeometry(context.geometry).atLatest
                }
                userScrolling = moving
            }
            .onScrollGeometryChange(for: TimelineGeometry.self, of: TimelineGeometry.init) { old, new in
                guard new.viewport > 0 else { return }
                scrollOffsetY = new.offset
                atLatest = new.atLatest
                if !positioned {
                    positioned = true
                    if !positionReplyTarget(proxy) { proxy.scrollTo(TimelineAnchor.latest, anchor: .bottom) }
                } else if userScrolling {
                    followsLatest = new.atLatest
                } else if followsLatest && (old.content != new.content || old.viewport != new.viewport) {
                    // Keep the end in view on finals, activity growth, and keyboard/viewport changes.
                    proxy.scrollTo(TimelineAnchor.latest, anchor: .bottom)
                }
            }
            .onChange(of: readyReplyTarget) {
                if positioned { _ = positionReplyTarget(proxy) }
            }
            .overlay(alignment: .bottomTrailing) {
                if (!atLatest || !workspace.historyIncludesLatest) && positioned {
                    Button {
                        Task {
                            if !workspace.historyIncludesLatest { await workspace.jumpToLatestHistory() }
                            followsLatest = true
                            proxy.scrollTo(TimelineAnchor.latest, anchor: .bottom)
                        }
                    } label: {
                        MeridianIcon(systemName: "arrow.down")
                            .background(palette.field, in: Circle())
                            .overlay { Circle().strokeBorder(palette.input).allowsHitTesting(false) }
                    }
                    .accessibilityLabel("Latest message")
                    .accessibilityHint("Scrolls to the end of this conversation")
                    .padding(12)
                }
            }
            .onDisappear {
                positioned = false
                followsLatest = true
                atLatest = true
                userScrolling = false
                visibleTurnFrames.removeAll()
                prependAnchor = nil
            }
        }
    }

    private func positionReplyTarget(_ proxy: ScrollViewProxy) -> Bool {
        guard let target = readyReplyTarget else { return false }
        if workspace.turns.contains(where: { $0.id == target.id && $0.answer != nil }) {
            switch target {
            case .inbox(let id): proxy.scrollTo(TimelineAnchor.reply(id), anchor: .top)
            case .firstUnread(let id): proxy.scrollTo(TimelineAnchor.agent(id), anchor: .top)
            }
            followsLatest = false
            workspace.consumeReplyTarget()
            return true
        }
        if workspace.threadHistoryLoaded && (!workspace.usesHistoryWindow || (workspace.historyVerified && !workspace.hasEarlierHistory)) {
            workspace.consumeReplyTarget()
        }
        return false
    }

    private func loadEarlierPreservingPosition() {
        let firstID = workspace.turns.first?.id
        if let firstID, let anchor = workspace.turns.first(where: { (visibleTurnFrames[$0.id]?.maxY ?? 0) > 0 }),
           let frame = visibleTurnFrames[anchor.id] {
            prependAnchor = PrependAnchor(id: anchor.id, firstID: firstID, minY: frame.minY, offsetY: scrollOffsetY)
        }
        followsLatest = false
        Task {
            await workspace.loadEarlierHistory()
            if workspace.turns.first?.id == firstID { prependAnchor = nil }
        }
    }

    @ViewBuilder private func timelineTurn(_ turn: Turn) -> some View {
        if workspace.usesHistoryWindow {
            let firstID = workspace.turns.first?.id
            let isAnchor = turn.id == prependAnchor?.id
            turnMessages(turn)
                .onGeometryChange(for: TurnGeometry?.self) { geometry in
                    let frame = geometry.frame(in: .scrollView)
                    let height = geometry.bounds(of: .scrollView)?.height ?? 0
                    let visible = frame.maxY > 0 && frame.minY < height
                    guard visible || isAnchor else { return nil }
                    return TurnGeometry(frame: frame, visible: visible, firstID: firstID)
                } action: { geometry in
                    visibleTurnFrames[turn.id] = geometry.flatMap { $0.visible ? $0.frame : nil }
                    if let anchor = prependAnchor, anchor.id == turn.id, let geometry, geometry.firstID != anchor.firstID {
                        prependAnchor = nil
                        // Add the anchor's change in content coordinates to the original offset.
                        let shift = (scrollOffsetY + geometry.frame.minY) - (anchor.offsetY + anchor.minY)
                        scrollPosition.scrollTo(y: max(0, anchor.offsetY + shift))
                    }
                }
                .onDisappear { visibleTurnFrames[turn.id] = nil }
        } else {
            turnMessages(turn)
        }
    }

}

private extension ConversationView {
    func turnMessages(_ turn: Turn) -> some View {
        VStack(alignment: .leading, spacing: 12) {
            if !turn.text.isEmpty || !turn.attachments.isEmpty {
                MessageRow(workspace: workspace, role: .owner, kind: "Message", palette: palette,
                           timestamp: turn.sentAt, timestampID: "ownerMessageTime") {
                    if !turn.text.isEmpty { Text(verbatim: turn.text).textSelection(.enabled) }
                    ForEach(turn.attachments) { file in
                        Button {
                            Task { await workspace.download(file.id) }
                        } label: {
                            Label("Open \(file.filename)", systemImage: "paperclip")
                                .font(.callout).multilineTextAlignment(.leading)
                                .foregroundStyle(palette.accentForeground)
                                .frame(maxWidth: .infinity, minHeight: 44, alignment: .leading)
                                .padding(.horizontal, 10)
                                .background(palette.card, in: RoundedRectangle(cornerRadius: MeridianSize.radiusControl))
                                .contentShape(Rectangle())
                        }
                        .disabled(workspace.busy)
                    }
                }
            }
            let updates = workspace.updates[turn.id] ?? []
            let activity = updates.filter { $0.choices.isEmpty }
            let lazyActivity = workspace.usesHistoryWindow && workspace.hasActivity(turnID: turn.id) &&
                (turn.answer != nil || turn.state == .released || turn.state == .answered)
            if turn.state != .answered || !updates.isEmpty || turn.answer != nil || lazyActivity {
                MessageRow(workspace: workspace, role: .agent,
                           kind: turn.answer != nil ? "Reply" : updates.isEmpty ? "Turn state" : "Activity", palette: palette,
                           timestamp: turn.answer != nil ? turn.answeredAt : nil, timestampID: "agentMessageTime",
                           unread: turn.answer != nil && workspace.entryUnread?.contains(turn.id) == true) {
                    if turn.state != .answered {
                        Text(stateLabel(turn.state))
                            .font(.caption).foregroundStyle(palette.mutedForeground)
                            .accessibilityIdentifier("turnState-\(turn.state.rawValue)")
                    }
                    if lazyActivity {
                        let opened = workspace.openedActivityTurns.contains(turn.id)
                        Button {
                            Task { await workspace.toggleActivity(turnID: turn.id) }
                        } label: { MeridianDisclosureLabel(title: "Activity", expanded: opened, palette: palette) }
                        .buttonStyle(.plain)
                        .accessibilityValue(opened ? "Expanded" : "Collapsed")
                        .disabled(workspace.busy || !workspace.historyVerified)
                        if opened { ForEach(updates) { update in updateCard(update) } }
                    } else if turn.answer != nil && !activity.isEmpty {
                        DisclosureGroup(isExpanded: Binding(
                            get: { workspace.openedActivityTurns.contains(turn.id) },
                            set: { expanded in
                                if expanded { workspace.openedActivityTurns.insert(turn.id) }
                                else { workspace.openedActivityTurns.remove(turn.id) }
                            }
                        )) {
                            ForEach(activity) { update in updateCard(update) }
                        } label: {
                            MeridianDisclosureLabel(title: "Activity (\(activity.count))", palette: palette)
                        }
                        ForEach(updates.filter { !$0.choices.isEmpty }) { update in updateCard(update) }
                    } else {
                        ForEach(updates) { update in updateCard(update) }
                    }
                    if turn.state == .unknown {
                        Button("Stop waiting for this turn", role: .destructive) { release = turn }
                            .buttonStyle(ActionStyle(palette: palette))
                            .disabled(workspace.busy || (workspace.usesHistoryWindow && !workspace.historyVerified))
                            .confirmationDialog("Release this turn?", isPresented: Binding(
                                get: { release?.id == turn.id }, set: { if !$0 { release = nil } }
                            ), titleVisibility: .visible) {
                                Button("Stop waiting", role: .destructive) {
                                    Task { await workspace.releaseTurn(chat: chat, id: turn.id) }
                                }
                            } message: {
                                Text("This unblocks the queue. It doesn’t cancel, replay, or move a late reply.")
                            }
                    }
                    if let answer = turn.answer {
                        FinalReply(workspace: workspace, chat: chat, turn: turn.id, answer: answer,
                                   eligible: allowsRead && (!workspace.usesHistoryWindow || workspace.historyVerified))
                            .id(TimelineAnchor.reply(turn.id))
                    }
                }
                .id(TimelineAnchor.agent(turn.id))
            }
        }
        .frame(maxWidth: .infinity, alignment: .leading)
    }

    private func updateCard(_ update: TurnUpdate) -> some View {
        VStack(alignment: .leading, spacing: 8) {
            ViewThatFits(in: .horizontal) {
                HStack(alignment: .firstTextBaseline, spacing: 12) { updateMetadata(update) }
                VStack(alignment: .leading, spacing: 4) { updateMetadata(update) }
            }
            let approval = !update.choices.isEmpty
            Text(verbatim: update.text).font(.callout).textSelection(.enabled)
            if approval {
                ViewThatFits(in: .horizontal) {
                    HStack { approvalChoices(update, singleLine: true) }
                    VStack { approvalChoices(update, singleLine: false) }
                }
            }
        }
        .padding(10)
        .frame(maxWidth: .infinity, alignment: .leading)
        .background(update.choices.isEmpty ? palette.card : palette.warningSurface, in: RoundedRectangle(cornerRadius: MeridianSize.radiusControl))
        .overlay(alignment: .leading) { (update.choices.isEmpty ? palette.border : palette.warning).frame(width: 2).padding(.vertical, 6) }
    }

    @ViewBuilder private func updateMetadata(_ update: TurnUpdate) -> some View {
        let approval = !update.choices.isEmpty
        InstrumentLabel(text: approval ? "Approval requested" : update.kind.rawValue,
                        palette: palette, foreground: approval ? palette.warning : palette.mutedForeground)
        WorkspaceTimestamp(seconds: update.recordedAt, palette: palette, id: "activityTime")
    }

    private func approvalChoices(_ update: TurnUpdate, singleLine: Bool) -> some View {
        ForEach(update.choices) { choice in
            Button {
                Task { await workspace.decide(chat: chat, id: update.id, choice: choice) }
            } label: {
                Text(choice.label).fixedSize(horizontal: singleLine, vertical: true)
            }
            .buttonStyle(ActionStyle(palette: palette))
            .disabled(workspace.busy)
        }
    }

    private func stateLabel(_ state: Turn.State) -> String {
        switch state {
        case .queued: "Queued"
        case .reserved: "Reserved by backend"
        case .accepted: "Accepted by backend"
        case .unknown: "Delivery unknown · queue paused"
        case .released: "Released from queue"
        case .answered: "Answered"
        }
    }
}

private struct MessageRow<Content: View>: View {
    let workspace: Workspace
    let role: Workspace.IdentityRole
    let kind: String
    let palette: Palette
    let timestamp: Int64?
    let timestampID: String
    var unread = false
    @ViewBuilder let content: Content

    var body: some View {
        HStack(alignment: .top, spacing: 12) {
            ProfileAvatarView(role: role, image: workspace.identityAvatar(role), size: 28, palette: palette)
                .background(alignment: .bottom) { palette.border.frame(width: 1).offset(y: 7) }
            VStack(alignment: .leading, spacing: 6) {
                ViewThatFits(in: .horizontal) {
                    HStack(alignment: .firstTextBaseline, spacing: 8) { nameAndKind; time }
                    VStack(alignment: .leading, spacing: 2) {
                        HStack(alignment: .firstTextBaseline, spacing: 8) { nameAndKind }
                        time
                    }
                    VStack(alignment: .leading, spacing: 4) { nameAndKind; time }
                }
                content
            }
            .frame(maxWidth: .infinity, alignment: .leading)
        }
    }

    @ViewBuilder private var nameAndKind: some View {
        Text(workspace.identityName(role)).font(.subheadline.bold()).foregroundStyle(palette.foreground)
        InstrumentLabel(text: kind, palette: palette)
        if unread {
            MeridianBadge(text: "Unread", emphasized: true, palette: palette)
                .accessibilityIdentifier("unreadReply")
        }
    }

    private var time: some View { WorkspaceTimestamp(seconds: timestamp, palette: palette, id: timestampID) }
}

private struct FinalReply: View {
    let workspace: Workspace
    let chat: String
    let turn: String
    let answer: String
    let eligible: Bool
    @State private var visible = false

    var body: some View {
        Text((try? AttributedString(markdown: answer, options: .init(interpretedSyntax: .inlineOnlyPreservingWhitespace)))
             ?? AttributedString(answer))
            .textSelection(.enabled)
            .environment(\.openURL, OpenURLAction { url in
                ["http", "https"].contains(url.scheme?.lowercased() ?? "") ? .systemAction : .discarded
            })
            .accessibilityIdentifier("finalReply")
            .onGeometryChange(for: Bool.self) { geometry in
                let frame = geometry.frame(in: .scrollView)
                let viewport = geometry.bounds(of: .scrollView) ?? .zero
                let seen = frame.intersection(CGRect(origin: .zero, size: viewport.size))
                return frame.height > 0 && seen.height >= min(48, frame.height / 2)
            } action: { visible = $0 }
            .task(id: eligible && visible) {
                guard eligible && visible else { workspace.markVisible(chat: chat, turn: turn, visible: false); return }
                do { try await Task.sleep(for: .milliseconds(600)) } catch { return }
                workspace.markVisible(chat: chat, turn: turn, visible: true)
            }
            .onDisappear { workspace.markVisible(chat: chat, turn: turn, visible: false) }
    }
}
