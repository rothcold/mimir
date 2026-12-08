import Foundation

struct EmailChallenge: Decodable, Sendable {
    let challenge: String
    let expiresAt: Int64
    let resendAt: Int64
    let deliveryAccepted: Bool
}

struct RecoveryChallenge: Decodable, Sendable {
    let challenge: String
    let expiresAt: Int64
    let resendAt: Int64
}

struct AccountEmail: Decodable, Sendable { let email: String?; let hasPassword: Bool }
struct GitHubAuthorize: Decodable, Sendable { let url: String; let expiresAt: Int64 }
struct GitHubVerified: Decodable, Sendable { let proof: String; let needsUsername: Bool; let expiresAt: Int64 }
