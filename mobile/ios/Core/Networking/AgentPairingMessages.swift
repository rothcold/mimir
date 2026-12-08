import Foundation

enum AgentPairDecision: String, Encodable, Sendable { case allow, deny }

enum AgentPresence: String, Decodable, Sendable { case disconnected, waiting, connecting, connected, offline }

struct AgentConnection: Decodable, Sendable, Equatable {
    let generation: String
    let bound: Bool
    let instanceName: String?
    let lastSeen: Int64?
    let presence: AgentPresence?
    let sourceIp: String?
}

enum AgentPairStatus: String, Decodable, Sendable { case waiting, connecting, connected, denied, expired, superseded }

struct AgentPairPreview: Decodable, Sendable, Equatable {
    let instanceName: String
    let platform: String
    let userCode: String
    let expiresAt: Int64
    let workspace: String
    let replacing: Bool
    let generation: String
}

struct AgentPairProgressReply: Decodable, Sendable { let status: AgentPairStatus }
