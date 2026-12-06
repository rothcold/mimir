import Foundation

struct GitHubIntent {
    let authorizationURL: URL
    let state: String
    let host: String
    let callbackPath: String
    let expiresAt: Int64

    init(_ response: GitHubAuthorize, callbackHost: String, now: Date = Date()) throws {
        guard let url = URL(string: response.url, encodingInvalidCharacters: false),
              let parts = URLComponents(url: url, resolvingAgainstBaseURL: false),
              Self.matches(parts, host: "github.com", path: "/login/oauth/authorize"),
              let redirect = Self.single("redirect_uri", in: parts),
              let path = ["/auth/callback", "/"].first(where: { redirect == "https://\(callbackHost)\($0)" }),
              let state = Self.single("state", in: parts), !state.isEmpty,
              now.timeIntervalSince1970 < Double(response.expiresAt) else { throw APIError.incompatible }
        authorizationURL = url
        self.state = state
        host = callbackHost
        callbackPath = path
        expiresAt = response.expiresAt
    }

    func code(from callback: URL, now: Date = Date()) throws -> String {
        guard now.timeIntervalSince1970 < Double(expiresAt),
              let parts = URLComponents(url: callback, resolvingAgainstBaseURL: false),
              Self.matches(parts, host: host, path: callbackPath),
              Self.validIssuer(in: parts),
              !((parts.queryItems ?? []).contains { $0.name == "error" }),
              Self.single("state", in: parts) == state,
              let code = Self.single("code", in: parts), !code.isEmpty, code.utf8.count <= 512 else {
            throw APIError.rejected(.invalid, "GitHub sign-in could not be verified. Start again.")
        }
        return code
    }

    private static func matches(_ parts: URLComponents, host: String, path: String) -> Bool {
        parts.scheme == "https" && parts.percentEncodedHost == host && parts.percentEncodedPath == path &&
            parts.user == nil && parts.password == nil && parts.port == nil && parts.fragment == nil
    }

    private static func validIssuer(in parts: URLComponents) -> Bool {
        let issuers = (parts.queryItems ?? []).filter { $0.name == "iss" }
        return issuers.isEmpty || (issuers.count == 1 && issuers[0].value == "https://github.com/login/oauth")
    }

    private static func single(_ name: String, in parts: URLComponents) -> String? {
        let matches = (parts.queryItems ?? []).filter { $0.name == name }
        return matches.count == 1 ? matches[0].value : nil
    }
}
