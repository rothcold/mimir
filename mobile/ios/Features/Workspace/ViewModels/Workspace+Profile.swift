import Foundation
import ImageIO
import UniformTypeIdentifiers

extension Workspace {
    func identity(_ role: IdentityRole) -> Profile.Identity? {
        role == .owner ? profile?.owner : profile?.agent
    }

    func identityName(_ role: IdentityRole) -> String {
        guard let name = identity(role)?.name, !name.isEmpty else { return role.defaultName }
        return name
    }

    func identityAvatar(_ role: IdentityRole) -> CGImage? {
        guard let id = identity(role)?.avatar, case .image(let image) = profileAvatars[id] else { return nil }
        return image
    }

    func discardProfileAvatars() {
        profileAvatarGeneration += 1
        profileAvatars.removeAll()
    }

    private func acceptProfile(_ next: Profile) {
        profile = next
        profileAvatars = profileAvatars.filter { avatarIDs.contains($0.key) }
    }

    func refreshProfile(_ api: NativeAPI) async throws {
        let receipt: ProfileReceipt = try await api.call(.profile, .profile)
        acceptProfile(receipt.profile)
    }

    private var avatarIDs: Set<String> {
        if multiAgent { return Set(agents.roster.compactMap(\.avatar) + [profile?.owner.avatar].compactMap { $0 }) }
        return Set([profile?.owner.avatar, profile?.agent.avatar].compactMap { $0 })
    }

    func loadProfileAvatars(_ api: NativeAPI) async throws {
        guard foregroundAvatars else { return }
        let generation = profileAvatarGeneration
        for id in avatarIDs {
            guard profileAvatarGeneration == generation else { return }
            switch profileAvatars[id] {
            case .image: continue
            case .unavailable(let until) where .now < until: continue
            default: break
            }
            let result: (NativeAttachment, Data)?
            do {
                result = try await api.downloadAvatar(id: id) { [weak self] in
                    await self?.profileAvatarGeneration == generation
                }
            } catch APIError.rejected(let code, _) where code != .unauthorized {
                result = nil
            }
            guard profileAvatarGeneration == generation else { return }
            if let (attachment, data) = result, let image = Self.avatarThumbnail(attachment, data: data) {
                profileAvatars[id] = .image(image)
            } else {
                profileAvatars[id] = .unavailable(until: .now.advanced(by: .seconds(60)))
            }
        }
    }

    private static func avatarThumbnail(_ attachment: NativeAttachment, data: Data) -> CGImage? {
        guard let expected = UTType(mimeType: attachment.mime),
              let source = CGImageSourceCreateWithData(data as CFData, [kCGImageSourceShouldCache: false] as CFDictionary),
              CGImageSourceGetType(source) as String? == expected.identifier,
              CGImageSourceGetStatus(source) == .statusComplete,
              let properties = CGImageSourceCopyPropertiesAtIndex(source, 0, nil) as? [CFString: Any],
              let width = properties[kCGImagePropertyPixelWidth] as? Int,
              let height = properties[kCGImagePropertyPixelHeight] as? Int,
              (1...8192).contains(width), (1...8192).contains(height), width * height <= 32 * 1024 * 1024 else { return nil }
        return CGImageSourceCreateThumbnailAtIndex(source, 0, [
            kCGImageSourceCreateThumbnailFromImageAlways: true,
            kCGImageSourceCreateThumbnailWithTransform: true,
            kCGImageSourceThumbnailMaxPixelSize: 128,
            kCGImageSourceShouldCacheImmediately: true,
        ] as CFDictionary)
    }

    func settingsProfile(_ role: IdentityRole, patch: IdentityPatch) async {
        await use { api in try await patchProfile(api, role: role, patch: patch) }
    }

    func updateAvatar(_ role: IdentityRole, url: URL) async {
        await use(transfer: true) { api in
            let item = try await api.upload(url, purpose: .avatar, mime: nil)
            try await patchProfile(api, role: role, patch: IdentityPatch(avatar: .set(item.id)))
        }
    }

    private func patchProfile(_ api: NativeAPI, role: IdentityRole, patch: IdentityPatch) async throws {
        let request = NativeRequest.updateProfile(owner: role == .owner ? patch : nil, agent: role == .agent ? patch : nil)
        let receipt: ProfileReceipt = try await api.call(request, .profile)
        acceptProfile(receipt.profile)
        try await loadProfileAvatars(api)
    }

    func syncProfile(_ backend: String?) async {
        await use { api in
            let receipt: ProfileReceipt = try await api.call(.syncProfile(backend: backend), .profile)
            acceptProfile(receipt.profile)
            try await loadProfileAvatars(api)
            switch receipt.profile.sync?.refresh {
            case .refreshed: message = "Agent profile refreshed."
            case .timedOut: message = "The backend didn’t respond before the refresh deadline."
            case .offline: message = "The backend is offline."
            case nil: break
            }
            backends = try await api.backends()
        }
    }

    func revoke(_ id: String) async {
        await use { api in
            let result: Revocation = try await api.call(.revokeDevice(id: id), .revoked)
            if result.current { await clearAuthorization(api) }
            else { devices = try await api.devices() }
        }
    }
}

