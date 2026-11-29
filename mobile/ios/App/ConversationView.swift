import SwiftUI
import UniformTypeIdentifiers

struct ConversationView<Feedback: View>: View {
    let workspace: Workspace
    let palette: Palette
    let chat: String
    let foreground: Bool
    @ViewBuilder let feedback: Feedback
    @State private var rename: EditName?
    @State private var release: Turn?
    @State private var composerModal = false
    @State private var positioned = false
    @State private var followsLatest = true
    @State private var atLatest = true
    @State private var userScrolling = false

    private enum TimelineAnchor: Hashable { case reply(String), latest }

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
    private var allowsRead: Bool { foreground && positioned && rename == nil && release == nil && !composerModal }
    private var archived: Bool { thread.map { workspace.directory?.isArchived($0) == true } ?? false }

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
                MessageComposer(workspace: workspace, palette: palette, scope: .thread(chat)) { composerModal = $0 }
            }
        }
        .frame(maxWidth: 560)
        .frame(maxWidth: .infinity)
        .background(palette.thread.ignoresSafeArea(edges: .bottom))
        .editName($rename)
        .onChange(of: allowsRead) { _, allowed in if !allowed { workspace.suspendReadReceipts() } }
    }

    private var header: some View {
        HStack(spacing: 4) {
            Button { Task { await workspace.backFromThread() } } label: { threadIcon("chevron.left") }
                .accessibilityLabel("Back")
                .disabled(workspace.busy)
            VStack(alignment: .leading, spacing: 2) {
                if let thread, let category = workspace.directory?.categories.first(where: { $0.id == thread.channel }) {
                    Text(archived ? "\(category.name) · Archived" : category.name)
                        .font(.caption).foregroundStyle(palette.secondary).lineLimit(1)
                }
                Text(thread?.title ?? "Thread")
                    .font(.headline).foregroundStyle(palette.title).lineLimit(2)
                    .accessibilityAddTraits(.isHeader)
            }
            .frame(maxWidth: .infinity, alignment: .leading)
            .accessibilityIdentifier("threadHeading")
            Menu {
                if let thread { threadActions(thread) }
                Button("Refresh conversation", systemImage: "arrow.clockwise") { Task { await workspace.refresh() } }
            } label: {
                threadIcon("ellipsis.circle")
            }
            .accessibilityLabel("Manage thread")
            .disabled(workspace.busy)
        }
        .padding(.horizontal, 4)
        .padding(.vertical, 4)
        .background(alignment: .bottom) { palette.line.frame(height: 1) }
    }

    @ViewBuilder private func threadActions(_ thread: DirectoryThread) -> some View {
        Button("Rename thread", systemImage: "pencil") {
            rename = EditName(title: "Rename thread", value: thread.title) { title in
                await workspace.mutate(.renameThread(id: chat, title: title), .threadRenamed)
            }
        }
        if !archived {
            let categories = workspace.directory?.categories.filter { !$0.archived && $0.id != thread.channel } ?? []
            Menu("Move thread", systemImage: "folder") {
                ForEach(categories) { category in
                    Button(category.name) {
                        Task { await workspace.mutate(.moveThread(id: chat, channel: category.id), .threadMoved) }
                    }
                }
            }
            .disabled(categories.isEmpty)
        }
        Button(thread.archived ? "Restore thread" : "Archive thread", systemImage: "archivebox") {
            Task { await workspace.mutate(.archiveThread(id: chat, archived: !thread.archived), .archived) }
        }
        Button("Mark whole thread read", systemImage: "checkmark.circle") {
            Task { await workspace.mutate(.readThread(chat: chat), .ok) }
        }
    }

    private var timeline: some View {
        ScrollViewReader { proxy in
            ScrollView {
                VStack(alignment: .leading, spacing: 12) {
                    if workspace.turns.isEmpty {
                        Text("No messages yet.").font(.callout).foregroundStyle(palette.secondary)
                    }
                    ForEach(workspace.turns) { turn in
                        turnMessages(turn)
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
                atLatest = new.atLatest
                if !positioned {
                    positioned = true
                    if let target = workspace.replyTarget {
                        workspace.consumeReplyTarget()
                        if workspace.turns.contains(where: { $0.id == target && $0.answer != nil }) {
                            followsLatest = false
                            proxy.scrollTo(TimelineAnchor.reply(target), anchor: .top)
                            return
                        }
                    }
                    proxy.scrollTo(TimelineAnchor.latest, anchor: .bottom)
                } else if userScrolling {
                    followsLatest = new.atLatest
                } else if followsLatest && (old.content != new.content || old.viewport != new.viewport) {
                    // Keep the end in view on finals, activity growth, and keyboard/viewport changes.
                    proxy.scrollTo(TimelineAnchor.latest, anchor: .bottom)
                }
            }
            .overlay(alignment: .bottomTrailing) {
                if !atLatest && positioned {
                    Button {
                        followsLatest = true
                        proxy.scrollTo(TimelineAnchor.latest, anchor: .bottom)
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
            }
        }
    }

    private func turnMessages(_ turn: Turn) -> some View {
        VStack(alignment: .leading, spacing: 12) {
            if !turn.text.isEmpty || !turn.attachments.isEmpty {
                MessageRow("You", icon: "person", palette: palette) {
                    if !turn.text.isEmpty { Text(verbatim: turn.text).textSelection(.enabled) }
                    ForEach(turn.attachments) { file in
                        Button {
                            Task { await workspace.download(file.id) }
                        } label: {
                            Label("Open \(file.filename)", systemImage: "paperclip")
                                .font(.callout).multilineTextAlignment(.leading)
                                .frame(minHeight: 44, alignment: .leading)
                                .contentShape(Rectangle())
                        }
                        .disabled(workspace.busy)
                    }
                }
            }
            let updates = workspace.updates[turn.id] ?? []
            let activity = updates.filter { $0.choices.isEmpty }
            if turn.state != .answered || !updates.isEmpty || turn.answer != nil {
                MessageRow("Agent", icon: "sparkle", palette: palette, agent: true) {
                    if turn.state != .answered {
                        Text(stateLabel(turn.state))
                            .font(.caption).foregroundStyle(palette.secondary)
                            .accessibilityIdentifier("turnState-\(turn.state.rawValue)")
                    }
                    if turn.answer != nil && !activity.isEmpty {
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
                            .buttonStyle(ActionStyle(palette: palette)).disabled(workspace.busy)
                            .confirmationDialog("Release this turn?", isPresented: Binding(
                                get: { release?.id == turn.id }, set: { if !$0 { release = nil } }
                            ), titleVisibility: .visible) {
                                Button("Stop waiting", role: .destructive) {
                                    Task { await workspace.mutate(.releaseTurn(chat: chat, id: turn.id), .ok) }
                                }
                            } message: {
                                Text("This unblocks the queue. It doesn’t cancel, replay, or move a late reply.")
                            }
                    }
                    if let answer = turn.answer {
                        FinalReply(workspace: workspace, chat: chat, turn: turn.id, answer: answer, eligible: allowsRead)
                            .id(TimelineAnchor.reply(turn.id))
                    }
                }
            }
        }
        .frame(maxWidth: .infinity, alignment: .leading)
    }

    private func updateCard(_ update: TurnUpdate) -> some View {
        VStack(alignment: .leading, spacing: 6) {
            Text(update.choices.isEmpty ? update.kind.rawValue.capitalized : "Approval requested")
                .font(.caption.bold()).foregroundStyle(palette.secondary)
            Text(verbatim: update.text).font(.callout).textSelection(.enabled)
            ForEach(update.choices) { choice in
                Button(choice.label) { Task { await workspace.decide(chat: chat, id: update.id, choice: choice) } }
                    .buttonStyle(ActionStyle(palette: palette)).disabled(workspace.busy)
            }
        }
        .padding(.vertical, 4)
        .padding(.leading, 8)
        .overlay(alignment: .leading) { palette.line.frame(width: 2) }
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

private struct MessageRow<Content: View>: View {
    let name: String
    let icon: String
    let palette: Palette
    let agent: Bool
    @ViewBuilder let content: Content

    init(_ name: String, icon: String, palette: Palette, agent: Bool = false, @ViewBuilder content: () -> Content) {
        self.name = name
        self.icon = icon
        self.palette = palette
        self.agent = agent
        self.content = content()
    }

    var body: some View {
        HStack(alignment: .top, spacing: 9) {
            Image(systemName: icon).font(.system(size: 14, weight: .medium))
                .frame(width: 28, height: 28)
                .foregroundStyle(agent ? palette.accent : palette.title)
                .background(agent ? palette.active : palette.navigation, in: RoundedRectangle(cornerRadius: 7))
                .accessibilityHidden(true)
            VStack(alignment: .leading, spacing: 4) {
                Text(name).font(.subheadline.bold()).foregroundStyle(palette.title)
                content
            }
            .frame(maxWidth: .infinity, alignment: .leading)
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
    var presentationChanged: (Bool) -> Void = { _ in }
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
            editor
            if pending {
                HStack {
                    Text("No send receipt. Retry the same message or unlock after checking whether it was queued.")
                        .font(.footnote).foregroundStyle(palette.secondary)
                        .frame(maxWidth: .infinity, alignment: .leading)
                    if !draft.attachments.isEmpty { attachmentMenu }
                }
                .padding(.horizontal, 8)
                retryControls
            } else {
                controls
            }
        }
        .padding(4)
        .background(palette.input, in: RoundedRectangle(cornerRadius: 10))
        .overlay {
            RoundedRectangle(cornerRadius: 10)
                .strokeBorder(focused ? palette.accent : palette.border, lineWidth: focused ? 2 : 1)
                .allowsHitTesting(false)
        }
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
        .onDisappear { presentationChanged(false) }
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
        HStack(spacing: 0) {
            Button { focused = false; picker = true } label: { threadIcon("paperclip") }
                .accessibilityLabel("Attach files")
                .disabled(!editable || draft.attachments.count >= 8)
            Button { focused = false; commands = true } label: { threadIcon("command") }
                .accessibilityLabel("Slash commands")
                .disabled(!editable)
            if !draft.attachments.isEmpty { attachmentMenu }
            Spacer(minLength: 0)
            if focused {
                Button { focused = false } label: { threadIcon("keyboard.chevron.compact.down") }
                    .accessibilityLabel("Dismiss keyboard")
            }
            Button(action: send) {
                Text(sendTitle).font(.callout.weight(.semibold))
                    .padding(.horizontal, 10)
                    .frame(minWidth: 44, minHeight: 44)
                    .foregroundStyle(canSend ? palette.actionText : palette.secondary)
                    .background(canSend ? palette.action : palette.thread, in: RoundedRectangle(cornerRadius: 7))
                    .contentShape(Rectangle())
            }
            .disabled(!canSend)
        }
    }

    private var retryControls: some View {
        ViewThatFits(in: .horizontal) {
            HStack { unlockButton; retryButton }
            VStack { unlockButton; retryButton }
        }
    }

    private var unlockButton: some View {
        Button("Unlock draft", role: .destructive) { unlock = true }
            .font(.callout).padding(.horizontal, 8).frame(minHeight: 44)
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
        NavigationStack {
            List {
                if let catalog = workspace.catalog {
                    let commands = ordinaryCommands(catalog.commands)
                    let skills = ordinaryCommands(catalog.skills)
                    if commands.isEmpty && skills.isEmpty { Text("No commands in this catalog.") }
                    commandSection("Commands", items: commands)
                    commandSection("Skills", items: skills)
                } else if workspace.busy {
                    ProgressView("Loading commands…")
                } else {
                    Text("No live slash directory. You can still type a command.")
                }
                Text("Selecting a command replaces the draft text without sending it.")
                    .font(.footnote).foregroundStyle(palette.secondary)
            }
            .scrollContentBackground(.hidden)
            .background(palette.canvas)
            .navigationTitle("Slash commands")
            .navigationBarTitleDisplayMode(.inline)
            .toolbar { ToolbarItem(placement: .cancellationAction) { Button("Done") { commands = false } } }
        }
        .task { await workspace.fetchCatalog() }
    }

    private func ordinaryCommands(_ items: [String]) -> [String] {
        items.filter { !["approve", "deny"].contains($0.lowercased()) }
    }

    @ViewBuilder private func commandSection(_ title: String, items: [String]) -> some View {
        if !items.isEmpty {
            Section(title) {
                ForEach(items, id: \.self) { item in
                    Button("/\(item)") {
                        workspace.setText("/\(item) ", scope: scope)
                        commands = false
                    }
                    .frame(minHeight: 44, alignment: .leading)
                    .disabled(!editable)
                }
            }
        }
    }

    private func send() {
        focused = false
        Task { await workspace.send(scope) }
    }
}
