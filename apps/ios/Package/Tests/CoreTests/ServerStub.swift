import Foundation

@testable import Core

/// A server made of a closure, so what the network does is up to the test.
final class ServerStub: URLProtocol, @unchecked Sendable {
    struct Call: Sendable {
        var path: String
        var headers: [String: String]
        var body: Data
        var key: String { headers["idempotency-key"] ?? headers["Idempotency-Key"] ?? "" }
    }
    typealias Answer = @Sendable (Call) throws -> (Int, String)

    private static let lock = NSLock()
    nonisolated(unsafe) private static var answers: [String: Answer] = [:]

    /// A network that reaches only this stub. Each has a name of its own, so
    /// tests can run side by side.
    static func network(_ answer: @escaping Answer) -> (server: URL, network: URLSession) {
        let host = "\(UUID().uuidString.lowercased()).test"
        lock.withLock { answers[host] = answer }
        let configuration = URLSessionConfiguration.ephemeral
        configuration.protocolClasses = [ServerStub.self]
        return (URL(string: "https://\(host)")!, URLSession(configuration: configuration))
    }

    override class func canInit(with _: URLRequest) -> Bool { true }
    override class func canonicalRequest(for request: URLRequest) -> URLRequest { request }
    override func stopLoading() {}

    override func startLoading() {
        var body = Data()
        if let stream = request.httpBodyStream {
            stream.open()
            var buffer = [UInt8](repeating: 0, count: 4096)
            while case let count = stream.read(&buffer, maxLength: buffer.count), count > 0 { body.append(buffer, count: count) }
            stream.close()
        }
        let call = Call(path: request.url!.path(), headers: request.allHTTPHeaderFields ?? [:], body: body)
        do {
            guard let answer = Self.lock.withLock({ Self.answers[request.url!.host()!] }) else { throw URLError(.cannotFindHost) }
            let (status, text) = try answer(call)
            let response = HTTPURLResponse(url: request.url!, statusCode: status, httpVersion: nil, headerFields: ["content-type": "application/json"])!
            client?.urlProtocol(self, didReceive: response, cacheStoragePolicy: .notAllowed)
            client?.urlProtocol(self, didLoad: Data(text.utf8))
            client?.urlProtocolDidFinishLoading(self)
        } catch { client?.urlProtocol(self, didFailWithError: error) }
    }
}

/// What a stub was asked, in order.
final class Calls: @unchecked Sendable {
    private let lock = NSLock()
    private var calls: [ServerStub.Call] = []
    func add(_ call: ServerStub.Call) -> Int { lock.withLock { calls.append(call); return calls.count } }
    var all: [ServerStub.Call] { lock.withLock { calls } }
}

/// A folder of the test's own, for what the app would keep on the device.
func someFolder() -> URL { .temporaryDirectory.appending(path: "workspace-tests-\(UUID().uuidString)") }

@MainActor
func session(_ answer: @escaping ServerStub.Answer, in folder: URL = someFolder()) -> Session {
    let (server, network) = ServerStub.network(answer)
    let account = Account(
        server: server, workspace: "home",
        cookieLines: ["agent_workspace_session=secret; Path=/; HttpOnly", "agent_workspace_csrf=token; Path=/"])
    return Session(
        account: account, cache: Cache(folder: folder.appending(path: "answers")),
        outbox: Outbox(file: folder.appending(path: "outbox.json")), network: network)
}
