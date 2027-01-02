import Foundation
import Testing

@testable import Core

private let line = ProcessInfo.processInfo.environment["WORKSPACE_TEST_SERVER"]

/// Everything the app asks of the server, asked of a real one. Runs only when
/// there is one (tools/test.sh starts it, and CI does).
@MainActor @Suite(.enabled(if: line != nil)) struct RealServerTests {
    struct Server: Decodable { var url: URL; var login, password, space, channel, task, page: String }
    let server: Server

    init() throws { server = try JSONDecoder().decode(Server.self, from: Data((line ?? "").utf8)) }

    @Test func theAppSignsInReadsWritesAndHears() async throws {
        let account = try await signIn()
        let folder = someFolder()
        let session = Session(
            account: account, cache: Cache(folder: folder.appending(path: "answers")), outbox: Outbox(file: folder.appending(path: "outbox.json")))
        let client = session.client
        let running = Task { await session.run() }
        defer { running.cancel() }
        try await until("connected") { session.live.state == .connected }
        #expect(session.me?.user?.displayName == "Riley Park")

        // Chats, and one sent from another device arriving by itself.
        let chats = try await client.run(ConversationList(limit: 200)).conversations
        #expect(chats.contains { $0.id == server.channel && $0.name == "planting" })
        let query = Query(ConversationGet(conversationId: server.channel, limit: 50), in: session)
        let following = Task { await query.follow() }
        defer { following.cancel() }
        try await until("the conversation") { query.answer != nil }
        session.outbox.send("From the app", to: .conversation(server.channel))
        try await until("sent") { query.answer?.messages.contains { $0.text == "From the app" } == true }
        let message = try #require(query.answer?.messages.last { $0.text == "From the app" }?.id)
        _ = try await client.run(MessageReact(messageId: message, emoji: "🎉"))
        try await until("the reaction") { query.answer?.messages.last { $0.id == message }?.reactions?.first?.emoji == "🎉" }
        _ = try await client.run(ConversationMarkRead(conversationId: server.channel, upToSequence: query.answer?.messages.last?.sequence ?? 0))
        let thread = try await client.run(ThreadStart(conversationId: server.channel, fromMessageId: message)).id
        #expect(try await client.run(ConversationGet(conversationId: thread)).conversation.kind == "thread")

        // Tasks.
        let spaces = try await client.run(SpaceList()).spaces
        #expect(spaces.contains { $0.id == server.space && $0.kind != "workspace" })
        let key = UUID().uuidString
        let new = TaskCreate(projectId: server.space, title: "Oil the hinges", assignee: "me")
        let made = try await client.run(new, key: key).workItemId
        #expect(try await client.run(new, key: key).workItemId == made, "the same key makes one")
        #expect(try await client.run(TaskList(assignee: ["me"], limit: 200)).tasks.contains { $0.id == made })
        let task = try await client.run(TaskGet(taskId: made)).task
        let statuses = try await client.run(WorkflowGet(projectId: server.space)).choices(from: task.status.name)
        let next = try #require(statuses.first { $0 != task.status.name })
        _ = try await client.run(TaskUpdate(taskId: made, expectedVersion: task.version, status: next))
        #expect(try await client.run(TaskGet(taskId: made)).task.status.name == next)
        await #expect(throws: Refusal.self, "a change to an old version") {
            try await client.run(TaskUpdate(taskId: made, expectedVersion: task.version, status: task.status.name))
        }
        session.outbox.send("Done by noon", to: .task(made))
        await session.outbox.flush()
        try await until("the comment") { session.outbox.items(in: .task(made)).allSatisfy { $0.messageId != nil } }
        #expect(try await client.run(TaskGet(taskId: made)).comments?.contains { $0.text == "Done by noon" } == true)

        // Finding things.
        #expect(try await client.run(PeopleSearch(query: "ril", projectId: server.space, limit: 8)).people.contains { $0.handle == "riley" })
        #expect(try await client.run(QuickSearch(q: "gate", limit: 30)).hits.contains { $0.title.contains("gate") })
        #expect(try await client.run(DocList(spaceId: server.space)).entries.contains { $0.title == "Planting calendar" })

        // Out, and really out.
        await session.signOut()
        await #expect(throws: SignedOut.self) { try await client.run(SpaceList()) }
    }

    /// What the system browser does, without its window.
    private func signIn() async throws -> Account {
        let attempt = SignIn(server: server.url)
        let browser = URLSession(configuration: .ephemeral)
        let origin = server.url.absoluteString
        var login = URLRequest(url: server.url.appending(path: "api/v1/auth/login"))
        login.httpMethod = "POST"
        login.httpBody = try JSONEncoder().encode(["loginName": server.login, "password": server.password])
        login.setValue("application/json", forHTTPHeaderField: "content-type")
        login.setValue(origin, forHTTPHeaderField: "origin")
        _ = try await browser.data(for: login)

        let question = String(decoding: try await browser.data(from: attempt.page).0, as: UTF8.self)
        #expect(question.contains("Riley Park"))
        let fields = question.matches(of: /name=(\w+) value="([^"]*)"/).map { "\($0.1)=\($0.2)" }
        var yes = URLRequest(url: server.url.appending(path: "oauth/app"))
        yes.httpMethod = "POST"
        yes.httpBody = Data(fields.joined(separator: "&").utf8)
        yes.setValue("application/x-www-form-urlencoded", forHTTPHeaderField: "content-type")
        yes.setValue(origin, forHTTPHeaderField: "origin")
        let answer = String(decoding: try await browser.data(for: yes).0, as: UTF8.self)
        let back = try #require(answer.firstMatch(of: /href="(agent-workspace:[^"]*)"/)?.1)
        let callback = try #require(URL(string: String(back.replacing("&amp;", with: "&"))))

        let account = try await attempt.finish(callback)
        await #expect(throws: Refusal.self, "a code works once") { try await attempt.finish(callback) }
        return account
    }

    private func until(_ what: Comment, _ done: () -> Bool) async throws {
        for _ in 0..<1000 where !done() { try await Task.sleep(for: .milliseconds(10)) }
        try #require(done(), what)
    }
}
