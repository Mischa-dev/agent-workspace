import Foundation
import Observation

/// Everything that belongs to being signed in. Signing out throws it away.
@MainActor @Observable
public final class Session {
    public private(set) var client: Client
    public private(set) var me: Me?
    public let live: Live
    public let outbox: Outbox
    @ObservationIgnored public let cache: Cache
    /// The server ended the session: the app shows sign-in again.
    public private(set) var hasEnded = false

    public init(account: Account, cache: Cache = Cache(), outbox: Outbox = Outbox(), network: URLSession = Client.network()) {
        let client = Client(account: account, network: network)
        self.client = client
        self.cache = cache
        self.outbox = outbox
        live = Live(client: client)
        outbox.session = self
    }

    public var account: Account { client.account }

    /// Runs while the app is in front: live updates, and sending what waits.
    public func run() async {
        await refresh()
        async let listening: Void = live.run()
        while !Task.isCancelled {
            await outbox.flush()
            try? await Task.sleep(for: .seconds(5))
        }
        await listening
    }

    public func refresh() async {
        do {
            let me = try JSONDecoder().decode(Me.self, from: try await client.get("api/v1/auth/session"))
            if me.user == nil { hasEnded = true } else { self.me = me }
            live.begin(after: me.position)
        } catch { heard(error) }
    }

    func heard(_ error: Error) { if error is SignedOut { hasEnded = true } }

    public func show(workspace: String) {
        var account = client.account
        account.workspace = workspace
        client.account = account
        try? Keychain.save(account)
        cache.clear()
    }

    /// Ends the session on the server too, when it can be reached.
    public func signOut() async {
        try? await client.post("api/v1/auth/logout")
        forget()
    }

    public func forget() {
        Keychain.clear()
        cache.clear()
        outbox.clear()
        Drafts.clear()
    }
}

/// What was typed and not sent, by where.
public enum Drafts {
    private static let prefix = "draft."
    public static func read(_ place: String) -> String { UserDefaults.standard.string(forKey: prefix + place) ?? "" }
    public static func write(_ place: String, _ text: String) {
        UserDefaults.standard.set(text.isEmpty ? nil : text, forKey: prefix + place)
    }
    static func clear() {
        for key in UserDefaults.standard.dictionaryRepresentation().keys where key.hasPrefix(prefix) {
            UserDefaults.standard.removeObject(forKey: key)
        }
    }
}
