import SwiftUI

struct DirectoryView: View {
    let workspace: Workspace
    let palette: Palette
    let isCurrent: Bool
    @State private var search = ""
    @State private var showArchived = false
    @State private var edit: EditName?
    @FocusState private var searching: Bool

    private var needle: String { search.trimmingCharacters(in: .whitespacesAndNewlines) }

    var body: some View {
        WorkspaceHeading("Workspace", palette: palette, section: "Private workspace / Directory")
        HStack(spacing: 8) {
            Image(systemName: "magnifyingglass")
                .foregroundStyle(palette.mutedForeground)
                .accessibilityHidden(true)
            TextField("Search categories and threads", text: $search,
                      prompt: Text("Search categories and threads").foregroundStyle(palette.mutedForeground))
                .focused($searching)
                .onChange(of: isCurrent) { if !isCurrent { searching = false } }
                .textInputAutocapitalization(.never)
                .accessibilityIdentifier("directorySearch")
        }
        .modifier(InputStyle(palette: palette, focused: searching))
        if let directory = workspace.directory {
            if needle.isEmpty {
                workspaceHub
                if workspace.multiAgent { DirectMessages(workspace: workspace, palette: palette) }
                categoryList(directory)
            }
            else { searchResults(directory) }
        }
    }

    @ViewBuilder private var workspaceHub: some View {
        if workspace.multiAgent || workspace.knowledgeAvailable {
            VStack(spacing: 0) {
                if workspace.multiAgent {
                    let activeCount = workspace.agents.roster.filter(\.active).count
                    let onlineCount = workspace.agents.roster.filter { $0.active && $0.online }.count
                    hubRow(title: "Agents", detail: "\(activeCount) active · \(onlineCount) online", icon: "person.2") {
                        Task { await workspace.navigate(.agents) }
                    }
                }
                if workspace.knowledgeAvailable {
                    let detail = workspace.knowledge.librariesLoaded
                        ? "\(workspace.knowledge.libraries.count) \(workspace.knowledge.libraries.count == 1 ? "library" : "libraries")"
                        : "Libraries and proposals"
                    hubRow(title: "Knowledge", detail: detail, icon: "books.vertical") {
                        Task { await workspace.openKnowledgeHome() }
                    }
                }
            }
            .background(palette.card, in: RoundedRectangle(cornerRadius: MeridianSize.radiusPanel))
            .overlay {
                RoundedRectangle(cornerRadius: MeridianSize.radiusPanel)
                    .strokeBorder(palette.border, lineWidth: 1)
                    .allowsHitTesting(false)
            }
        }
    }

    private func hubRow(title: String, detail: String, icon: String, action: @escaping () -> Void) -> some View {
        Button(action: action) {
            HStack(spacing: MeridianSize.space3) {
                Image(systemName: icon)
                    .font(.body.weight(.semibold))
                    .foregroundStyle(palette.accentForeground)
                    .frame(width: 24)
                    .accessibilityHidden(true)
                VStack(alignment: .leading, spacing: 2) {
                    Text(title).font(.headline).foregroundStyle(palette.foreground)
                    Text(detail).font(.caption).foregroundStyle(palette.mutedForeground)
                }
                Spacer(minLength: 0)
                Image(systemName: "chevron.right")
                    .font(.caption.weight(.semibold))
                    .foregroundStyle(palette.mutedForeground)
                    .accessibilityHidden(true)
            }
            .padding(.horizontal, MeridianSize.space4)
            .padding(.vertical, MeridianSize.space3)
            .frame(minHeight: 52)
            .contentShape(Rectangle())
        }
        .accessibilityLabel(title)
        .accessibilityValue(detail)
        .disabled(workspace.busy)
    }

    private var actions: some View {
        ViewThatFits(in: .horizontal) {
            HStack { categoryButtons }
            VStack { categoryButtons }
        }
        .editName($edit)
        .disabled(workspace.busy)
    }

    @ViewBuilder private var categoryButtons: some View {
        Button("New category", systemImage: "plus") {
            edit = EditName(title: "New category", value: "") { name in
                await workspace.mutate(.createCategory(name: name), .categoryCreated)
            }
        }
        .buttonStyle(ActionStyle(palette: palette, compact: true))
        Button("Refresh directory", systemImage: "arrow.clockwise") { Task { await workspace.refresh() } }
            .buttonStyle(ActionStyle(palette: palette, compact: true))
    }

    private func categoryList(_ directory: WorkspaceDirectory) -> some View {
        Group {
            OrbitalPlate(palette: palette, label: "Category index / \(directory.active.count)", count: directory.active.count)
            InstrumentLabel(text: "Categories", palette: palette).accessibilityAddTraits(.isHeader)
            VStack(spacing: 0) {
                ForEach(Array(directory.active.enumerated()), id: \.element.id) { index, group in
                    let count = group.threads.count
                    let detail = count == 0 ? "No active threads" : count == 1 ? "1 active thread" : "\(count) active threads"
                    categoryButton(group.name, id: group.id, index: index, detail: detail)
                }
            }
            actions
            MeridianSwitch(title: "Show archived", isOn: $showArchived, palette: palette)
            if showArchived {
                ForEach(directory.categories.filter(\.archived)) { category in
                    WorkspaceCard(palette: palette) { categoryButton(category.name, id: category.id, detail: "Archived") }
                }
                ForEach(directory.threads.filter(directory.isArchived)) { thread in
                    ThreadRow(workspace: workspace, palette: palette, thread: thread)
                }
            }
        }
    }

    private func searchResults(_ directory: WorkspaceDirectory) -> some View {
        let categories = directory.active.filter { $0.name.localizedCaseInsensitiveContains(needle) }
        let threads = directory.threads.filter { !directory.isArchived($0) && $0.title.localizedCaseInsensitiveContains(needle) }
        let dms = workspace.multiAgent ? workspace.agents.visible.filter { chat in
            guard let dmID = chat.dm else { return false }
            let peer = workspace.agents.agent(dmID)
            return chat.title.localizedCaseInsensitiveContains(needle) || (peer?.label.localizedCaseInsensitiveContains(needle) == true)
        } : []
        return Group {
            if categories.isEmpty && threads.isEmpty && dms.isEmpty { Text("No matching active entries.").foregroundStyle(palette.mutedForeground) }
            if !dms.isEmpty {
                InstrumentLabel(text: "Matching direct messages", palette: palette).accessibilityAddTraits(.isHeader)
                ForEach(dms) { chat in
                    Button { Task { await workspace.navigate(.thread(chat.id)) } } label: {
                        if let peer = workspace.agents.agent(chat.dm) {
                            AgentLabel(workspace: workspace, palette: palette, agent: peer)
                        } else { Text(chat.title).foregroundStyle(palette.foreground) }
                    }
                    .frame(maxWidth: .infinity, minHeight: 48, alignment: .leading)
                    .overlay(alignment: .top) { palette.border.frame(height: 1) }
                    .disabled(workspace.busy)
                }
            }
            if !categories.isEmpty {
                InstrumentLabel(text: "Matching categories", palette: palette).accessibilityAddTraits(.isHeader)
                ForEach(Array(categories.enumerated()), id: \.element.id) { index, category in
                    categoryButton(category.name, id: category.id, index: index)
                }
            }
            if !threads.isEmpty {
                InstrumentLabel(text: "Matching threads", palette: palette).accessibilityAddTraits(.isHeader)
                ForEach(Array(threads.enumerated()), id: \.element.id) { index, thread in
                    ThreadRow(workspace: workspace, palette: palette, thread: thread, index: index)
                }
            }
        }
    }

    private func categoryButton(_ name: String, id: String, index: Int? = nil, detail: String? = nil) -> some View {
        Button { Task { await workspace.navigate(.category(id)) } } label: {
            MeridianListRow(index: index, title: name, detail: detail, palette: palette)
                .frame(minHeight: 48)
        }
        .overlay(alignment: .top) { palette.border.frame(height: 1) }
        .accessibilityLabel(name)
        .accessibilityValue([index.map { "Index \(indexLabel($0))" }, detail].compactMap { $0 }.joined(separator: ", "))
        .disabled(workspace.busy)
    }
}

struct CategoryViewPosition {
    let offset: CGFloat
    let thread: String?
    let showArchived: Bool
}

struct CategoryView<Feedback: View>: View {
    let workspace: Workspace
    let palette: Palette
    let id: String
    let isCurrent: Bool
    let returnPosition: CategoryViewPosition?
    let rememberPosition: (CategoryViewPosition) -> Void
    let back: () -> Void
    let edgeBack: (WorkspaceBackGesture) -> Void
    @ViewBuilder let feedback: Feedback
    @State private var editingMessage = false
    @State private var composerModal = false
    @State private var showArchived = false
    @State private var edit: EditName?
    @State private var scroll = ScrollPosition()
    @State private var offset: CGFloat = 0
    @State private var laidOut = false
    @State private var openedThread: String?
    @AccessibilityFocusState private var focusedThread: String?

    var body: some View {
        VStack(spacing: 0) {
            categoryBack
            VStack(alignment: .leading, spacing: 8) { feedback }
                .padding(.horizontal, MeridianSize.space4)
            if let directory = workspace.directory, let category = directory.categories.first(where: { $0.id == id }) {
                let threads = directory.threads.filter { $0.channel == id && (category.archived || showArchived || !$0.archived) }
                ScrollView {
                    VStack(alignment: .leading, spacing: MeridianSize.space3) {
                        listHeader(category, count: threads.count)
                        VStack(spacing: 0) {
                            ForEach(Array(threads.enumerated()), id: \.element.id) { index, thread in
                                ThreadRow(workspace: workspace, palette: palette, thread: thread, index: index) {
                                    openedThread = thread.id
                                }
                                .accessibilityFocused($focusedThread, equals: thread.id)
                            }
                        }
                    }
                    .padding(MeridianSize.space4)
                    .frame(maxWidth: .infinity, alignment: .leading)
                }
                .accessibilityIdentifier("categoryDirectory")
                .scrollDismissesKeyboard(.never)
                .scrollPosition($scroll)
                .onScrollGeometryChange(for: CGFloat.self) { geometry in
                    max(0, geometry.contentOffset.y + geometry.contentInsets.top)
                } action: { _, value in offset = value }
                .onAppear {
                    guard !laidOut else { return }
                    laidOut = true
                    if let returnPosition {
                        showArchived = returnPosition.showArchived
                        scroll.scrollTo(y: returnPosition.offset)
                        if isCurrent { focusedThread = returnPosition.thread }
                    }
                }
                if !category.archived {
                    MessageComposer(workspace: workspace, palette: palette, scope: .category(id), isCurrent: isCurrent,
                                    focusChanged: { editingMessage = $0 }, presentationChanged: { composerModal = $0 })
                }
            }
        }
        .frame(maxWidth: 560, maxHeight: .infinity, alignment: .top)
        .frame(maxWidth: .infinity)
        .modifier(WorkspaceEdgeBack(workspace: workspace, panel: .category(id),
                                    blocked: edit != nil || composerModal || editingMessage, gesture: edgeBack))
        .onChange(of: isCurrent) {
            if !isCurrent { rememberReadingPosition() }
            focusedThread = isCurrent ? openedThread ?? returnPosition?.thread : nil
        }
        .onDisappear { if isCurrent { rememberReadingPosition() } }
    }

    private func rememberReadingPosition() {
        rememberPosition(CategoryViewPosition(offset: offset, thread: openedThread, showArchived: showArchived))
    }

    private var categoryBack: some View {
        Button(action: back) {
            Label("Workspace directory", systemImage: "chevron.left")
                .font(.callout.weight(.medium))
                .foregroundStyle(palette.accentForeground)
                .frame(maxWidth: .infinity, minHeight: 44, alignment: .leading)
                .padding(.horizontal, MeridianSize.space4)
                .contentShape(Rectangle())
        }
        .accessibilityIdentifier("categoryBack")
        .disabled(workspace.busy)
        .background(palette.sidebar)
        .overlay(alignment: .bottom) { palette.border.frame(height: 1) }
    }

    @ViewBuilder private func listHeader(_ category: DirectoryCategory, count: Int) -> some View {
        HStack {
            WorkspaceHeading(category.name, palette: palette, section: "Workspace / Category")
            Spacer()
            categoryActions(category)
        }
        if !editingMessage { OrbitalPlate(palette: palette, label: "Thread plot / \(count)", count: count) }
        if category.archived {
            Label("Restore this category before starting a thread.", systemImage: "archivebox")
                .font(.callout).foregroundStyle(palette.mutedForeground)
        }
        if !category.archived { MeridianSwitch(title: "Show archived threads", isOn: $showArchived, palette: palette) }
    }

    private func categoryActions(_ category: DirectoryCategory) -> some View {
        Menu {
            Button("Rename category") {
                edit = EditName(title: "Rename category", value: category.name) { name in
                    await workspace.mutate(.renameCategory(id: id, name: name), .categoryRenamed)
                }
            }
            if id != "general" {
                Button(category.archived ? "Restore category" : "Archive category") {
                    Task { await workspace.mutate(.archiveCategory(id: id, archived: !category.archived), .archived) }
                }
            }
        } label: {
            MeridianIcon(systemName: "ellipsis")
        }
        .accessibilityLabel("Manage category")
        .editName($edit)
        .disabled(workspace.busy)
    }
}

struct ThreadRow: View {
    let workspace: Workspace
    let palette: Palette
    let thread: DirectoryThread
    var index: Int? = nil
    var onOpen: () -> Void = {}

    private var rowDetail: String? {
        var parts: [String] = []
        if let name = workspace.directory?.categories.first(where: { $0.id == thread.channel })?.name { parts.append(name) }
        if workspace.multiAgent, let chat = workspace.agents.chat(thread.id) {
            let count = workspace.agents.active(chat.members).count
            parts.append(count == 1 ? "1 agent" : "\(count) agents")
            let unread = workspace.inbox.reduce(into: 0) { sum, entry in
                if entry.chat == thread.id && entry.unread { sum += 1 }
            }
            if unread > 0 { parts.append("\(unread) unread") }
        }
        return parts.isEmpty ? nil : parts.joined(separator: " · ")
    }

    var body: some View {
        Button {
            onOpen()
            Task { await workspace.navigate(.thread(thread.id)) }
        } label: {
            MeridianListRow(index: index, title: thread.title,
                            detail: rowDetail,
                            palette: palette, archived: workspace.directory?.isArchived(thread) == true)
                .padding(.horizontal, MeridianSize.space3).frame(minHeight: 48)
        }
        .overlay(alignment: .top) { palette.border.frame(height: 1) }
        .accessibilityLabel(thread.title)
        .accessibilityValue([
            index.map { "Index \(indexLabel($0))" },
            rowDetail,
            workspace.directory?.isArchived(thread) == true ? "Archived" : nil
        ].compactMap { $0 }.joined(separator: ", "))
        .disabled(workspace.busy)
    }
}
