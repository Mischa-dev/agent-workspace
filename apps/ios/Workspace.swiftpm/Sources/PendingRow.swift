import SwiftUI

struct PendingRow: View {
  let entry: PendingSend
  let room: Conversation
  @Binding var demo: OfflineDemo
  let focus: () -> Void

  @Environment(\.dynamicTypeSize) private var typeSize
  @State private var confirmingSend = false
  @State private var confirmingDismiss = false

  private var status: String {
    switch entry.state {
    case .queued: return "Queued"
    case .sending: return "Sending"
    case .unconfirmed: return "Waiting for confirmation"
    case .unsent: return "Not sent"
    case .needsReview: return "Delivery unknown"
    }
  }

  private var quote: Message? {
    demo.client.cache.message(entry.write.input.replyToMessageId, in: room.id)
  }
  private var lostQuote: Bool { entry.write.input.replyToMessageId != nil && quote == nil }
  private var canEdit: Bool {
    entry.state == .unsent && room.canPost && demo.client.draft(in: room.id) == Draft()
  }

  var body: some View {
    VStack(alignment: .leading, spacing: 8) {
      Label(status, systemImage: entry.needsDecision ? "exclamationmark.triangle" : "clock")
        .font(.subheadline.weight(.semibold))
        .accessibilityIdentifier("delivery-\(entry.id)")
      if let quote { Quote(message: quote) }
      Text(entry.write.input.text).textSelection(.enabled)
      if entry.needsDecision {
        if entry.state == .needsReview {
          Text("Check the chat first. This message may already be there.")
            .font(.subheadline)
        }
        if !room.canPost {
          Text("Saved here. You decide when to send.")
            .font(.subheadline)
        } else if lostQuote {
          Text(
            canEdit
              ? "Edit to remove the unavailable quote."
              : "The quote is gone. You can still copy this text."
          )
          .font(.subheadline)
        }
        if typeSize.isAccessibilitySize {
          VStack(alignment: .leading, spacing: 4) { actions }
        } else {
          HStack(spacing: 16) { actions }
        }
      }
    }
    .frame(maxWidth: .infinity, alignment: .leading)
    .padding(14)
    .background(
      entry.needsDecision ? Color.orange.opacity(0.12) : Color.indigo.opacity(0.07),
      in: RoundedRectangle(cornerRadius: 14))
  }

  @ViewBuilder private var actions: some View {
    if room.canPost && !lostQuote && demo.client.connection == .current {
      Button {
        if entry.state == .needsReview { confirmingSend = true } else { send() }
      } label: {
        Text(entry.state == .needsReview ? "Send again" : "Send now")
          .font(.subheadline.bold()).frame(minHeight: 44)
      }
      .confirmationDialog(
        "Send as a new message?", isPresented: $confirmingSend, titleVisibility: .visible
      ) {
        Button("Send as new") { send() }
        Button("Cancel", role: .cancel) {}
      } message: {
        Text("The first message may already be in this chat. This can create a second copy.")
      }
    }
    if canEdit {
      Button {
        demo.resolve(entry, action: .edit, now: Date())
        focus()
      } label: {
        Text("Edit").font(.subheadline.weight(.medium)).frame(minWidth: 44, minHeight: 44)
      }
      .accessibilityHint("Moves this unsent message into the composer")
    }
    Button {
      confirmingDismiss = true
    } label: {
      Text("Dismiss").font(.subheadline.weight(.medium)).frame(minHeight: 44)
    }
    .confirmationDialog(
      "Discard this local copy?", isPresented: $confirmingDismiss, titleVisibility: .visible
    ) {
      Button("Discard local copy", role: .destructive) {
        demo.resolve(entry, action: .dismiss, now: Date())
      }
      Button("Cancel", role: .cancel) {}
    } message: {
      Text("This leaves any posted message and your current draft alone.")
    }
  }

  private func send() {
    demo.resolve(entry, action: .sendAsNew(id: UUID().uuidString), now: Date())
  }
}
