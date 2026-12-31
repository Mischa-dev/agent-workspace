import SwiftUI

struct ChatView: View {
  let room: Conversation
  @Binding var demo: OfflineDemo
  @Binding var navigation: Navigation
  @FocusState private var composing: Bool
  @Environment(\.accessibilityReduceMotion) private var reduceMotion
  @Environment(\.dynamicTypeSize) private var typeSize

  private var cache: Snapshot { demo.client.cache }
  private var draft: Draft { demo.client.draft(in: room.id) }
  private var showSavedDraft: Bool { !room.canPost && draft != Draft() }
  private var pending: [PendingSend] {
    demo.client.pending.filter { $0.write.input.conversationId == room.id }
  }

  var body: some View {
    ScrollViewReader { reader in
      VStack(spacing: 0) {
        ScrollView {
          LazyVStack(alignment: .leading, spacing: 12) {
            if typeSize.wrapsDetailTitle {
              Text(room.name).font(.title2.bold()).accessibilityAddTraits(.isHeader)
                .fixedSize(horizontal: false, vertical: true)
            }
            if case .thread(let root, let id) = room.place, let parent = cache.message(id, in: root)
            {
              Button {
                navigation.open(.room(root))
              } label: {
                Quote(message: parent)
              }
              .buttonStyle(.plain)
              .accessibilityLabel("Original message from \(parent.author), \(parent.text)")
              .accessibilityHint("Opens the original conversation")
              if let task = cache.tasks.first(where: { $0.threadId == room.id }) {
                taskLink(task)
              }
              Divider()
            }
            ForEach(cache.timeline(room.id)) { message in
              MessageView(
                message: message, cache: cache, canReply: room.canPost,
                isMine: message.authorId == demo.client.viewer?.account
              ) {
                var draft = demo.client.draft(in: room.id)
                draft.replyToMessageId = message.id
                demo.client.edit(draft, in: room.id)
                composing = true
              } jump: { id in
                scroll(to: id, with: reader, anchor: .top)
              } links: {
                if let thread = cache.thread(for: message) { threadLinks(thread) }
              }
              .id(message.id)
            }
            ForEach(pending) { entry in
              PendingRow(entry: entry, room: room, demo: $demo) {
                composing = true
              }
            }
            if showSavedDraft {
              VStack(alignment: .leading, spacing: 6) {
                Text("Saved draft").font(.subheadline.bold())
                if let quote = cache.message(draft.replyToMessageId, in: room.id) {
                  Quote(message: quote)
                    .accessibilityElement(children: .ignore)
                    .accessibilityLabel("Replying to \(quote.author), \(quote.text)")
                }
                if !draft.text.isEmpty { Text(draft.text).textSelection(.enabled) }
              }
              .frame(maxWidth: .infinity, alignment: .leading)
              .padding()
              .background(.quaternary, in: RoundedRectangle(cornerRadius: 14))
            }
            Color.clear.frame(height: 1).id("latest")
          }
          .padding(.horizontal, 16)
          .padding(.top, 12)
          .frame(maxWidth: 700, alignment: .leading)
          .frame(maxWidth: .infinity)
        }
        .scrollDismissesKeyboard(.interactively)
        .onAppear {
          if cache.timeline(room.id).last?.authorId == demo.client.viewer?.account
            || !pending.isEmpty || showSavedDraft
          {
            reader.scrollTo("latest", anchor: .bottom)
          }
        }
        .onChange(of: cache.timeline(room.id).last?.id) { _, _ in
          scroll(to: "latest", with: reader)
        }
        .onChange(of: pending.last?.id) { _, _ in
          scroll(to: "latest", with: reader)
        }
        .onChange(of: room.canPost) { _, allowed in
          if !allowed {
            composing = false
            scroll(to: "latest", with: reader)
          }
        }
        Composer(room: room, demo: $demo, focus: $composing) {
          demo.send(in: room.id, id: UUID().uuidString, now: Date())
        }
        .frame(maxWidth: 700)
      }
    }
    .inlineTitle(room.name, at: typeSize)
  }

  private func scroll(to id: String, with reader: ScrollViewProxy, anchor: UnitPoint = .bottom) {
    withAnimation(reduceMotion ? nil : .easeOut(duration: 0.2)) {
      reader.scrollTo(id, anchor: anchor)
    }
  }

  private func threadLinks(_ thread: Conversation) -> some View {
    VStack(alignment: .leading, spacing: 0) {
      Button {
        navigation.open(.room(thread.id))
      } label: {
        Label(thread.name, systemImage: "bubble.left.and.bubble.right")
          .frame(minHeight: 44)
      }
      .accessibilityHint("Opens the thread")
      if let task = cache.tasks.first(where: { $0.threadId == thread.id }) {
        taskLink(task)
      }
    }
    .font(.subheadline.weight(.medium))
  }

  private func taskLink(_ task: WorkItem) -> some View {
    Button {
      navigation.open(.task(task.id))
    } label: {
      Label("\(task.key) · \(task.status)", systemImage: "checkmark.circle")
        .font(.subheadline.weight(.medium)).frame(minHeight: 44)
    }
    .accessibilityHint("Opens \(task.title)")
  }
}
