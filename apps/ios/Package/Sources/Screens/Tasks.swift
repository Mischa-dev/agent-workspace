import Core
import SwiftUI

struct TasksScreen: View {
    @Environment(Session.self) private var session
    /// Whose tasks: mine, or one project's.
    @SceneStorage("tasks.project") private var project = ""
    @State private var spaces: [SpaceView] = []
    @State private var isAdding = false

    var body: some View {
        Split(hint: "Choose a task") { chosen in
            TaskRows(project: project, session: session, chosen: chosen)
                .id(project)
                .navigationTitle(spaces.first { $0.id == project }?.name ?? "My tasks")
                .toolbar {
                    ToolbarItem {
                        Menu("Show", systemImage: "line.3.horizontal.decrease") {
                            Picker("Show", selection: $project) {
                                Text("My tasks").tag("")
                                ForEach(spaces) { Text($0.name).tag($0.id) }
                            }
                        }
                        .accessibilityIdentifier("task-filter")
                    }
                    ToolbarItem {
                        Button("New task", systemImage: "plus") { isAdding = true }
                            .keyboardShortcut("n")
                            .disabled(spaces.isEmpty)
                            .accessibilityIdentifier("new-task")
                    }
                }
                .sheet(isPresented: $isAdding) {
                    NewTask(spaces: spaces, project: project.isEmpty ? spaces[0].id : project) { chosen.wrappedValue = .task($0) }
                }
        }
        .task {
            let found = try? await session.client.run(SpaceList()).spaces
            spaces = (found ?? []).filter { !$0.archived && $0.kind != "workspace" }
        }
    }
}

private struct TaskRows: View {
    @State private var tasks: Query<TaskList>
    @Binding var chosen: Place?

    init(project: String, session: Session, chosen: Binding<Place?>) {
        let list = project.isEmpty ? TaskList(assignee: ["me"], limit: 200) : TaskList(projectId: project, limit: 200)
        tasks = Query(list, in: session, pause: .seconds(2))
        _chosen = chosen
    }

    var body: some View {
        List(selection: $chosen) {
            ForEach(groups, id: \.status) { group in
                Section {
                    ForEach(group.tasks) { task in NavigationLink(value: Place.task(task.id)) { TaskRow(task: task) } }
                } header: { Heading(group.status) }
            }
            if let answer = tasks.answer, answer.total > answer.tasks.count {
                Text("Showing \(answer.tasks.count) of \(answer.total). Search finds the rest.").font(.footnote).foregroundStyle(.quiet)
            }
        }
        .overlay { Status(query: tasks, isEmpty: groups.isEmpty, empty: "No open tasks", image: "checklist") }
        .refreshable { await tasks.load() }
        .connectionNote()
        .task { await tasks.follow() }
    }

    /// By status, the ones being worked on first.
    private var groups: [(status: String, tasks: [TaskSummary])] {
        let order = ["active": 0, "in_progress": 0, "review": 1, "ready": 2, "todo": 3, "backlog": 4]
        return Dictionary(grouping: tasks.answer?.tasks ?? [], by: \.status)
            .map { (status: $0.key, tasks: $0.value) }
            .sorted { (order[$0.tasks[0].statusGroup] ?? 5, $0.status) < (order[$1.tasks[0].statusGroup] ?? 5, $1.status) }
    }
}

private struct TaskRow: View {
    let task: TaskSummary

    var body: some View {
        VStack(alignment: .leading, spacing: 3) {
            Text(task.title).foregroundStyle(Color.primary).lineLimit(3)
            HStack(spacing: 8) {
                Text(task.key).monospacedDigit()
                if task.priority == "urgent" || task.priority == "high" {
                    Label(task.priority.capitalized, systemImage: "exclamationmark").foregroundStyle(.orange)
                }
                if task.blocked { Label("Blocked", systemImage: "hand.raised").foregroundStyle(.red) }
                if let due = task.dueDate { Label(due, systemImage: "calendar").foregroundStyle(task.overdue == true ? .red : .quiet) }
                if let assignee = task.assignee { Text(assignee).lineLimit(1) }
            }
            .font(.caption).foregroundStyle(.quiet).labelStyle(.titleAndIcon)
        }
        .accessibilityElement(children: .combine)
    }
}

private struct NewTask: View {
    let spaces: [SpaceView]
    @State var project: String
    let made: (String) -> Void
    @State private var title = ""
    @State private var details = ""
    @State private var isMine = true
    @State private var problem: String?
    @State private var isSaving = false
    /// One key for this sheet: a second try makes no second task.
    @State private var key = UUID().uuidString
    @Environment(Session.self) private var session
    @Environment(\.dismiss) private var dismiss

    var body: some View {
        NavigationStack {
            Form {
                TextField("Title", text: $title, axis: .vertical).accessibilityIdentifier("task-title")
                TextField("Description", text: $details, axis: .vertical).lineLimit(3...10)
                Picker("Project", selection: $project) { ForEach(spaces) { Text($0.name).tag($0.id) } }
                Toggle("Assign to me", isOn: $isMine)
                if let problem { Text(problem).foregroundStyle(.red) }
            }
            .formStyle(.grouped)
            .navigationTitle("New task")
            .smallTitle()
            .toolbar {
                ToolbarItem(placement: .cancellationAction) { Button("Cancel") { dismiss() } }
                ToolbarItem(placement: .confirmationAction) {
                    Button("Add", action: save).disabled(title.trimmingCharacters(in: .whitespaces).isEmpty || isSaving)
                }
            }
            .onChange(of: [title, details, project, String(isMine)]) { key = UUID().uuidString }
        }
    }

    private func save() {
        isSaving = true
        Task {
            defer { isSaving = false }
            do {
                let task = TaskCreate(projectId: project, title: title, description: details.isEmpty ? nil : details, assignee: isMine ? "me" : nil)
                made(try await session.client.run(task, key: key).workItemId)
                dismiss()
            } catch { problem = words(for: error) }
        }
    }
}

struct TaskScreen: View {
    let id: String
    @State private var task: Query<TaskGet>
    @State private var statuses: [WorkflowStatus] = []
    @State private var problem: String?
    @State private var isSaving = false
    @Environment(Session.self) private var session
    @Environment(\.go) private var go

    init(id: String, session: Session) {
        self.id = id
        task = Query(TaskGet(taskId: id), in: session)
    }

    var body: some View {
        List {
            if let answer = task.answer {
                Section {
                    Text(answer.task.title).font(.title2.bold()).accessibilityAddTraits(.isHeader)
                    Picker("Status", selection: status(of: answer.task)) {
                        ForEach(names(including: answer.task.status.name), id: \.self) { Text($0) }
                    }
                    .pickerStyle(.menu)
                    .disabled(isSaving)
                    .accessibilityIdentifier("status")
                    LabeledContent("Assigned to", value: answer.task.assignee?.displayName ?? "Nobody")
                    if answer.task.priority != "no_priority" { LabeledContent("Priority", value: answer.task.priority.capitalized) }
                    if let due = answer.dueDate { LabeledContent("Due", value: due) }
                    if let claim = answer.claimedBy { LabeledContent("Being worked on by", value: claim.claimedBy) }
                    if let blocked = answer.task.blocked { Label(blocked.reason, systemImage: "hand.raised").foregroundStyle(.red) }
                }
                if !answer.task.description.isEmpty {
                    Section { WordsView(answer.task.description) } header: { Heading("Description") }
                }
                if !answer.task.acceptanceCriteria.isEmpty {
                    Section {
                        ForEach(answer.task.acceptanceCriteria) { criterion in
                            Label(criterion.text, systemImage: criterion.completed ? "checkmark.circle.fill" : "circle")
                                .accessibilityValue(criterion.completed ? "Done" : "Not done")
                        }
                    } header: { Heading("Done when") }
                }
                if let subtasks = answer.subtasks, !subtasks.isEmpty {
                    Section {
                        ForEach(subtasks) { subtask in Button { go(.task(subtask.id)) } label: { TaskRow(task: subtask) }.foregroundStyle(.primary) }
                    } header: { Heading("Subtasks") }
                }
                Section {
                    ForEach(answer.comments ?? []) { comment in
                        VStack(alignment: .leading, spacing: 4) {
                            HStack {
                                Text(displayName(comment.author)).font(.subheadline.bold())
                                if let at = moment(comment.at) { Text(at, format: .relative(presentation: .named)).font(.caption).foregroundStyle(.quiet) }
                            }
                            WordsView(comment.text)
                        }
                    }
                    ForEach(waiting) { OutboxRow(item: $0) }
                    if (answer.comments ?? []).isEmpty && waiting.isEmpty { Text("No comments yet").foregroundStyle(.quiet) }
                } header: { Heading("Comments") }
            }
        }
        .overlay { Status(query: task, isEmpty: task.answer == nil, empty: "", image: "checklist") }
        .safeAreaInset(edge: .bottom, spacing: 0) {
            Composer(place: .task(id), projectId: task.answer?.task.projectId, replyingTo: .constant(nil))
        }
        .navigationTitle(task.answer?.task.key ?? "")
        .smallTitle()
        .toolbar {
            // Everything else a task can do is a tap away, in the web app's page.
            ToolbarItem { Button("Edit as a web page", systemImage: "square.and.pencil") { go(.web(Place.task(id).path)) } }
        }
        .connectionNote()
        .refreshable { await task.load() }
        .alert("That didn’t work", isPresented: .constant(problem != nil)) { Button("OK") { problem = nil } } message: { Text(problem ?? "") }
        .task { await task.follow() }
        .task(id: task.answer?.task.projectId) {
            guard let project = task.answer?.task.projectId else { return }
            statuses = (try? await session.client.run(WorkflowGet(projectId: project)).statuses) ?? []
        }
        .onChange(of: task.answer, initial: true) { session.outbox.settle(Set((task.answer?.comments ?? []).map(\.id))) }
    }

    private var waiting: [Outbox.Item] { session.outbox.items(in: .task(id)) }

    private func names(including current: String) -> [String] {
        let names = statuses.map(\.name)
        return names.contains(current) ? names : [current] + names
    }

    private func status(of current: WorkItemProjection) -> Binding<String> {
        Binding(get: { current.status.name }) { new in
            guard new != current.status.name else { return }
            isSaving = true
            Task {
                defer { isSaving = false }
                do {
                    // The server refuses this if someone changed the task since it was read.
                    _ = try await session.client.run(TaskUpdate(taskId: id, expectedVersion: current.version, status: new))
                } catch { problem = words(for: error) }
                await task.load()
            }
        }
    }
}
