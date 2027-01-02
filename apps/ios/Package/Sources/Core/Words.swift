import Foundation

/// A message or description in pieces a screen can lay out. Foundation reads
/// the Markdown; this only gathers its runs into blocks.
public struct Words: Hashable, Sendable {
    public enum Kind: Hashable, Sendable {
        case paragraph
        case heading(Int)
        case item(marker: String, depth: Int)
        case quote
        case code
    }
    public struct Block: Hashable, Sendable, Identifiable {
        public var id: Int
        public var kind: Kind
        public var text: AttributedString
    }
    public var blocks: [Block] = []

    public init(_ markdown: String) {
        guard
            let parsed = try? AttributedString(
                markdown: Self.keepingLines(markdown),
                options: .init(interpretedSyntax: .full, failurePolicy: .returnPartiallyParsedIfPossible)
            ), !parsed.runs.isEmpty
        else {
            if !markdown.isEmpty { blocks = [Block(id: 0, kind: .paragraph, text: AttributedString(markdown))] }
            return
        }
        var last: PresentationIntent?
        for run in parsed.runs {
            let intent = run.presentationIntent
            var text = AttributedString(parsed[run.range])
            text.presentationIntent = nil
            if intent == last, !blocks.isEmpty {
                blocks[blocks.count - 1].text += text
            } else {
                // A table's cells come one by one: keep a row on a line.
                if let row = Self.row(intent), row == Self.row(last), !blocks.isEmpty {
                    blocks[blocks.count - 1].text += AttributedString("  ·  ") + text
                } else {
                    blocks.append(Block(id: blocks.count, kind: Self.kind(intent), text: text))
                }
                last = intent
            }
        }
        for index in blocks.indices where blocks[index].kind == .code {
            while blocks[index].text.characters.last == "\n" { blocks[index].text.characters.removeLast() }
        }
    }

    /// The words alone, for a line in a list.
    public var plain: String { blocks.map { String($0.text.characters) }.joined(separator: " ").replacing("\n", with: " ") }

    /// In a chat a new line is a new line, which Markdown says with two
    /// spaces before it. Code keeps its own.
    static func keepingLines(_ markdown: String) -> String {
        var inCode = false
        return markdown.split(separator: "\n", omittingEmptySubsequences: false).map { line in
            let trimmed = line.drop { $0 == " " }
            if trimmed.hasPrefix("```") || trimmed.hasPrefix("~~~") {
                inCode.toggle()
                return String(line)
            }
            return inCode || trimmed.isEmpty || trimmed.hasPrefix("|") ? String(line) : line + "  "
        }.joined(separator: "\n")
    }

    private static func row(_ intent: PresentationIntent?) -> Int? {
        intent?.components.first {
            switch $0.kind {
            case .tableRow, .tableHeaderRow: true
            default: false
            }
        }?.identity
    }

    private static func kind(_ intent: PresentationIntent?) -> Kind {
        let components = intent?.components ?? []
        var depth = 0
        var ordinal: Int?
        var ordered: Bool?
        var quoted = false
        for component in components {
            switch component.kind {
            case .header(let level): return .heading(level)
            case .codeBlock: return .code
            case .listItem(let number): if ordinal == nil { ordinal = number }
            case .orderedList:
                depth += 1
                if ordered == nil { ordered = true }
            case .unorderedList:
                depth += 1
                if ordered == nil { ordered = false }
            case .blockQuote: quoted = true
            default: break
            }
        }
        if let ordinal, let ordered { return .item(marker: ordered ? "\(ordinal)." : "•", depth: depth - 1) }
        return quoted ? .quote : .paragraph
    }
}

/// An author's name, without the handle the server writes after it.
public func displayName(_ author: String) -> String { author.replacing(/\ \(@[\w.-]+\)$/, with: "") }

/// A moment as the server writes it: `2027-01-02T08:24:20Z`, or the way its
/// database does, `2027-01-02 08:24:20.215+00`.
public func moment(_ text: String) -> Date? {
    let text = text.replacing(" ", with: "T").replacing(/[+-]00(:?00)?$/, with: "Z")
    return (try? Date(text, strategy: .iso8601.year().month().day().timeZone(separator: .omitted).time(includingFractionalSeconds: true)))
        ?? (try? Date(text, strategy: .iso8601))
}
