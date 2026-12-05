import Foundation

extension Workspace {
    func download(_ id: String) async {
        await use(transfer: true) { api in
            let generation = fileGeneration
            let result = try await api.download(id: id)
            try await checkFileAuthorization(api)
            guard generation == fileGeneration else { result.discard(); return }
            file = result
        }
    }

    func authorizeFileExport(_ presented: DownloadedFile) async -> Bool {
        var allowed = false
        await use { api in
            guard file === presented else { return }
            try await checkFileAuthorization(api)
            allowed = file === presented
        }
        return allowed
    }

    func checkFileAuthorization(_ api: NativeAPI) async throws {
        do {
            try await api.validateMediaAccess()
            nextFileAuthorization = .now.advanced(by: .seconds(1))
        } catch {
            dismissFile()
            throw error
        }
    }

    func dismissFile() {
        fileGeneration += 1
        file?.discard()
        file = nil
    }

    func cancelTransfer() async {
        guard transferring else { return }
        await api?.close()
    }
}

