import SwiftUI
import UniformTypeIdentifiers

/// Settings 10: the user's own Git public keys and the Mimir Git host key. Agent keys are managed
/// only from the Connect panel.
struct GitKeysSection: View {
    let workspace: Workspace
    let palette: Palette
    @State private var input = ""
    @State private var choosing = false
    @State private var removing: KnowledgeKey?
    private var knowledge: KnowledgeBase { workspace.knowledge }
    /// A public key line is short; anything larger is not a `.pub` file.
    private static let fileLimit = 16 * 1024

    var body: some View {
        let full = knowledge.keys.count >= KnowledgeLimits.keyCount
        let problem = input.isEmpty ? nil : GitKeyInput.problem(input)
        VStack(alignment: .leading, spacing: MeridianSize.space3) {
            Text("Add your own Git client's public key. Agent keys are not listed here.")
                .font(.callout).foregroundStyle(palette.mutedForeground)
            Text("Public key").font(.callout.weight(.semibold)).foregroundStyle(palette.foreground)
            PlainTextEditor(text: Binding(get: { input }, set: accept), palette: palette,
                            accessibilityLabel: "Public key", accessibilityIdentifier: "gitPublicKey")
                .frame(minHeight: 88)
                .modifier(InputStyle(palette: palette, focused: false))
            if let message = problem ?? knowledge.keyNotice ?? (full ? KnowledgeLimits.keys : nil) {
                MeridianAlert(text: message, tone: .error, palette: palette).accessibilityIdentifier("gitKeyError")
            }
            HStack(spacing: MeridianSize.space2) {
                Button("Choose .pub file") { choosing = true }
                    .buttonStyle(ActionStyle(palette: palette))
                Button("Add key") {
                    Task { if await workspace.addGitKey(input) { input = "" } }
                }
                .buttonStyle(ActionStyle(palette: palette, variant: .primary))
                .disabled(input.isEmpty || problem != nil || full)
                .accessibilityIdentifier("addGitKey")
            }
            HStack {
                Text("Your keys").font(.headline).foregroundStyle(palette.foreground).accessibilityAddTraits(.isHeader)
                Spacer(minLength: 0)
                Text("\(knowledge.keys.count) of \(KnowledgeLimits.keyCount)").font(.caption.monospaced()).foregroundStyle(palette.mutedForeground)
            }
            if knowledge.keysLoaded && knowledge.keys.isEmpty {
                Text("No personal keys yet.").font(.callout).foregroundStyle(palette.mutedForeground)
            }
            ForEach(knowledge.keys) { key in
                HStack(alignment: .top, spacing: MeridianSize.space2) {
                    VStack(alignment: .leading, spacing: 2) {
                        Text(verbatim: key.fingerprint).font(.caption.monospaced()).foregroundStyle(palette.foreground).textSelection(.enabled)
                        Text(verbatim: [key.algorithm, key.comment.isEmpty ? nil : key.comment,
                                        "Added \(Date(timeIntervalSince1970: Double(key.addedAt)).formatted(date: .abbreviated, time: .omitted))"]
                            .compactMap { $0 }.joined(separator: " · "))
                            .font(.caption).foregroundStyle(palette.mutedForeground)
                    }
                    Spacer(minLength: 0)
                    Button("Remove", role: .destructive) { removing = key }
                        .buttonStyle(ActionStyle(palette: palette, compact: true, fillsWidth: false))
                        .accessibilityLabel("Remove key \(key.comment.isEmpty ? key.fingerprint : key.comment)")
                }
            }
            if !knowledge.hostKeys.isEmpty {
                Text("Mimir Git host key").font(.headline).foregroundStyle(palette.foreground).accessibilityAddTraits(.isHeader)
                ForEach(knowledge.hostKeys, id: \.fingerprint) { host in
                    KnowledgeCopyRow(label: "host key fingerprint", value: "\(host.algorithm) \(host.fingerprint)", palette: palette)
                }
                Text("Check it the first time your Git client connects.").font(.caption).foregroundStyle(palette.mutedForeground)
            }
        }
        .disabled(workspace.busy)
        .fileImporter(isPresented: $choosing, allowedContentTypes: [.data, .text]) { result in
            switch result {
            case .success(let url):
                guard let value = Self.read(url), !value.isEmpty else {
                    input = ""
                    knowledge.keyNotice = "Choose a public key file (.pub) of at most 16 KB."
                    return
                }
                accept(value)
            case .failure(let error): workspace.report(error)
            }
        }
        .confirmationDialog(removing.map { "Remove \($0.comment.isEmpty ? $0.fingerprint : $0.comment)?" } ?? "Remove key?",
                            isPresented: Binding(get: { removing != nil }, set: { if !$0 { removing = nil } }), titleVisibility: .visible) {
            if let removing {
                Button("Remove key", role: .destructive) { Task { await workspace.removeGitKey(removing.id) } }
            }
        } message: {
            Text("Git clients using this key lose access. You can add it again later.")
        }
    }

    private func accept(_ value: String) {
        if knowledgePublicKeyProblem(input: value) == .privateKey {
            input = ""
            knowledge.keyNotice = GitKeyInput.problem(value)
        } else {
            input = value
            knowledge.keyNotice = nil
        }
    }

    /// Reads a small local text file. The private key check runs on the text before anything is sent.
    private static func read(_ url: URL) -> String? {
        let access = url.startAccessingSecurityScopedResource()
        defer { if access { url.stopAccessingSecurityScopedResource() } }
        guard let handle = try? FileHandle(forReadingFrom: url) else { return nil }
        defer { try? handle.close() }
        guard let data = try? handle.read(upToCount: fileLimit + 1), data.count <= fileLimit else { return nil }
        return String(data: data, encoding: .utf8)
    }
}
