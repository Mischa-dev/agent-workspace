import Foundation
import Testing

@testable import Core

@Suite struct PlaceTests {
    let server = URL(string: "https://work.example")!
    let id = "01a2b035-ac14-7831-bf9a-b7b1318a8edc"

    @Test func chatsAndTasksOpenHere() {
        for path in ["/w/acme/s/\(id)/chat/\(id)", "/w/-/dm/\(id)", "/w/acme/s/\(id)/threads/\(id)", "/w/-/t/channel/\(id)"] {
            #expect(Place(path, on: server) == .conversation(id), "\(path)")
        }
        #expect(Place("https://work.example/w/acme/s/\(id)/tasks/\(id)#comments", on: server) == .task(id))
        let thread = "01a2b035-ac14-7831-bf9a-b7b1318a8eee"
        #expect(Place("/w/-/dm/\(id)?thread=\(thread)", on: server) == .conversation(thread))
    }

    @Test func everythingElseOpensAsItsPage() {
        for path in ["/w/acme/s/\(id)/pages/\(id)?x=1#part", "/w/acme/s/\(id)/tasks", "/w/acme/something/new", "/settings", "/"] {
            #expect(Place(path, on: server) == .web(path), "\(path)")
        }
        #expect(Place(kind: "whiteboard", id: id) == .web("/w/-/t/whiteboard/\(id)"))
    }

    @Test func otherSitesAreForTheBrowser() {
        #expect(Place("https://example.com/w/acme/s/\(id)/tasks/\(id)", on: server) == nil)
        #expect(Place("https://work.example:8443/", on: server) == nil)
        #expect(Place("mailto:someone@example.com", on: server) == nil)
    }
}
