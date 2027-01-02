import Foundation
import Security

/// A signed-in person on one server. It holds an ordinary browser session, so
/// the web pages the app shows are signed in by the same one.
public struct Account: Codable, Hashable, Sendable {
    public var server: URL
    /// The workspace the app shows, by id.
    public var workspace: String
    /// The `Set-Cookie` lines the session came with.
    var cookieLines: [String]

    public init(server: URL, workspace: String = "-", cookieLines: [String]) {
        self.server = server
        self.workspace = workspace
        self.cookieLines = cookieLines
    }

    /// For the web view's own cookie store.
    public var cookies: [HTTPCookie] {
        cookieLines.flatMap { HTTPCookie.cookies(withResponseHeaderFields: ["Set-Cookie": $0], for: server) }
    }

    private var pairs: [(name: Substring, value: Substring)] {
        cookieLines.compactMap { line in
            let pair = line.prefix { $0 != ";" }
            guard let equals = pair.firstIndex(of: "=") else { return nil }
            return (pair[..<equals], pair[pair.index(after: equals)...])
        }
    }

    var cookieHeader: String { pairs.map { "\($0.name)=\($0.value)" }.joined(separator: "; ") }

    /// The server asks every write to repeat this cookie in a header.
    var requestToken: String { pairs.first { $0.name.hasSuffix("agent_workspace_csrf") }.map { String($0.value) } ?? "" }

    var origin: String {
        var origin = "\(server.scheme ?? "https")://\(server.host() ?? "")"
        if let port = server.port { origin += ":\(port)" }
        return origin
    }
}

/// Keeps the account in the device's keychain: readable only on this device,
/// once it has been unlocked, and never in a backup.
public enum Keychain {
    private static var item: [CFString: Any] {
        [kSecClass: kSecClassGenericPassword, kSecAttrService: "agent-workspace", kSecAttrAccount: "session"]
    }

    public static func load() -> Account? {
        var query = item
        query[kSecReturnData] = true
        var found: CFTypeRef?
        guard SecItemCopyMatching(query as CFDictionary, &found) == errSecSuccess, let data = found as? Data else { return nil }
        return try? JSONDecoder().decode(Account.self, from: data)
    }

    public static func save(_ account: Account) throws {
        clear()
        var new = item
        new[kSecValueData] = try JSONEncoder().encode(account)
        new[kSecAttrAccessible] = kSecAttrAccessibleAfterFirstUnlockThisDeviceOnly
        let status = SecItemAdd(new as CFDictionary, nil)
        guard status == errSecSuccess else { throw NSError(domain: NSOSStatusErrorDomain, code: Int(status)) }
    }

    public static func clear() { SecItemDelete(item as CFDictionary) }
}
