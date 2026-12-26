import SwiftUI

struct AgentTimelineView: View {
    let workspace: Workspace
    let palette: Palette
    let chat: String
    let foreground: Bool
    @State private var atBottom = true
    @State private var positioned = false
    private var timeline: AgentTimeline { workspace.agents.timeline }
    private var readyReplyTarget: Workspace.ReplyTarget? {
        guard workspace.threadHistoryLoaded, workspace.historyVerified,
              let target = workspace.replyTarget,
              timeline.entries.contains(where: { $0.notifiable && $0.id == target.id }) || timeline.older == nil else { return nil }
        return target
    }

    var body: some View {
        ScrollViewReader { proxy in
            ScrollView {
                LazyVStack(alignment: .leading, spacing: 12) {
                    if timeline.older != nil {
                        Button("Load earlier messages") {
                            let anchor = timeline.entries.first?.key
                            Task {
                                await workspace.earlierAgentHistory()
                                if let anchor { proxy.scrollTo(anchor, anchor: .top) }
                            }
                        }.buttonStyle(ActionStyle(palette: palette)).disabled(workspace.busy)
                    }
                    if timeline.entries.isEmpty { Text("No messages yet.").foregroundStyle(palette.mutedForeground) }
                    ForEach(timeline.entries, id: \.key) { entry in
                        AgentMessage(workspace: workspace, palette: palette, chat: chat, entry: entry,
                                     foreground: foreground && positioned && workspace.historyVerified)
                            .id(entry.key)
                    }
                    ForEach(timeline.handoffs) { proposal in
                        HandoffCard(workspace: workspace, palette: palette, proposal: proposal)
                            .id("handoff:\(proposal.id):\(proposal.revision)")
                    }
                    Color.clear.frame(height: 1).id("latest").onScrollVisibilityChange { atBottom = $0 }
                }
                .padding(MeridianSize.space4)
            }
            .scrollDismissesKeyboard(.interactively)
            .defaultScrollAnchor(.bottom, for: .initialOffset)
            .defaultScrollAnchor(.top, for: .alignment)
            .onChange(of: readyReplyTarget, initial: true) { _, target in
                if let target {
                    if let row = timeline.entries.first(where: { $0.notifiable && $0.id == target.id }) {
                        proxy.scrollTo(row.key, anchor: .center)
                    }
                    workspace.consumeReplyTarget()
                    positioned = true
                } else if workspace.replyTarget == nil && workspace.threadHistoryLoaded {
                    positioned = true
                }
            }
            .onChange(of: workspace.threadHistoryLoaded, initial: true) { _, loaded in
                if loaded && workspace.replyTarget == nil { positioned = true }
            }
            .onChange(of: timeline.entries.last?.key) { if atBottom { proxy.scrollTo("latest", anchor: .bottom) } }
            .onChange(of: timeline.handoffs.last?.revision) { if atBottom { proxy.scrollTo("latest", anchor: .bottom) } }
            .overlay(alignment: .bottomTrailing) {
                if !atBottom && !workspace.agents.promptOpen && !timeline.handoffs.contains(where: { $0.state == .pending }) {
                    Button("Latest", systemImage: "arrow.down") { proxy.scrollTo("latest", anchor: .bottom) }
                        .buttonStyle(ActionStyle(palette: palette, compact: true, fillsWidth: false)).padding(MeridianSize.space2)
                }
            }
        }
        .accessibilityIdentifier("threadTimeline")
    }
}

private struct AgentMessage: View {
    let workspace: Workspace
    let palette: Palette
    let chat: String
    let entry: AgentEntry
    let foreground: Bool
    @State private var visible = false
    @State private var expanded = false

    private var isSystemNotice: Bool {
        entry.origin == .invited || entry.origin == .removed || entry.origin == .system || entry.origin == .silence
    }

    var body: some View {
        VStack(alignment: .leading, spacing: 8) {
            if isSystemNotice {
                Text(entry.origin == .silence ? "No agents responded" : entry.text)
                    .font(.caption)
                    .foregroundStyle(palette.mutedForeground)
                    .frame(maxWidth: .infinity, alignment: .leading)
                WorkspaceTimestamp(seconds: entry.at, palette: palette, id: "agentTime-\(entry.key)")
            } else {
                if entry.notifiable && workspace.entryUnread?.contains(entry.id) == true {
                    MeridianBadge(text: "Unread", emphasized: true, palette: palette)
                        .accessibilityIdentifier("unreadReply")
                }
                if let author = workspace.agents.agent(entry.author) {
                    AgentLabel(workspace: workspace, palette: palette, agent: author, compact: true)
                } else if entry.origin == .owner || entry.origin == .handoffSummary {
                    HStack(spacing: 8) {
                        ProfileAvatarView(role: .owner, image: workspace.identityAvatar(.owner), size: 26, palette: palette)
                        Text(workspace.identityName(.owner)).font(.subheadline.weight(.semibold)).foregroundStyle(palette.foreground)
                    }
                }
                if entry.origin == .handoffSummary {
                    MeridianBadge(text: entry.author == nil ? "Confirmed by you" : "Confirmed summary",
                                  emphasized: false, palette: palette)
                }
                if !entry.text.isEmpty {
                    Text((try? AttributedString(markdown: entry.text, options: .init(interpretedSyntax: .inlineOnlyPreservingWhitespace)))
                         ?? AttributedString(entry.text))
                        .textSelection(.enabled)
                        .environment(\.openURL, OpenURLAction { url in
                            ["http", "https"].contains(url.scheme?.lowercased() ?? "") ? .systemAction : .discarded
                        })
                        .accessibilityIdentifier(entry.notifiable ? "finalReply" : "agentMessageText")
                }
                ForEach(entry.attachments) { attachment in
                    Button(attachment.filename, systemImage: "paperclip") { Task { await workspace.download(attachment.id) } }
                        .buttonStyle(ActionStyle(palette: palette))
                }
                WorkspaceTimestamp(seconds: entry.at, palette: palette, id: "agentTime-\(entry.key)")
                if entry.hasActivity {
                    DisclosureGroup("Activity", isExpanded: $expanded) {
                        ForEach(workspace.agents.timeline.activity[entry.id] ?? []) { step in
                            Text(step.text).font(.callout).frame(maxWidth: .infinity, alignment: .leading)
                            WorkspaceTimestamp(seconds: step.at, palette: palette, id: "step-\(step.id)")
                        }
                    }.onChange(of: expanded) {
                        if expanded { Task { await workspace.showAgentActivity(entry.id) } }
                    }
                }
            }
            Divider()
        }
        .frame(maxWidth: .infinity, alignment: .leading)
        .onGeometryChange(for: Bool.self) { geometry in
            let frame = geometry.frame(in: .scrollView)
            let viewport = geometry.bounds(of: .scrollView) ?? .zero
            let seen = frame.intersection(CGRect(origin: .zero, size: viewport.size))
            return frame.height > 0 && seen.height >= min(48, frame.height / 2)
        } action: { visible = $0 }
        .task(id: entry.notifiable && foreground && visible) {
            guard entry.notifiable else { return }
            guard foreground && visible else { workspace.markVisible(chat: chat, turn: entry.id, visible: false); return }
            do { try await Task.sleep(for: .milliseconds(600)) } catch { return }
            workspace.markVisible(chat: chat, turn: entry.id, visible: true)
        }
        .onDisappear { if entry.notifiable { workspace.markVisible(chat: chat, turn: entry.id, visible: false) } }
    }
}

struct AgentMembership: View {
    let workspace: Workspace
    let palette: Palette
    let chat: AgentConversation
    let done: () -> Void
    @State private var search = ""
    @State private var removing: WorkspaceAgent?
    @State private var confirming = false

    private var matching: [WorkspaceAgent] {
        workspace.agents.roster.filter {
            ($0.routable || chat.members.contains($0.id)) &&
            (search.isEmpty || $0.label.localizedCaseInsensitiveContains(search))
        }
    }
    private var inThread: [WorkspaceAgent] { matching.filter { chat.members.contains($0.id) } }
    private var inviteable: [WorkspaceAgent] { matching.filter { !chat.members.contains($0.id) } }

    var body: some View {
        Text("Members stay in this thread until removed. New members can read its earlier messages.")
            .font(.callout).foregroundStyle(palette.mutedForeground)
        TextField("Search members", text: $search)
            .textInputAutocapitalization(.never)
            .modifier(InputStyle(palette: palette, focused: false))
        if !inThread.isEmpty {
            InstrumentLabel(text: "In this thread (\(inThread.count))", palette: palette)
            ForEach(inThread) { agent in
                Button { removing = agent } label: {
                    HStack {
                        AgentLabel(workspace: workspace, palette: palette, agent: agent)
                        Spacer()
                        Text("Remove").foregroundStyle(palette.destructive)
                    }
                }.disabled(agent.status == .deleted)
            }
        }
        if !inviteable.isEmpty {
            InstrumentLabel(text: "Add a participant", palette: palette)
            ForEach(inviteable) { agent in
                Button {
                    done()
                    Task { await workspace.agentMutation(.members(chat, chat.members + [agent.id])) }
                } label: {
                    HStack {
                        AgentLabel(workspace: workspace, palette: palette, agent: agent)
                        Spacer()
                        Text("Invite")
                    }
                }.disabled(chat.members.count >= 16)
            }
        }
        Color.clear.frame(height: 0)
            .sheet(item: $removing) { agent in
                let remaining = chat.members.filter { $0 != agent.id }
                WorkspaceSheet(title: "Remove @\(agent.username)", section: "Members / This thread", palette: palette, done: { removing = nil }) {
                    Text("History and attribution stay. The DM and other threads do not change. Rejoining does not replay tasks.")
                    if workspace.agents.active(remaining).isEmpty {
                        MeridianAlert(text: "Removing the last active agent makes this thread read-only until you add someone.", tone: .warning, palette: palette)
                    }
                    AgentTaskList(workspace: workspace, palette: palette, agent: agent.id, chat: chat.id)
                    Button("Remove from thread", role: .destructive) { confirming = true }
                        .disabled(workspace.agents.checkedTasks != .init(agent: agent.id, chat: chat.id) || !workspace.agents.tasks.isEmpty)
                        .confirmationDialog("Remove @\(agent.username) from this thread?", isPresented: $confirming, titleVisibility: .visible) {
                            Button("Remove", role: .destructive) {
                                removing = nil
                                done()
                                Task { await workspace.agentMutation(.members(chat, remaining)) }
                            }
                        }
                }.buttonStyle(ActionStyle(palette: palette))
            }
    }
}
