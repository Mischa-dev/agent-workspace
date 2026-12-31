// Two invented, independently editable sessions. They share a read-only notice
// and a task. Each has its own memberships, conversations and outbox.
enum SampleAccount: String {
  case guide = "Robin"
  case press = "Jules"

  var other: SampleAccount { self == .guide ? .press : .guide }
  var home: String { self == .guide ? Sample.firstRoom : "bindery" }

  var viewer: Viewer {
    switch self {
    case .guide: return Sample.viewer
    case .press: return Viewer(server: "local", account: "jules", session: "proofs")
    }
  }

  var hears: Hears {
    switch self {
    case .guide: return Sample.hears
    case .press:
      return Hears(
        workspaces: ["studio"], spaces: ["press"], conversations: ["bindery", "reed-dm"])
    }
  }

  var snapshot: Snapshot {
    guard self == .press else { return Sample.snapshot }
    var rows = Sample.snapshot.visible(to: hears)
    rows.conversations += [
      Conversation(
        id: home, name: "Bindery", place: .channel(spaceId: "press", restricted: true)),
      Conversation(id: "reed-dm", name: "Reed", place: .direct),
    ]
    rows.messages += [
      Message(
        id: "fold", conversationId: home, sequence: 1, authorId: "reed", author: "Reed",
        time: "10:02", text: "The folded proofs are ready. How many should I set aside?"),
      Message(
        id: "paper-dm", conversationId: "reed-dm", sequence: 1, authorId: "reed", author: "Reed",
        time: "9:54", text: "I left the stock samples on your desk."),
    ]
    rows.tasks.append(
      WorkItem(
        id: "reserve", spaceId: "press", key: "PS-5", title: "Reserve folded proofs",
        detail: "Set aside one copy per reviewer.", status: "Ready", version: 1,
        choices: Sample.workflow))
    return rows
  }
}

struct SampleWindow {
  var demo: OfflineDemo
  var navigation: Navigation

  init(_ account: SampleAccount) {
    demo = OfflineDemo(account: account)
    navigation = Navigation(chats: [.room(account.home)])
  }
}
