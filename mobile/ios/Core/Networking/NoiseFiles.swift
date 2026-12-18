import Foundation

struct AttachmentInput: Sendable {
    let filename: String
    let handle: FileHandle
    let size: UInt64

    init(url: URL, purpose: UploadPurpose) throws { try self.init(url: url, limit: purpose.limit) }

    init(url: URL, limit: UInt64, oversized: String? = nil) throws {
        guard url.isFileURL,
              let values = try? url.resourceValues(forKeys: [.isRegularFileKey, .fileSizeKey]),
              values.isRegularFile == true, let length = values.fileSize, length >= 0 else { throw APIError.localFile }
        if UInt64(length) > limit, let oversized { throw APIError.rejected(.limit, oversized) }
        guard length > 0, UInt64(length) <= limit else {
            throw APIError.rejected(.limit, "Choose a nonempty file up to \(limit / 1_048_576) MiB.")
        }
        guard let handle = try? FileHandle(forReadingFrom: url) else { throw APIError.localFile }
        self.handle = handle
        filename = url.lastPathComponent
        size = UInt64(length)
    }

    func chunk(count: Int) throws -> Data {
        var data = Data()
        while data.count < count {
            guard let piece = try? handle.read(upToCount: count - data.count), !piece.isEmpty else {
                throw APIError.localFile
            }
            data.append(piece)
        }
        return data
    }
}

final class DownloadedFile: Identifiable, Sendable {
    let attachment: NativeAttachment
    let url: URL
    private let directory: URL
    private static let directoryPrefix = "rothcold-noise-file-"

    var id: String { attachment.id }

    init(_ attachment: NativeAttachment) throws {
        self.attachment = attachment
        let safeName = attachment.filename
        guard !["", ".", ".."].contains(safeName), !safeName.contains("/"), !safeName.contains("\\"),
              !safeName.contains(where: \.isNewline), !safeName.utf8.contains(0) else { throw APIError.incompatible }
        directory = FileManager.default.temporaryDirectory.appending(path: Self.directoryPrefix + UUID().uuidString)
        url = directory.appending(path: safeName)
        var directoryAttributes: [FileAttributeKey: Any] = [.posixPermissions: 0o700]
        var fileAttributes: [FileAttributeKey: Any] = [.posixPermissions: 0o600]
        #if os(iOS)
        directoryAttributes[.protectionKey] = FileProtectionType.complete
        fileAttributes[.protectionKey] = FileProtectionType.complete
        #endif
        do {
            try FileManager.default.createDirectory(at: directory, withIntermediateDirectories: false,
                                                    attributes: directoryAttributes)
            guard FileManager.default.createFile(atPath: url.path, contents: nil, attributes: fileAttributes) else {
                throw APIError.localFile
            }
        } catch {
            discard()
            throw APIError.localFile
        }
    }

    deinit { discard() }

    func discard() { try? FileManager.default.removeItem(at: directory) }

    static func discardPreviousDownloads() {
        let manager = FileManager.default
        let files = try? manager.contentsOfDirectory(at: manager.temporaryDirectory, includingPropertiesForKeys: nil)
        for file in files ?? [] where file.lastPathComponent.hasPrefix(directoryPrefix) {
            try? manager.removeItem(at: file)
        }
    }
}

/// Bytes for one upload: a local file or text staged in memory.
enum UploadSource: Sendable {
    case file(AttachmentInput)
    case bytes(Data)

    var size: UInt64 {
        switch self {
        case .file(let input): input.size
        case .bytes(let data): UInt64(data.count)
        }
    }

    func chunk(offset: UInt64, count: Int) throws -> Data {
        switch self {
        case .file(let input): return try input.chunk(count: count)
        case .bytes(let data):
            let start = data.startIndex + Int(offset)
            return data.subdata(in: start..<start + count)
        }
    }

    func checkExhausted() throws {
        if case .file(let input) = self, !(try input.handle.read(upToCount: 1) ?? Data()).isEmpty { throw APIError.localFile }
    }
}

extension WireLink {
    func upload(start: NativeRequest, source: UploadSource) async throws -> NativeAttachment {
        let encoder = JSONEncoder()
        encoder.keyEncodingStrategy = .convertToSnakeCase
        return try await upload(start: encoder.encode(start), source: source)
    }

    func upload(start: Data, source: UploadSource) async throws -> NativeAttachment {
        try await send(json: start)
        guard case .uploadReady = try await receive() else { throw APIError.incompatible }
        var sent: UInt64 = 0
        var sequence: UInt32 = 0
        let deadline = ContinuousClock.now.advanced(by: .seconds(120))
        while sent < source.size {
            try checkTransfer(deadline)
            let count = Int(min(source.size - sent, UInt64(nativeChunkBytes())))
            let bytes = try source.chunk(offset: sent, count: count)
            try await socket.write(codec.uploadChunk(sequence: sequence, bytes: bytes))
            guard case .uploadChunkAccepted(let accepted) = try await receive(), accepted == sequence else {
                throw APIError.incompatible
            }
            sequence += 1
            sent += UInt64(count)
        }
        try source.checkExhausted()
        try checkTransfer(deadline)
        try await send(.uploadFinish)
        guard case .uploadComplete(let item) = try await receive(), item.size == source.size else {
            throw APIError.incompatible
        }
        return item
    }

    func download(id: String) async throws -> DownloadedFile {
        try await send(.download(id: id))
        guard case .downloadStart(let item) = try await receive(), item.id == id, item.size <= UploadPurpose.turn.limit else {
            throw APIError.incompatible
        }
        let file = try DownloadedFile(item)
        do {
            let handle = try FileHandle(forWritingTo: file.url)
            defer { try? handle.close() }
            _ = try await receiveFile(item.size) { try handle.write(contentsOf: $0) }
            try handle.synchronize()
            return file
        } catch {
            file.discard()
            throw error
        }
    }

    func downloadAvatar(id: String, isCurrent: @Sendable () async -> Bool) async throws -> (NativeAttachment, Data)? {
        guard await isCurrent() else { return nil }
        try await send(.download(id: id), timeout: 3)
        guard case .downloadStart(let item) = try await receive(timeout: 3), item.id == id else {
            throw APIError.incompatible
        }
        guard item.size > 0, item.size <= UploadPurpose.avatar.limit, item.kind == "image",
              ["image/png", "image/jpeg", "image/gif", "image/webp"].contains(item.mime) else {
            try await cancelDownload(timeout: 3)
            return nil
        }
        let deadline = ContinuousClock.now.advanced(by: .seconds(8))
        var data = Data(capacity: Int(item.size))
        let completed = try await receiveFile(item.size, timeout: 3, shouldContinue: {
            guard ContinuousClock.now < deadline else { return false }
            return await isCurrent()
        }) { data.append($0) }
        return completed ? (item, data) : nil
    }

    private func receiveFile(_ size: UInt64, timeout: TimeInterval = 30,
                             shouldContinue: () async -> Bool = { true },
                             consume: (Data) throws -> Void) async throws -> Bool {
        let deadline = ContinuousClock.now.advanced(by: .seconds(120))
        var sequence: UInt32 = 0
        var remaining = size
        while true {
            if !(await shouldContinue()) {
                try await cancelDownload(timeout: timeout)
                return false
            }
            try checkTransfer(deadline)
            try await send(.downloadNext, timeout: timeout)
            let reply = try await receive(timeout: timeout)
            if remaining == 0 {
                guard case .downloadComplete = reply else { throw APIError.incompatible }
                return true
            }
            let count = Int(min(remaining, UInt64(nativeChunkBytes())))
            guard case .downloadChunk(let next, let bytes) = reply, next == sequence, bytes.count == count else {
                throw APIError.incompatible
            }
            try consume(bytes)
            sequence += 1
            remaining -= UInt64(count)
        }
    }

    private func cancelDownload(timeout: TimeInterval) async throws {
        try await send(.downloadCancel, timeout: timeout)
        guard case .downloadCancelled = try await receive(timeout: timeout) else { throw APIError.incompatible }
    }

    private func checkTransfer(_ deadline: ContinuousClock.Instant) throws {
        try Task.checkCancellation()
        guard ContinuousClock.now < deadline else { throw APIError.disconnected }
    }
}
