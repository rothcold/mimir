import SwiftUI
import UniformTypeIdentifiers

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

    private enum TimelineAnchor: Hashable { case turn(String), reply(String), latest }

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
    private var presentsModal: Bool { rename != nil || release != nil || composerModal || managesThread }
    private var allowsRead: Bool { foreground && positioned && !presentsModal }
    private var archived: Bool { thread.map { workspace.directory?.isArchived($0) == true } ?? false }
    private var readyReplyTarget: String? {
        guard workspace.threadHistoryLoaded, !workspace.usesHistoryWindow || workspace.historyVerified,
              let target = workspace.replyTarget,
              workspace.turns.contains(where: { $0.id == target && $0.answer != nil }) || !workspace.hasEarlierHistory else { return nil }
        return target
    }

    var body: some View {
        VStack(spacing: 0) {
            header
            VStack(alignment: .leading, spacing: 8) { feedback }
                .padding(.horizontal, 12)
            if workspace.threadHistoryLoaded {
                timeline
            } else {
                Color.clear.overlay(alignment: .topLeading) {
                    if workspace.busy {
                        ProgressView("Loading conversation…").padding(12)
                    }
                }
            }
            if archived {
                Label("Restore this thread and its category before sending a reply.", systemImage: "archivebox")
                    .font(.callout).foregroundStyle(palette.secondary)
                    .frame(maxWidth: .infinity, alignment: .leading)
                    .padding(12)
                    .background(alignment: .top) { palette.line.frame(height: 1) }
            } else if thread != nil {
                MessageComposer(workspace: workspace, palette: palette, scope: .thread(chat),
                                focusChanged: { editingReply = $0 }, presentationChanged: { composerModal = $0 })
            }
        }
        .frame(maxWidth: 560)
        .frame(maxWidth: .infinity)
        .background(palette.thread.ignoresSafeArea(edges: .bottom))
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
            Button(action: back) { threadIcon("chevron.left") }
                .accessibilityLabel("Back")
                .disabled(workspace.busy)
            VStack(alignment: .leading, spacing: 2) {
                if let thread, let category = workspace.directory?.categories.first(where: { $0.id == thread.channel }) {
                    InstrumentLabel(text: archived ? "\(category.name) / Archived" : category.name, palette: palette)
                        .lineLimit(1)
                        .accessibilityIdentifier("threadCategory")
                }
                Text(thread?.title ?? "Thread")
                    .font(.headline).foregroundStyle(palette.title).lineLimit(2)
                    .accessibilityAddTraits(.isHeader)
                    .accessibilityIdentifier("threadHeading")
            }
            .frame(maxWidth: .infinity, alignment: .leading)
            Button { managesThread = true } label: { threadIcon("ellipsis") }
            .accessibilityLabel("Manage thread")
            .disabled(workspace.busy)
        }
        .padding(.horizontal, 4)
        .padding(.vertical, 4)
        .background(palette.directory)
        .overlay(alignment: .bottom) { palette.navigationDivider.frame(height: 1) }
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
        Button("Mark whole thread read", systemImage: "checkmark.circle") {
            managesThread = false
            Task { await workspace.mutate(.readThread(chat: chat), .ok) }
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
                        Text("No messages yet.").font(.callout).foregroundStyle(palette.secondary)
                    }
                    ForEach(workspace.turns) { turn in
                        timelineTurn(turn)
                            .id(TimelineAnchor.turn(turn.id))
                        if turn.id != workspace.turns.last?.id { Rectangle().fill(palette.line).frame(height: 1) }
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
                        threadIcon("arrow.down")
                            .background(palette.input, in: Circle())
                            .overlay { Circle().strokeBorder(palette.border).allowsHitTesting(false) }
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
        if workspace.turns.contains(where: { $0.id == target && $0.answer != nil }) {
            proxy.scrollTo(TimelineAnchor.reply(target), anchor: .top)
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
                                .foregroundStyle(palette.accent)
                                .frame(maxWidth: .infinity, minHeight: 44, alignment: .leading)
                                .padding(.horizontal, 10)
                                .background(palette.panel, in: RoundedRectangle(cornerRadius: 8))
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
                           timestamp: turn.answer != nil ? turn.answeredAt : nil, timestampID: "agentMessageTime") {
                    if turn.state != .answered {
                        Text(stateLabel(turn.state))
                            .font(.caption).foregroundStyle(palette.secondary)
                            .accessibilityIdentifier("turnState-\(turn.state.rawValue)")
                    }
                    if lazyActivity {
                        let opened = workspace.openedActivityTurns.contains(turn.id)
                        Button("Activity", systemImage: opened ? "chevron.down" : "chevron.right") {
                            Task { await workspace.toggleActivity(turnID: turn.id) }
                        }
                        .buttonStyle(ActionStyle(palette: palette))
                        .accessibilityValue(opened ? "Expanded" : "Collapsed")
                        .disabled(workspace.busy || !workspace.historyVerified)
                        if opened { ForEach(updates) { update in updateCard(update) } }
                    } else if turn.answer != nil && !activity.isEmpty {
                        DisclosureGroup {
                            ForEach(activity) { update in updateCard(update) }
                        } label: {
                            Text("Activity (\(activity.count))").font(.callout).frame(minHeight: 44)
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
        .background(update.choices.isEmpty ? palette.panel : palette.warningSurface, in: RoundedRectangle(cornerRadius: 8))
        .overlay(alignment: .leading) { (update.choices.isEmpty ? palette.line : palette.warning).frame(width: 2).padding(.vertical, 6) }
    }

    @ViewBuilder private func updateMetadata(_ update: TurnUpdate) -> some View {
        let approval = !update.choices.isEmpty
        InstrumentLabel(text: approval ? "Approval requested" : update.kind.rawValue,
                        palette: palette, foreground: approval ? palette.warning : palette.secondary)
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

private func threadIcon(_ name: String) -> some View {
    Image(systemName: name).font(.body.weight(.medium))
        .frame(minWidth: 44, minHeight: 44)
        .contentShape(Rectangle())
        .accessibilityHidden(true)
}

func formattedWorkspaceTime(_ seconds: Int64?) -> String? {
    seconds.map { Date(timeIntervalSince1970: TimeInterval($0)).formatted(date: .abbreviated, time: .shortened) }
}

private struct WorkspaceTimestamp: View {
    let seconds: Int64?
    let palette: Palette
    let id: String

    var body: some View {
        if let time = formattedWorkspaceTime(seconds) {
            Text(time).font(.caption2.monospaced()).foregroundStyle(palette.secondary)
                .accessibilityIdentifier(id)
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
    @ViewBuilder let content: Content

    var body: some View {
        HStack(alignment: .top, spacing: 12) {
            ProfileAvatarView(role: role, image: workspace.identityAvatar(role), size: 28, palette: palette)
                .background(alignment: .bottom) { palette.line.frame(width: 1).offset(y: 7) }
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
        Text(workspace.identityName(role)).font(.subheadline.bold()).foregroundStyle(palette.title)
        InstrumentLabel(text: kind, palette: palette)
    }

    private var time: some View { WorkspaceTimestamp(seconds: timestamp, palette: palette, id: timestampID) }
}

struct ProfileAvatarView: View {
    let role: Workspace.IdentityRole
    let image: CGImage?
    let size: CGFloat
    let palette: Palette

    var body: some View {
        let shape = ProfileAvatarShape(role: role)
        ZStack {
            palette.input
            if let image {
                Image(decorative: image, scale: 1).resizable().scaledToFill()
            } else {
                Image(systemName: role == .agent ? "sparkle" : "person")
                    .font(.system(size: size / 2, weight: .medium))
                    .foregroundStyle(role == .agent ? palette.accent : palette.title)
            }
        }
        .frame(width: size, height: size)
        .clipShape(shape)
        .overlay { shape.stroke(palette.border, lineWidth: 1) }
        .accessibilityHidden(true)
    }
}

private struct ProfileAvatarShape: Shape {
    let role: Workspace.IdentityRole

    func path(in rect: CGRect) -> Path {
        guard role == .agent else {
            return RoundedRectangle(cornerRadius: rect.width * 0.22).path(in: rect)
        }
        let shoulder = rect.height / 4
        return Path { path in
            path.addLines([
                CGPoint(x: rect.midX, y: rect.minY), CGPoint(x: rect.maxX, y: rect.minY + shoulder),
                CGPoint(x: rect.maxX, y: rect.maxY - shoulder), CGPoint(x: rect.midX, y: rect.maxY),
                CGPoint(x: rect.minX, y: rect.maxY - shoulder), CGPoint(x: rect.minX, y: rect.minY + shoulder),
            ])
            path.closeSubpath()
        }
    }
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

struct MessageComposer: View {
    let workspace: Workspace
    let palette: Palette
    let scope: Workspace.DraftScope
    var isCurrent = true
    var focusChanged: (Bool) -> Void = { _ in }
    var presentationChanged: (Bool) -> Void = { _ in }
    @Environment(\.scenePhase) private var scenePhase
    @State private var picker = false
    @State private var commands = false
    @State private var unlock = false
    @State private var editorContentHeight: CGFloat = 0
    @FocusState private var focused: Bool
    @ScaledMetric(relativeTo: .body) private var lineHeight: CGFloat = 22

    private var startsThread: Bool { if case .category = scope { true } else { false } }
    private var sendTitle: LocalizedStringKey { startsThread ? "Start thread" : "Send reply" }
    private var draft: Workspace.Draft { workspace.draft(scope) }
    private var pending: Bool { workspace.awaitingReceipt(scope) }
    private var editable: Bool { !pending && !workspace.busy }
    private var canSend: Bool { !workspace.busy && draft.hasContent }

    var body: some View {
        VStack(spacing: 0) {
            if pending {
                InstrumentLabel(text: "Draft recovery", palette: palette, foreground: palette.warning)
                    .frame(maxWidth: .infinity, alignment: .leading)
                    .padding(.horizontal, 8)
                    .padding(.top, 6)
            }
            editor
            if pending {
                HStack {
                    Text("No send receipt. Retry the same message or unlock after checking whether it was queued.")
                        .font(.footnote).foregroundStyle(palette.secondary)
                        .frame(maxWidth: .infinity, alignment: .leading)
                    if scenePhase == .active && !draft.attachments.isEmpty { attachmentMenu }
                }
                .padding(.horizontal, 8)
                retryControls
            } else {
                controls
            }
        }
        .padding(6)
        .background(pending ? palette.warningSurface : palette.input, in: RoundedRectangle(cornerRadius: 12))
        .overlay {
            RoundedRectangle(cornerRadius: 12)
                .strokeBorder(focused ? palette.accent : palette.border, lineWidth: focused ? 2 : 1)
                .allowsHitTesting(false)
        }
        .overlay(alignment: .topLeading) {
            (pending ? palette.warning : palette.accent).frame(width: 40, height: 2)
                .padding(.leading, 12).allowsHitTesting(false)
        }
        .onChange(of: isCurrent) { if !isCurrent { focused = false } }
        .onChange(of: focused) { _, editing in focusChanged(editing) }
        .confirmationDialog("Unlock the draft?", isPresented: $unlock, titleVisibility: .visible) {
            Button("Unlock draft", role: .destructive) { workspace.discardPending(scope) }
        } message: {
            Text("A previous attempt may already be queued. A new send can create a duplicate.")
        }
        .fileImporter(isPresented: $picker, allowedContentTypes: [.item], allowsMultipleSelection: true) { result in
            switch result {
            case .success(let urls): Task { await workspace.attach(urls, scope: scope) }
            case .failure(let error): workspace.report(error)
            }
        }
        .sheet(isPresented: $commands) { commandDirectory }
        .onChange(of: picker || commands || unlock) { _, presented in presentationChanged(presented) }
        .onDisappear {
            focusChanged(false)
            presentationChanged(false)
        }
        .padding(.horizontal, 12)
        .padding(.top, 4)
        .padding(.bottom, 6)
    }

    private var editor: some View {
        TextEditor(text: Binding(get: { draft.text }, set: { workspace.setText($0, scope: scope) }))
            .font(.body)
            .scrollContentBackground(.hidden)
            .padding(.horizontal, 4)
            .frame(height: max(44, min(editorContentHeight + 16, max(100, lineHeight + 16))))
            .background(alignment: .topLeading) {
                Text(verbatim: draft.text + "\u{200B}").font(.body)
                    .fixedSize(horizontal: false, vertical: true)
                    .padding(.horizontal, 9)
                    .hidden()
                    .accessibilityHidden(true)
                    .onGeometryChange(for: CGFloat.self, of: { $0.size.height }) { editorContentHeight = $0 }
            }
            .overlay(alignment: .topLeading) {
                if draft.text.isEmpty {
                    Text(startsThread ? "Write the first message…" : "Write a reply…").foregroundStyle(palette.secondary)
                        .padding(.leading, 9).padding(.top, 8)
                        .allowsHitTesting(false).accessibilityHidden(true)
                }
            }
            .focused($focused)
            .accessibilityLabel(startsThread ? "First message" : "Reply")
            .accessibilityIdentifier("messageEditor")
            .disabled(!editable)
    }

    private var controls: some View {
        ViewThatFits(in: .horizontal) {
            HStack(spacing: 0) {
                composerTools
                Spacer(minLength: 4)
                keyboardDismiss
                sendButton(singleLine: true)
            }
            VStack(alignment: .trailing, spacing: 4) {
                HStack(spacing: 0) {
                    composerTools
                    Spacer(minLength: 0)
                    keyboardDismiss
                }
                sendButton(singleLine: false)
            }
        }
    }

    private var composerTools: some View {
        HStack(spacing: 0) {
            Button { focused = false; picker = true } label: { threadIcon("paperclip") }
                .accessibilityLabel("Attach files")
                .disabled(!editable || draft.attachments.count >= 8)
            Button { focused = false; commands = true } label: { threadIcon("command") }
                .accessibilityLabel("Slash commands")
                .disabled(!editable)
            if scenePhase == .active && !draft.attachments.isEmpty { attachmentMenu }
        }
        .foregroundStyle(palette.accent)
    }

    @ViewBuilder private var keyboardDismiss: some View {
        if focused {
            Button { focused = false } label: { threadIcon("keyboard.chevron.compact.down") }
                .foregroundStyle(palette.accent)
                .accessibilityLabel("Dismiss keyboard")
        }
    }

    private func sendButton(singleLine: Bool) -> some View {
        Button(action: send) {
            Text(sendTitle).font(.callout.weight(.semibold))
                .fixedSize(horizontal: singleLine, vertical: true)
                .padding(.horizontal, 10)
                .frame(minWidth: 44, minHeight: 44)
                .foregroundStyle(canSend ? palette.actionText : palette.secondary)
                .background(canSend ? palette.action : palette.panel, in: RoundedRectangle(cornerRadius: 7))
                .contentShape(Rectangle())
        }
        .disabled(!canSend)
    }

    private var retryControls: some View {
        ViewThatFits(in: .horizontal) {
            HStack { unlockButton; retryButton }
            VStack { unlockButton; retryButton }
        }
    }

    private var unlockButton: some View {
        Button("Unlock draft") { unlock = true }
            .buttonStyle(ActionStyle(palette: palette))
            .disabled(workspace.busy)
    }

    private var retryButton: some View {
        Button("Retry same send", action: send)
            .buttonStyle(ActionStyle(palette: palette, primary: true))
            .disabled(!canSend)
    }

    private var attachmentMenu: some View {
        Menu {
            ForEach(draft.attachments) { file in
                if pending {
                    Text(file.filename)
                } else {
                    Button("Remove \(file.filename)", systemImage: "xmark.circle", role: .destructive) {
                        workspace.removeAttachment(file.id, scope: scope)
                    }
                }
            }
        } label: {
            Label("\(draft.attachments.count)", systemImage: "doc.on.doc")
                .font(.callout)
                .padding(.horizontal, 4)
                .frame(minWidth: 44, minHeight: 44)
                .contentShape(Rectangle())
        }
        .accessibilityLabel("Attached files: \(draft.attachments.count)")
        .accessibilityIdentifier("draftAttachments")
        .disabled(workspace.busy)
    }

    private var commandDirectory: some View {
        WorkspaceSheet(title: "Commands", section: "Draft / Suggestions", palette: palette, done: { commands = false }) {
            if let catalog = workspace.catalog {
                let commands = ordinaryCommands(catalog.commands)
                let skills = ordinaryCommands(catalog.skills)
                if commands.isEmpty && skills.isEmpty { Text("No commands in this catalog.") }
                commandSection("Commands", kind: "Command", items: commands)
                commandSection("Skills", kind: "Skill", items: skills, startingAt: commands.count)
            } else if workspace.busy {
                ProgressView("Loading commands…")
            } else {
                Text("No live slash directory. You can still type a command.")
            }
            Text("Selecting a command replaces the draft text without sending it.")
                .font(.footnote).foregroundStyle(palette.secondary)
        }
        .buttonStyle(SheetRowStyle(palette: palette))
        .presentationDetents([.medium, .large])
        .task { await workspace.fetchCatalog() }
    }

    private func ordinaryCommands(_ items: [String]) -> [String] {
        items.filter { !["approve", "deny"].contains($0.lowercased()) }
    }

    @ViewBuilder private func commandSection(_ title: String, kind: String, items: [String], startingAt: Int = 0) -> some View {
        if !items.isEmpty {
            InstrumentLabel(text: title, palette: palette).accessibilityAddTraits(.isHeader)
            ForEach(Array(items.enumerated()), id: \.element) { index, item in
                Button {
                    workspace.setText("/\(item) ", scope: scope)
                    commands = false
                } label: {
                    HStack(spacing: 10) {
                        InstrumentLabel(text: indexLabel(startingAt + index), palette: palette)
                        VStack(alignment: .leading, spacing: 4) {
                            Text("/\(item)").font(.headline.monospaced()).foregroundStyle(palette.title)
                            Text(kind).font(.caption).foregroundStyle(palette.secondary)
                        }
                        Spacer(minLength: 0)
                        Image(systemName: "chevron.right").accessibilityHidden(true)
                    }
                }
                .accessibilityLabel("/\(item)")
                .accessibilityValue(kind)
                .disabled(!editable)
            }
        }
    }

    private func send() {
        focused = false
        Task { await workspace.send(scope) }
    }
}
