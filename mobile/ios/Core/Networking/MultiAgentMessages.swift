import Foundation

enum AgentBackend: String, Decodable, Sendable {
    case hermes, openClaw = "open_claw", acp, openAICompatible = "open_ai_compatible"
    var title: String {
        switch self {
        case .hermes: "Hermes"
        case .openClaw: "OpenClaw"
        case .acp: "ACP"
        case .openAICompatible: "OpenAI Compatible API"
        }
    }
}

struct WorkspaceAgent: Decodable, Identifiable, Sendable {
    enum Status: String, Decodable, Sendable { case active, archived, deleted }
    struct Suggestion: Decodable, Sendable { let id, about: String }
    let id, username, displayName, about, revision, generation: String
    let avatar, host, library: String?
    let knowledgeAccess: Bool?
    let manual, online: Bool
    let status: Status
    let suggestion: Suggestion?
    let backend: AgentBackend?
    let features, commands: [String]

    var active: Bool { status == .active }
    var routable: Bool { active && backend != nil && features.contains("chat") }
    var label: String { "\(displayName) · @\(username)" }
    var availability: String {
        if !active { return status == .deleted ? "Deleted agent" : "Archived" }
        if backend == nil { return "Disconnected" }
        let presence = online ? "Online" : "Offline"
        return features.contains("decide") ? presence : "\(presence) · Mention only"
    }
}

struct AgentConversation: Decodable, Identifiable, Sendable {
    let id, title, revision, activitySeq: String
    let channel, dm: String?
    let members: [String]
    let archived, pinned, hidden: Bool

    init(id: String, title: String, revision: String, activitySeq: String,
         channel: String?, dm: String?, members: [String], archived: Bool, pinned: Bool, hidden: Bool) {
        self.id = id; self.title = title; self.revision = revision; self.activitySeq = activitySeq
        self.channel = channel; self.dm = dm; self.members = members
        self.archived = archived; self.pinned = pinned; self.hidden = hidden
    }

    private enum CodingKeys: String, CodingKey {
        case id, title, revision, activitySeq, channel, dm, members, archived, pinned, hidden
    }

    init(from decoder: Decoder) throws {
        let box = try decoder.container(keyedBy: CodingKeys.self)
        id = try box.decode(String.self, forKey: .id)
        title = try box.decode(String.self, forKey: .title)
        revision = try box.decode(String.self, forKey: .revision)
        activitySeq = try box.decode(String.self, forKey: .activitySeq)
        channel = try box.decodeIfPresent(String.self, forKey: .channel)
        dm = try box.decodeIfPresent(String.self, forKey: .dm)
        members = try box.decode([String].self, forKey: .members)
        archived = try box.decode(Bool.self, forKey: .archived)
        pinned = try box.decode(Bool.self, forKey: .pinned)
        hidden = try box.decode(Bool.self, forKey: .hidden)
        guard (channel == nil) != (dm == nil),
              !activitySeq.isEmpty, activitySeq.unicodeScalars.allSatisfy({ $0.value >= 48 && $0.value <= 57 }) else {
            throw APIError.incompatible
        }
    }
}

struct AgentEntry: Decodable, Sendable {
    enum Origin: String, Decodable, Sendable { case owner, reply, push, handoffSummary = "handoff_summary", invited, removed, silence, system }
    let id, round, text: String
    let origin: Origin
    let author, parent: String?
    let at: Int64?
    let attachments: [NativeAttachment]
    let hasActivity: Bool
    var key: String { "\(origin.rawValue):\(id)" }
    var notifiable: Bool { origin == .reply || origin == .push }

    private enum CodingKeys: String, CodingKey {
        case id, round, text, origin, author, parent, at, attachments, hasActivity
    }

    init(from decoder: Decoder) throws {
        let box = try decoder.container(keyedBy: CodingKeys.self)
        id = try box.decode(String.self, forKey: .id)
        round = try box.decode(String.self, forKey: .round)
        text = try box.decode(String.self, forKey: .text)
        origin = try box.decode(Origin.self, forKey: .origin)
        author = try box.decodeIfPresent(String.self, forKey: .author)
        parent = try box.decodeIfPresent(String.self, forKey: .parent)
        at = try box.decodeIfPresent(Int64.self, forKey: .at)
        attachments = try box.decode([NativeAttachment].self, forKey: .attachments)
        hasActivity = try box.decode(Bool.self, forKey: .hasActivity)
        let allowedKinds: Set<String> = ["image", "audio", "video", "file"]
        guard attachments.allSatisfy({ allowedKinds.contains($0.kind) }) else { throw APIError.incompatible }
    }
}

struct AgentNotice: Decodable, Sendable {
    let id, chat, agent, preview: String
    let unread: Bool
}

struct AgentWork: Decodable, Identifiable, Sendable {
    enum State: String, Codable, Sendable { case queued, reserved, accepted, unknown, answered, declined, cancelled, failed, released }
    enum Mode: String, Codable, Sendable { case direct, decide, handoff }
    enum Choice: String, Codable, Sendable { case once, session, deny }
    struct Approval: Decodable, Sendable { let id, text: String; let choices: [Choice] }
    let delivery, generation, round, chat, agent: String
    let mode: Mode
    let state: State
    let at: Int64?
    let progress: String?
    let approval: Approval?
    var id: String { delivery }
    var resolution: String? {
        switch state {
        case .queued: "Cancel queued message"
        case .reserved, .accepted: "Stop waiting"
        case .unknown: "Release unknown result"
        default: nil
        }
    }
    func statusLabel(online: Bool) -> String {
        if approval != nil { return "Approval required" }
        switch state {
        case .queued: return online ? "Queued" : "Offline · Queued"
        case .reserved: return mode == .decide ? "Deciding" : "Working"
        case .accepted: return mode == .decide ? "Deciding" : "Working"
        case .unknown: return "Result unknown"
        case .answered: return "Answered"
        case .declined: return "Declined"
        case .cancelled: return "Cancelled"
        case .failed: return "Failed"
        case .released: return "Released"
        }
    }
}

struct AgentActivity: Decodable, Identifiable, Sendable { let id, text: String; let at: Int64? }

struct HandoffCategory: Codable, Equatable, Sendable {
    enum Kind: String, Codable, Sendable { case existing, new }
    let kind: Kind
    var id: String?
    var name: String?

    init(kind: Kind, id: String? = nil, name: String? = nil) {
        self.kind = kind
        self.id = id
        self.name = name
    }

    private enum CodingKeys: String, CodingKey { case kind, id, name }

    init(from decoder: Decoder) throws {
        let box = try decoder.container(keyedBy: CodingKeys.self)
        kind = try box.decode(Kind.self, forKey: .kind)
        id = try box.decodeIfPresent(String.self, forKey: .id)
        name = try box.decodeIfPresent(String.self, forKey: .name)
        switch kind {
        case .existing:
            guard let id, !id.isEmpty, name == nil else { throw APIError.incompatible }
        case .new:
            guard let name, !name.isEmpty, id == nil else { throw APIError.incompatible }
        }
    }
}

struct HandoffDraft: Codable, Equatable, Sendable {
    var title, summary: String
    var category: HandoffCategory
    var members: [String]
}

struct AgentHandoff: Identifiable, Decodable, Sendable {
    enum State: String, Decodable, Sendable { case generating, pending, created, cancelled, expired, failed }
    let id, dm, agent, revision, title, summary: String
    let state: State
    let manual: Bool
    let category: HandoffCategory?
    let members: [String]
    let createdChat: String?
    let expiresAt: Int64
    var isExpired: Bool { Int64(Date().timeIntervalSince1970) >= expiresAt }
}

struct AgentProfile: Codable, Sendable {
    var username = ""
    var displayName = ""
    var avatar: String?
    var about = ""
    func encode(to encoder: Encoder) throws {
        var box = encoder.container(keyedBy: CodingKeys.self)
        try box.encode(username, forKey: .username)
        try box.encode(displayName, forKey: .displayName)
        try box.encode(avatar, forKey: .avatar)
        try box.encode(about, forKey: .about)
    }
    var trimmed: AgentProfile {
        AgentProfile(
            username: username.trimmingCharacters(in: .whitespacesAndNewlines),
            displayName: displayName.trimmingCharacters(in: .whitespacesAndNewlines),
            avatar: avatar,
            about: about
        )
    }
    var valid: Bool { !username.trimmingCharacters(in: .whitespacesAndNewlines).isEmpty && !displayName.trimmingCharacters(in: .whitespacesAndNewlines).isEmpty }
}

struct AgentPreview: Decodable, Sendable {
    let code, host, revision: String
    let backend: AgentBackend
    let features: [String]
    let expiresAt: Int64
    var isExpired: Bool { Int64(Date().timeIntervalSince1970) >= expiresAt }
}

enum AgentLifecycle: String, Encodable, Sendable { case disconnect, archive, restore, delete, revoke }

enum AgentIntent: Encodable, Equatable, Sendable {
    case auto, all, mention([String]), command(agent: String, generation: String, name: String)
    private enum Key: CodingKey { case kind, agents, agent, generation, name }
    func encode(to encoder: Encoder) throws {
        var box = encoder.container(keyedBy: Key.self)
        switch self {
        case .auto: try box.encode("auto", forKey: .kind)
        case .all: try box.encode("all", forKey: .kind)
        case .mention(let ids):
            try box.encode("mention", forKey: .kind)
            try box.encode(ids, forKey: .agents)
        case let .command(agent, generation, name):
            try box.encode("command", forKey: .kind)
            try box.encode(agent, forKey: .agent)
            try box.encode(generation, forKey: .generation)
            try box.encode(name, forKey: .name)
        }
    }
}

struct AgentRequest: Encodable, Sendable {
    let type = "multi_agent"
    let command: AgentCommand
    func encoded() throws -> Data {
        let encoder = JSONEncoder()
        encoder.keyEncodingStrategy = .convertToSnakeCase
        return try encoder.encode(self)
    }
}

enum AgentCommand: Encodable, Sendable {
    case roster(String?), conversations(String?), inbox(String?)
    case knowledgeAccess(WorkspaceAgent, Bool)
    case defaultAgent(String?, revision: String)
    case edit(WorkspaceAgent, AgentProfile, suggestion: String?)
    case refreshBio(WorkspaceAgent), dismissBio(WorkspaceAgent, String), manage(WorkspaceAgent, AgentLifecycle)
    case pairPreview(String), pairProgress(String), pairDecide(AgentPreview, allow: Bool, target: WorkspaceAgent?, profile: AgentProfile?)
    case dm(String), dmPreferences(chat: String, pinned: Bool, hidden: Bool)
    case members(AgentConversation, [String])
    case start(channel: String, members: [String], message: WireMessage, intent: AgentIntent)
    case send(chat: String, revision: String, message: WireMessage, intent: AgentIntent)
    case history(chat: String, older: String?), changes(chat: String, since: String)
    case work(chat: String?, agent: String?, after: String?), activity(delivery: String, after: String?)
    case resolve(AgentWork), decide(AgentWork, request: String, choice: AgentWork.Choice)
    case read(chat: String, delivery: String), readThread(String)
    case handoffs(dm: String, after: String?), confirmHandoff(AgentHandoff, HandoffDraft)
    case cancelHandoff(AgentHandoff), handoffStatus(AgentHandoff, HandoffDraft)

    private enum Key: CodingKey {
        case op, after, agent, enabled, revision, profile, suggestion, generation, action, code, allow, target, chat, pinned, hidden
        case members, channel, message, intent, older, since, delivery, expected, request, choice, dm, id, draft
    }
    func encode(to encoder: Encoder) throws {
        var box = encoder.container(keyedBy: Key.self)
        func op(_ name: String) throws { try box.encode(name, forKey: .op) }
        func profile(_ agent: WorkspaceAgent) throws {
            try box.encode(agent.id, forKey: .agent)
            try box.encode(agent.revision, forKey: .revision)
        }
        func handoff(_ proposal: AgentHandoff) throws {
            try box.encode(proposal.id, forKey: .id)
            try box.encode(proposal.revision, forKey: .revision)
        }
        switch self {
        case .roster(let after): try op("roster"); try box.encode(after, forKey: .after)
        case .conversations(let after): try op("conversations"); try box.encode(after, forKey: .after)
        case .inbox(let after): try op("inbox"); try box.encode(after, forKey: .after)
        case let .knowledgeAccess(agent, enabled):
            try op("knowledge_access"); try box.encode(agent.id, forKey: .agent); try box.encode(agent.generation, forKey: .generation); try box.encode(enabled, forKey: .enabled)
        case let .defaultAgent(id, revision):
            try op("default_agent"); try box.encode(id, forKey: .agent); try box.encode(revision, forKey: .revision)
        case let .edit(agent, value, suggestion):
            try op("edit"); try profile(agent); try box.encode(value, forKey: .profile); try box.encode(suggestion, forKey: .suggestion)
        case .refreshBio(let agent): try op("refresh_bio"); try profile(agent)
        case let .dismissBio(agent, id): try op("dismiss_bio"); try profile(agent); try box.encode(id, forKey: .suggestion)
        case let .manage(agent, action):
            try op("manage"); try profile(agent); try box.encode(agent.generation, forKey: .generation); try box.encode(action, forKey: .action)
        case .pairPreview(let code): try op("pair_preview"); try box.encode(code, forKey: .code)
        case .pairProgress(let code): try op("pair_progress"); try box.encode(code, forKey: .code)
        case let .pairDecide(preview, allow, target, value):
            try op("pair_decide"); try box.encode(preview.code, forKey: .code); try box.encode(preview.revision, forKey: .revision)
            try box.encode(allow, forKey: .allow); try box.encode(target?.id, forKey: .target)
            try box.encode(target?.generation, forKey: .generation); try box.encode(value, forKey: .profile)
        case .dm(let agent): try op("dm"); try box.encode(agent, forKey: .agent)
        case let .dmPreferences(chat, pinned, hidden):
            try op("dm_preferences"); try box.encode(chat, forKey: .chat); try box.encode(pinned, forKey: .pinned); try box.encode(hidden, forKey: .hidden)
        case let .members(chat, ids):
            try op("members"); try box.encode(chat.id, forKey: .chat); try box.encode(chat.revision, forKey: .revision); try box.encode(ids, forKey: .members)
        case let .start(channel, ids, message, intent):
            try op("start"); try box.encode(channel, forKey: .channel); try box.encode(ids, forKey: .members)
            try box.encode(message, forKey: .message); try box.encode(intent, forKey: .intent)
        case let .send(chat, revision, message, intent):
            try op("send"); try box.encode(chat, forKey: .chat); try box.encode(revision, forKey: .revision)
            try box.encode(message, forKey: .message); try box.encode(intent, forKey: .intent)
        case let .history(chat, older): try op("history"); try box.encode(chat, forKey: .chat); try box.encode(older, forKey: .older)
        case let .changes(chat, since): try op("changes"); try box.encode(chat, forKey: .chat); try box.encode(since, forKey: .since)
        case let .work(chat, agent, after):
            try op("work"); try box.encode(chat, forKey: .chat); try box.encode(agent, forKey: .agent); try box.encode(after, forKey: .after)
        case let .activity(delivery, after): try op("activity"); try box.encode(delivery, forKey: .delivery); try box.encode(after, forKey: .after)
        case .resolve(let item):
            try op("resolve"); try box.encode(item.delivery, forKey: .delivery); try box.encode(item.generation, forKey: .generation); try box.encode(item.state, forKey: .expected)
        case let .decide(item, request, choice):
            try op("decide"); try box.encode(item.delivery, forKey: .delivery); try box.encode(request, forKey: .request); try box.encode(choice, forKey: .choice)
        case let .read(chat, delivery): try op("read"); try box.encode(chat, forKey: .chat); try box.encode(delivery, forKey: .delivery)
        case .readThread(let chat): try op("read_thread"); try box.encode(chat, forKey: .chat)
        case let .handoffs(dm, after): try op("handoffs"); try box.encode(dm, forKey: .dm); try box.encode(after, forKey: .after)
        case let .confirmHandoff(value, draft): try op("confirm_handoff"); try handoff(value); try box.encode(draft, forKey: .draft)
        case let .handoffStatus(value, draft): try op("handoff_status"); try handoff(value); try box.encode(draft, forKey: .draft)
        case .cancelHandoff(let value): try op("cancel_handoff"); try handoff(value)
        }
    }
}

enum AgentOperation: String, Decodable, Sendable {
    case ok, roster, conversations, inbox, work, activity, dm, sent, history, changes, reset, handoffs, handoff
    case pairPreview = "pair_preview", pairProgress = "pair_progress"
}

struct AgentResult<Value: Decodable & Sendable>: Decodable, Sendable {
    let op: AgentOperation
    let value: Value
    private enum Key: CodingKey { case type, result, op }
    init(from decoder: Decoder) throws {
        let box = try decoder.container(keyedBy: Key.self)
        guard try box.decode(String.self, forKey: .type) == "multi_agent" else { throw APIError.incompatible }
        let result = try box.superDecoder(forKey: .result)
        op = try result.container(keyedBy: Key.self).decode(AgentOperation.self, forKey: .op)
        value = try Value(from: result)
    }

    static func decode(_ json: Data, expecting operation: AgentOperation) throws -> Value {
        let decoder = JSONDecoder()
        decoder.keyDecodingStrategy = .convertFromSnakeCase
        let result = try decoder.decode(Self.self, from: json)
        guard result.op == operation || (operation == .changes && result.op == .reset) else { throw APIError.incompatible }
        return result.value
    }
}

struct AgentRoster: Decodable, Sendable {
    let items: [WorkspaceAgent]
    let defaultAgent, next: String?
    let revision: String
    let supported: [AgentBackend]?
}
struct AgentHistory: Decodable, Sendable { let items: [AgentEntry]; let revision: String; let older: String? }
enum AgentChanges: Decodable, Sendable {
    case reset, changes([AgentEntry], revision: String, more: Bool)
    private enum Key: CodingKey { case op, items, revision, more }
    init(from decoder: Decoder) throws {
        let box = try decoder.container(keyedBy: Key.self)
        if try box.decode(AgentOperation.self, forKey: .op) == .reset { self = .reset; return }
        self = try .changes(box.decode([AgentEntry].self, forKey: .items), revision: box.decode(String.self, forKey: .revision), more: box.decode(Bool.self, forKey: .more))
    }
}
struct AgentSent: Decodable, Sendable { let chat, round: String; let fresh: Bool }
struct AgentDM: Decodable, Sendable { let chat: String }
struct AgentPairResult: Decodable, Sendable { let preview: AgentPreview }
struct AgentHandoffResult: Decodable, Sendable { let proposal: AgentHandoff }
