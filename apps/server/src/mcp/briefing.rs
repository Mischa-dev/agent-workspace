//! Orientation tools: `briefing_get` answers "what should I do next?",
//! `space_list` shows where the caller can work, and `space_overview_get` gets them
//! oriented in one space.
//!
//! The briefing is where an agent starts (AWD-228). It reads the caller's
//! whole situation in one call and leads with `next`: what to do, in
//! order, each with the call that does it, so an agent that is new, one
//! with nothing to do, one coming back, one with work assigned, one that is
//! blocked and one that was interrupted each get a clear first step. Below
//! it each part is a short list of pointers to open (requests, mentions,
//! work in hand, work assigned, unread conversations, notifications, ready
//! work, settled threads); empty parts are left out, so a briefing with
//! nothing waiting costs almost nothing to read.

use rmcp::schemars;
use serde::{Deserialize, Serialize};
use serde_json::{Map, Value, json};
use sqlx::FromRow;
use uuid::Uuid;

use super::{
    McpPrincipal,
    common::{ToolResult, accessible_project_ids, link_url, parse_id, project_role, truncate_text},
    replies::{InboxItem, InboxListArguments, ReplyToolResult, inbox_list},
    talk::{Comments, ConversationSummary, ListFilter, list_rows, summary},
};
use crate::{
    AppState, error::AppError, layouts, memory, modules::state::ProjectModules, policy::ActorKind,
    work_item_labels, work_item_planning::HAS_OPEN_BLOCKER,
};

const GUIDE_CHARACTERS: usize = 20_000;
/// The most label names space_overview_get lists.
const PROJECT_LABELS: i64 = 100;
/// How many of each part the briefing shows; `more` counts the rest.
const SHOWN: usize = 10;
/// How many next steps it suggests.
const STEPS: usize = 5;
/// How much of a message a pointer quotes.
const EXCERPT: usize = 200;

#[derive(Clone, Debug, Deserialize, Serialize, schemars::JsonSchema)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub(crate) struct BriefingArguments {
    // Read by the MCP middleware, which scopes the call to this space.
    #[allow(dead_code)]
    /// Only this space. Leave it out for everything.
    pub project_id: Option<String>,
}

#[derive(Clone, Debug, Default, Serialize, schemars::JsonSchema)]
#[serde(rename_all = "camelCase")]
pub(crate) struct Briefing {
    pub you: You,
    /// What to do now, most pressing first: each says why, and the call
    /// that does it. Make the first one unless you know better.
    pub next: Vec<Step>,
    /// Agents: people waiting for your answer. reply_claim one to answer
    /// it (it brings the conversation); a claimed one is yours to finish
    /// with reply_send. What doesn't name you is only counted in `more`:
    /// inbox_list has it.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub requests: Vec<ReplyRequestLine>,
    /// Messages that @mention you that you haven't read.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub mentions: Vec<Mention>,
    /// Tasks you hold a claim on, and claims of yours that ran out on
    /// unfinished work (`lapsed`).
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub working: Vec<TaskLine>,
    /// Open tasks assigned or handed to you that you aren't working on;
    /// a blocked one says what it waits on.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub assigned: Vec<TaskLine>,
    /// Spaces with tasks nobody has taken that can start now:
    /// task_claim_next takes the best one.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub ready: Vec<ReadyLine>,
    /// Spaces you joined recently and haven't worked in: read their guide
    /// with space_overview_get first.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub new_here: Vec<SpaceLine>,
    /// Unread notifications: assignments, approvals, runs, pull requests.
    /// notification_update marks them; notification_list has the rest.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub notifications: Vec<NotificationPointer>,
    /// Conversations with messages you haven't read, most recent first.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub unread: Vec<UnreadLine>,
    /// Threads whose status or outcome someone else changed this week.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub thread_updates: Vec<ThreadUpdate>,
    /// How many more of a part there are than it shows, by part.
    #[serde(default, skip_serializing_if = "Map::is_empty")]
    #[schemars(with = "std::collections::BTreeMap<String, i64>")]
    pub more: Map<String, Value>,
}

#[derive(Clone, Debug, Default, Serialize, schemars::JsonSchema)]
#[serde(rename_all = "camelCase")]
pub(crate) struct You {
    pub account_id: String,
    pub name: String,
    pub handle: String,
    /// person or agent
    pub kind: String,
    /// The app you act through, when a person connected one.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub connected_through: Option<String>,
    /// Missing when you may change things; "read" when you may only read.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub access: Option<&'static str>,
}

/// One thing to do: why, and the call that does it.
#[derive(Clone, Debug, Serialize, schemars::JsonSchema)]
#[serde(rename_all = "camelCase")]
pub(crate) struct Step {
    /// What and why, in a line.
    pub why: String,
    /// The tool to call.
    pub tool: &'static str,
    /// Its arguments, ready to send.
    #[schemars(with = "std::collections::BTreeMap<String, serde_json::Value>")]
    pub arguments: Value,
}

#[derive(Clone, Debug, Serialize, schemars::JsonSchema)]
#[serde(rename_all = "camelCase")]
pub(crate) struct ReplyRequestLine {
    pub request_id: String,
    /// Who asked.
    pub from: String,
    /// Where: a channel's name, a group's name, or "DM".
    #[serde(rename = "in")]
    pub place: String,
    pub text: String,
    /// waiting, or claimed (by you: finish it).
    pub status: String,
    /// Needs a reply or a release; one that isn't may be passed.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub required: bool,
    /// A claimed one: when your hold on it ends.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub until: Option<String>,
    pub at: String,
}

#[derive(Clone, Debug, Serialize, schemars::JsonSchema, FromRow)]
#[serde(rename_all = "camelCase")]
pub(crate) struct Mention {
    pub conversation_id: String,
    #[serde(rename = "in")]
    pub conversation: String,
    pub message_id: String,
    pub from: String,
    pub text: String,
    pub at: String,
}

#[derive(Clone, Debug, Serialize, schemars::JsonSchema, FromRow)]
#[serde(rename_all = "camelCase")]
pub(crate) struct TaskLine {
    pub id: String,
    pub key: String,
    pub title: String,
    pub status: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    #[sqlx(default)]
    pub priority: Option<String>,
    /// Working: when your claim ends (or ended, when `lapsed`).
    #[serde(skip_serializing_if = "Option::is_none")]
    #[sqlx(default)]
    pub claim_ends_at: Option<String>,
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    #[sqlx(default)]
    pub lapsed: bool,
    /// What it waits on: its blocked reason, or the unfinished tasks
    /// blocking it.
    #[serde(skip_serializing_if = "Option::is_none")]
    #[sqlx(default)]
    pub blocked: Option<String>,
    /// Someone else is working on it.
    #[serde(skip_serializing_if = "Option::is_none")]
    #[sqlx(default)]
    pub claimed_by: Option<String>,
}

#[derive(Clone, Debug, Serialize, schemars::JsonSchema, FromRow)]
#[serde(rename_all = "camelCase")]
pub(crate) struct ReadyLine {
    #[serde(rename = "spaceId")]
    pub space_id: String,
    pub space: String,
    /// How many can start now that nobody holds.
    pub count: i64,
    /// The one task_claim_next would most likely take.
    pub top: String,
}

#[derive(Clone, Debug, Serialize, schemars::JsonSchema, FromRow)]
#[serde(rename_all = "camelCase")]
pub(crate) struct SpaceLine {
    #[serde(rename = "spaceId")]
    pub space_id: String,
    pub name: String,
}

#[derive(Clone, Debug, Serialize, schemars::JsonSchema)]
#[serde(rename_all = "camelCase")]
pub(crate) struct NotificationPointer {
    pub id: String,
    pub kind: String,
    pub title: String,
    /// What it is about: a task, conversation, run or pull request, and
    /// its id.
    pub about: String,
    pub about_id: String,
    pub at: String,
}

#[derive(Clone, Debug, Serialize, schemars::JsonSchema)]
#[serde(rename_all = "camelCase")]
pub(crate) struct UnreadLine {
    pub conversation_id: String,
    pub name: String,
    pub kind: String,
    /// The space it is in; missing for DMs and groups.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub space: Option<String>,
    pub unread: i64,
}

#[derive(Clone, Debug, Serialize, schemars::JsonSchema, FromRow)]
#[serde(rename_all = "camelCase")]
pub(crate) struct ThreadUpdate {
    pub thread_id: String,
    pub name: String,
    pub status: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub outcome: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub by: Option<String>,
    pub at: String,
}

fn step(why: impl Into<String>, tool: &'static str, arguments: Value) -> Step {
    Step {
        why: why.into(),
        tool,
        arguments,
    }
}

fn excerpt(text: &str) -> String {
    let (text, cut) = truncate_text(text.trim(), EXCERPT);
    if cut { format!("{text}…") } else { text }
}

/// Keeps the first `SHOWN` of a part and counts the rest under `more`.
fn shown<T>(
    part: &'static str,
    mut items: Vec<T>,
    total: usize,
    more: &mut Map<String, Value>,
) -> Vec<T> {
    let total = total.max(items.len());
    items.truncate(SHOWN);
    if total > items.len() {
        more.insert(part.to_owned(), json!(total - items.len()));
    }
    items
}

pub(crate) async fn briefing(
    state: &AppState,
    principal: &McpPrincipal,
    _arguments: BriefingArguments,
) -> ToolResult<Briefing> {
    if !principal.can_read() {
        return ToolResult::denied("This connection can't read.");
    }
    let result = async {
        let reached = accessible_project_ids(state, principal).await?;
        let projects = if principal.project_explicit {
            vec![principal.project_id]
        } else {
            reached.clone()
        };
        // AWD-75: each part reads only where its module is on.
        let mut every = reached.clone();
        every.extend(projects.iter().filter(|project| !reached.contains(project)));
        let modules = {
            let mut connection = crate::db::scoped_tx(&state.pool).await?;
            ProjectModules::load(&mut connection, principal.actor_id, &every).await?
        };
        let talk_projects = modules.with_conversations(&projects);
        let tasks_on = modules.with(&every, "tasks");
        let task_projects = crate::search::projects_showing_tasks(
            &state.pool,
            principal.actor_id,
            &tasks_on
                .iter()
                .copied()
                .filter(|project| projects.contains(project))
                .collect::<Vec<_>>(),
        )
        .await?;
        // Where the caller may see tasks, whatever the briefing is scoped
        // to: a blocker there is named, anywhere else it isn't.
        let mut readable = if principal.project_explicit {
            crate::search::projects_showing_tasks(
                &state.pool,
                principal.actor_id,
                &tasks_on,
            )
            .await?
        } else {
            task_projects.clone()
        };
        for project in &task_projects {
            if !readable.contains(project) {
                readable.push(*project);
            }
        }
        let (name, handle) = sqlx::query_as::<_, (String, String)>(
            "SELECT display_name, handle FROM project_memberships WHERE project_id = $1 AND actor_id = $2",
        )
        .bind(principal.project_id)
        .bind(principal.actor_id)
        .fetch_optional(crate::db::scoped(&state.pool))
        .await?
        .unwrap_or_else(|| (principal.client_name.clone(), String::new()));
        let answers_requests = principal.actor_kind == ActorKind::ExternalAgent; // kind-check: mechanical (reply requests are addressed to an agent's connection)
        let mut more = Map::new();

        let requests = if answers_requests {
            match inbox_list(state, principal, InboxListArguments { limit: Some(50), cursor: None }).await {
                ReplyToolResult::Ok { value } => value.requests,
                _ => Vec::new(),
            }
        } else {
            Vec::new()
        };
        let requests_total = requests.len();
        // Nobody waits for this agent in particular on what doesn't name it.
        let (requests, heard): (Vec<_>, Vec<_>) = requests
            .into_iter()
            .partition(|item| item.required || item.mentioned || item.status == "claimed");
        let requests: Vec<ReplyRequestLine> = requests.into_iter().map(request_line).collect();
        let mentions = sqlx::query_as::<_, Mention>(
            r#"
            SELECT conversation.id::text AS conversation_id,
                   CASE WHEN conversation.kind = 'dm' THEN 'DM'
                        ELSE COALESCE(project.name || ' / ', '') || conversation_title(conversation) END
                       AS conversation,
                   message.id::text AS message_id,
                   COALESCE(author.display_name, 'Someone') AS "from",
                   left(message.plain_text, 280) AS text,
                   message.created_at::text AS at
            FROM message_mentions mention
            JOIN messages message ON message.id = mention.message_id
            JOIN conversations conversation ON conversation.id = message.conversation_id
            LEFT JOIN projects project ON project.id = conversation.project_id
            JOIN conversation_entries entry ON entry.message_id = message.id
            LEFT JOIN conversation_read_states read_state
              ON read_state.conversation_id = conversation.id AND read_state.actor_id = $1
            LEFT JOIN LATERAL place_profile(message.project_id, message.author_actor_id) author
              ON true
            WHERE mention.actor_id = $1
              AND COALESCE(message.project_id, direct_scope_id()) = ANY($2)
              AND message.author_actor_id <> $1
              AND message.removed_at IS NULL
              AND message.created_at > now() - interval '30 days'
              AND entry.sequence > COALESCE(read_state.highest_seen_sequence, 0)
              AND conversation.archived_at IS NULL
              AND conversation_visible_to(conversation.id, $1)
              -- A mention that is also a reply request is listed there.
              AND NOT EXISTS (SELECT 1 FROM reply_requests request
                              WHERE request.message_id = message.id
                                AND request.agent_actor_id = $1
                                AND request.status IN ('pending', 'claimed'))
              -- The credential's reach (`access::Bounds`).
              AND credential_reaches(message.project_id, conversation.id, $3::uuid[], $4::uuid[])
            ORDER BY message.created_at DESC
            LIMIT 50
            "#,
        )
        .bind(principal.actor_id)
        .bind(&talk_projects)
        .bind(crate::access::Bounds::current(principal.actor_id, None).spaces)
        .bind(crate::access::Bounds::current(principal.actor_id, None).direct)
        .fetch_all(crate::db::scoped(&state.pool))
        .await?
        .into_iter()
        .map(|mut mention| {
            mention.text = excerpt(&mention.text);
            mention
        })
        .collect::<Vec<_>>();
        let working = task_lines(state, &task_projects, &readable, principal.actor_id, TaskFilter::Working).await?;
        let assigned = task_lines(state, &task_projects, &readable, principal.actor_id, TaskFilter::Assigned).await?;
        let ready = ready_lines(state, &task_projects).await?;
        let new_here = new_spaces(state, principal.actor_id, &projects).await?;
        let notifications: Vec<NotificationPointer> =
            super::notifications::unread_lines(state, principal, &projects)
                .await?
                .into_iter()
                // A mention already listed above, with what it says, isn't
                // repeated (its notification is the conversation's); an
                // @everyone, a group mention, an answer to a working note or
                // a mention in a comment stays.
                .filter(|line| {
                    line.kind != "mention"
                        || line.subject_kind != "conversation"
                        || !mentions
                            .iter()
                            .any(|mention| mention.conversation_id == line.subject_id)
                })
                .map(|line| NotificationPointer {
                    id: line.id,
                    kind: line.kind,
                    title: line.title,
                    about: line.subject_kind,
                    about_id: line.subject_id,
                    at: line.at,
                })
                .collect();
        let unread_rows = list_rows(
            state,
            principal.actor_id,
            &talk_projects,
            ListFilter {
                kinds: None,
                with_person: None,
                unread_only: true,
                status: None,
                query: String::new(),
                only_id: None,
                comments: Comments::Listed,
            },
            0,
            50,
        )
        .await?;
        let unread: Vec<UnreadLine> = unread_rows
            .into_iter()
            .map(|row| summary(state, principal.actor_id, row))
            .filter(|summary| !summary.muted)
            .map(unread_line)
            .collect();
        let thread_updates = sqlx::query_as::<_, ThreadUpdate>(
            r#"
            SELECT thread.id::text AS thread_id, thread.name, thread.thread_status AS status,
                   thread.thread_outcome AS outcome,
                   changer.display_name AS by,
                   thread.thread_status_changed_at::text AS at
            FROM conversations thread
            LEFT JOIN LATERAL place_profile(thread.project_id, thread.thread_status_changed_by_actor_id) changer ON true
            WHERE thread.kind = 'thread'
              AND thread.project_id = ANY($2)
              AND thread.thread_status_changed_at > now() - interval '7 days'
              AND thread.thread_status_changed_by_actor_id IS DISTINCT FROM $1
              AND thread.archived_at IS NULL
              AND conversation_visible_to(thread.id, $1)
            ORDER BY thread.thread_status_changed_at DESC
            LIMIT 5
            "#,
        )
        .bind(principal.actor_id)
        .bind(&talk_projects)
        .fetch_all(crate::db::scoped(&state.pool))
        .await?;

        let next = next_steps(
            &requests,
            heard.len(),
            &mentions,
            &working,
            &assigned,
            &ready,
            &new_here,
            &unread,
            &notifications,
            principal.can_write(),
        );
        let (mentions_total, unread_total, notifications_total) =
            (mentions.len(), unread.len(), notifications.len());
        Ok::<_, AppError>(ToolResult::ok(Briefing {
            you: You {
                account_id: principal.actor_id.to_string(),
                name,
                handle,
                kind: if answers_requests { "agent" } else { "person" }.to_owned(),
                connected_through: principal
                    .via_grant_id()
                    .map(|_| principal.client_name.clone()),
                access: (!principal.can_write()).then_some("read"),
            },
            next,
            requests: shown("requests", requests, requests_total, &mut more),
            mentions: shown("mentions", mentions, mentions_total, &mut more),
            working,
            assigned,
            ready,
            new_here,
            notifications: shown("notifications", notifications, notifications_total, &mut more),
            unread: shown("unread", unread, unread_total, &mut more),
            thread_updates,
            more,
        }))
    }
    .await;
    result.unwrap_or_else(|error| ToolResult::from_error(error, "briefing"))
}

fn request_line(item: InboxItem) -> ReplyRequestLine {
    let claimed = item.status == "claimed";
    ReplyRequestLine {
        request_id: item.request_id,
        from: item.message_author,
        place: if item.conversation_kind == "dm" {
            "DM".to_owned()
        } else {
            item.conversation_name
        },
        text: excerpt(&item.message_excerpt),
        status: if claimed { "claimed" } else { "waiting" }.to_owned(),
        required: item.required,
        until: if claimed { item.lease_expires_at } else { None },
        at: item.created_at,
    }
}

fn unread_line(summary: ConversationSummary) -> UnreadLine {
    let direct = summary.project_name.is_empty() || summary.project_name == "Messages";
    UnreadLine {
        conversation_id: summary.id,
        name: summary.name,
        kind: summary.kind,
        space: (!direct).then_some(summary.project_name),
        unread: summary.unread_count,
    }
}

/// What to do next, most pressing first. Someone waiting on you comes
/// before your own work; work you were in the middle of before new work;
/// and with nothing in hand, the queue, then catching up.
#[allow(clippy::too_many_arguments)]
fn next_steps(
    requests: &[ReplyRequestLine],
    heard: usize,
    mentions: &[Mention],
    working: &[TaskLine],
    assigned: &[TaskLine],
    ready: &[ReadyLine],
    new_here: &[SpaceLine],
    unread: &[UnreadLine],
    notifications: &[NotificationPointer],
    can_write: bool,
) -> Vec<Step> {
    let mut steps = Vec::new();
    // Interrupted: an answer you had started.
    for request in requests
        .iter()
        .filter(|request| request.status == "claimed")
    {
        steps.push(step(
            format!(
                "Finish answering {} in {}: you claimed it.",
                request.from, request.place
            ),
            "reply_send",
            json!({"requestId": request.request_id, "text": "…"}),
        ));
    }
    // Someone is waiting.
    for request in requests
        .iter()
        .filter(|request| request.status != "claimed")
    {
        steps.push(step(
            format!(
                "{} asked you in {}: \"{}\"",
                request.from, request.place, request.text
            ),
            "reply_claim",
            json!({"requestId": request.request_id}),
        ));
    }
    // Interrupted: work in hand, then work whose claim ran out.
    for task in working.iter().filter(|task| !task.lapsed) {
        steps.push(step(
            format!(
                "Carry on with {} \"{}\": you're working on it.",
                task.key, task.title
            ),
            "task_get",
            json!({"taskId": task.key}),
        ));
    }
    for task in working.iter().filter(|task| task.lapsed) {
        steps.push(step(
            format!(
                "Your claim on {} \"{}\" ran out before it was done: claim it again to carry on, or release it with a handoff note.",
                task.key, task.title
            ),
            "task_claim",
            json!({"taskId": task.key}),
        ));
    }
    for mention in mentions {
        steps.push(step(
            format!("{} mentioned you in {}: \"{}\"", mention.from, mention.conversation, mention.text),
            "conversation_get",
            json!({"conversationId": mention.conversation_id, "aroundMessageId": mention.message_id}),
        ));
    }
    // A new space: its guide says how work goes there.
    for space in new_here {
        steps.push(step(
            format!(
                "You're new in {}: read its guide and skills before you change things there.",
                space.name
            ),
            "space_overview_get",
            json!({"spaceId": space.space_id}),
        ));
    }
    // Assigned work that can start, then what blocks the rest.
    for task in assigned
        .iter()
        .filter(|task| task.blocked.is_none() && task.claimed_by.is_none())
    {
        steps.push(step(
            format!(
                "{} \"{}\" is assigned to you: claim it and start.",
                task.key, task.title
            ),
            "task_claim",
            json!({"taskId": task.key}),
        ));
    }
    for task in assigned.iter().filter(|task| task.blocked.is_some()) {
        steps.push(step(
            format!(
                "{} \"{}\" is assigned to you but waits on {}: see whether you can unblock it.",
                task.key,
                task.title,
                task.blocked.as_deref().unwrap_or("something")
            ),
            "task_get",
            json!({"taskId": task.key}),
        ));
    }
    // What was said to everyone here, which may need nothing.
    if heard > 0 {
        steps.push(step(
            format!(
                "{heard} message{} you heard without being named: read the latest first, and speak only where it helps.",
                if heard == 1 { "" } else { "s" }
            ),
            "inbox_list",
            json!({}),
        ));
    }
    // Nothing in hand: the queue.
    if can_write && working.iter().all(|task| task.lapsed) {
        for space in ready {
            steps.push(step(
                format!(
                    "{} task{} ready in {} that nobody has taken, such as \"{}\": take the best one.",
                    space.count,
                    if space.count == 1 { " is" } else { "s are" },
                    space.space,
                    space.top
                ),
                "task_claim_next",
                json!({"spaceId": space.space_id}),
            ));
        }
    }
    // Catching up.
    for conversation in unread {
        steps.push(step(
            format!("{} unread in {}.", conversation.unread, conversation.name),
            "conversation_get",
            json!({"conversationId": conversation.conversation_id, "markRead": true}),
        ));
    }
    if !notifications.is_empty() {
        steps.push(step(
            format!(
                "{} unread notification{}.",
                notifications.len(),
                if notifications.len() == 1 { "" } else { "s" }
            ),
            "notification_list",
            json!({"view": "unread"}),
        ));
    }
    steps.truncate(STEPS);
    if steps.is_empty() {
        steps.push(step(
            "Nothing needs you now. Wait for the next thing that does: event_list answers as soon as something happens.",
            "event_list",
            json!({"waitSeconds": 30}),
        ));
    }
    steps
}

pub(crate) enum TaskFilter {
    /// Claimed by the caller (and claims of theirs that ran out in the last
    /// week on work nobody else took).
    Working,
    /// Assigned or handed to the caller, not claimed by them.
    Assigned,
}

pub(crate) async fn task_lines(
    state: &AppState,
    projects: &[Uuid],
    readable: &[Uuid],
    actor_id: Uuid,
    filter: TaskFilter,
) -> Result<Vec<TaskLine>, AppError> {
    let condition = match filter {
        TaskFilter::Working => {
            "claim.actor_id = $2 AND (claim.expires_at > now() OR claim.expires_at > now() - interval '7 days')"
        }
        TaskFilter::Assigned => {
            "(item.assignee_actor_id = $2 OR item.delegate_actor_id = $2)
             AND (claim.actor_id IS DISTINCT FROM $2 OR claim.expires_at <= now() - interval '7 days')"
        }
    };
    Ok(sqlx::query_as::<_, TaskLine>(&format!(
        r#"
        SELECT item.id::text AS id, project.project_key || '-' || item.number::text AS key,
               item.title, status.name AS status,
               NULLIF(item.priority, 'no_priority') AS priority,
               CASE WHEN claim.actor_id = $2 THEN claim.expires_at::text END AS claim_ends_at,
               COALESCE(claim.actor_id = $2 AND claim.expires_at <= now(), false) AS lapsed,
               COALESCE(item.blocked_reason, (
                   -- A blocker in a space the caller can't read is mentioned, never named.
                   SELECT string_agg(DISTINCT CASE WHEN blocker.project_id = ANY($3)
                              THEN blocker_project.project_key || '-' || blocker.number::text
                              ELSE 'a task you can''t open' END, ', ')
                   FROM task_dependencies dependency
                   JOIN task_rows blocker
                     ON blocker.project_id = dependency.blocking_project_id
                    AND blocker.id = dependency.blocking_work_item_id
                   JOIN projects blocker_project ON blocker_project.id = blocker.project_id
                   JOIN work_item_statuses blocker_status
                     ON blocker_status.project_id = blocker.project_id
                    AND blocker_status.id = blocker.status_id
                   WHERE dependency.project_id = item.project_id
                     AND dependency.blocked_work_item_id = item.id
                     AND blocker.archived_at IS NULL
                     AND blocker_status.semantic_category NOT IN ('completed', 'canceled'))) AS blocked,
               CASE WHEN claim.actor_id <> $2 AND claim.expires_at > now()
                    THEN claimer.display_name END AS claimed_by
        FROM task_rows item
        JOIN projects project ON project.id = item.project_id
        JOIN work_item_statuses status
          ON status.project_id = item.project_id AND status.id = item.status_id
        LEFT JOIN work_item_claims claim ON claim.work_item_id = item.id
        LEFT JOIN project_memberships claimer
          ON claimer.project_id = item.project_id AND claimer.actor_id = claim.actor_id
        WHERE item.project_id = ANY($1) AND item.archived_at IS NULL
          AND status.semantic_category NOT IN ('completed', 'canceled')
          AND {condition}
        ORDER BY claim.expires_at > now() DESC NULLS LAST, item.updated_at DESC
        LIMIT 20
        "#
    ))
    .bind(projects)
    .bind(actor_id)
    .bind(readable)
    .fetch_all(crate::db::scoped(&state.pool))
    .await?)
}

/// Per space, how many tasks can start now that nobody holds or was given,
/// and the most pressing of them: what `task_claim_next` takes from.
async fn ready_lines(state: &AppState, projects: &[Uuid]) -> Result<Vec<ReadyLine>, AppError> {
    Ok(sqlx::query_as::<_, ReadyLine>(&format!(
        r#"
        WITH ready AS (
            SELECT item.project_id, item.title,
                   row_number() OVER (
                       PARTITION BY item.project_id
                       ORDER BY CASE item.priority WHEN 'urgent' THEN 0 WHEN 'high' THEN 1
                                WHEN 'medium' THEN 2 WHEN 'low' THEN 3 ELSE 4 END,
                                item.created_at) AS rank,
                   count(*) OVER (PARTITION BY item.project_id) AS count
            FROM task_rows item
            JOIN work_item_statuses status
              ON status.project_id = item.project_id AND status.id = item.status_id
            LEFT JOIN work_item_claims claim
              ON claim.work_item_id = item.id AND claim.expires_at > now()
            WHERE item.project_id = ANY($1) AND item.archived_at IS NULL
              AND status.semantic_category IN ('backlog', 'unstarted')
              AND item.blocked_reason IS NULL
              AND item.assignee_actor_id IS NULL AND item.delegate_actor_id IS NULL
              AND claim.work_item_id IS NULL
              AND NOT {HAS_OPEN_BLOCKER}
        )
        SELECT ready.project_id::text AS space_id, project.name AS space, ready.count,
               ready.title AS top
        FROM ready JOIN projects project ON project.id = ready.project_id
        WHERE ready.rank = 1
        ORDER BY ready.count DESC
        LIMIT 5
        "#
    ))
    .bind(projects)
    .fetch_all(crate::db::scoped(&state.pool))
    .await?)
}

/// Spaces the caller joined in the last week and hasn't written in yet,
/// that have a guide to read.
async fn new_spaces(
    state: &AppState,
    actor_id: Uuid,
    projects: &[Uuid],
) -> Result<Vec<SpaceLine>, AppError> {
    Ok(sqlx::query_as::<_, SpaceLine>(
        r#"
        SELECT project.id::text AS space_id, project.name
        FROM project_memberships membership
        JOIN projects project ON project.id = membership.project_id
        WHERE membership.actor_id = $1 AND membership.project_id = ANY($2)
          AND membership.enabled
          AND membership.created_at > now() - interval '7 days'
          AND EXISTS (SELECT 1 FROM project_pages page
                      WHERE page.project_id = project.id AND page.is_guide
                        AND page.archived_at IS NULL)
          -- visibility: only whether the caller wrote here; their own messages, no text read.
          AND NOT EXISTS (SELECT 1 FROM messages message
                          WHERE message.project_id = project.id
                            AND message.author_actor_id = $1
                            AND message.register <> 'status')
          AND NOT EXISTS (SELECT 1 FROM work_item_claims claim
                          WHERE claim.project_id = project.id AND claim.actor_id = $1)
        ORDER BY membership.created_at DESC
        LIMIT 5
        "#,
    )
    .bind(actor_id)
    .bind(projects)
    .fetch_all(crate::db::scoped(&state.pool))
    .await?)
}

// ---------------------------------------------------------------------------
// projects_list

#[derive(Clone, Debug, Serialize, schemars::JsonSchema, FromRow)]
#[serde(rename_all = "camelCase")]
pub(crate) struct ProjectLine {
    pub id: String,
    pub key: String,
    pub name: String,
    pub role: String,
    /// True for the Messages space that holds DMs and groups.
    pub messages_space: bool,
    /// Only listed with includeArchived. Restore one with space_restore.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub archived: bool,
    /// Pass as expectedVersion to space_update or space_archive.
    pub version: i64,
    pub open_tasks: i64,
    pub unread_conversations: i64,
    pub url: String,
}

#[derive(Clone, Debug, Serialize, schemars::JsonSchema)]
#[serde(rename_all = "camelCase")]
pub(crate) struct ProjectsValue {
    pub projects: Vec<ProjectLine>,
}

#[derive(Clone, Debug, Deserialize, Serialize, schemars::JsonSchema)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub(crate) struct ProjectsListArguments {
    /// Also list archived projects you belong to.
    pub include_archived: Option<bool>,
}

pub(crate) async fn projects_list(
    state: &AppState,
    principal: &McpPrincipal,
    arguments: ProjectsListArguments,
) -> ToolResult<ProjectsValue> {
    if !principal.can_read() {
        return ToolResult::denied("This connection can't read.");
    }
    let result = async {
        let mut projects = accessible_project_ids(state, principal).await?;
        if arguments.include_archived.unwrap_or(false) && principal.account_wide {
            // Archived projects are out of reach for everything except
            // space_restore, which brings them back.
            projects.extend(
                sqlx::query_scalar::<_, Uuid>(
                    r#"
                    SELECT project.id
                    FROM projects project
                    JOIN project_memberships membership
                      ON membership.project_id = project.id AND membership.actor_id = $1
                     AND membership.enabled
                    JOIN organization_memberships organization_membership
                      ON organization_membership.organization_id = project.organization_id
                     AND organization_membership.actor_id = $1
                     AND organization_membership.enabled
                    WHERE project.archived_at IS NOT NULL
                    LIMIT 200
                    "#,
                )
                .bind(principal.actor_id)
                .fetch_all(crate::db::scoped(&state.pool))
                .await?,
            );
        }
        // AWD-75: a project shows only where Projects is on for the caller;
        // the Messages space stays, as it always has.
        let projects = {
            let mut connection = crate::db::scoped_tx(&state.pool).await?;
            ProjectModules::load(&mut connection, principal.actor_id, &projects)
                .await?
                .keep(&projects, |set, direct| direct || set.contains("projects"))
        };
        let mut rows = sqlx::query_as::<_, ProjectLine>(
            r#"
            SELECT project.id::text AS id, project.project_key AS key,
                   project.name AS name,
                   membership.role, false AS messages_space,
                   project.archived_at IS NOT NULL AS archived, project.version,
                   (SELECT count(*) FROM task_rows item
                    JOIN work_item_statuses status
                      ON status.project_id = item.project_id AND status.id = item.status_id
                    WHERE item.project_id = project.id AND item.archived_at IS NULL
                      AND status.semantic_category NOT IN ('completed', 'canceled')) AS open_tasks,
                   (SELECT count(*) FROM conversations conversation
                    LEFT JOIN conversation_read_states read_state
                      ON read_state.conversation_id = conversation.id AND read_state.actor_id = $1
                    WHERE conversation.project_id = project.id AND conversation.archived_at IS NULL
                      AND conversation.last_message_sequence
                          > COALESCE(read_state.highest_seen_sequence, 0)
                      AND conversation_notification_level($1, conversation.id) <> 'nothing'
                      AND conversation_visible_to(conversation.id, $1)) AS unread_conversations,
                   '' AS url
            FROM projects project
            JOIN project_memberships membership
              ON membership.project_id = project.id AND membership.actor_id = $1
            WHERE project.id = ANY($2)
            UNION ALL
            -- DMs and groups, which live in no space (K4.17).
            SELECT direct_scope_id()::text, '', 'Messages', 'member', true, false, 0, 0,
                   (SELECT count(*) FROM conversations conversation
                    LEFT JOIN conversation_read_states read_state
                      ON read_state.conversation_id = conversation.id AND read_state.actor_id = $1
                    WHERE conversation.project_id IS NULL
                      AND conversation.kind IN ('dm', 'group') AND conversation.archived_at IS NULL
                      AND conversation.last_message_sequence
                          > COALESCE(read_state.highest_seen_sequence, 0)
                      AND conversation_notification_level($1, conversation.id) <> 'nothing'
                      AND conversation_visible_to(conversation.id, $1)),
                   ''
            WHERE direct_scope_id() = ANY($2)
            ORDER BY 6, 5, 3, 1
            "#,
        )
        .bind(principal.actor_id)
        .bind(&projects)
        .fetch_all(crate::db::scoped(&state.pool))
        .await?;
        for row in &mut rows {
            row.url = match Uuid::parse_str(&row.id) {
                Ok(space) if !row.messages_space => link_url(
                    state,
                    None,
                    &crate::addresses::Target::space(space, crate::addresses::Place::Home),
                ),
                _ => link_url(state, None, &crate::addresses::Target::Messages),
            };
        }
        Ok::<_, AppError>(ToolResult::ok(ProjectsValue { projects: rows }))
    }
    .await;
    result.unwrap_or_else(|error| ToolResult::from_error(error, "projects_list"))
}

// ---------------------------------------------------------------------------
// project_open

#[derive(Clone, Debug, Deserialize, Serialize, schemars::JsonSchema)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub(crate) struct ProjectOpenArguments {
    /// The project's ID, link or key (such as "AWD"). space_list shows them.
    pub project_id: String,
}

#[derive(Clone, Debug, Serialize, schemars::JsonSchema)]
#[serde(rename_all = "camelCase")]
pub(crate) struct ProjectOverview {
    pub project: ProjectHeader,
    /// The project's guide page: how this project works. Read it first.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub guide: Option<GuidePage>,
    /// The project's memory page, with its first lines: durable facts for
    /// anyone working here. Keep it current with memory_page_set.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub memory: Option<crate::memory::memory_pages::MemoryPointer>,
    /// Skills: instructions for a kind of work, each with when to use it.
    /// Load the ones that fit your work with skill_get.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub skills: Vec<super::memory_tools::SkillLine>,
    /// Other pages, titles only. Read one with page_get.
    pub pages: Vec<PageLine>,
    /// Recent decisions that still hold.
    pub decisions: Vec<DecisionLine>,
    pub tasks: TaskOverview,
    /// Threads still being worked out, across the project's channels.
    pub open_threads: Vec<ConversationSummary>,
    pub channels: Vec<ConversationSummary>,
    pub repositories: Vec<RepositoryLine>,
    /// Labels used here; label_list has colors and counts.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub labels: Vec<String>,
    /// The project's layout: what it's for, how to write for the people in
    /// it and the nouns it renames. Match its tone and words. Missing when
    /// nobody chose one.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub layout: Option<LayoutLine>,
    /// Modules that are off here (AWD-75); what they hold is left out, and
    /// their tools say they're off. module_list says why.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub modules_off: Vec<String>,
    /// The project's custom task fields, by name: task_create and
    /// task_update set them with fields, such as {"Risk": "High"}.
    /// field_list has their types and options.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub task_fields: Vec<String>,
    /// Collections whose records act like tasks, such as "Bugs": make one
    /// with task_create (collection: "Bugs") and list them with task_list
    /// (collection); their fields are the collection's own
    /// (collection_get).
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub task_collections: Vec<String>,
}

#[derive(Clone, Debug, Serialize, schemars::JsonSchema)]
#[serde(rename_all = "camelCase")]
pub(crate) struct LayoutLine {
    /// The preset's name, such as "Personal life" or "Software team".
    pub preset: String,
    /// How to write for people in this project.
    pub tone: String,
    /// Nouns this project calls something else, such as tasks called
    /// "to-dos". Use these words when you write to people here; tool names
    /// and arguments stay the same.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub words: Vec<WordLine>,
    /// True when the project follows the workspace's default layout.
    pub from_workspace: bool,
}

#[derive(Clone, Debug, Serialize, schemars::JsonSchema)]
#[serde(rename_all = "camelCase")]
pub(crate) struct WordLine {
    /// The app's own noun, such as "task".
    pub noun: String,
    pub one: String,
    pub many: String,
}

impl From<crate::layouts::ProjectTone> for LayoutLine {
    fn from(tone: crate::layouts::ProjectTone) -> Self {
        Self {
            preset: tone.preset,
            tone: tone.tone,
            words: tone
                .words
                .into_iter()
                .map(|(noun, word)| WordLine {
                    noun,
                    one: word.one,
                    many: word.many,
                })
                .collect(),
            from_workspace: tone.from_workspace,
        }
    }
}

#[derive(Clone, Debug, Serialize, schemars::JsonSchema)]
#[serde(rename_all = "camelCase")]
pub(crate) struct ProjectHeader {
    pub id: String,
    pub key: String,
    pub name: String,
    pub role: String,
    pub url: String,
}

#[derive(Clone, Debug, Serialize, schemars::JsonSchema)]
#[serde(rename_all = "camelCase")]
pub(crate) struct GuidePage {
    pub page_id: String,
    pub title: String,
    pub body: String,
    pub truncated: bool,
    pub version: i64,
    pub updated_at: String,
    pub stale: bool,
}

#[derive(Clone, Debug, Serialize, schemars::JsonSchema)]
#[serde(rename_all = "camelCase")]
pub(crate) struct PageLine {
    pub id: String,
    pub title: String,
    pub updated_at: String,
    pub stale: bool,
}

#[derive(Clone, Debug, Serialize, schemars::JsonSchema)]
#[serde(rename_all = "camelCase")]
pub(crate) struct DecisionLine {
    pub id: String,
    pub title: String,
    pub decided_by: String,
    pub decided_at: String,
}

#[derive(Clone, Debug, Serialize, schemars::JsonSchema)]
#[serde(rename_all = "camelCase")]
pub(crate) struct TaskOverview {
    /// Counts by status.
    pub by_status: Vec<StatusCount>,
    /// The first open tasks in board order: what's next.
    pub next: Vec<TaskLine>,
    /// Marked blocked, or waiting on a task that isn't finished.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub blocked: Vec<TaskLine>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub claimed: Vec<TaskLine>,
}

#[derive(Clone, Debug, Serialize, schemars::JsonSchema, FromRow)]
#[serde(rename_all = "camelCase")]
pub(crate) struct StatusCount {
    pub status: String,
    pub category: String,
    pub count: i64,
}

#[derive(Clone, Debug, Serialize, schemars::JsonSchema, FromRow)]
#[serde(rename_all = "camelCase")]
pub(crate) struct RepositoryLine {
    pub id: String,
    pub name: String,
    pub default_branch: String,
}

pub(crate) async fn project_open(
    state: &AppState,
    principal: &McpPrincipal,
    arguments: ProjectOpenArguments,
) -> ToolResult<ProjectOverview> {
    if !principal.can_read() {
        return ToolResult::denied("This connection can't read.");
    }
    let Some(project_id) = parse_id(&arguments.project_id) else {
        return ToolResult::invalid("projectId", "Pass a project ID or link.");
    };
    if project_id != principal.project_id {
        return ToolResult::not_found("That project");
    }
    let result = async {
        let Some(role) = project_role(state, principal, project_id).await? else {
            return Ok(ToolResult::not_found("That project"));
        };
        let (key, name, kind) = sqlx::query_as::<_, (String, String, String)>(
            "SELECT project_key, name, kind FROM projects WHERE id = $1",
        )
        .bind(project_id)
        .fetch_one(crate::db::scoped(&state.pool))
        .await?;
        let guide = memory::guide_page(&state.pool, project_id, principal.actor_id)
            .await?
            .map(|page| {
                let (body, truncated) = truncate_text(&page.body, GUIDE_CHARACTERS);
                GuidePage {
                    page_id: page.id.to_string(),
                    title: page.title,
                    body,
                    truncated,
                    version: page.version,
                    updated_at: page.updated_at,
                    stale: page.stale,
                }
            });
        let skills =
            super::memory_tools::skill_lines(memory::list_skills(&state.pool, project_id).await?);
        let pages = memory::list_pages(&state.pool, project_id, false)
            .await?
            .into_iter()
            .filter(|page| !page.is_guide && page.skill_description.is_none())
            .take(50)
            .map(|page| PageLine {
                id: page.id.to_string(),
                title: page.title,
                updated_at: page.updated_at,
                stale: page.stale,
            })
            .collect();
        let decisions = memory::list_decisions(&state.pool, project_id, principal.actor_id, false, 15, 0)
            .await?
            .into_iter()
            .map(|decision| DecisionLine {
                id: decision.id.to_string(),
                title: decision.title,
                decided_by: decision.decided_by,
                decided_at: decision.created_at,
            })
            .collect();
        let by_status = sqlx::query_as::<_, StatusCount>(
            r#"
            SELECT status.name AS status, status.semantic_category AS category, count(item.id) AS count
            FROM work_item_statuses status
            LEFT JOIN task_rows item
              ON item.project_id = status.project_id AND item.status_id = status.id
             AND item.archived_at IS NULL
            WHERE status.project_id = $1 AND status.enabled
            GROUP BY status.id, status.name, status.semantic_category, status.position
            ORDER BY status.position
            "#,
        )
        .bind(project_id)
        .fetch_all(crate::db::scoped(&state.pool))
        .await?;
        // Tasks only for those whose role (and limit) lets them see tasks.
        let sees_tasks = !crate::search::projects_showing_tasks(
            &state.pool,
            principal.actor_id,
            &[project_id],
        )
        .await?
        .is_empty();
        let (next, blocked, claimed) = if sees_tasks {
            (
                project_tasks(state, project_id, ProjectTaskFilter::Next).await?,
                project_tasks(state, project_id, ProjectTaskFilter::Blocked).await?,
                project_tasks(state, project_id, ProjectTaskFilter::Claimed).await?,
            )
        } else {
            (Vec::new(), Vec::new(), Vec::new())
        };
        let by_status = if sees_tasks { by_status } else { Vec::new() };
        let conversations = list_rows(
            state,
            principal.actor_id,
            &[project_id],
            ListFilter {
                kinds: Some(vec!["channel".to_owned(), "thread".to_owned()]),
                with_person: None,
                unread_only: false,
                status: None,
                query: String::new(),
                only_id: None,
                comments: Comments::Listed,
            },
            0,
            200,
        )
        .await?;
        let (mut channels, mut open_threads) = (Vec::new(), Vec::new());
        for row in conversations {
            let item = summary(state, principal.actor_id, row);
            if item.kind == "channel" {
                channels.push(item);
            } else if item
                .status
                .as_deref()
                .is_some_and(|status| !crate::conversations::is_settled_thread_status(status))
                && open_threads.len() < 15
            {
                open_threads.push(item);
            }
        }
        // Repositories only for those whose role (and limit) lets them see code.
        let sees_code = !crate::search::projects_allowing(
            &state.pool,
            principal.actor_id,
            &[project_id],
            crate::policy::Permission::CodeView,
        )
        .await?
        .is_empty();
        let repositories = if sees_code {
            sqlx::query_as::<_, RepositoryLine>(
                r#"
                SELECT id::text AS id, owner || '/' || name AS name, default_branch
                FROM repositories
                WHERE project_id = $1 AND archived_at IS NULL
                ORDER BY owner, name
                LIMIT 20
                "#,
            )
            .bind(project_id)
            .fetch_all(crate::db::scoped(&state.pool))
            .await?
        } else {
            Vec::new()
        };
        let labels = work_item_labels::project_names(&state.pool, project_id, PROJECT_LABELS).await?;
        let layout = {
            let mut connection = crate::db::scoped_tx(&state.pool).await?;
            layouts::project_tone(&mut connection, project_id)
                .await?
                .map(LayoutLine::from)
        };
        // AWD-75: leave out what belongs to modules that are off here.
        let modules = {
            let mut connection = crate::db::scoped_tx(&state.pool).await?;
            crate::modules::state::for_project(&mut connection, project_id, principal.actor_id)
                .await?
                .unwrap_or_default()
        };
        let on = |module: &str| modules.contains(module);
        let (guide, skills, pages, decisions) = if on("pages") {
            (guide, skills, pages, decisions)
        } else {
            Default::default()
        };
        let task_fields = crate::work_item_fields::definitions(&state.pool, project_id, false)
            .await?
            .into_iter()
            .map(|field| field.name)
            .collect::<Vec<_>>();
        let task_collections = sqlx::query_scalar::<_, String>(
            "SELECT name FROM collections \
             WHERE project_id = $1 AND acts_like_task AND builtin IS NULL AND archived_at IS NULL \
             ORDER BY position, id",
        )
        .bind(project_id)
        .fetch_all(crate::db::scoped(&state.pool))
        .await?;
        let (by_status, next, blocked, claimed, labels, task_fields) = if on("tasks") {
            (by_status, next, blocked, claimed, labels, task_fields)
        } else {
            Default::default()
        };
        let task_collections = if on("tasks") && on("collections") {
            task_collections
        } else {
            Vec::new()
        };
        let (channels, open_threads) = if on("channels") {
            (channels, open_threads)
        } else {
            Default::default()
        };
        let repositories = if on("code") { repositories } else { Vec::new() };
        let modules_off = modules.off().map(|module| module.id.clone()).collect();
        let memory = crate::memory::memory_pages::pointer_from_pool(
            &state.pool,
            crate::memory::memory_pages::MemoryFor::Space,
            project_id,
            principal.actor_id,
        )
        .await;
        Ok::<_, AppError>(ToolResult::ok(ProjectOverview {
            memory,
            project: ProjectHeader {
                id: project_id.to_string(),
                key,
                name: if kind == "direct" {
                    "Messages".to_owned()
                } else {
                    name
                },
                role: role.role,
                url: link_url(
                    state,
                    None,
                    &if kind == "direct" {
                        crate::addresses::Target::Messages
                    } else {
                        crate::addresses::Target::space(project_id, crate::addresses::Place::Home)
                    },
                ),
            },
            guide,
            skills,
            pages,
            decisions,
            tasks: TaskOverview {
                by_status,
                next,
                blocked,
                claimed,
            },
            open_threads,
            channels,
            repositories,
            labels,
            layout,
            modules_off,
            task_fields,
            task_collections,
        }))
    }
    .await;
    result.unwrap_or_else(|error| ToolResult::from_error(error, "project_open"))
}

enum ProjectTaskFilter {
    Next,
    Blocked,
    Claimed,
}

async fn project_tasks(
    state: &AppState,
    project_id: Uuid,
    filter: ProjectTaskFilter,
) -> Result<Vec<TaskLine>, AppError> {
    // A task waiting on an unfinished dependency isn't next, however high
    // it sits on the board; it shows with the blocked ones.
    let (condition, limit) = match filter {
        ProjectTaskFilter::Next => (
            format!(
                "status.semantic_category IN ('unstarted', 'started', 'review', 'verification') AND item.blocked_reason IS NULL AND NOT {HAS_OPEN_BLOCKER}"
            ),
            10,
        ),
        ProjectTaskFilter::Blocked => (
            format!("(item.blocked_reason IS NOT NULL OR {HAS_OPEN_BLOCKER})"),
            10,
        ),
        ProjectTaskFilter::Claimed => (
            "claim.actor_id IS NOT NULL \
             AND status.semantic_category NOT IN ('completed', 'canceled')"
                .to_owned(),
            10,
        ),
    };
    Ok(sqlx::query_as::<_, TaskLine>(&format!(
        r#"
        SELECT item.id::text AS id, project.project_key || '-' || item.number::text AS key,
               item.title, status.name AS status, item.priority, project.name AS project,
               item.updated_at::text AS updated_at, claimer.display_name AS claimed_by
        FROM task_rows item
        JOIN projects project ON project.id = item.project_id
        JOIN work_item_statuses status
          ON status.project_id = item.project_id AND status.id = item.status_id
        LEFT JOIN work_item_claims claim
          ON claim.work_item_id = item.id AND claim.expires_at > now()
        LEFT JOIN project_memberships claimer
          ON claimer.project_id = item.project_id AND claimer.actor_id = claim.actor_id
        WHERE item.project_id = $1 AND item.archived_at IS NULL
          AND status.semantic_category NOT IN ('completed', 'canceled')
          AND {condition}
        ORDER BY status.position, item.board_rank, item.id
        LIMIT {limit}
        "#
    ))
    .bind(project_id)
    .fetch_all(crate::db::scoped(&state.pool))
    .await?)
}
