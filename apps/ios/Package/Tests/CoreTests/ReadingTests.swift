import Foundation
import Testing

@testable import Core

@MainActor @Suite struct ReadingTests {
    nonisolated private let chat = "01a2b035-ac14-7831-bf9a-b7b1318a8edc"

    nonisolated private func list(_ name: String) -> String {
        #"{"outcome":"ok","value":{"conversations":[{"id":"\#(chat)","kind":"channel","name":"\#(name)","projectId":"p","projectName":"P","unreadCount":0,"url":"/","aFieldFromNextYear":{"x":1}}]}}"#
    }

    @Test func aScreenRereadsWhenSomethingItShowsChanges() async {
        let calls = Calls()
        let session = session { [self] call in (200, list("read \(calls.add(call))")) }
        let query = Query(ConversationList(), in: session, pause: .zero)
        let following = Task { await query.follow() }
        defer { following.cancel() }
        await until { query.answer != nil }
        #expect(query.answer?.conversations.first?.name == "read 1", "and a field it doesn't know is no trouble")

        session.live.touch(["01a2b035-0000-7000-8000-000000000000"])
        try? await Task.sleep(for: .milliseconds(50))
        #expect(calls.all.count == 1, "not for something else")

        session.live.touch([chat])
        await until { query.answer?.conversations.first?.name == "read 2" }
        session.live.touch(nil)
        await until { query.answer?.conversations.first?.name == "read 3" }
        #expect(calls.all.count == 3)
    }

    @Test func withoutAConnectionItShowsWhatWasThere() async {
        let folder = someFolder()
        let online = session({ [self] _ in (200, list("planting")) }, in: folder)
        await Query(ConversationList(), in: online).load()

        let offline = session({ _ in throw URLError(.notConnectedToInternet) }, in: folder)
        let query = Query(ConversationList(), in: offline)
        let following = Task { await query.follow() }
        defer { following.cancel() }
        await until { query.problem != nil }
        #expect(query.answer?.conversations.first?.name == "planting")
        #expect(query.problem == "You’re offline.")
    }

    @Test func whatIsNoLongerTheirsIsForgotten() async {
        let folder = someFolder()
        await Query(ConversationList(), in: session({ [self] _ in (200, list("secret")) }, in: folder)).load()
        let refused = session({ _ in (404, #"{"outcome":"not_found","message":"That isn’t here."}"#) }, in: folder)
        let query = Query(ConversationList(), in: refused)
        await query.load()
        #expect(query.answer == nil)
        #expect(query.problem == "That isn’t here.")
        #expect(refused.cache.read(ConversationList()) == nil)
    }

    @Test func anEndedSessionIsNoticed() async {
        let session = session { _ in (401, #"{"code":"authentication_required","message":"Sign in."}"#) }
        await Query(ConversationList(), in: session).load()
        #expect(session.hasEnded)
    }

    @Test func anEventNamesWhatChangedNotWhoDidIt() {
        let event: [String: Any] = [
            "type": "message.created", "actorId": "01a2b035-ac14-7831-bf9a-000000000001", "workspaceId": "01a2b035-ac14-7831-bf9a-000000000002",
            "payload": ["conversationId": chat, "authorActorId": "01a2b035-ac14-7831-bf9a-000000000003", "count": 3],
        ]
        #expect(Live.ids(in: event) == [chat])
    }

    private func until(_ done: () -> Bool) async {
        for _ in 0..<300 where !done() { try? await Task.sleep(for: .milliseconds(10)) }
        #expect(done())
    }
}

@Suite struct SignInTests {
    @Test func addresses() {
        #expect(SignIn.server(from: " Work.example/w/acme ")?.absoluteString.lowercased() == "https://work.example")
        #expect(SignIn.server(from: "https://work.example:8443/")?.absoluteString == "https://work.example:8443")
        #expect(SignIn.server(from: "http://127.0.0.1:3900")?.absoluteString == "http://127.0.0.1:3900")
        #expect(SignIn.server(from: "http://work.example") == nil, "never unencrypted over a network")
        for wrong in ["", "   ", "ftp://work.example", "https://"] { #expect(SignIn.server(from: wrong) == nil, "\(wrong)") }
    }

    @Test func everyCookieIsItsOwnLine() throws {
        let response = try #require(
            HTTPURLResponse(
                url: URL(string: "https://work.example")!, statusCode: 200, httpVersion: nil,
                headerFields: [
                    "Set-Cookie":
                        "__Host-agent_workspace_session=abc; Path=/; Expires=Sat, 02 Jan 2027 08:00:00 GMT; HttpOnly, __Host-agent_workspace_csrf=d-e_f; Path=/; Secure"
                ]))
        let account = Account(server: response.url!, cookieLines: SignIn.cookieLines(of: response))
        #expect(account.cookieHeader == "__Host-agent_workspace_session=abc; __Host-agent_workspace_csrf=d-e_f")
        #expect(account.requestToken == "d-e_f")
        #expect(account.cookies.count == 2)
    }

    @Test func anAnswerToAnotherQuestionIsRefused() async {
        let attempt = SignIn(server: URL(string: "https://work.example")!)
        await #expect(throws: Refusal.self) { try await attempt.finish(URL(string: "agent-workspace://signed-in?code=x&state=someone-elses")!) }
    }
}
