import Foundation

struct AgentTimeline {
    var entries: [AgentEntry] = []
    var older: String?
    var revision: String?
    var work: [AgentWork] = []
    var handoffs: [AgentHandoff] = []
    var activity: [String: [AgentActivity]] = [:]

    mutating func prepend(_ page: AgentHistory) {
        var existing = Set(entries.map(\.key))
        entries.insert(contentsOf: page.items.filter { existing.insert($0.key).inserted }, at: 0)
        older = page.older
        if revision == nil { revision = page.revision }
    }

    mutating func merge(_ items: [AgentEntry], revision: String) {
        var index = Dictionary(uniqueKeysWithValues: entries.indices.map { (entries[$0].key, $0) })
        for item in items {
            if let row = index[item.key] { entries[row] = item }
            else { index[item.key] = entries.count; entries.append(item) }
        }
        self.revision = revision
    }
}

struct AgentWorkspace {
    var roster: [WorkspaceAgent] = []
    var revision = ""
    var defaultAgent: String?
    var supported: [AgentBackend] = []
    var conversations: [AgentConversation] = []
    var timeline = AgentTimeline()
    var tasks: [AgentWork] = []
    struct TaskScope: Equatable { let agent: String; let chat: String? }
    var checkedTasks: TaskScope?
    var commandDeadline = ContinuousClock.now
    var pending: [Workspace.DraftScope: AgentCommand] = [:]
    var uncertainHandoffs: [String: (AgentHandoff, HandoffDraft)] = [:]
    var pairCode: String?
    var pairProgress: AgentPairStatus?

    func agent(_ id: String?) -> WorkspaceAgent? { roster.first { $0.id == id } }
    func chat(_ id: String) -> AgentConversation? { conversations.first { $0.id == id } }
    func title(_ chat: AgentConversation) -> String { agent(chat.dm)?.label ?? chat.title }
    var visible: [AgentConversation] {
        let rows = conversations.map { ConversationOrder(id: $0.id, activity: $0.activitySeq, pinned: $0.pinned, hidden: $0.hidden) }
        let byID = Dictionary(uniqueKeysWithValues: conversations.map { ($0.id, $0) })
        return visibleConversations(rows: rows).compactMap { byID[$0] }
    }
    func active(_ ids: [String]) -> [WorkspaceAgent] { ids.compactMap(agent).filter(\.routable) }
    func commands(_ agent: WorkspaceAgent) -> [String] {
        guard agent.active, agent.features.contains("commands"), .now < commandDeadline else { return [] }
        return agent.commands
    }
}
