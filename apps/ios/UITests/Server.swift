import Foundation

/// The server the tests run against (tools/test_server.py), and a second
/// person at it: what the tests do here is what the app has to hear about.
@MainActor
struct Server: Decodable {
    var url: URL
    var login: String
    var password: String
    var space: String
    var channel: String
    var task: String
    var page: String

    /// `xcodebuild` hands the tests what starts with TEST_RUNNER_, without it.
    static let current: Server = {
        let text = ProcessInfo.processInfo.environment["WORKSPACE_TEST_SERVER"] ?? ""
        guard let server = try? JSONDecoder().decode(Server.self, from: Data(text.utf8)) else {
            fatalError("Start tools/test_server.py and pass its line on as TEST_RUNNER_WORKSPACE_TEST_SERVER")
        }
        return server
    }()

    /// A browser's session of its own. Kept: the server limits how often
    /// someone signs in.
    private static var session: URLSession?
    private static var workspace = ""

    private func signIn() async throws -> URLSession {
        if let session = Self.session { return session }
        let session = URLSession(configuration: .ephemeral)
        _ = try await send("api/v1/auth/login", ["loginName": login, "password": password], in: session)
        let me = try await send("api/v1/auth/session", nil, in: session)
        Self.workspace = (me["organizations"] as? [[String: Any]])?.first?["id"] as? String ?? ""
        Self.session = session
        return session
    }

    /// Runs an operation as that other device.
    @discardableResult
    func run(_ name: String, _ arguments: [String: Any]) async throws -> [String: Any] {
        let session = try await signIn()
        let answer = try await send("api/v2/w/\(Self.workspace)/ops/\(name)", arguments, in: session)
        return answer["value"] as? [String: Any] ?? [:]
    }

    private func send(_ path: String, _ body: [String: Any]?, in session: URLSession) async throws -> [String: Any] {
        var request = URLRequest(url: url.appending(path: path))
        request.setValue("\(url.scheme!)://\(url.host()!):\(url.port!)", forHTTPHeaderField: "origin")
        if let body {
            request.httpMethod = "POST"
            request.httpBody = try JSONSerialization.data(withJSONObject: body)
            request.setValue("application/json", forHTTPHeaderField: "content-type")
            request.setValue(UUID().uuidString, forHTTPHeaderField: "idempotency-key")
            let token = session.configuration.httpCookieStorage?.cookies?.first { $0.name.hasSuffix("csrf") }?.value
            request.setValue(token, forHTTPHeaderField: "x-csrf-token")
        }
        let (data, response) = try await session.data(for: request)
        let status = (response as! HTTPURLResponse).statusCode
        guard status == 200 else { throw NSError(domain: "\(path): \(status) \(String(decoding: data, as: UTF8.self))", code: status) }
        return try JSONSerialization.jsonObject(with: data) as? [String: Any] ?? [:]
    }
}
