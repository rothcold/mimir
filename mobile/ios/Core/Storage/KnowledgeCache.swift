import CryptoKit
import Foundation

/// The Keychain credential scopes this directory to one enrollment, not just a server.
/// No credential, file path or library name appears in a filesystem name.
struct KnowledgeCache {
    private let root: URL

    init(selection: ServerSelection, credential: Data) {
        let scope = Self.digest(Data(selection.keychainAccount.utf8) + credential)
        root = URL.applicationSupportDirectory.appending(path: "MimirKnowledge/\(scope)", directoryHint: .isDirectory)
    }

    private static func digest(_ data: Data) -> String {
        SHA256.hash(data: data).map { String(format: "%02x", $0) }.joined()
    }

    private func url(_ key: String) -> URL { root.appending(path: Self.digest(Data(key.utf8))) }

    func read<T: Decodable>(_ key: String, as: T.Type) -> T? {
        guard let data = try? Data(contentsOf: url(key)) else { return nil }
        return try? JSONDecoder().decode(T.self, from: data)
    }

    @discardableResult func write<T: Encodable>(_ key: String, _ item: T) -> Bool {
        do {
            var directory = root
            try FileManager.default.createDirectory(at: directory, withIntermediateDirectories: true)
            var values = URLResourceValues()
            values.isExcludedFromBackup = true
            try directory.setResourceValues(values)
            let data = try JSONEncoder().encode(item)
            #if os(iOS)
            try data.write(to: url(key), options: [.atomic, .completeFileProtection])
            #else
            try data.write(to: url(key), options: .atomic)
            #endif
            return true
        } catch { return false }
    }

    func remove(_ key: String) { try? FileManager.default.removeItem(at: url(key)) }
    func clear() { try? FileManager.default.removeItem(at: root) }

    struct Library: Codable {
        let id: String
        let global: Bool
        let name: String
        let bound: Bool
        let head: String?
        let updated: Int64?
        let clone: String

        init(_ item: KnowledgeLibrary) {
            id = item.id
            global = item.kind == .global
            name = item.name
            bound = item.bound
            head = item.head
            updated = item.updatedAt
            clone = item.cloneUrl
        }

        var value: KnowledgeLibrary {
            KnowledgeLibrary(id: id, kind: global ? .global : .agent, name: name, bound: bound,
                             head: head, updatedAt: updated, cloneUrl: clone)
        }
    }

    struct Entry: Codable {
        let path: String
        let directory: Bool
        let size: UInt64?

        init(_ item: KnowledgeEntry) {
            path = item.path
            directory = item.kind == .directory
            size = item.size
        }

        var value: KnowledgeEntry { KnowledgeEntry(path: path, kind: directory ? .directory : .file, size: size) }
    }

    struct Folder: Codable {
        let commit: String?
        let items: [Entry]
        // Older caches do not say whether the last page was fetched.
        let complete: Bool?
    }

    struct File: Codable {
        let commit: String
        let text: String
    }
}
