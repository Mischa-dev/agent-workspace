import Foundation

/// One of the server's operations: its arguments, and what it answers.
/// `API.generated.swift` has the ones the app uses.
public protocol Operation: Codable, Hashable, Sendable {
    associatedtype Answer: Codable, Hashable, Sendable
    static var name: String { get }
    static var writes: Bool { get }
}

private struct Envelope<Value: Decodable>: Decodable { var value: Value }

/// Why the server said no, in its own words.
public struct Refusal: Error, LocalizedError, Hashable {
    public var outcome: String
    public var message: String
    public var errorDescription: String? { message }
}

/// The session has ended: signed out here or elsewhere, or expired.
public struct SignedOut: Error {}

/// Speaks to one server as one signed-in person, the way the web app does.
public struct Client: Sendable {
    public var account: Account
    private let network: URLSession

    public init(account: Account, network: URLSession = Client.network()) {
        self.account = account
        self.network = network
    }

    /// Cookies and caches are this app's own business, so the system keeps none.
    public static func network() -> URLSession {
        let configuration = URLSessionConfiguration.ephemeral
        configuration.httpCookieStorage = nil
        configuration.urlCache = nil
        configuration.timeoutIntervalForRequest = 30
        return URLSession(configuration: configuration)
    }

    /// Runs an operation. `key` names one write: sent again with the same
    /// key, it happens once.
    public func run<Op: Operation>(_ operation: Op, key: String = UUID().uuidString) async throws -> Op.Answer {
        let data = try await answer(to: operation, key: key)
        return try Self.read(Op.self, from: data)
    }

    /// The same, as the server wrote it, for keeping.
    func answer<Op: Operation>(to operation: Op, key: String = UUID().uuidString) async throws -> Data {
        var request = URLRequest(url: account.server.appending(path: "api/v2/w/\(account.workspace)/ops/\(Op.name)"))
        request.httpMethod = "POST"
        request.httpBody = try JSONEncoder().encode(operation)
        request.setValue("application/json", forHTTPHeaderField: "content-type")
        if Op.writes { request.setValue(key, forHTTPHeaderField: "idempotency-key") }
        return try await send(request)
    }

    static func read<Op: Operation>(_: Op.Type, from data: Data) throws -> Op.Answer {
        try JSONDecoder().decode(Envelope<Op.Answer>.self, from: data).value
    }

    /// Reads an address of the server's outside its operations.
    public func get(_ path: String, query: [URLQueryItem] = []) async throws -> Data {
        var url = account.server.appending(path: path)
        if !query.isEmpty { url.append(queryItems: query) }
        return try await send(URLRequest(url: url))
    }

    public func post(_ path: String) async throws {
        var request = URLRequest(url: account.server.appending(path: path))
        request.httpMethod = "POST"
        request.httpBody = Data("{}".utf8)
        request.setValue("application/json", forHTTPHeaderField: "content-type")
        _ = try await send(request)
    }

    private func send(_ request: URLRequest) async throws -> Data {
        var request = request
        request.setValue(account.origin, forHTTPHeaderField: "origin")
        request.setValue(account.cookieHeader, forHTTPHeaderField: "cookie")
        request.setValue(account.requestToken, forHTTPHeaderField: "x-csrf-token")
        let (data, response) = try await network.data(for: request)
        let status = (response as? HTTPURLResponse)?.statusCode ?? 0
        if status == 401 { throw SignedOut() }
        struct Said: Decodable { var outcome: String?; var code: String?; var message: String? }
        let said = (200..<300).contains(status) ? nil : try? JSONDecoder().decode(Said.self, from: data)
        if !(200..<300).contains(status) {
            // A server being restarted or a proxy in front of it: worth trying again.
            if status >= 500 || status == 429 { throw URLError(.badServerResponse) }
            throw Refusal(
                outcome: said?.outcome ?? said?.code ?? "http_\(status)",
                message: said?.message ?? "The server answered with an error (\(status))."
            )
        }
        return data
    }

    func socket(_ path: String) -> URLSessionWebSocketTask {
        var parts = URLComponents(url: account.server.appending(path: path), resolvingAgainstBaseURL: false)!
        parts.scheme = parts.scheme == "http" ? "ws" : "wss"
        var request = URLRequest(url: parts.url!)
        request.setValue(account.origin, forHTTPHeaderField: "origin")
        let socket = network.webSocketTask(with: request)
        socket.maximumMessageSize = 8 * 1024 * 1024
        return socket
    }
}

/// Whether trying the same thing again later could work.
public func isPassing(_ error: Error) -> Bool { error is URLError }

/// What to tell the person about a failure.
public func words(for error: Error) -> String {
    switch error {
    case let refusal as Refusal: refusal.message
    case is SignedOut: "You’ve been signed out."
    case let error as URLError where error.code == .notConnectedToInternet: "You’re offline."
    case is URLError: "Can’t reach the server."
    default: "The app didn’t understand the server’s answer. It may need an update."
    }
}
