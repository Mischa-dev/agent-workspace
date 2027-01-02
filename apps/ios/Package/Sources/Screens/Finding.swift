import Core
import SwiftUI

/// Search over everything. What it finds opens like anything else.
struct SearchScreen: View {
    @Environment(Session.self) private var session
    @State private var text = ""
    @State private var hits: [QuickHit] = []
    @State private var problem: String?

    var body: some View {
        Split(hint: "Search for anything") { chosen in
            List(hits, selection: chosen) { hit in
                NavigationLink(value: place(of: hit)) {
                    Label {
                        VStack(alignment: .leading) {
                            Text(hit.title).lineLimit(2)
                            if let detail = hit.snippet ?? hit.detail { Text(detail).font(.subheadline).foregroundStyle(.secondary).lineLimit(2) }
                        }
                    } icon: { Image(systemName: image(forKind: hit.kind)) }
                }
            }
            .overlay {
                if let problem { ContentUnavailableView(problem, systemImage: "wifi.slash") } else if hits.isEmpty && !text.isEmpty {
                    ContentUnavailableView.search(text: text)
                }
            }
            .navigationTitle("Search")
            .searchable(text: $text, prompt: "Chats, tasks, docs, people")
        }
        .task(id: text) { await find() }
    }

    private func find() async {
        let query = text.trimmingCharacters(in: .whitespaces)
        guard !query.isEmpty else { return hits = [] }
        try? await Task.sleep(for: .milliseconds(200))
        if Task.isCancelled { return }
        do {
            let found = try await session.client.run(QuickSearch(q: query, limit: 30)).hits
            if !Task.isCancelled { (hits, problem) = (found, nil) }
        } catch { if !Task.isCancelled { problem = words(for: error) } }
    }

    private func place(of hit: QuickHit) -> Place {
        hit.path.flatMap { Place($0, on: session.account.server) } ?? Place(kind: hit.kind, id: hit.id)
    }
}

/// Every project's docs. Each opens in the web app's own editor.
struct DocsScreen: View {
    @State private var spaces: Query<SpaceList>

    init(session: Session) { spaces = Query(SpaceList(), in: session, pause: .seconds(2)) }

    var body: some View {
        Split(hint: "Choose a page") { chosen in
            List(selection: chosen) {
                ForEach(shown) { space in
                    DisclosureGroup { DocRows(space: space.id, folder: nil) } label: { Label(space.name, systemImage: "folder") }
                }
            }
            .overlay { Status(query: spaces, isEmpty: shown.isEmpty, empty: "No projects yet", image: "doc.text") }
            .navigationTitle("Docs")
            .connectionNote()
        }
        .task { await spaces.follow() }
    }

    private var shown: [SpaceView] { (spaces.answer?.spaces ?? []).filter { !$0.archived && $0.kind != "workspace" } }
}

/// What is in a project or a folder, read when it is opened.
private struct DocRows: View {
    let space: String
    let folder: String?
    @Environment(Session.self) private var session
    @State private var docs: Query<DocList>?

    var body: some View {
        Group {
            if let entries = docs?.answer?.entries {
                if entries.isEmpty { Text("Nothing here yet").foregroundStyle(.secondary) }
                ForEach(entries) { entry in
                    if entry.kind == "folder" {
                        DisclosureGroup { DocRows(space: space, folder: entry.id) } label: { Label(entry.title, systemImage: "folder") }
                    } else {
                        NavigationLink(value: Place(kind: entry.kind, id: entry.id)) { Label(entry.title, systemImage: image(forKind: entry.kind)) }
                    }
                }
            } else if let problem = docs?.problem { Text(problem).foregroundStyle(.secondary) } else { ProgressView() }
        }
        .task {
            let query = docs ?? Query(DocList(spaceId: space, folderId: folder), in: session, pause: .seconds(2))
            docs = query
            await query.follow()
        }
    }
}

func image(forKind kind: String) -> String {
    switch kind {
    case "task": "checklist"
    case "channel": "number"
    case "thread", "message", "conversation": "text.bubble"
    case "dm", "group", "person", "account": "person"
    case "agent": "sparkles"
    case "sheet", "collection": "tablecells"
    case "whiteboard": "scribble"
    case "dashboard": "chart.bar"
    case "project", "space": "folder"
    default: "doc.text"
    }
}
