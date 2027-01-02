extension WorkflowGet.Answer {
    /// The statuses a task can have next, in board order, its own included.
    /// The server refuses any other step.
    public func choices(from current: String) -> [String] {
        statuses.map(\.name).filter { name in name == current || transitions.contains { $0.from == current && $0.to == name } }
    }
}
