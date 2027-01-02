import Foundation
import Testing

@testable import Core

@Suite struct WordsTests {
    private func shape(_ markdown: String) -> [(Words.Kind, String)] {
        Words(markdown).blocks.map { ($0.kind, String($0.text.characters)) }
    }

    @Test func aChatKeepsItsLines() {
        let blocks = shape("First line\nSecond line\n\nNew paragraph")
        #expect(blocks.map(\.0) == [.paragraph, .paragraph])
        #expect(blocks[0].1 == "First line\nSecond line")
    }

    @Test func listsHeadingsQuotesAndCode() {
        let blocks = shape("# Plan\n\n1. Dig\n2. Plant\n   - peas\n\n> Every day\n\n```\nlet a = 1\n  let b = 2\n```")
        #expect(
            blocks.map(\.0) == [
                .heading(1), .item(marker: "1.", depth: 0), .item(marker: "2.", depth: 0), .item(marker: "•", depth: 1), .quote, .code,
            ])
        #expect(blocks.last?.1 == "let a = 1\n  let b = 2")
    }

    @Test func aTableRowStaysOnALine() {
        let blocks = shape("| Bed | Plant |\n| --- | --- |\n| 1 | Peas |")
        #expect(blocks.map(\.1) == ["Bed  ·  Plant", "1  ·  Peas"])
    }

    @Test func emphasisAndLinksSurvive() {
        let text = Words("**Peas** and [beans](https://example.com)").blocks[0].text
        #expect(text.runs.contains { $0.inlinePresentationIntent == .stronglyEmphasized })
        #expect(text.runs.contains { $0.link?.absoluteString == "https://example.com" })
    }

    @Test func aLineInAList() {
        #expect(Words("Bring the **peas**\n\n- and string").plain == "Bring the peas and string")
        #expect(displayName("Riley Park (@riley)") == "Riley Park")
        #expect(displayName("Riley (at home)") == "Riley (at home)")
    }

    @Test func nothingIsNothing() { #expect(Words("").blocks.isEmpty) }

    @Test func momentsAsTheServerWritesThem() {
        #expect(moment("2027-01-02T08:24:20.215366Z") != nil)
        #expect(moment("2027-01-02T08:24:20Z") != nil)
        #expect(moment("2027-01-02 08:24:20.215366+00") == moment("2027-01-02T08:24:20.215366Z"))
        #expect(moment("yesterday") == nil)
    }
}
