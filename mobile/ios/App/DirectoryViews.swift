import SwiftUI

struct WorkspaceCard<Content: View>: View {
    let palette: Palette
    @ViewBuilder let content: Content
    var body: some View {
        VStack(alignment: .leading, spacing: 10) { content }
            .padding(14)
            .frame(maxWidth: .infinity, alignment: .leading)
            .background(palette.panel, in: RoundedRectangle(cornerRadius: 12))
    }
}

struct EditName: Identifiable {
    var id: String { title }
    let title: String
    var value: String
    let submit: @MainActor (String) async -> Void
}

extension View {
    func editName(_ edit: Binding<EditName?>) -> some View {
        modifier(WorkspaceNameAlert(edit: edit))
    }
}

private struct WorkspaceNameAlert: ViewModifier {
    @Environment(\.scenePhase) private var scenePhase
    let edit: Binding<EditName?>

    func body(content: Content) -> some View {
        content.alert(edit.wrappedValue?.title ?? "Edit name", isPresented: Binding(
            get: { edit.wrappedValue != nil }, set: { if !$0 { edit.wrappedValue = nil } }
        )) {
            TextField("Name", text: Binding(get: { edit.wrappedValue?.value ?? "" }, set: { edit.wrappedValue?.value = $0 }))
            Button("Cancel", role: .cancel) {}
            Button("Save") {
                guard let field = edit.wrappedValue else { return }
                let name = field.value.trimmingCharacters(in: .whitespacesAndNewlines)
                guard !name.isEmpty else { return }
                Task { await field.submit(name) }
            }
        }
        .onChange(of: scenePhase) { _, phase in if phase != .active { edit.wrappedValue = nil } }
    }
}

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
                .foregroundStyle(palette.secondary)
                .accessibilityHidden(true)
            TextField("Search categories and threads", text: $search,
                      prompt: Text("Search categories and threads").foregroundStyle(palette.secondary))
                .focused($searching)
                .onChange(of: isCurrent) { if !isCurrent { searching = false } }
                .textInputAutocapitalization(.never)
                .accessibilityIdentifier("directorySearch")
        }
        .modifier(InputStyle(palette: palette, focused: searching))
        if let directory = workspace.directory {
            if needle.isEmpty { categoryList(directory) }
            else { searchResults(directory) }
        }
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
            Toggle("Show archived", isOn: $showArchived).frame(minHeight: 44)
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
        return Group {
            if categories.isEmpty && threads.isEmpty { Text("No matching active entries.").foregroundStyle(palette.secondary) }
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
            HStack {
                if let index { InstrumentLabel(text: indexLabel(index), palette: palette).fixedSize() }
                VStack(alignment: .leading, spacing: 2) {
                    Text(name).font(.headline).foregroundStyle(palette.title)
                    if let detail { Text(detail).font(.caption).foregroundStyle(palette.secondary) }
                }.multilineTextAlignment(.leading)
                Spacer(minLength: 0)
                Image(systemName: "chevron.right").accessibilityHidden(true)
            }
            .frame(minHeight: 48)
            .contentShape(Rectangle())
        }
        .overlay(alignment: .top) { palette.line.frame(height: 1) }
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
                .padding(.horizontal, 12)
            if let directory = workspace.directory, let category = directory.categories.first(where: { $0.id == id }) {
                let threads = directory.threads.filter { $0.channel == id && (category.archived || showArchived || !$0.archived) }
                ScrollView {
                    VStack(alignment: .leading, spacing: 12) {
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
                    .padding(12)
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
                .foregroundStyle(palette.accent)
                .frame(maxWidth: .infinity, minHeight: 44, alignment: .leading)
                .padding(.horizontal, 12)
                .contentShape(Rectangle())
        }
        .accessibilityIdentifier("categoryBack")
        .disabled(workspace.busy)
        .background(palette.directory)
        .overlay(alignment: .bottom) { palette.navigationDivider.frame(height: 1) }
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
                .font(.callout).foregroundStyle(palette.secondary)
        }
        if !category.archived { Toggle("Show archived threads", isOn: $showArchived).frame(minHeight: 44) }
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
            Image(systemName: "ellipsis").frame(minWidth: 44, minHeight: 44)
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

    var body: some View {
        Button {
            onOpen()
            Task { await workspace.navigate(.thread(thread.id)) }
        } label: {
            HStack(spacing: 8) {
                if let index { InstrumentLabel(text: indexLabel(index), palette: palette).fixedSize() }
                else { Image(systemName: "bubble.left").accessibilityHidden(true) }
                VStack(alignment: .leading, spacing: 4) {
                    Text(thread.title).multilineTextAlignment(.leading).font(.headline).foregroundStyle(palette.title)
                    if let category = workspace.directory?.categories.first(where: { $0.id == thread.channel }) {
                        Text(category.name).font(.caption).foregroundStyle(palette.secondary)
                    }
                    if workspace.directory?.isArchived(thread) == true {
                        Text("Archived").font(.caption).foregroundStyle(palette.secondary)
                    }
                }
                Spacer(minLength: 0)
                Image(systemName: "chevron.right").accessibilityHidden(true)
            }
            .padding(.horizontal, 12).frame(minHeight: 48)
            .contentShape(Rectangle())
        }
        .overlay(alignment: .top) { palette.line.frame(height: 1) }
        .accessibilityLabel(thread.title)
        .accessibilityValue([
            index.map { "Index \(indexLabel($0))" },
            workspace.directory?.categories.first(where: { $0.id == thread.channel })?.name,
            workspace.directory?.isArchived(thread) == true ? "Archived" : nil
        ].compactMap { $0 }.joined(separator: ", "))
        .disabled(workspace.busy)
    }
}

struct InboxView: View {
    let workspace: Workspace
    let palette: Palette

    var body: some View {
        WorkspaceHeading("Inbox", palette: palette, section: "Workspace / Deliveries")
        Button("Refresh inbox", systemImage: "arrow.clockwise") { Task { await workspace.refresh() } }
            .buttonStyle(ActionStyle(palette: palette)).disabled(workspace.busy)
        if workspace.inbox.isEmpty { Text("No replies yet.").foregroundStyle(palette.secondary) }
        InstrumentLabel(text: "Recent deliveries", palette: palette).accessibilityAddTraits(.isHeader)
        ForEach(workspace.inbox) { entry in
            Button {
                Task { await workspace.navigate(.thread(entry.chat), reply: entry.request) }
            } label: {
                HStack(spacing: 12) {
                    VStack(alignment: .leading, spacing: 4) {
                        InstrumentLabel(text: entry.unread ? "Unread" : "Read", palette: palette)
                        Text(entry.title).font(.headline).foregroundStyle(palette.title)
                        if !entry.preview.isEmpty { Text(entry.preview).font(.callout).foregroundStyle(palette.secondary) }
                    }
                    Spacer(minLength: 0)
                    Image(systemName: "chevron.right").foregroundStyle(palette.secondary).accessibilityHidden(true)
                }
                .padding(12)
                .frame(minHeight: 44)
                .background(entry.unread ? palette.panel : palette.canvas, in: RoundedRectangle(cornerRadius: 8))
                .multilineTextAlignment(.leading)
                .overlay(alignment: .leading) { if entry.unread { palette.accent.frame(width: 3).padding(.vertical, 8) } }
                .contentShape(Rectangle())
            }
            .disabled(workspace.busy)
        }
    }
}
