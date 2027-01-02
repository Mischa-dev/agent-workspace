import Core
import SwiftUI

/// Words as the server writes them, in Markdown.
struct WordsView: View {
    private let words: Words

    init(_ markdown: String) { words = Words(markdown) }

    var body: some View {
        VStack(alignment: .leading, spacing: 6) {
            ForEach(words.blocks) { block in
                switch block.kind {
                case .paragraph: Text(block.text)
                case .heading(let level): Text(block.text).font(level == 1 ? .title3.bold() : .headline).accessibilityAddTraits(.isHeader)
                case .item(let marker, let depth):
                    HStack(alignment: .firstTextBaseline, spacing: 6) {
                        Text(marker).foregroundStyle(.quiet)
                        Text(block.text)
                    }
                    .padding(.leading, CGFloat(depth) * 18)
                    .accessibilityElement(children: .combine)
                case .quote:
                    Text(block.text).foregroundStyle(.quiet)
                        .padding(.leading, 10)
                        .overlay(alignment: .leading) { Rectangle().fill(.tertiary).frame(width: 3) }
                case .code:
                    ScrollView(.horizontal) { Text(block.text).font(.callout.monospaced()).padding(10) }
                        .background(.quaternary.opacity(0.5), in: .rect(cornerRadius: 8))
                }
            }
        }
        .textSelection(.enabled)
    }
}

extension ShapeStyle where Self == Color {
    /// Text that matters less. The system's own secondary grey is too faint
    /// to read at the size of a caption, and turns blue in a selected row.
    static var quiet: Color { Color.primary.opacity(0.65) }
}

/// The name over a part of a list.
struct Heading: View {
    private let text: String
    init(_ text: String) { self.text = text }
    var body: some View { Text(text).foregroundStyle(.quiet) }
}

/// A picture, or a file to open.
struct AttachmentView: View {
    let file: FileSummary
    @Environment(Session.self) private var session
    @State private var picture: Image?

    var body: some View {
        Group {
            if let picture {
                picture.resizable().scaledToFit()
                    .frame(maxWidth: 420, maxHeight: 320, alignment: .leading)
                    .clipShape(.rect(cornerRadius: 10))
            } else {
                Label(file.name, systemImage: isPicture ? "photo" : "paperclip")
                    .font(.footnote).padding(8)
                    .background(.quaternary.opacity(0.5), in: .rect(cornerRadius: 8))
            }
        }
        .accessibilityLabel(file.name)
        .task {
            guard isPicture, picture == nil, let data = try? await session.client.get("api/v1/files/\(file.fileId)/content") else { return }
            picture = Image(data: data)
        }
    }

    private var isPicture: Bool { file.contentType.hasPrefix("image/") && file.contentType != "image/svg+xml" }
}

/// What a screen shows when it has nothing to show, and why.
struct Status<Op: Core.Operation>: View {
    let query: Query<Op>
    let isEmpty: Bool
    let empty: String
    let image: String

    var body: some View {
        if isEmpty {
            if let problem = query.problem {
                ContentUnavailableView {
                    Label(problem, systemImage: "exclamationmark.bubble")
                } actions: { Button("Try again") { Task { await query.load() } } }
            } else if query.answer == nil {
                ProgressView()
            } else {
                ContentUnavailableView(empty, systemImage: image)
            }
        }
    }
}

extension View {
    /// Says so when what is on screen may be out of date.
    func connectionNote() -> some View { modifier(ConnectionNote()) }
}

private struct ConnectionNote: ViewModifier {
    @Environment(Session.self) private var session
    @State private var isShown = false

    func body(content: Content) -> some View {
        content
            .safeAreaInset(edge: .top, spacing: 0) {
                if isShown {
                    Text("Can’t reach the server. Showing what was last here.")
                        .font(.footnote).frame(maxWidth: .infinity).padding(6).background(.yellow.opacity(0.25))
                        .accessibilityIdentifier("offline")
                }
            }
            // A moment's gap isn't worth saying.
            .task(id: session.live.state == .connected) {
                if session.live.state == .connected { return isShown = false }
                try? await Task.sleep(for: .seconds(5))
                if !Task.isCancelled { isShown = true }
            }
    }
}
