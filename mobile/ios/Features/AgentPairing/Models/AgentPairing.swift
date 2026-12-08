import Foundation

extension AgentPresence {
    var label: String {
        switch self {
        case .connected: "Connected"
        case .disconnected: "Not connected"
        case .connecting: "Hermes is connecting…"
        case .waiting: "Waiting for Hermes"
        case .offline: "Offline"
        }
    }
}

extension AgentConnection {
    /// The native plugin reports `Hermes · <hostname>`; any other label is not a hostname.
    var reportedHostname: String? {
        let prefix = "Hermes · "
        guard let name = instanceName, name.hasPrefix(prefix) else { return nil }
        let host = name.dropFirst(prefix.count)
        let allowed = host.unicodeScalars.allSatisfy { $0.isASCII && (CharacterSet.alphanumerics.contains($0) || $0 == "." || $0 == "-") }
        return !host.isEmpty && allowed ? String(host) : nil
    }
}

extension AgentPairStatus {
    var result: String {
        switch self {
        case .waiting: "Allowed. Waiting for Hermes to connect…"
        case .connecting: "Hermes is connecting…"
        case .connected: "Hermes connected"
        case .denied: "Pairing cancelled"
        case .expired: "Connection code expired"
        case .superseded: "Pairing request no longer applies"
        }
    }
}

enum PairingCode {
    private static let alphabet = Set("ABCDEFGHJKLMNPQRSTUVWXYZ23456789")

    /// Accepts the eight-character code with or without its separator, in any case.
    static func normalize(_ value: String) -> String {
        let compact = value.trimmingCharacters(in: .whitespacesAndNewlines).uppercased()
        guard compact.count == 8, compact.allSatisfy(alphabet.contains) else { return compact }
        return "\(compact.prefix(4))-\(compact.suffix(4))"
    }

    static func isValid(_ value: String) -> Bool {
        let parts = value.split(separator: "-", omittingEmptySubsequences: false)
        return parts.count == 2 && parts.allSatisfy { $0.count == 4 && $0.allSatisfy(alphabet.contains) }
    }
}
