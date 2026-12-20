//! The agent home's operations: reading a home, pinning agents, an agent
//! declaring its views, and its Activity. Every one works for any agent
//! account; none names one.

use chrono::{DateTime, Utc};
use rmcp::schemars::{self, JsonSchema};
use serde::{Deserialize, Serialize};
use uuid::Uuid;

use super::{AgentActivityEntry, AgentCard, AgentHomeView, OpenReply, WorkingTask};
use crate::{
    access,
    error::AppError,
    ops::{
        Idempotency, OpCall, OpError, OpKind, Operation, Perm, Registry, Target, Targeted,
        refs::IdRef,
    },
    requests::RequestView,
};

pub fn register_ops(registry: &mut Registry) {
    registry
        .add::<AgentHomeGet>()
        .add::<AgentHomeList>()
        .add::<AgentHomePinList>()
        .add::<AgentHomePinSet>()
        .add::<AgentHomeViewsSet>()
        .add::<AgentActivityList>();
}

const AGENT: &str = "That agent";

/// The agent named, else the caller (an agent reading its own home).
fn agent_of(call: &OpCall<'_>, agent: Option<IdRef>) -> Uuid {
    agent.map_or_else(|| call.account_id(), IdRef::id)
}

/// The agent, when it is an agent or app account in the call's workspace.
async fn agent_card(call: &mut OpCall<'_>, agent: Uuid) -> Result<AgentCard, OpError> {
    let workspace = call.ctx.workspace_id;
    let tx = call.tx().await?;
    super::agent_in(tx, workspace, agent)
        .await?
        .ok_or(OpError::not_found(AGENT))
}

/// May the caller change what `agent` declares: it is the agent itself, or
/// they manage it.
async fn may_declare(call: &mut OpCall<'_>, agent: Uuid) -> Result<bool, OpError> {
    if agent == call.account_id() {
        return Ok(true);
    }
    let caller = call.ctx.caller.clone();
    let tx = call.tx().await?;
    Ok(access::may_manage_account(tx, &caller, agent)
        .await?
        .is_ok())
}

// --- agent_home_get ----------------------------------------------------------

pub struct AgentHomeGet;

#[derive(Debug, Default, Deserialize, Serialize, JsonSchema)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct AgentHomeGetInput {
    /// The agent: its id or link. Left out: your own home, when you are an
    /// agent.
    #[serde(default, alias = "agentId", skip_serializing_if = "Option::is_none")]
    pub agent: Option<IdRef>,
}

impl Targeted for AgentHomeGetInput {
    fn target(&self) -> Target {
        Target::Workspace(None)
    }
}

/// An agent's home, as the caller sees it.
#[derive(Debug, Serialize, JsonSchema)]
#[serde(rename_all = "camelCase")]
pub struct AgentHomeOutput {
    pub agent: AgentCard,
    /// The DM between you and the agent, once one exists: its main chat.
    /// Side chats are named threads in it (thread_start with this id).
    #[schemars(with = "Option<String>")]
    pub chat_id: Option<Uuid>,
    /// Whether you keep it pinned in Messages.
    pub pinned: bool,
    /// The views the agent declares for its home, in order.
    pub views: Vec<AgentHomeView>,
    /// Pass it as expectedVersion to agent_home_views_set.
    pub views_version: i64,
    /// Whether you may change its views (you are the agent, or manage it).
    pub may_declare_views: bool,
}

impl Operation for AgentHomeGet {
    const NAME: &'static str = "agent_home_get";
    const KIND: OpKind = OpKind::Describe;
    const MODULE: &'static str = "agent_home";
    const PERMISSION: Option<Perm> = None;
    const IDEMPOTENCY: Idempotency = Idempotency::None;
    const TITLE: &'static str = "Read an agent's home";
    const DESCRIPTION: &'static str = "Read an agent's home in Messages: its main chat (the DM \
        between you), whether you pinned it, and the views it declares. Side chats are named \
        threads in that DM: start one with thread_start. Left out, agent is you. \
        agent_activity_list reads what it has been doing.";

    type Input = AgentHomeGetInput;
    type Output = AgentHomeOutput;

    async fn run(
        call: &mut OpCall<'_>,
        input: AgentHomeGetInput,
    ) -> Result<AgentHomeOutput, OpError> {
        let agent_id = agent_of(call, input.agent);
        let agent = agent_card(call, agent_id).await?;
        let may_declare_views = may_declare(call, agent_id).await?;
        let (workspace, viewer) = (call.ctx.workspace_id, call.account_id());
        let tx = call.tx().await?;
        let chat_id = if agent_id == viewer {
            None
        } else {
            crate::direct::find_dm_in(tx, viewer, agent_id, Some(workspace)).await?
        };
        let pinned = super::is_pinned(tx, workspace, viewer, agent_id).await?;
        let (views, views_version) = super::views(tx, workspace, agent_id).await?;
        Ok(AgentHomeOutput {
            agent,
            chat_id,
            pinned,
            views,
            views_version,
            may_declare_views,
        })
    }
}

// --- agent_home_list ---------------------------------------------------------

/// Which agents have a home in this workspace.
pub struct AgentHomeList;

#[derive(Debug, Default, Deserialize, Serialize, JsonSchema)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct AgentHomeListInput {}

impl Targeted for AgentHomeListInput {
    fn target(&self) -> Target {
        Target::Workspace(None)
    }
}

#[derive(Debug, Serialize, JsonSchema)]
#[serde(rename_all = "camelCase")]
pub struct AgentHomeListOutput {
    /// The agents and apps that are members here, by name.
    pub agents: Vec<super::AgentCard>,
}

impl Operation for AgentHomeList {
    const NAME: &'static str = "agent_home_list";
    const KIND: OpKind = OpKind::Query;
    const MODULE: &'static str = "agent_home";
    // The same as the member directory it lists from.
    const PERMISSION: Option<Perm> = Some(Perm::DirectoryView);
    const IDEMPOTENCY: Idempotency = Idempotency::None;
    const TITLE: &'static str = "List agents with a home";
    const DESCRIPTION: &'static str = "The agents that have a home in Messages in this \
        workspace: every agent or app that is a member here, by name. Open one with \
        agent_home_get.";

    type Input = AgentHomeListInput;
    type Output = AgentHomeListOutput;

    async fn run(
        call: &mut OpCall<'_>,
        _input: AgentHomeListInput,
    ) -> Result<AgentHomeListOutput, OpError> {
        let workspace = call.ctx.workspace_id;
        let tx = call.tx().await?;
        Ok(AgentHomeListOutput {
            agents: super::agents_in(tx, workspace).await?,
        })
    }
}

// --- agent_home_pin_list -----------------------------------------------------

pub struct AgentHomePinList;

#[derive(Debug, Default, Deserialize, Serialize, JsonSchema)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct AgentHomePinListInput {}

impl Targeted for AgentHomePinListInput {
    fn target(&self) -> Target {
        Target::Workspace(None)
    }
}

/// One pinned agent.
#[derive(Debug, Serialize, JsonSchema)]
#[serde(rename_all = "camelCase")]
pub struct PinnedAgent {
    #[schemars(with = "String")]
    pub agent_id: Uuid,
    pub name: String,
    /// Its main chat with you, once one exists.
    #[schemars(with = "Option<String>")]
    pub chat_id: Option<Uuid>,
}

#[derive(Debug, Serialize, JsonSchema)]
#[serde(rename_all = "camelCase")]
pub struct AgentHomePinListOutput {
    /// In your order.
    pub agents: Vec<PinnedAgent>,
}

impl Operation for AgentHomePinList {
    const NAME: &'static str = "agent_home_pin_list";
    const KIND: OpKind = OpKind::Query;
    const MODULE: &'static str = "agent_home";
    const PERMISSION: Option<Perm> = None;
    const IDEMPOTENCY: Idempotency = Idempotency::None;
    const TITLE: &'static str = "List pinned agents";
    const DESCRIPTION: &'static str = "The agents you keep pinned in Messages in this workspace, \
        in your order, each with its main chat with you. Pin or unpin with agent_home_pin_set.";

    type Input = AgentHomePinListInput;
    type Output = AgentHomePinListOutput;

    async fn run(
        call: &mut OpCall<'_>,
        _input: AgentHomePinListInput,
    ) -> Result<AgentHomePinListOutput, OpError> {
        let (workspace, viewer) = (call.ctx.workspace_id, call.account_id());
        let tx = call.tx().await?;
        let mut agents = Vec::new();
        for pin in super::pins(tx, workspace, viewer).await? {
            let chat_id =
                crate::direct::find_dm_in(tx, viewer, pin.agent_id, Some(workspace)).await?;
            agents.push(PinnedAgent {
                agent_id: pin.agent_id,
                name: pin.name,
                chat_id,
            });
        }
        Ok(AgentHomePinListOutput { agents })
    }
}

// --- agent_home_pin_set ------------------------------------------------------

pub struct AgentHomePinSet;

#[derive(Debug, Deserialize, Serialize, JsonSchema)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct AgentHomePinSetInput {
    /// The agent: its id or link.
    #[serde(alias = "agentId")]
    pub agent: IdRef,
    /// true pins it, false unpins it.
    pub pinned: bool,
    /// Where it goes among your pins, from 0. Left out: after the others
    /// (or where it already is).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub position: Option<u16>,
}

impl Targeted for AgentHomePinSetInput {
    fn target(&self) -> Target {
        Target::Workspace(None)
    }
}

impl Operation for AgentHomePinSet {
    const NAME: &'static str = "agent_home_pin_set";
    const KIND: OpKind = OpKind::Change;
    const MODULE: &'static str = "agent_home";
    const PERMISSION: Option<Perm> = None;
    const IDEMPOTENCY: Idempotency = Idempotency::Dispatcher;
    const EMITS: &'static [&'static str] = &["agent_home.pins_changed"];
    const TITLE: &'static str = "Pin an agent";
    const DESCRIPTION: &'static str = "Pin an agent in your Messages, or unpin it. A pinned agent \
        opens as its home: its chat, side chats, Activity and the views it declares. Pins are \
        yours alone; at most 50 in a workspace.";

    type Input = AgentHomePinSetInput;
    type Output = AgentHomePinListOutput;

    async fn run(
        call: &mut OpCall<'_>,
        input: AgentHomePinSetInput,
    ) -> Result<AgentHomePinListOutput, OpError> {
        let agent = input.agent.id();
        if agent == call.account_id() {
            return Err(OpError::invalid(
                "agent",
                "Pin another agent; your own home is always yours.",
            ));
        }
        // Unpinning needs no home: a pin of an agent that has gone can
        // always be taken off.
        if input.pinned {
            agent_card(call, agent).await?;
        }
        let (workspace, viewer) = (call.ctx.workspace_id, call.account_id());
        let tx = call.tx().await?;
        super::set_pin(
            tx,
            workspace,
            viewer,
            agent,
            input.pinned,
            input.position.map(i32::from),
        )
        .await
        .map_err(|error| match error {
            AppError::Validation("pins") => {
                OpError::invalid("agent", "You have 50 pinned agents here. Unpin one first.")
            }
            other => other.into(),
        })?;
        call.audit_target(
            "account",
            agent,
            serde_json::json!({ "pinned": input.pinned }),
        );
        AgentHomePinList::run(call, AgentHomePinListInput {}).await
    }
}

// --- agent_home_views_set ----------------------------------------------------

pub struct AgentHomeViewsSet;

#[derive(Debug, Deserialize, Serialize, JsonSchema)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct AgentHomeViewsSetInput {
    /// The agent: its id or link. Left out: you, declaring your own views.
    #[serde(default, alias = "agentId", skip_serializing_if = "Option::is_none")]
    pub agent: Option<IdRef>,
    /// Every view, in order; this replaces the list. Empty removes them all.
    pub views: Vec<AgentHomeView>,
    /// The viewsVersion you read from agent_home_get (0 before any were
    /// set). Left out: replace whatever is there.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub expected_version: Option<i64>,
}

impl Targeted for AgentHomeViewsSetInput {
    fn target(&self) -> Target {
        Target::Workspace(None)
    }
}

#[derive(Debug, Serialize, JsonSchema)]
#[serde(rename_all = "camelCase")]
pub struct AgentHomeViewsOutput {
    pub views: Vec<AgentHomeView>,
    pub views_version: i64,
}

impl Operation for AgentHomeViewsSet {
    const NAME: &'static str = "agent_home_views_set";
    const KIND: OpKind = OpKind::Change;
    const MODULE: &'static str = "agent_home";
    const PERMISSION: Option<Perm> = None;
    const IDEMPOTENCY: Idempotency = Idempotency::Dispatcher;
    const EMITS: &'static [&'static str] = &["agent_home.views_changed"];
    const TITLE: &'static str = "Declare an agent's home views";
    const DESCRIPTION: &'static str = "Set the views shown in an agent's home in Messages, \
        replacing the list: each a label and either an href (the app's own address for a page, \
        view, dashboard or sheet) or a connected module's panel. An agent sets its own; whoever \
        manages it may too. Each reader sees only what their own access shows.";

    type Input = AgentHomeViewsSetInput;
    type Output = AgentHomeViewsOutput;

    async fn run(
        call: &mut OpCall<'_>,
        input: AgentHomeViewsSetInput,
    ) -> Result<AgentHomeViewsOutput, OpError> {
        let agent = agent_of(call, input.agent);
        agent_card(call, agent).await?;
        if !may_declare(call, agent).await? {
            return Err(OpError::invalid(
                "agent",
                "Only the agent itself, or someone who manages it, sets its views.",
            ));
        }
        super::validate_views(&input.views)
            .map_err(|(field, message)| OpError::invalid(field, message))?;
        let (workspace, writer) = (call.ctx.workspace_id, call.account_id());
        let tx = call.tx().await?;
        let views_version = super::set_views(
            tx,
            workspace,
            agent,
            writer,
            &input.views,
            input.expected_version,
        )
        .await?;
        call.audit_target(
            "account",
            agent,
            serde_json::json!({ "views": input.views.len() }),
        );
        Ok(AgentHomeViewsOutput {
            views: input.views,
            views_version,
        })
    }
}

// --- agent_activity_list -----------------------------------------------------

pub struct AgentActivityList;

#[derive(Debug, Default, Deserialize, Serialize, JsonSchema)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct AgentActivityListInput {
    /// The agent: its id or link. Left out: you.
    #[serde(default, alias = "agentId", skip_serializing_if = "Option::is_none")]
    pub agent: Option<IdRef>,
    /// Only entries older than this position (nextBefore of the last
    /// page). A first page also says what is open now.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub before: Option<i64>,
    /// How many entries, newest first (default 40, at most 200).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub limit: Option<u16>,
}

impl Targeted for AgentActivityListInput {
    fn target(&self) -> Target {
        Target::Workspace(None)
    }
}

/// A request the agent raised that is still open.
#[derive(Debug, Serialize, JsonSchema)]
#[serde(rename_all = "camelCase")]
pub struct WaitingRequest {
    pub request: RequestView,
    /// Whether you may answer it (request_respond).
    pub may_answer: bool,
}

/// A run of the agent's.
#[derive(Debug, Serialize, JsonSchema)]
#[serde(rename_all = "camelCase")]
pub struct AgentRunView {
    #[schemars(with = "String")]
    pub id: Uuid,
    pub title: String,
    pub state: String,
    /// What it says it is doing.
    pub status_line: Option<String>,
    #[schemars(with = "Option<String>")]
    pub space_id: Option<Uuid>,
    #[schemars(with = "Option<String>")]
    pub conversation_id: Option<Uuid>,
    #[schemars(with = "Option<String>")]
    pub task_id: Option<Uuid>,
    /// It is waiting on this request.
    #[schemars(with = "Option<String>")]
    pub waiting_on_request_id: Option<Uuid>,
    pub created_at: DateTime<Utc>,
    pub finished_at: Option<DateTime<Utc>>,
}

#[derive(Debug, Serialize, JsonSchema)]
#[serde(rename_all = "camelCase")]
pub struct AgentActivityOutput {
    pub agent: AgentCard,
    /// Open requests it raised, ones you may answer first. First page only.
    pub waiting: Vec<WaitingRequest>,
    /// Its unfinished runs, then its latest finished ones. First page only.
    pub runs: Vec<AgentRunView>,
    /// Replies it was asked for and hasn't finished. First page only.
    pub replies: Vec<OpenReply>,
    /// Tasks it holds that are under way. First page only.
    pub tasks: Vec<WorkingTask>,
    /// What it did, newest first.
    pub entries: Vec<AgentActivityEntry>,
    /// Pass as before for older entries; missing at the end.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub next_before: Option<i64>,
}

impl Operation for AgentActivityList {
    const NAME: &'static str = "agent_activity_list";
    const KIND: OpKind = OpKind::Query;
    const MODULE: &'static str = "agent_home";
    const PERMISSION: Option<Perm> = None;
    const IDEMPOTENCY: Idempotency = Idempotency::None;
    const TITLE: &'static str = "List an agent's activity";
    const DESCRIPTION: &'static str = "What an agent is doing and has done, as you may see it: \
        open requests it raised (answerable ones first), its runs, replies it owes, tasks under \
        way, then what it did, newest first, from the workspace's log. Ids and titles only: \
        open a thing for more. Left out, agent is you.";

    type Input = AgentActivityListInput;
    type Output = AgentActivityOutput;

    async fn run(
        call: &mut OpCall<'_>,
        input: AgentActivityListInput,
    ) -> Result<AgentActivityOutput, OpError> {
        let agent_id = agent_of(call, input.agent);
        let agent = agent_card(call, agent_id).await?;
        let caller = call.ctx.caller.clone();
        let (workspace, viewer) = (call.ctx.workspace_id, call.account_id());
        let limit = i64::from(input.limit.unwrap_or(40));
        let first = input.before.is_none();
        let tx = call.tx().await?;
        // A shared agent answering someone shows only what they could see too.
        let reach = super::Reach::bounded(tx, &caller).await?;
        let (mut waiting, runs, replies, tasks) = if first {
            let waiting = crate::requests::open_raised_by(tx, workspace, agent_id, &caller, &reach)
                .await?
                .into_iter()
                .map(|(row, may_answer)| WaitingRequest {
                    request: RequestView::from(&row),
                    may_answer,
                })
                .collect::<Vec<_>>();
            let runs =
                crate::runs::reads::for_agent_home(tx, workspace, agent_id, viewer, &reach, 10)
                    .await?
                    .into_iter()
                    .map(|run| AgentRunView {
                        id: run.id,
                        title: run.title,
                        state: run.state,
                        status_line: run.status_line,
                        space_id: run.space_id,
                        conversation_id: run.conversation_id,
                        task_id: run.work_item_id,
                        waiting_on_request_id: run.waiting_on_request_id,
                        created_at: run.created_at,
                        finished_at: run.finished_at,
                    })
                    .collect();
            let replies = super::open_replies(tx, workspace, agent_id, viewer, &reach).await?;
            let tasks = super::working_tasks(tx, workspace, agent_id, viewer, &reach).await?;
            (waiting, runs, replies, tasks)
        } else {
            (Vec::new(), Vec::new(), Vec::new(), Vec::new())
        };
        // What you can answer comes first; the newest first within each.
        waiting.sort_by_key(|request| !request.may_answer);
        let mut read = super::ActivityRead {
            source: "events",
            workspace,
            agent: agent_id,
            viewer,
            reach: &reach,
            floor: None,
        };
        let (mut entries, mut next_before) =
            super::activity(tx, &read, input.before, limit).await?;
        // Older facts may be in the cold log's files (K3.25), this
        // workspace's and the direct scope's, as the live read reads both.
        // The two scopes archive on their own, so a file can hold facts
        // newer than live ones. Files aren't indexed by who acted, so a page
        // that a file reaches into is read again with the newest such file
        // and every file overlapping its range, shows nothing older than
        // that file's start and points the next page there while anything
        // older remains.
        let limit = limit.clamp(1, 200);
        let full = entries.len() as i64 >= limit;
        // How far down the live read is known: to where its next page
        // starts (its last entry when the page filled first, where the scan
        // stopped when it ran out, even past a full page), to its last entry
        // when it ended exactly full, and all the way when it reached the end.
        let known_to = next_before.or_else(|| {
            full.then(|| entries.last().map(|entry| entry.position))
                .flatten()
        });
        let mut archives = Vec::new();
        for scope in [workspace, crate::spaces::DIRECT] {
            archives.extend(
                crate::events::archive::reaching_back(tx, scope, None, input.before, None).await?,
            );
        }
        archives.sort_by_key(|file| std::cmp::Reverse(file.last_position));
        let reaches_in = |file: &crate::events::archive::Archive| {
            known_to.is_none_or(|known| file.last_position > known)
        };
        if let Some(floor) = archives
            .iter()
            .find(|file| reaches_in(file))
            .map(|file| file.first_position)
        {
            let live_next = next_before;
            let live_below = entries.iter().any(|entry| entry.position < floor);
            let (load, older): (Vec<_>, Vec<_>) = archives
                .into_iter()
                .partition(|file| file.last_position >= floor);
            // Fetching is a network call: no transaction is held across it.
            call.release_tx().await?;
            let actor = agent_id.to_string();
            let mut rows = Vec::new();
            for file in &load {
                rows.extend(
                    crate::events::archive::fetch(call.state, file)
                        .await?
                        .into_iter()
                        .filter(|row| {
                            row.get("actor_account_id").and_then(|v| v.as_str()) == Some(&actor)
                        }),
                );
            }
            let tx = call.tx().await?;
            crate::events::archive::load(tx, rows).await?;
            read.source = crate::events::archive::WITH_ARCHIVED;
            read.floor = Some(floor);
            (entries, next_before) = super::activity(tx, &read, input.before, limit).await?;
            if next_before.is_none() {
                // The read reached the floor. Older facts remain if a file
                // or the live log holds any below it; the live log does
                // when its own read was cut short or showed some.
                let more = !older.is_empty()
                    || load.iter().any(|file| file.first_position < floor)
                    || live_next.is_some()
                    || live_below;
                if more {
                    next_before = Some(floor);
                }
            }
        } else if next_before.is_none() && full {
            // The live log ended exactly at a full page: read on only if a
            // file holds older facts.
            let edge = entries.last().map(|entry| entry.position);
            if archives
                .iter()
                .any(|file| edge.is_some_and(|edge| file.first_position < edge))
            {
                next_before = edge;
            }
        }
        Ok(AgentActivityOutput {
            agent,
            waiting,
            runs,
            replies,
            tasks,
            entries,
            next_before,
        })
    }
}
