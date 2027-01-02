import CryptoKit
import Foundation

/// Signing in through the system browser (the server's `auth/app.rs`). The
/// app never sees a password: the person approves in the browser, and the
/// code it sends back works once, and only with the verifier kept here.
public struct SignIn: Sendable {
    public static let scheme = "agent-workspace"

    public let server: URL
    private let verifier = Self.random()
    private let state = Self.random()

    public init(server: URL) { self.server = server }

    /// What the browser opens.
    public var page: URL {
        let challenge = Self.plain(Data(SHA256.hash(data: Data(verifier.utf8))))
        return server.appending(path: "oauth/app").appending(queryItems: [
            URLQueryItem(name: "challenge", value: challenge),
            URLQueryItem(name: "state", value: state),
        ])
    }

    /// Trades what the browser came back with for a session.
    public func finish(_ callback: URL, network: URLSession = Client.network()) async throws -> Account {
        let values = URLComponents(url: callback, resolvingAgainstBaseURL: false)?.queryItems ?? []
        guard callback.scheme == Self.scheme,
            values.first(where: { $0.name == "state" })?.value == state,
            let code = values.first(where: { $0.name == "code" })?.value
        else { throw Refusal(outcome: "invalid_request", message: "That sign-in wasn’t the one this app asked for. Try again.") }

        var request = URLRequest(url: server.appending(path: "api/v1/auth/app"))
        request.httpMethod = "POST"
        request.setValue("application/json", forHTTPHeaderField: "content-type")
        request.httpBody = try JSONEncoder().encode(["code": code, "verifier": verifier])
        let (data, response) = try await network.data(for: request)
        guard let response = response as? HTTPURLResponse, response.statusCode == 200 else {
            throw Refusal(outcome: "unauthenticated", message: "The sign-in ran out or was already used. Try again.")
        }
        let lines = Self.cookieLines(of: response)
        let person = try JSONDecoder().decode(Me.self, from: data)
        return Account(server: server, workspace: person.home ?? "-", cookieLines: lines)
    }

    /// Foundation joins repeated headers with commas, and a cookie's date has
    /// one of its own. A new cookie starts where a name and "=" follow.
    static func cookieLines(of response: HTTPURLResponse) -> [String] {
        let joined = response.value(forHTTPHeaderField: "set-cookie") ?? ""
        return joined.split(separator: /,\s*(?=[^;,=\s]+=)/).map(String.init)
    }

    /// The address someone typed, as a server's: `https` unless they say
    /// otherwise, and nothing after the host. Only this computer may go
    /// without encryption, for tests.
    public static func server(from typed: String) -> URL? {
        let typed = typed.trimmingCharacters(in: .whitespacesAndNewlines)
        guard !typed.isEmpty, var parts = URLComponents(string: typed.contains("://") ? typed : "https://\(typed)"),
            let host = parts.host, !host.isEmpty
        else { return nil }
        parts.path = ""
        parts.query = nil
        parts.fragment = nil
        parts.user = nil
        parts.password = nil
        parts.scheme = parts.scheme?.lowercased()
        guard parts.scheme == "https" || (parts.scheme == "http" && ["127.0.0.1", "localhost"].contains(host)) else { return nil }
        return parts.url
    }

    private static func random() -> String {
        plain(Data((0..<32).map { _ in UInt8.random(in: .min ... .max) }))
    }

    private static func plain(_ data: Data) -> String {
        data.base64EncodedString().replacing("+", with: "-").replacing("/", with: "_").replacing("=", with: "")
    }
}

/// Who is signed in (`GET /api/v1/auth/session`), which isn't an operation.
public struct Me: Codable, Hashable, Sendable {
    public struct Person: Codable, Hashable, Sendable {
        public var actorId: String
        public var displayName: String
        public var defaultOrganizationId: String?
    }
    public struct Workspace: Codable, Hashable, Sendable, Identifiable {
        public var id: String
        public var name: String
    }
    public var user: Person?
    public var organizations: [Workspace]
    /// Where the log of changes stood when this was read.
    public var position: String?

    var home: String? { user?.defaultOrganizationId ?? organizations.first?.id }
}
