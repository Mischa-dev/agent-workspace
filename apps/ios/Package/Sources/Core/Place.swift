import Foundation

/// Where something opens. The one rule that keeps this app small: chats and
/// tasks have screens of their own, and every other address of the web app
/// opens as that page, inside the app. So a new kind of thing on the server
/// works here the day it ships.
public enum Place: Hashable, Sendable, Codable {
    case conversation(String)
    case task(String)
    /// A page of the web app, by its path.
    case web(String)

    /// An address in the web app, whole or from its `/`. `nil` when it leads
    /// somewhere else, which is the browser's business.
    public init?(_ address: String, on server: URL) {
        guard let url = URL(string: address, relativeTo: server)?.absoluteURL,
            url.host() == server.host(), url.port == server.port
        else { return nil }
        let parts = url.path().split(separator: "/").map(String.init)
        // /w/<workspace>/… (docs: apps/server/src/addresses.rs)
        if parts.count >= 4, parts[0] == "w" {
            let tail = Array(parts[2...])
            let inSpace = tail.count >= 4 && tail[0] == "s" ? Array(tail[2...]) : tail
            let inThing = tail[0] == "t" ? Array(tail[1...]) : inSpace
            if inThing.count == 2, UUID(uuidString: inThing[1]) != nil {
                switch inThing[0] {
                case "chat", "threads", "channel", "thread", "conversation", "dm":
                    self = .conversation(Self.thread(in: url) ?? inThing[1])
                    return
                case "tasks", "task":
                    self = .task(inThing[1])
                    return
                default: break
                }
            }
        }
        var path = url.path()
        if path.isEmpty { path = "/" }
        if let query = url.query() { path += "?\(query)" }
        if let fragment = url.fragment() { path += "#\(fragment)" }
        self = .web(path)
    }

    /// A thing's lasting address, for a kind with no screen here.
    public init(kind: String, id: String) {
        switch kind {
        case "channel", "thread", "dm", "group", "conversation": self = .conversation(id)
        case "task": self = .task(id)
        default: self = .web("/w/-/t/\(kind)/\(id)")
        }
    }

    /// The web app's own page for it.
    public var path: String {
        switch self {
        case .conversation(let id): "/w/-/t/conversation/\(id)"
        case .task(let id): "/w/-/t/task/\(id)"
        case .web(let path): path
        }
    }

    /// A direct message's thread is named beside it: `/dm/<id>?thread=<id>`.
    private static func thread(in url: URL) -> String? {
        URLComponents(url: url, resolvingAgainstBaseURL: false)?.queryItems?.first { $0.name == "thread" }?.value
    }
}
