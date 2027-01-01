//! What each page of the web app reads for its first screen.
//!
//! **Adding a page, or a read to one:** put it in [`Page::reads`], in the
//! page's own arm, written exactly as the web app asks for it (the path and
//! query `requestJson` gets, or the operation and input `callOp` gets).
//! Parameters may be in any order. Put what the page can't draw without
//! first. `apps/web/e2e/start.spec.ts` opens pages and fails when one asks
//! the server for something its first screen needed and this list left out.

use serde_json::{Value, json};
use uuid::Uuid;

use crate::addresses::{CURRENT_WORKSPACE, is_workspace_path, split_path, workspace_path};

/// One read, as the web app asks for it.
#[derive(Clone, Debug, PartialEq)]
pub(super) enum Read {
    Get(String),
    /// An operation that only reads, in a named workspace or none.
    Op {
        workspace: Option<Uuid>,
        name: &'static str,
        input: Value,
    },
}

impl Read {
    pub(super) fn get(path: impl Into<String>) -> Self {
        Self::Get(path.into())
    }

    /// As the promise names it: the method, the path and an operation's
    /// input. One that names no workspace is answered for the workspace on
    /// screen, so that is part of its name too.
    pub(super) fn wire(&self, on_screen: Option<&str>) -> Value {
        match self {
            Self::Get(path) => json!(["GET", path]),
            Self::Op {
                workspace: Some(workspace),
                name,
                input,
            } => json!(["POST", format!("/api/v2/w/{workspace}/ops/{name}"), input]),
            Self::Op {
                workspace: None,
                name,
                input,
            } => json!(["POST", format!("/api/v2/ops/{name}"), input, on_screen]),
        }
    }
}

/// What is known about the reader and the page before its reads are listed.
#[derive(Clone, Debug, Default)]
pub(super) struct Known {
    pub account: Uuid,
    pub workspace: Option<Uuid>,
    /// The Tasks collection of the page's space, or of the unfolded project.
    pub tasks_collection: Option<Uuid>,
    /// The project the sidebar has unfolded, on a page that is in no space.
    pub unfolded: Option<Uuid>,
    /// The workspace's own space, on the page of its agents.
    pub own_space: Option<Uuid>,
    /// How the person last left this space's tasks: the query their address
    /// would have carried.
    pub remembered: Vec<(String, String)>,
}

/// A page's address, taken apart.
#[derive(Clone, Debug, Default)]
pub(super) struct Page {
    /// `None` for an address that names no workspace, or says "the last one".
    workspace: Option<String>,
    /// The address inside its workspace: `["s", "<id>", "tasks"]`.
    inner: Vec<String>,
    query: Vec<(String, String)>,
}

/// Parameters that say how the task page draws, not what it reads.
const TASK_VIEW_PARAMETERS: &[&str] = &[
    "view",
    "lanes",
    "task",
    "fields",
    "showDone",
    "savedView",
    "create",
    "limit",
    "cursor",
];

impl Page {
    /// Any address the app has a page for, today's shape or an older one.
    /// One it doesn't know is a page with only the shell around it.
    pub(super) fn of(address: &str) -> Self {
        let address = if is_workspace_path(address) {
            Some(address.to_owned())
        } else {
            workspace_path(CURRENT_WORKSPACE, address)
        };
        let Some(address) = address else {
            return Self::default();
        };
        let (path, rest) = split_path(&address);
        let mut segments = path
            .split('/')
            .filter(|segment| !segment.is_empty())
            .skip(1)
            .map(str::to_owned);
        let workspace = segments.next().filter(|name| name != CURRENT_WORKSPACE);
        let query = rest
            .split('#')
            .next()
            .unwrap_or_default()
            .trim_start_matches('?');
        Self {
            workspace,
            inner: segments.collect(),
            query: url::form_urlencoded::parse(query.as_bytes())
                .into_owned()
                .collect(),
        }
    }

    pub(super) fn workspace(&self) -> Option<&str> {
        self.workspace.as_deref()
    }

    /// The space the page is in.
    pub(super) fn space(&self) -> Option<Uuid> {
        match self.words().as_slice() {
            ["s", space, ..] => Uuid::parse_str(space).ok(),
            _ => None,
        }
    }

    pub(super) fn shows_tasks(&self) -> bool {
        self.space().is_some() && self.inner.len() == 3 && self.words().ends_with(&["tasks"])
    }

    pub(super) fn shows_agents(&self) -> bool {
        self.words() == ["messages", "agents"]
    }

    /// Whether the address says nothing about how to show the page, so it
    /// opens as the person left it.
    pub(super) fn plain(&self) -> bool {
        self.query.iter().all(|(name, _)| name == "create")
    }

    fn words(&self) -> Vec<&str> {
        self.inner.iter().map(String::as_str).collect()
    }

    fn parameter(&self, name: &str) -> Option<&str> {
        self.query
            .iter()
            .find(|(key, _)| key == name)
            .map(|(_, value)| value.as_str())
    }

    /// Everything the page's first screen reads, what it can't draw without
    /// first.
    pub(super) fn reads(&self, known: &Known) -> Vec<Read> {
        let mut reads = vec![Read::get("/api/v1/projects?limit=100")];
        let Some(workspace) = known.workspace else {
            return reads;
        };
        let get = |path: String| Read::Get(path);
        let op = |name, input| Read::Op {
            workspace: Some(workspace),
            name,
            input,
        };
        // An operation whose input says where it acts names no workspace.
        let anywhere = |name, input| Read::Op {
            workspace: None,
            name,
            input,
        };
        reads.push(get(format!("/api/v1/organizations/{workspace}/layout")));

        // The space around the page.
        let space = self.space();
        if let Some(space) = space {
            let in_space = |tail: &str| get(format!("/api/v1/projects/{space}{tail}"));
            reads.extend([
                in_space(""),
                in_space("/layout"),
                op("module_list", json!({ "projectId": space })),
            ]);
        }

        // The page itself.
        let words = self.words();
        match (words.as_slice(), space) {
            ([] | ["home"], _) => reads.extend([
                get("/api/v1/inbox?view=unread&category=all&limit=50".into()),
                get("/api/v1/home".into()),
                op("working_list", json!({})),
                get("/api/v1/my-work".into()),
                get("/api/v1/usage".into()),
                get(format!(
                    "/api/v1/projects?limit=100&workspaceId={workspace}"
                )),
                get(format!("/api/v1/organizations/{workspace}/onboarding")),
            ]),
            (["inbox"], _) if self.query.is_empty() => reads.extend([
                get("/api/v1/inbox?view=inbox&category=all&limit=50".into()),
                op("inbox_view_list", json!({})),
            ]),
            (["docs"], _) => reads.extend([
                op("doc_recent_list", json!({ "limit": 120 })),
                op("space_personal_get", json!({})),
                get(format!(
                    "/api/v1/projects?limit=100&workspaceId={workspace}"
                )),
            ]),
            (["messages", "agents"], _) => {
                reads.extend([
                    op("agent_list", json!({ "limit": 100 })),
                    op("host_list", json!({})),
                ]);
                if let Some(space) = known.own_space {
                    reads.push(get(format!("/api/v1/projects/{space}/external-agents")));
                }
            }
            (["my-work"], _) => reads.push(get("/api/v1/my-work".into())),
            (["dm" | "messages", conversation], _) => {
                if let Ok(conversation) = Uuid::parse_str(conversation) {
                    reads.push(get(format!("/api/v1/direct?workspaceId={workspace}")));
                    conversation_reads(&mut reads, conversation, "?limit=50");
                    reads.extend([
                        get(format!("/api/v1/conversations/{conversation}/threads")),
                        op("dm_standing_get", json!({ "conversationId": conversation })),
                    ]);
                }
            }
            (["s", _, "tasks"], Some(space)) => {
                self.task_reads(&mut reads, space, known);
                reads.push(op("task_waiting_list", json!({ "space": space })));
            }
            (["s", _, "tasks", task], Some(space)) => {
                let tasks = format!("/api/v1/projects/{space}");
                reads.extend([
                    get(format!("{tasks}/work-items/{task}")),
                    get(format!("{tasks}/work-item-workflow")),
                    get(format!("{tasks}/fields")),
                    get(format!("{tasks}/work-items/{task}/timeline?limit=100")),
                    get(format!("{tasks}/work-items/{task}/files")),
                    get(format!("{tasks}/work-items/{task}/readiness")),
                    op("working_list", json!({ "taskId": task })),
                    op("request_list", json!({ "taskId": task })),
                ]);
            }
            (["s", _, "chat", channel], Some(space)) => {
                if let Ok(channel) = Uuid::parse_str(channel) {
                    conversation_reads(&mut reads, channel, "?limit=50");
                    let sidebar = format!(
                        "/api/v1/projects/{space}/conversation-sidebar?selectedChannelId={channel}"
                    );
                    reads.extend([
                        get(format!("/api/v1/conversations/{channel}/threads")),
                        get(sidebar.clone()),
                        get(format!("{sidebar}&expandedChannelId={channel}")),
                        anywhere("channel_get", json!({ "channelId": channel })),
                        anywhere(
                            "conversation_tab_list",
                            json!({ "conversationId": channel }),
                        ),
                    ]);
                }
            }
            (["s", _, "threads", thread], Some(_)) => {
                if let Ok(thread) = Uuid::parse_str(thread) {
                    conversation_reads(&mut reads, thread, "");
                    reads.push(get(format!(
                        "/api/v1/conversations/{thread}/agent-sessions"
                    )));
                }
            }
            (["s", _, "docs"], Some(space)) => reads.extend([
                anywhere("doc_list", json!({ "spaceId": space, "deep": true })),
                anywhere("file_store_list", json!({})),
            ]),
            (["s", _, "pages", page], Some(space)) => reads.extend([
                get(format!("/api/v1/pages/{page}")),
                get(format!("/api/v1/pages/{page}/document")),
                get(format!("/api/v1/projects/{space}/pages")),
                get(format!("/api/v1/pages/{page}/discussion")),
            ]),
            (["s", _], Some(space)) => reads.extend([
                get(format!(
                    "/api/v1/inbox?view=unread&category=all&projectId={space}&limit=20"
                )),
                get(format!(
                    "/api/v1/projects/{space}/work-items?limit=6&sort=updated&includeDone=false"
                )),
                op("doc_recent_list", json!({ "limit": 5, "spaceId": space })),
                op("space_tree_get", json!({ "spaceId": space })),
                op("space_status_get", json!({ "spaceId": space })),
                get(format!("/api/v1/whiteboards?projectId={space}")),
                get(format!(
                    "/api/v1/whiteboard-links?targetKind=project&targetId={space}"
                )),
            ]),
            _ => {}
        }

        // The sidebar.
        if let Some(space) = space {
            let in_space = |tail: &str| get(format!("/api/v1/projects/{space}{tail}"));
            reads.extend([
                in_space("/conversation-sidebar"),
                in_space("/collections"),
                in_space("/agents"),
                in_space("/navigation"),
            ]);
        } else if let Some(unfolded) = known.unfolded {
            let in_project = |tail: &str| get(format!("/api/v1/projects/{unfolded}{tail}"));
            reads.extend([
                in_project("/layout"),
                in_project("/conversation-sidebar"),
                in_project("/collections"),
                op("module_list", json!({ "projectId": unfolded })),
            ]);
        }
        if let Some(collection) = known.tasks_collection {
            reads.push(anywhere("view_list", json!({ "collection": collection })));
        }
        for read in [
            get(format!("/api/v1/direct?workspaceId={workspace}")),
            get("/api/v1/inbox/summary".into()),
            op("profile_avatar_list", json!({})),
            op("status_list", json!({ "accounts": [known.account] })),
            op("sidebar_list", json!({})),
            op("setting_list", json!({})),
            get("/api/v1/notification-settings".into()),
            get("/api/v1/account/appearance".into()),
        ] {
            // A page may have asked for one of these first.
            if !reads.contains(&read) {
                reads.push(read);
            }
        }
        reads
    }

    /// The task list or board, as its address (or the way it was left) says.
    fn task_reads(&self, reads: &mut Vec<Read>, space: Uuid, known: &Known) {
        let tasks = format!("/api/v1/projects/{space}");
        let left = Self {
            query: known.remembered.clone(),
            ..Self::default()
        };
        let shown = if self.plain() { &left } else { self };
        let mut parameters: Vec<(&str, &str)> = shown
            .query
            .iter()
            .map(|(name, value)| (name.as_str(), value.as_str()))
            .filter(|(name, _)| !TASK_VIEW_PARAMETERS.contains(name))
            .collect();
        let has = |parameters: &[(&str, &str)], name: &str| {
            parameters.iter().any(|(given, _)| *given == name)
        };
        let read = |kind: &str, parameters: &[(&str, &str)]| {
            let query = url::form_urlencoded::Serializer::new(String::new())
                .extend_pairs(parameters)
                .finish();
            Read::Get(format!("{tasks}/{kind}?{query}"))
        };
        let workflow = Read::Get(format!("{tasks}/work-item-workflow"));
        // Mirror tucksDone and doneCountQuery in the web app. A status
        // board can count its own completed columns. Other boards, and the
        // list, read totals separately so hiding done work still shows its count.
        let board = shown.parameter("view") == Some("board");
        let status_board = board && shown.parameter("columnsBy").unwrap_or("status") == "status";
        let tucked = !status_board
            && !has(&parameters, "statusId")
            && !has(&parameters, "semanticCategory")
            && shown.parameter("includeDone") != Some("false");
        let expanded = shown.parameter("showDone") == Some("true");
        let count = tucked.then(|| {
            let mut counted = parameters.clone();
            counted.retain(|(name, _)| {
                !["sort", "includeDone", "groupBy", "columnsBy"].contains(name)
            });
            counted.push(("groupBy", "status"));
            read("work-items/groups", &counted)
        });
        if tucked && (!board || !expanded) {
            parameters.retain(|(name, _)| *name != "includeDone");
            parameters.push(("includeDone", "false"));
        }
        if board {
            parameters.retain(|(name, _)| !["sort", "groupBy"].contains(name));
            if !has(&parameters, "columnsBy") {
                parameters.push(("columnsBy", "status"));
            }
            // The board and its workflow scan the task set. Start them
            // alongside the shell in the first batch of the stream.
            reads.splice(..0, [read("work-items/board", &parameters), workflow]);
        } else {
            reads.push(workflow);
            parameters.retain(|(name, _)| !["sort", "columnsBy"].contains(name));
            let mut listed = vec![
                ("sort", shown.parameter("sort").unwrap_or("newest")),
                ("limit", "100"),
            ];
            listed.extend(&parameters);
            reads.push(read("work-items", &listed));
            if has(&parameters, "groupBy") {
                reads.push(read("work-items/groups", &parameters));
            }
            if tucked && expanded {
                // The list shows completed work, then canceled work, each
                // with its own cursor independent of the grouped open items.
                listed.retain(|(name, _)| !["groupBy", "includeDone"].contains(name));
                for category in ["completed", "canceled"] {
                    listed.push(("semanticCategory", category));
                    reads.push(read("work-items", &listed));
                    listed.pop();
                }
            }
        }
        reads.extend(count);
        reads.extend([
            Read::Get(format!("{tasks}/labels")),
            Read::Get(format!("{tasks}/milestones")),
            Read::Get(format!("{tasks}/fields")),
            Read::Get(format!("{tasks}/work-item-assignees?q=&limit=20")),
        ]);
    }
}

/// A conversation: its latest messages, then what its header and composer show.
fn conversation_reads(reads: &mut Vec<Read>, conversation: Uuid, latest: &str) {
    let base = format!("/api/v1/conversations/{conversation}");
    reads.extend([
        Read::Get(format!("{base}/timeline{latest}")),
        Read::Get(format!("{base}/notification-level")),
        Read::Get(format!("{base}/pins")),
        Read::Get(format!(
            "/api/v1/scheduled-messages?conversationId={conversation}"
        )),
        Read::Op {
            workspace: None,
            name: "message_draft_list",
            input: json!({ "conversationId": conversation }),
        },
    ]);
}

#[cfg(test)]
mod tests {
    use super::*;

    const SPACE: &str = "00000000-0000-0000-0000-000000000007";
    const CHAT: &str = "00000000-0000-0000-0000-000000000009";

    fn known() -> Known {
        Known {
            account: Uuid::from_u128(1),
            workspace: Some(Uuid::from_u128(2)),
            tasks_collection: Some(Uuid::from_u128(3)),
            unfolded: Some(Uuid::from_u128(4)),
            own_space: Some(Uuid::from_u128(5)),
            remembered: Vec::new(),
        }
    }

    fn asks(address: &str, known: &Known, part: &str) -> Vec<String> {
        Page::of(address)
            .reads(known)
            .iter()
            .map(|read| read.wire(None)[1].as_str().unwrap_or_default().to_owned())
            .filter(|path| path.contains(part))
            .collect()
    }

    #[test]
    fn a_board_is_read_as_its_address_or_the_way_it_was_left_says() {
        let board = |address: &str, known: &Known| asks(address, known, "/work-items");
        let base = format!("/api/v1/projects/{SPACE}");
        assert_eq!(
            board(
                &format!("/w/acme/s/{SPACE}/tasks?view=board&priority=high&task=AW-1"),
                &known()
            ),
            [format!(
                "{base}/work-items/board?priority=high&columnsBy=status"
            )]
        );
        assert_eq!(
            board(&format!("/projects/{SPACE}/work-items"), &known()),
            [
                format!("{base}/work-items?sort=newest&limit=100&includeDone=false"),
                format!("{base}/work-items/groups?groupBy=status"),
            ]
        );
        let left = Known {
            remembered: vec![
                ("view".into(), "board".into()),
                ("columnsBy".into(), "assignee".into()),
            ],
            ..known()
        };
        assert_eq!(
            board(&format!("/w/acme/s/{SPACE}/tasks"), &left),
            [
                format!("{base}/work-items/board?columnsBy=assignee&includeDone=false"),
                format!("{base}/work-items/groups?groupBy=status"),
            ]
        );
        // An address that says how to show the page isn't overruled by it.
        assert_eq!(
            board(&format!("/w/acme/s/{SPACE}/tasks?sort=due"), &left),
            [
                format!("{base}/work-items?sort=due&limit=100&includeDone=false"),
                format!("{base}/work-items/groups?groupBy=status"),
            ]
        );
        assert_eq!(
            board(
                &format!("/w/acme/s/{SPACE}/tasks?groupBy=assignee&semanticCategory=completed"),
                &left
            ),
            [
                format!(
                    "{base}/work-items?sort=newest&limit=100&groupBy=assignee&semanticCategory=completed"
                ),
                format!("{base}/work-items/groups?groupBy=assignee&semanticCategory=completed"),
            ]
        );
    }

    #[test]
    fn done_work_is_read_as_each_view_displays_it() {
        let base = format!("/api/v1/projects/{SPACE}/work-items");
        let reads = |query: &str| {
            asks(
                &format!("/w/acme/s/{SPACE}/tasks?{query}"),
                &known(),
                "/work-items",
            )
        };
        assert_eq!(
            reads("view=board&columnsBy=label&priority=high&showDone=true"),
            [
                format!("{base}/board?columnsBy=label&priority=high"),
                format!("{base}/groups?priority=high&groupBy=status"),
            ]
        );
        for filter in [
            "includeDone=false",
            "statusId=ready",
            "semanticCategory=completed",
        ] {
            assert_eq!(
                reads(&format!("view=board&columnsBy=priority&{filter}")),
                [format!("{base}/board?columnsBy=priority&{filter}")]
            );
        }
        assert_eq!(
            reads("groupBy=priority&sort=due&showDone=true&priority=low"),
            [
                format!(
                    "{base}?sort=due&limit=100&groupBy=priority&priority=low&includeDone=false"
                ),
                format!("{base}/groups?groupBy=priority&priority=low&includeDone=false"),
                format!("{base}?sort=due&limit=100&priority=low&semanticCategory=completed"),
                format!("{base}?sort=due&limit=100&priority=low&semanticCategory=canceled"),
                format!("{base}/groups?priority=low&groupBy=status"),
            ]
        );
    }

    #[test]
    fn both_direct_addresses_read_the_same_messages() {
        let reads = |path: &str| Page::of(&format!("/w/acme/{path}")).reads(&known());
        assert_eq!(
            reads(&format!("dm/{CHAT}")),
            reads(&format!("messages/{CHAT}"))
        );
        for path in ["messages/agents", "messages/new", "messages/nonsense"] {
            assert!(
                !reads(path)
                    .iter()
                    .any(|read| matches!(read, Read::Get(p) if p.contains("/timeline")))
            );
        }
    }

    #[test]
    fn every_page_reads_each_thing_once_and_only_operations_that_read() {
        let registry = crate::ops::registry();
        for address in [
            "/".to_owned(),
            "/w/acme/home".into(),
            "/w/acme/inbox".into(),
            "/w/acme/docs".into(),
            "/w/acme/messages/agents".into(),
            format!("/w/acme/dm/{CHAT}"),
            format!("/messages/{CHAT}"),
            format!("/w/acme/s/{SPACE}"),
            format!("/w/acme/s/{SPACE}/tasks?view=board"),
            format!("/w/acme/s/{SPACE}/tasks/{CHAT}"),
            format!("/w/acme/s/{SPACE}/chat/{CHAT}"),
            format!("/w/acme/s/{SPACE}/threads/{CHAT}"),
            format!("/w/acme/s/{SPACE}/docs"),
            format!("/w/acme/s/{SPACE}/pages/{CHAT}"),
            "/w/acme/s/not-an-id/tasks".into(),
            "/settings/account".into(),
            "/sign-in".into(),
            "nonsense".into(),
        ] {
            let reads = Page::of(&address).reads(&known());
            for (at, read) in reads.iter().enumerate() {
                assert!(
                    !reads[..at].contains(read),
                    "{address} reads {read:?} twice"
                );
                if let Read::Op { name, .. } = read {
                    let entry = registry.get(name).unwrap_or_else(|| panic!("no {name}"));
                    assert!(!entry.meta.kind.writes(), "{address} runs {name}");
                }
            }
        }
    }

    #[test]
    fn an_address_nobody_can_open_reads_only_the_list_of_spaces() {
        let nowhere = Known {
            workspace: None,
            ..known()
        };
        assert_eq!(
            Page::of(&format!("/w/theirs/s/{SPACE}/tasks")).reads(&nowhere),
            [Read::get("/api/v1/projects?limit=100")]
        );
    }
}
