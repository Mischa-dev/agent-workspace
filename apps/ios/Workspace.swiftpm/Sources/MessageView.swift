import SwiftUI

struct MessageView<Links: View>: View {
    let message: Message
    let cache: Snapshot
    let canReply: Bool
    let reply: () -> Void
    let jump: (String) -> Void
    @ViewBuilder let links: () -> Links
    @Environment(\.dynamicTypeSize) private var typeSize

    var body: some View {
        HStack(alignment: .top, spacing: 12) {
            if !typeSize.isAccessibilitySize {
                Text(String(message.author.prefix(1)))
                    .font(.subheadline.bold())
                    .foregroundStyle(mark)
                    .frame(width: 34, height: 34)
                    .background(mark.opacity(0.12), in: RoundedRectangle(cornerRadius: 12))
                    .padding(.top, 1)
                    .accessibilityHidden(true)
            }
            VStack(alignment: .leading, spacing: 5) {
                HStack(spacing: 8) {
                    Text(message.author).font(.headline)
                    Text(message.time).font(.caption).foregroundStyle(.secondary)
                    Spacer(minLength: 0)
                    if canReply {
                        Button(action: reply) {
                            Image(systemName: "arrowshape.turn.up.left")
                                .font(.subheadline)
                                .frame(width: 44, height: 44)
                                .contentShape(Rectangle())
                                .padding(.vertical, -6)
                        }
                        .foregroundStyle(.secondary)
                        .accessibilityLabel("Reply to \(message.author) at \(message.time)")
                        .accessibilityHint("Quotes this message in the composer")
                    }
                }
                if let quote = cache.message(message.replyToMessageId, in: message.conversationId) {
                    Button { jump(quote.id) } label: {
                        Quote(message: quote)
                    }
                    .accessibilityLabel("Quoted message from \(quote.author), \(quote.text)")
                    .accessibilityHint("Jumps to the original message")
                }
                Text(message.text).textSelection(.enabled)
                let replies = cache.replies.filter { $0.messageId == message.id }
                if !replies.isEmpty {
                    VStack(alignment: .leading, spacing: 12) {
                        ForEach(replies) { reply in AgentLine(reply: reply) }
                    }
                    .padding(.top, 8)
                }
                links()
            }
        }
    }

    private var mark: Color {
        if message.authorId == Sample.viewer.account { return .indigo }
        return message.authorId == "pico" ? .teal : .orange
    }
}

private struct AgentLine: View {
    let reply: AgentReply

    private var symbol: String {
        switch reply.status {
        case .pending: return "clock"
        case .claimed: return "clock"
        case .replied: return "checkmark.circle.fill"
        case .notStarted, .expired: return "exclamationmark.triangle"
        case .passed, .released, .cancelled: return "minus.circle"
        }
    }

    var body: some View {
        HStack(alignment: .firstTextBaseline, spacing: 8) {
            if reply.status == .claimed {
                Circle().trim(from: 0.1, to: 0.86)
                    .stroke(.teal, style: StrokeStyle(lineWidth: 2.5, lineCap: .round))
                    .frame(width: 12, height: 12)
                    .accessibilityHidden(true)
            } else {
                Image(systemName: symbol)
                    .foregroundStyle(reply.status == .notStarted ? Color.orange : Color.teal)
                    .frame(width: 14).accessibilityHidden(true)
            }
            VStack(alignment: .leading, spacing: 2) {
                Text("\(reply.name) · \(reply.label)")
                    .font(.subheadline.weight(.semibold))
                    .accessibilityIdentifier("request-\(reply.id)")
                if let line = reply.progress {
                    Text(line).font(.subheadline).foregroundStyle(.secondary)
                }
            }
        }
    }
}
