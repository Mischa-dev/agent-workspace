import SwiftUI

struct Composer: View {
  let room: Conversation
  @Binding var demo: OfflineDemo
  var focus: FocusState<Bool>.Binding
  let send: () -> Void

  @Environment(\.dynamicTypeSize) private var typeSize

  private var draft: Draft { demo.client.draft(in: room.id) }

  private var text: Binding<String> {
    Binding(
      get: { draft.text },
      set: { value in
        var updated = draft
        updated.text = value
        demo.client.edit(updated, in: room.id)
      }
    )
  }

  var body: some View {
    VStack(spacing: 0) {
      ConnectionBar(demo: $demo)
      Divider()
      if !room.canPost {
        if typeSize.isAccessibilitySize {
          Text("Read-only").font(.subheadline.bold()).padding(.vertical, 8)
            .accessibilityLabel("This chat is read-only.")
        } else {
          Label("This chat is read-only.", systemImage: "lock")
            .font(.subheadline).foregroundStyle(.secondary).padding()
        }
      } else {
        if let quote = demo.client.cache.message(draft.replyToMessageId, in: room.id) {
          HStack {
            if typeSize.isAccessibilitySize {
              Label(quote.author, systemImage: "arrowshape.turn.up.left")
                .font(.subheadline)
                .accessibilityLabel("Replying to \(quote.author), \(quote.text)")
            } else {
              Quote(message: quote)
            }
            Spacer()
            Button {
              demo.client.edit(Draft(text: draft.text), in: room.id)
            } label: {
              Image(systemName: "xmark.circle.fill").frame(width: 44, height: 44)
            }
            .foregroundStyle(.secondary)
            .accessibilityLabel("Cancel reply")
            .keyboardShortcut(".", modifiers: .command)
          }
          .padding(.horizontal)
          .padding(.top, 10)
        }
        Group {
          if typeSize.isAccessibilitySize {
            VStack(alignment: .trailing, spacing: 2) {
              field
              sendButton
            }
          } else {
            HStack(alignment: .bottom, spacing: 8) {
              field
              sendButton
            }
          }
        }
        .padding(.horizontal, 12)
        .padding(.vertical, 8)
      }
    }
  }

  private var field: some View {
    TextField(
      typeSize.isAccessibilitySize ? "Message" : "Message \(room.name)", text: text,
      axis: .vertical
    )
    .lineLimit(1...(typeSize.isAccessibilitySize ? 2 : 5))
    .textFieldStyle(.plain)
    .focused(focus)
    .padding(.horizontal, 14)
    .padding(.vertical, 11)
    .frame(minHeight: 44)
    .background(.quaternary, in: RoundedRectangle(cornerRadius: 20))
    .accessibilityLabel("Message \(room.name)")
    .accessibilityIdentifier("composer")
  }

  private var sendButton: some View {
    Button(action: send) {
      Text(demo.client.connection == .paused ? "Queue" : "Send")
        .font(typeSize.isAccessibilitySize ? .subheadline.bold() : .headline)
        .fixedSize(horizontal: true, vertical: false)
        .frame(minWidth: 44, minHeight: 44)
        .contentShape(Rectangle())
    }
    .disabled(draft.body.isEmpty)
    .accessibilityLabel(demo.client.connection == .paused ? "Queue message" : "Send message")
    .accessibilityIdentifier("send")
    .keyboardShortcut(.return, modifiers: .command)
  }
}

struct Quote: View {
  let message: Message

  var body: some View {
    VStack(alignment: .leading, spacing: 2) {
      Text(message.author).font(.caption.weight(.semibold))
      Text(message.text).font(.subheadline).lineLimit(2)
    }
    .foregroundStyle(.secondary)
    .padding(.leading, 10)
    .overlay(alignment: .leading) {
      RoundedRectangle(cornerRadius: 2).fill(.indigo.opacity(0.65)).frame(width: 3)
    }
  }
}
