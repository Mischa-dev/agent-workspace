//! "Why did this agent wake?" (AWD-394), and agents that keep waking each
//! other.
//!
//! `events::chain` keeps which wake each account was acting on. Here that is
//! read for a person: from a message or an agent back to whoever started it,
//! each step with who woke whom, why and where. A step in a place the reader
//! can't see says only that there is one.
//!
//! When two accounts have each been woken three times or more in one chain
//! (`kernel::wakes::going_in_circles`), the conversation shows it. That
//! changes nothing for them: it is for a person to look and, if they want,
//! stop it. In a stopped chain nothing an account writes or hands over wakes
//! anyone, and what was open is stopped as Stop does. It stays stopped until someone who took
//! no turn in it lets it go on. What a person writes starts a chain of its
//! own, so they never have to lift a stop to ask for something else.

use std::collections::HashMap;

use chrono::{DateTime, Utc};
use rmcp::schemars::{self, JsonSchema};
use serde::{Deserialize, Serialize};
use serde_json::json;
use sqlx::{FromRow, PgConnection, Postgres, Transaction};
use uuid::Uuid;

use agent_workspace_kernel::wakes::{self, Because};

use super::{
    NewMessage, decide_and_ask, notify, retry_request_in, room, shape_of, stop_request_in,
    working::{WorkedTask, Worker},
};
use crate::{
    access::Bounds,
    addresses::Target as Address,
    conversations::{lock_seen_conversation_for, seen_conversation},
    error::AppError,
    events::chain::{self, Chain, Wake},
    ops::{
        ConflictReason, Idempotency, OpCall, OpError, OpKind, Operation, Perm, Target, Targeted,
        refs::IdRef,
    },
    policy::Action,
};

/// How much of a message a step shows.
const EXCERPT: i32 = 160;
/// The most steps one chain shows, the latest kept.
const MOST_STEPS: usize = 200;
/// The most of an agent's wakes listed at once.
const MOST_WAKES: u8 = 50;
/// How long after its last wake a chain is still taken to be going.
const STILL_GOING_MINUTES: i64 = 30;
/// The most open requests one stop ends; `chain_stops` holds no more.
const MOST_STOPPED: i64 = 1_000;

// ---------------------------------------------------------------------------
// What a reader is shown

/// One wake.
#[derive(Clone, Debug, Serialize, JsonSchema)]
#[serde(rename_all = "camelCase")]
pub(crate) struct WakeStep {
    /// The event that woke it, as event_list and a delivery name it.
    #[schemars(with = "String")]
    pub event_id: Uuid,
    /// The chain it is part of, for wake_chain_get.
    #[schemars(with = "String")]
    pub chain_id: Uuid,
    /// The step whoever woke it was acting on. None at the start.
    #[schemars(with = "Option<String>")]
    #[serde(skip_serializing_if = "Option::is_none")]
    pub because_of: Option<Uuid>,
    pub at: DateTime<Utc>,
    /// It happened where you can't look. Nothing else is said about it.
    pub hidden: bool,
    /// Who woke.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub account: Option<Worker>,
    /// Who did what woke it.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub by: Option<Worker>,
    /// What woke it, in words: "Mischa named it."
    #[serde(skip_serializing_if = "Option::is_none")]
    pub reason: Option<String>,
    /// The step before it was worked out from where and when it wrote,
    /// because it didn't say what it was acting on.
    pub guessed: bool,
    /// It did something about it: wrote, or changed something.
    pub acted: bool,
    /// It was asked to answer and hasn't yet.
    pub waiting: bool,
    #[schemars(with = "Option<String>")]
    #[serde(skip_serializing_if = "Option::is_none")]
    pub conversation_id: Option<Uuid>,
    /// The channel's, thread's or group's name; none for a DM.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub conversation_name: Option<String>,
    /// dm, group, channel, thread or comments.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub conversation_kind: Option<String>,
    #[schemars(with = "Option<String>")]
    #[serde(skip_serializing_if = "Option::is_none")]
    pub message_id: Option<Uuid>,
    /// How the message starts.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub excerpt: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub task: Option<WorkedTask>,
    /// Where it opens in the web app.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub href: Option<String>,
}

/// How often one account was woken in a chain and did something about it.
#[derive(Clone, Debug, Serialize, JsonSchema)]
#[serde(rename_all = "camelCase")]
pub(crate) struct Turns {
    pub account: Worker,
    pub turns: u32,
}

/// Someone stopped a chain.
#[derive(Clone, Debug, Serialize, JsonSchema)]
#[serde(rename_all = "camelCase")]
pub(crate) struct Stopped {
    pub by: Worker,
    pub at: DateTime<Utc>,
}

/// Accounts that woke one another, seen from a conversation.
#[derive(Clone, Debug, Serialize, JsonSchema)]
#[serde(rename_all = "camelCase")]
pub(crate) struct ChainSummary {
    #[schemars(with = "String")]
    pub chain_id: Uuid,
    /// Who set it going, where you can see that.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub started_by: Option<Worker>,
    pub started_at: DateTime<Utc>,
    pub last_at: DateTime<Utc>,
    /// The accounts that took turns in it, in the order they came in.
    pub turns: Vec<Turns>,
    /// Two or more of them keep waking each other.
    pub going_in_circles: bool,
    /// Set while it is stopped: nothing in it wakes anyone.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub stopped: Option<Stopped>,
    /// Where you may stop it or let it go on: pass it as conversationId or
    /// taskId. None when you may do neither.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub steer_in: Option<SteerIn>,
}

/// The place a stop is pressed in.
#[derive(Clone, Copy, Debug, Serialize, JsonSchema)]
#[serde(rename_all = "camelCase")]
pub(crate) struct SteerIn {
    #[schemars(with = "Option<String>")]
    #[serde(skip_serializing_if = "Option::is_none")]
    pub conversation_id: Option<Uuid>,
    #[schemars(with = "Option<String>")]
    #[serde(skip_serializing_if = "Option::is_none")]
    pub task_id: Option<Uuid>,
}

/// Where a wake happened, for a reader who may see it.
#[derive(FromRow)]
struct PlaceRow {
    wake_id: Uuid,
    conversation_id: Option<Uuid>,
    conversation_kind: Option<String>,
    conversation_name: Option<String>,
    parent_id: Option<Uuid>,
    space_id: Option<Uuid>,
    author_id: Option<Uuid>,
    excerpt: Option<String>,
    asked_because: Option<String>,
    waiting: bool,
    task_id: Option<Uuid>,
    task_key: Option<String>,
    task_title: Option<String>,
}

/// Where each of `wakes` happened; one the reader can't see isn't in the
/// answer.
async fn places(
    connection: &mut PgConnection,
    viewer: Uuid,
    workspace: Uuid,
    wakes: &[&Wake],
) -> Result<HashMap<Uuid, PlaceRow>, AppError> {
    if wakes.is_empty() {
        return Ok(HashMap::new());
    }
    let reach = Bounds::current(viewer, None);
    let bound = super::asker::read_bound(connection, viewer).await?;
    let column =
        |of: fn(&Wake) -> Option<Uuid>| wakes.iter().map(|wake| of(wake)).collect::<Vec<_>>();
    Ok(sqlx::query_as::<_, PlaceRow>(
        r#"
        SELECT wake.id AS wake_id,
               place.id AS conversation_id, place.kind AS conversation_kind,
               CASE WHEN place.kind IN ('channel', 'thread', 'group')
                    THEN NULLIF(btrim(place.name), '') END AS conversation_name,
               place.parent_channel_id AS parent_id,
               space.id AS space_id,
               message.author_actor_id AS author_id,
               CASE WHEN message.removed_at IS NULL
                    THEN NULLIF(btrim(left(message.plain_text, $7)), '') END AS excerpt,
               request.asked_because,
               COALESCE(request.status IN ('pending', 'claimed'), false) AS waiting,
               task.id AS task_id,
               space.project_key || '-' || task.number::text AS task_key,
               task.title AS task_title
        FROM unnest($1::uuid[], $2::uuid[], $3::uuid[], $4::uuid[], $5::uuid[], $6::uuid[])
             AS wake(id, message_id, about_id, task_id, request_id, space_id)
        LEFT JOIN reply_requests request ON request.id = wake.request_id
        LEFT JOIN messages message ON message.id = COALESCE(wake.message_id, request.message_id)
        LEFT JOIN conversations place
          ON place.id = COALESCE(message.conversation_id, wake.about_id)
        LEFT JOIN conversations parent ON parent.id = place.parent_channel_id
        LEFT JOIN task_rows task
          ON task.id = COALESCE(
                 wake.task_id,
                 CASE WHEN place.subject_kind = 'task' THEN place.subject_id
                      WHEN parent.subject_kind = 'task' THEN parent.subject_id END)
        LEFT JOIN projects space
          ON space.id = COALESCE(place.project_id, task.project_id, wake.space_id)
        -- From a DM, which is in no workspace, whatever the reader is in.
        WHERE (space.id IS NULL OR $9 = direct_scope_id() OR space.organization_id = $9)
          AND credential_reaches(COALESCE(space.id, direct_scope_id()), place.id,
                                 $10::uuid[], $11::uuid[])
          AND CASE
              WHEN place.id IS NOT NULL THEN
                  conversation_visible_to(place.id, $8)
                  -- An agent held to its requester sees what they could.
                  AND ($12::uuid IS NULL OR conversation_visible_to(place.id, $12))
              WHEN task.id IS NOT NULL THEN
                  subject_visible_to('task', task.id, $8)
                  AND ($12::uuid IS NULL OR subject_visible_to('task', task.id, $12))
              -- A follow-up that came due, or a check it watches: it names
              -- nothing, and is said to whoever reads that space.
              ELSE space.id IS NOT NULL AND space_readable_by(space.id, $8)
                   AND ($12::uuid IS NULL OR space_readable_by(space.id, $12))
          END
        "#,
    )
    .bind(wakes.iter().map(|wake| wake.id).collect::<Vec<_>>())
    .bind(column(|wake| wake.message))
    .bind(column(|wake| wake.about))
    .bind(column(|wake| wake.task))
    .bind(column(|wake| wake.request))
    .bind(column(|wake| wake.space))
    .bind(EXCERPT)
    .bind(viewer)
    .bind(workspace)
    .bind(&reach.spaces)
    .bind(&reach.direct)
    .bind(bound)
    .fetch_all(connection)
    .await?
    .into_iter()
    .map(|row| (row.wake_id, row))
    .collect())
}

/// The accounts named in what is shown, as they are called in the
/// workspace.
async fn named(
    connection: &mut PgConnection,
    workspace: Uuid,
    accounts: Vec<Uuid>,
) -> Result<HashMap<Uuid, Worker>, AppError> {
    Ok(sqlx::query_as::<_, Worker>(
        "SELECT actor.id, named.display_name AS name, named.handle, actor.kind \
         FROM actors actor \
         CROSS JOIN LATERAL account_profile(actor.id, $2) named \
         WHERE actor.id = ANY($1)",
    )
    .bind(accounts)
    .bind(workspace)
    .fetch_all(connection)
    .await?
    .into_iter()
    .map(|worker| (worker.id, worker))
    .collect())
}

/// What woke an account, in words.
fn reason(wake: &Wake, asked_because: Option<&str>, by: Option<&str>) -> String {
    let by = by.unwrap_or("Someone");
    match wake.ty.as_str() {
        "reply.requested" | "reply.followup" => match asked_because.and_then(Because::parse) {
            Some(Because::Direct) => format!("{by} wrote to it directly."),
            Some(Because::Named) | None => format!("{by} named it."),
            Some(Because::Group) => format!("{by} wrote to the group."),
            Some(Because::FollowUp) => format!("{by} carried on where it was working."),
            Some(Because::JoinsIn) => format!("{by} wrote to everyone here."),
            Some(Because::Note) => format!("{by} left it a working note."),
            Some(Because::Ready) => "A task was ready and nobody had it.".to_owned(),
            Some(Because::Check) => {
                format!("{by} finished something that could do with a second look.")
            }
            Some(Because::Notice) => format!("{by} changed a task it has a part in."),
        },
        "message.mentioned" | "comment.mentioned" => format!("{by} named it."),
        "task.assigned" => format!("{by} gave it a task."),
        "task.delegated" => format!("{by} handed it a task to do."),
        "task.snooze_ended" => "A task it put off came back.".to_owned(),
        "run.start" => format!("{by} started a run of it."),
        "schedule.due" => "A follow-up it set came due.".to_owned(),
        "pull_request.checks_changed" | "workflow_run.completed" => {
            "A check it watches finished.".to_owned()
        }
        // Nobody was addressed: it follows where this happened.
        _ => format!("{by} did something in a place it follows."),
    }
}

fn step(wake: &Wake, place: Option<&PlaceRow>, people: &HashMap<Uuid, Worker>) -> WakeStep {
    let mut step = WakeStep {
        event_id: wake.id,
        chain_id: wake.chain,
        because_of: wake.cause,
        at: wake.at,
        hidden: place.is_none(),
        account: None,
        by: None,
        reason: None,
        guessed: false,
        acted: wake.acted,
        waiting: false,
        conversation_id: None,
        conversation_name: None,
        conversation_kind: None,
        message_id: None,
        excerpt: None,
        task: None,
        href: None,
    };
    let Some(place) = place else {
        return step;
    };
    // Who wrote the message, where there is one: a wake held back goes out
    // in the call of whoever finished what it waited behind.
    let by = place.author_id.or(wake.by);
    step.account = people.get(&wake.account).cloned();
    step.by = by.and_then(|by| people.get(&by)).cloned();
    step.reason = Some(reason(
        wake,
        place.asked_because.as_deref(),
        step.by.as_ref().map(|by| by.name.as_str()),
    ));
    step.guessed = wake.guessed;
    step.waiting = place.waiting;
    step.task = match (
        place.task_id,
        place.space_id,
        &place.task_key,
        &place.task_title,
    ) {
        (Some(id), Some(space_id), Some(key), Some(title)) => Some(WorkedTask {
            id,
            space_id,
            key: key.clone(),
            title: title.clone(),
        }),
        _ => None,
    };
    step.href = match (&step.task, place.conversation_id, &place.conversation_kind) {
        (Some(task), ..) => Some(Address::task(task.space_id, task.id)),
        (None, Some(id), Some(kind)) => Some(Address::conversation(
            place.space_id.unwrap_or(crate::spaces::DIRECT),
            kind,
            id,
            place.parent_id,
            place.space_id.is_none(),
            true,
        )),
        _ => None,
    }
    .map(|address| address.legacy_path());
    step.conversation_id = place.conversation_id;
    step.conversation_name.clone_from(&place.conversation_name);
    step.conversation_kind.clone_from(&place.conversation_kind);
    step.message_id = wake.message.filter(|_| place.author_id.is_some());
    step.excerpt.clone_from(&place.excerpt);
    step
}

/// A chain with what its reader may see of it.
struct Seen {
    chain: Chain,
    places: HashMap<Uuid, PlaceRow>,
    people: HashMap<Uuid, Worker>,
}

impl Seen {
    async fn read(
        connection: &mut PgConnection,
        viewer: Uuid,
        workspace: Uuid,
        id: Uuid,
    ) -> Result<Self, AppError> {
        let mut chain = chain::read(connection, id).await?;
        if chain.wakes.len() > MOST_STEPS {
            chain.wakes.drain(..chain.wakes.len() - MOST_STEPS);
            chain.cut = true;
        }
        Self::of(connection, viewer, workspace, chain).await
    }

    async fn of(
        connection: &mut PgConnection,
        viewer: Uuid,
        workspace: Uuid,
        chain: Chain,
    ) -> Result<Self, AppError> {
        let places = places(
            connection,
            viewer,
            workspace,
            &chain.wakes.iter().collect::<Vec<_>>(),
        )
        .await?;
        let people = named(
            connection,
            workspace,
            chain
                .wakes
                .iter()
                .filter_map(|wake| Some((wake, places.get(&wake.id)?)))
                .flat_map(|(wake, place)| [Some(wake.account), place.author_id, wake.by])
                .flatten()
                .collect(),
        )
        .await?;
        Ok(Self {
            chain,
            places,
            people,
        })
    }

    fn steps(&self) -> Vec<WakeStep> {
        // A request asked again woke its account twice: only the last time
        // is still waiting.
        let mut last = HashMap::new();
        for wake in &self.chain.wakes {
            if let Some(request) = wake.request {
                let at = last.entry(request).or_insert(wake.at);
                *at = (*at).max(wake.at);
            }
        }
        self.chain
            .wakes
            .iter()
            .map(|wake| {
                let mut step = step(wake, self.places.get(&wake.id), &self.people);
                step.waiting &= wake
                    .request
                    .is_some_and(|request| last.get(&request) == Some(&wake.at));
                step
            })
            .collect()
    }

    /// The part the reader may see: what they are told about turns comes
    /// from it alone.
    fn visible(&self) -> Chain {
        Chain {
            wakes: self
                .chain
                .wakes
                .iter()
                .filter(|wake| self.places.contains_key(&wake.id))
                .cloned()
                .collect(),
            cut: self.chain.cut,
        }
    }

    /// Whether the reader sees part of it happen in `place`.
    fn happened_in(&self, place: SteerIn) -> bool {
        self.places.values().any(|row| {
            place
                .conversation_id
                .is_some_and(|id| row.conversation_id == Some(id) || row.parent_id == Some(id))
                || place.task_id.is_some_and(|id| row.task_id == Some(id))
        })
    }

    async fn summary(
        &self,
        connection: &mut PgConnection,
        caller: &crate::ops::Caller,
        workspace: Uuid,
    ) -> Result<Option<ChainSummary>, AppError> {
        let visible = self.visible();
        let (Some(first), Some(last)) = (visible.wakes.first(), visible.wakes.last()) else {
            return Ok(None);
        };
        let by = self
            .places
            .get(&first.id)
            .and_then(|place| place.author_id)
            .or(first.by);
        Ok(Some(ChainSummary {
            chain_id: first.chain,
            started_by: by
                .filter(|_| first.depth == 0)
                .and_then(|by| self.people.get(&by))
                .cloned(),
            started_at: first.at,
            last_at: last.at,
            turns: visible
                .turns()
                .into_iter()
                .filter_map(|(account, turns)| {
                    Some(Turns {
                        account: self.people.get(&account)?.clone(),
                        turns,
                    })
                })
                .collect(),
            going_in_circles: visible.goes_in_circles(),
            stopped: standing_stop(connection, workspace, first.chain).await?,
            steer_in: self.steer_in(connection, caller, &visible).await?,
        }))
    }

    /// Where the reader may stop it: the latest place they see it in and may
    /// steer replies.
    async fn steer_in(
        &self,
        connection: &mut PgConnection,
        caller: &crate::ops::Caller,
        visible: &Chain,
    ) -> Result<Option<SteerIn>, AppError> {
        // One of its own accounts doesn't let itself go on, and stopping is
        // offered only to who may do both.
        if !caller.can_write
            || visible
                .turns()
                .iter()
                .any(|(account, _)| *account == caller.account_id)
        {
            return Ok(None);
        }
        let mut tried = Vec::new();
        for wake in visible.wakes.iter().rev() {
            let Some(row) = self.places.get(&wake.id) else {
                continue;
            };
            let place = SteerIn {
                conversation_id: row.conversation_id,
                task_id: row.task_id.filter(|_| row.conversation_id.is_none()),
            };
            let Some(id) = place.conversation_id.or(place.task_id) else {
                continue;
            };
            if tried.contains(&id) {
                continue;
            }
            tried.push(id);
            let may = match place.conversation_id {
                Some(conversation) => {
                    let seen =
                        seen_conversation(connection, caller.account_id, conversation).await?;
                    !seen.is_archived() && seen.allows(caller.account_id, Action::ReplySteer)?
                }
                None => match row.space_id {
                    Some(space) => crate::access::check(
                        connection,
                        caller,
                        crate::access::Need::permission(Perm::RepliesSteer).writes(),
                        crate::access::Target::Space(space),
                    )
                    .await?
                    .is_ok(),
                    None => false,
                },
            };
            if may {
                return Ok(Some(place));
            }
            if tried.len() == 5 {
                break;
            }
        }
        Ok(None)
    }
}

async fn standing_stop(
    connection: &mut PgConnection,
    workspace: Uuid,
    chain: Uuid,
) -> Result<Option<Stopped>, AppError> {
    let Some((by, at)) = sqlx::query_as::<_, (Uuid, DateTime<Utc>)>(
        "SELECT stopped_by, stopped_at FROM chain_stops \
         WHERE chain_id = $1 AND resumed_at IS NULL",
    )
    .bind(chain)
    .fetch_optional(&mut *connection)
    .await?
    else {
        return Ok(None);
    };
    Ok(named(connection, workspace, vec![by])
        .await?
        .remove(&by)
        .map(|by| Stopped { by, at }))
}

/// The workspace a call reads in. A DM or group is in none: the one the
/// request named, or every one the caller is in.
fn workspace_of(call: &OpCall<'_>) -> Uuid {
    if call.ctx.workspace_id == crate::spaces::DIRECT {
        call.ctx
            .requested_workspace
            .unwrap_or(crate::spaces::DIRECT)
    } else {
        call.ctx.workspace_id
    }
}

/// A conflict with how things stand, for a person to read.
fn refused(code: &'static str, message: &'static str) -> OpError {
    OpError::Conflict {
        reason: ConflictReason::State { code },
        message: message.into(),
        current: None,
    }
}

// ---------------------------------------------------------------------------
// Reading

/// What led to a message, or a whole chain.
pub(crate) struct WakeChainGet;

#[derive(Debug, Deserialize, Serialize, JsonSchema)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub(crate) struct WakeChainGetInput {
    /// What led to this message: its id or link.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub message_id: Option<IdRef>,
    /// A chain, as wake_list or wake_chain_list names it.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub chain_id: Option<IdRef>,
}

#[derive(Debug, Serialize, JsonSchema)]
#[serde(rename_all = "camelCase")]
pub(crate) struct WakeChainGetOutput {
    /// Whether what led to it was kept: not for what was written before the
    /// workspace kept it.
    pub known: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub chain: Option<ChainSummary>,
    /// Every wake in the chain, in order.
    pub steps: Vec<WakeStep>,
    /// For a message: the steps that led to it, the first one first, by
    /// eventId. Empty when nothing woke whoever wrote it.
    pub led_here: Vec<String>,
    /// For a message: what it was written in answer to was worked out, not
    /// said by whoever wrote it.
    pub guessed: bool,
    /// Earlier steps were left out.
    pub cut: bool,
}

impl Targeted for WakeChainGetInput {
    fn target(&self) -> Target {
        match self.message_id {
            Some(message) => Target::thing("message", message.id()),
            None => Target::Workspace(None),
        }
    }
}

impl Operation for WakeChainGet {
    const NAME: &'static str = "wake_chain_get";
    const KIND: OpKind = OpKind::Describe;
    const MODULE: &'static str = "messages";
    const PERMISSION: Option<Perm> = None;
    const IDEMPOTENCY: Idempotency = Idempotency::None;
    const TITLE: &'static str = "See what led to this";
    const DESCRIPTION: &'static str = "What led to a message, back to whoever started it: each \
        account that was woken on the way, who woke it, why and where. Or a whole chain, by its \
        id. Steps in places you can't see say only that they are there. wake_chain_stop stops \
        agents that keep waking each other.";

    type Input = WakeChainGetInput;
    type Output = WakeChainGetOutput;

    async fn run(
        call: &mut OpCall<'_>,
        input: WakeChainGetInput,
    ) -> Result<WakeChainGetOutput, OpError> {
        let caller = call.ctx.caller.clone();
        let workspace = workspace_of(call);
        let tx = call.tx().await?;
        let (chain_id, cause) = match (input.message_id, input.chain_id) {
            (Some(message), None) => match chain::of_message(tx, message.id()).await? {
                Some(cause) => (cause.chain, Some(cause)),
                None => {
                    return Ok(WakeChainGetOutput {
                        known: false,
                        chain: None,
                        steps: Vec::new(),
                        led_here: Vec::new(),
                        guessed: false,
                        cut: false,
                    });
                }
            },
            (None, Some(chain)) => (chain.id(), None),
            _ => {
                return Err(OpError::invalid(
                    "messageId",
                    "Name a message or a chain, one of the two.",
                ));
            }
        };
        let seen = Seen::read(tx, caller.account_id, workspace, chain_id).await?;
        let summary = seen.summary(tx, &caller, workspace).await?;
        // A chain named by its id exists only for who sees part of it.
        if summary.is_none() && cause.is_none() {
            return Err(OpError::not_found("That chain"));
        }
        Ok(WakeChainGetOutput {
            known: true,
            chain: summary,
            steps: seen.steps(),
            led_here: cause
                .and_then(|cause| cause.event)
                .map(|event| seen.chain.led_to(event))
                .unwrap_or_default()
                .iter()
                .map(Uuid::to_string)
                .collect(),
            guessed: cause.is_some_and(|cause| cause.guessed),
            cut: seen.chain.cut,
        })
    }
}

/// What woke an agent lately.
pub(crate) struct WakeList;

#[derive(Debug, Deserialize, Serialize, JsonSchema)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub(crate) struct WakeListInput {
    /// The agent: its id or a link to it.
    pub agent: IdRef,
    /// How many, up to 50. 20 when left out.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub limit: Option<u8>,
}

#[derive(Debug, Serialize, JsonSchema)]
#[serde(rename_all = "camelCase")]
pub(crate) struct WakeListOutput {
    /// The newest first.
    pub wakes: Vec<WakeStep>,
}

impl Targeted for WakeListInput {
    fn target(&self) -> Target {
        Target::Workspace(None)
    }
}

impl Operation for WakeList {
    const NAME: &'static str = "wake_list";
    const KIND: OpKind = OpKind::Query;
    const MODULE: &'static str = "messages";
    const PERMISSION: Option<Perm> = None;
    const IDEMPOTENCY: Idempotency = Idempotency::None;
    const TITLE: &'static str = "See what woke an agent";
    const DESCRIPTION: &'static str = "What woke an agent lately, where you can see it: who woke \
        it, why, where, and whether it did something about it. wake_chain_get has what led to \
        each.";

    type Input = WakeListInput;
    type Output = WakeListOutput;

    async fn run(call: &mut OpCall<'_>, input: WakeListInput) -> Result<WakeListOutput, OpError> {
        let viewer = call.account_id();
        let workspace = workspace_of(call);
        let limit = input.limit.unwrap_or(20).clamp(1, MOST_WAKES);
        let tx = call.tx().await?;
        let wakes = chain::of_account(tx, workspace, input.agent.id(), i64::from(limit)).await?;
        let seen = Seen::of(tx, viewer, workspace, Chain { wakes, cut: false }).await?;
        Ok(WakeListOutput {
            // One that can't be seen is left out: that an agent was woken
            // somewhere private is not this list's to say.
            wakes: seen
                .steps()
                .into_iter()
                .filter(|step| !step.hidden)
                .collect(),
        })
    }
}

/// Agents that keep waking each other in a conversation.
pub(crate) struct WakeChainList;

#[derive(Debug, Deserialize, Serialize, JsonSchema)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub(crate) struct WakeChainListInput {
    /// The conversation or thread.
    pub conversation_id: IdRef,
}

#[derive(Debug, Serialize, JsonSchema)]
#[serde(rename_all = "camelCase")]
pub(crate) struct WakeChainListOutput {
    /// Chains here whose accounts keep waking each other now, and those
    /// someone stopped, the latest first. Usually empty.
    pub chains: Vec<ChainSummary>,
}

impl Targeted for WakeChainListInput {
    fn target(&self) -> Target {
        Target::thing("conversation", self.conversation_id.id())
    }
}

impl Operation for WakeChainList {
    const NAME: &'static str = "wake_chain_list";
    const KIND: OpKind = OpKind::Query;
    const MODULE: &'static str = "messages";
    const PERMISSION: Option<Perm> = None;
    const IDEMPOTENCY: Idempotency = Idempotency::None;
    const TITLE: &'static str = "See agents that keep waking each other";
    const DESCRIPTION: &'static str = "Whether agents in a conversation keep waking each other \
        (two or more were each woken three times or more and did something about it since a \
        person last set them going), and what someone stopped there. wake_chain_stop stops one.";

    type Input = WakeChainListInput;
    type Output = WakeChainListOutput;

    async fn run(
        call: &mut OpCall<'_>,
        input: WakeChainListInput,
    ) -> Result<WakeChainListOutput, OpError> {
        let caller = call.ctx.caller.clone();
        let workspace = workspace_of(call);
        let conversation = input.conversation_id.id();
        let tx = call.tx().await?;
        // Two accounts can't each take three turns in fewer wakes than
        // this, so an ordinary conversation is done here.
        let deep = i16::try_from((wakes::TURNS_SHOWN - 1) * 2).unwrap_or(i16::MAX);
        let chains = sqlx::query_scalar::<_, Uuid>(
            r#"
            SELECT request.cause_chain_id
            FROM reply_requests request
            WHERE (request.conversation_id = $1 OR request.thread_id = $1)
              AND request.cause_chain_id IS NOT NULL
              AND request.created_at > now() - interval '1 day'
            GROUP BY request.cause_chain_id
            HAVING max(request.cause_depth) >= $2
                OR EXISTS (
                    SELECT 1 FROM chain_stops stop
                    WHERE stop.chain_id = request.cause_chain_id AND stop.resumed_at IS NULL
                      -- Something else was asked here since: the stop did its
                      -- work and is no longer what people need to see.
                      AND NOT EXISTS (
                          SELECT 1 FROM reply_requests newer
                          WHERE (newer.conversation_id = $1 OR newer.thread_id = $1)
                            AND newer.created_at > stop.stopped_at
                            AND newer.cause_chain_id <> stop.chain_id))
            ORDER BY max(request.created_at) DESC
            LIMIT 3
            "#,
        )
        .bind(conversation)
        .bind(deep)
        .fetch_all(&mut **tx)
        .await
        .map_err(AppError::from)?;
        let mut shown = Vec::new();
        for chain in chains {
            let seen = Seen::read(tx, caller.account_id, workspace, chain).await?;
            let Some(summary) = seen.summary(tx, &caller, workspace).await? else {
                continue;
            };
            let going = summary.going_in_circles
                && Utc::now() - summary.last_at < chrono::Duration::minutes(STILL_GOING_MINUTES);
            if summary.stopped.is_some() || going {
                shown.push(summary);
            }
        }
        Ok(WakeChainListOutput { chains: shown })
    }
}

// ---------------------------------------------------------------------------
// Stopping, and letting go on

#[derive(Debug, Deserialize, Serialize, JsonSchema)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub(crate) struct WakeChainSteerInput {
    /// The chain, as wake_chain_get, wake_chain_list or wake_list names it.
    pub chain_id: IdRef,
    /// A conversation it passed through, where you may stop agents
    /// (steerIn).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub conversation_id: Option<IdRef>,
    /// Or a task it passed through.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub task_id: Option<IdRef>,
}

impl WakeChainSteerInput {
    fn place(&self) -> Result<SteerIn, OpError> {
        let place = SteerIn {
            conversation_id: self.conversation_id.map(|id| id.id()),
            task_id: self.task_id.map(|id| id.id()),
        };
        if place.conversation_id.is_some() == place.task_id.is_some() {
            return Err(OpError::invalid(
                "conversationId",
                "Name a conversation or a task the chain passed through, one of the two.",
            ));
        }
        Ok(place)
    }
}

impl Targeted for WakeChainSteerInput {
    fn target(&self) -> Target {
        match (self.conversation_id, self.task_id) {
            (Some(conversation), _) => Target::thing("conversation", conversation.id()),
            (None, Some(task)) => Target::thing("task", task.id()),
            (None, None) => Target::Workspace(None),
        }
    }
}

/// The chain, once the caller is known to see it happen in `place` and to
/// steer replies there. Locks the conversation first, the order every stop
/// takes its locks in.
async fn steered(
    call: &mut OpCall<'_>,
    input: &WakeChainSteerInput,
    doing: &str,
) -> Result<(SteerIn, Seen), OpError> {
    let place = input.place()?;
    let caller = call.ctx.caller.clone();
    let workspace = workspace_of(call);
    let space = call.ctx.space_id;
    let tx = call.tx().await?;
    match place.conversation_id {
        Some(conversation) => {
            lock_seen_conversation_for(tx, caller.account_id, conversation, Action::ReplySteer)
                .await?;
        }
        None => {
            let space = space.ok_or_else(|| OpError::not_found("That task"))?;
            crate::ops::also_needs(
                tx,
                &caller,
                crate::access::Target::Space(space),
                Perm::RepliesSteer,
                doing,
            )
            .await?;
        }
    }
    let seen = Seen::read(tx, caller.account_id, workspace, input.chain_id.id()).await?;
    if !seen.happened_in(place) {
        return Err(OpError::not_found("That chain"));
    }
    Ok((place, seen))
}

/// Stop agents that keep waking each other.
pub(crate) struct WakeChainStop;

#[derive(Debug, Serialize, JsonSchema)]
#[serde(rename_all = "camelCase")]
pub(crate) struct WakeChainStopOutput {
    /// Reply requests that were waiting or being worked on, and are stopped.
    pub stopped_request_ids: Vec<String>,
}

impl Operation for WakeChainStop {
    const NAME: &'static str = "wake_chain_stop";
    const KIND: OpKind = OpKind::Change;
    const MODULE: &'static str = "messages";
    const PERMISSION: Option<Perm> = Some(Perm::ChannelsPost);
    const IDEMPOTENCY: Idempotency = Idempotency::Dispatcher;
    const TITLE: &'static str = "Stop agents waking each other";
    const DESCRIPTION: &'static str = "Stop a chain of agents that keep waking each other: what \
        is waiting or being worked on in it stops, and nothing in it wakes anyone, notes and \
        names included. They can still write, and anything a person writes starts afresh. \
        wake_chain_resume takes it back.";
    const EMITS: &'static [&'static str] = &["reply.stopped"];

    type Input = WakeChainSteerInput;
    type Output = WakeChainStopOutput;

    async fn run(
        call: &mut OpCall<'_>,
        input: WakeChainSteerInput,
    ) -> Result<WakeChainStopOutput, OpError> {
        let (place, _) = steered(call, &input, "Stopping agents here").await?;
        let actor = call.account_id();
        let workspace = call.ctx.workspace_id;
        let chain_id = input.chain_id.id();
        let tx = call.tx().await?;
        sqlx::query(
            "INSERT INTO chain_stops \
                 (id, workspace_id, chain_id, conversation_id, task_id, stopped_by) \
             VALUES ($1, $2, $3, $4, $5, $6) \
             ON CONFLICT (chain_id) WHERE resumed_at IS NULL DO NOTHING",
        )
        .bind(Uuid::now_v7())
        .bind(workspace)
        .bind(chain_id)
        .bind(place.conversation_id)
        .bind(place.task_id)
        .bind(actor)
        .execute(&mut **tx)
        .await
        .map_err(AppError::from)?;
        let stopped = stop_open_requests(tx, actor, chain_id).await?;
        // Also where it was stopped already: what was asked by hand since is
        // asked again with the rest.
        if !stopped.is_empty() {
            sqlx::query(
                "UPDATE chain_stops SET request_ids = (request_ids || $2)[1:$3] \
                 WHERE chain_id = $1 AND resumed_at IS NULL",
            )
            .bind(chain_id)
            .bind(&stopped)
            .bind(i32::try_from(MOST_STOPPED).unwrap_or(i32::MAX))
            .execute(&mut **tx)
            .await
            .map_err(AppError::from)?;
        }
        if let Some(conversation) = place.conversation_id {
            // A casual room's round ends with it: nobody else is told to
            // look.
            room::stopped(tx, conversation).await?;
            notify(tx, crate::spaces::DIRECT, conversation).await?;
        }
        audit(call, place, chain_id, stopped.len());
        Ok(WakeChainStopOutput {
            stopped_request_ids: stopped.iter().map(Uuid::to_string).collect(),
        })
    }
}

/// Stops what is waiting or being worked on in a chain, as Stop does on
/// each, wherever `actor` may. One elsewhere goes on to its answer, which
/// then wakes nobody.
async fn stop_open_requests(
    transaction: &mut Transaction<'_, Postgres>,
    actor: Uuid,
    chain: Uuid,
) -> Result<Vec<Uuid>, AppError> {
    let open = sqlx::query_scalar::<_, Uuid>(
        "SELECT id FROM reply_requests \
         WHERE cause_chain_id = $1 AND status IN ('pending', 'claimed') \
           AND conversation_visible_to(conversation_id, $2) \
         ORDER BY created_at, id LIMIT $3",
    )
    .bind(chain)
    .bind(actor)
    .bind(MOST_STOPPED)
    .fetch_all(&mut **transaction)
    .await?;
    let mut stopped = Vec::new();
    for request in open {
        // Stopping one takes what is queued behind it along.
        if stopped.contains(&request) {
            continue;
        }
        match stop_request_in(transaction, actor, request).await {
            Ok(outcome) => stopped.extend(outcome.stopped),
            Err(AppError::NotFound(_) | AppError::Forbidden | AppError::Conflict(..)) => {}
            Err(error) => return Err(error),
        }
    }
    stopped.truncate(usize::try_from(MOST_STOPPED).unwrap_or(0));
    Ok(stopped)
}

fn audit(call: &mut OpCall<'_>, place: SteerIn, chain: Uuid, requests: usize) {
    let about = json!({ "chainId": chain, "requests": requests });
    match (place.conversation_id, place.task_id) {
        (Some(conversation), _) => call.audit_target("conversation", conversation, about),
        (None, Some(task)) => call.audit_target("task", task, about),
        (None, None) => {}
    }
}

/// Let stopped agents go on.
pub(crate) struct WakeChainResume;

#[derive(Debug, Serialize, JsonSchema)]
#[serde(rename_all = "camelCase")]
pub(crate) struct WakeChainResumeOutput {
    /// How many reply requests were asked again.
    pub asked: usize,
}

impl Operation for WakeChainResume {
    const NAME: &'static str = "wake_chain_resume";
    const KIND: OpKind = OpKind::Change;
    const MODULE: &'static str = "messages";
    const PERMISSION: Option<Perm> = Some(Perm::ChannelsPost);
    const IDEMPOTENCY: Idempotency = Idempotency::Dispatcher;
    const TITLE: &'static str = "Let stopped agents go on";
    const DESCRIPTION: &'static str = "Take back wake_chain_stop: what it stopped is asked \
        again, and so is whoever the latest message there was for. An account that took a turn \
        in the chain can't let it go on.";
    const EMITS: &'static [&'static str] = &["reply.retried"];

    type Input = WakeChainSteerInput;
    type Output = WakeChainResumeOutput;

    async fn run(
        call: &mut OpCall<'_>,
        input: WakeChainSteerInput,
    ) -> Result<WakeChainResumeOutput, OpError> {
        let (place, seen) = steered(call, &input, "Letting agents go on here").await?;
        let actor = call.account_id();
        let chain_id = input.chain_id.id();
        if seen
            .chain
            .turns()
            .iter()
            .any(|(account, _)| *account == actor)
        {
            return Err(refused(
                "own_chain",
                "You took a turn in this chain, so someone who didn't has to let it go on.",
            ));
        }
        let tx = call.tx().await?;
        let Some((stopped_at, requests)) = sqlx::query_as::<_, (DateTime<Utc>, Vec<Uuid>)>(
            "UPDATE chain_stops SET resumed_by = $2, resumed_at = now() \
             WHERE chain_id = $1 AND resumed_at IS NULL \
             RETURNING stopped_at, request_ids",
        )
        .bind(chain_id)
        .bind(actor)
        .fetch_optional(&mut **tx)
        .await
        .map_err(AppError::from)?
        else {
            return Err(refused("not_stopped", "That isn't stopped."));
        };
        // Whoever lets them go on sets them going: what is asked again
        // starts a chain of theirs.
        let mut asked = 0;
        for request in requests {
            match retry_request_in(tx, actor, request).await {
                Ok(_) => asked += 1,
                // Answered since, its message removed, or its agent gone or
                // not theirs to ask.
                Err(AppError::NotFound(_) | AppError::Forbidden | AppError::Conflict(..)) => {}
                Err(error) => return Err(error.into()),
            }
        }
        if let Some(conversation) = place.conversation_id {
            asked += ask_what_was_held(tx, actor, conversation, chain_id, stopped_at).await?;
            notify(tx, crate::spaces::DIRECT, conversation).await?;
        }
        audit(call, place, chain_id, asked);
        Ok(WakeChainResumeOutput { asked })
    }
}

/// The latest message in a conversation, when it was written in the chain
/// while that was stopped: whoever it was for wasn't told, and is now.
/// Earlier ones were answered by what came after them, or are read with it.
async fn ask_what_was_held(
    transaction: &mut Transaction<'_, Postgres>,
    actor: Uuid,
    conversation_id: Uuid,
    chain_id: Uuid,
    stopped_at: DateTime<Utc>,
) -> Result<usize, AppError> {
    #[derive(FromRow)]
    struct Latest {
        id: Uuid,
        author: Uuid,
        created_at: DateTime<Utc>,
        note: bool,
        reply_to: Option<Uuid>,
        mentioned: Vec<Uuid>,
    }
    let Some(latest) = sqlx::query_as::<_, Latest>(
        r#"
        -- visibility: the conversation was locked for this caller just above
        SELECT message.id, message.author_actor_id AS author, message.created_at,
               message.register = 'note' AS note, message.reply_to_message_id AS reply_to,
               ARRAY(SELECT mention.actor_id FROM message_mentions mention
                     WHERE mention.message_id = message.id) AS mentioned
        FROM conversation_entries entry
        JOIN messages message ON message.id = entry.message_id
        WHERE entry.conversation_id = $1 AND message.removed_at IS NULL
        ORDER BY entry.sequence DESC
        LIMIT 1
        "#,
    )
    .bind(conversation_id)
    .fetch_optional(&mut **transaction)
    .await?
    else {
        return Ok(0);
    };
    let in_the_chain = chain::of_message(transaction, latest.id)
        .await?
        .is_some_and(|cause| cause.chain == chain_id);
    if latest.created_at <= stopped_at || !in_the_chain {
        return Ok(0);
    }
    let conversation = seen_conversation(transaction, actor, conversation_id).await?;
    let Some(place) = super::place_of(conversation.effective_kind()) else {
        return Ok(0);
    };
    let message = NewMessage {
        project_id: conversation.place(),
        conversation_id,
        members_conversation_id: conversation.membership_conversation_id(),
        conversation_kind: conversation.effective_kind(),
        message_id: latest.id,
        author_actor_id: latest.author,
        mentioned_actor_ids: &latest.mentioned,
        note: latest.note,
        reply_to_message_id: latest.reply_to,
        asker: Some(actor),
        while_working: None,
        hand_off: false,
        by_hand: false,
    };
    let shape = shape_of(transaction, &message, place, true, true).await?;
    Ok(decide_and_ask(transaction, &message, shape, 0)
        .await?
        .iter()
        .filter(|entry| entry.outcome.asked())
        .count())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_wake_has_a_reason_in_words() {
        let wake = |ty: &str| Wake {
            id: Uuid::nil(),
            chain: Uuid::nil(),
            ty: ty.to_owned(),
            at: Utc::now(),
            depth: 0,
            cause: None,
            guessed: false,
            account: Uuid::nil(),
            by: None,
            space: None,
            about: None,
            request: None,
            message: None,
            task: None,
            acted: false,
        };
        for ty in chain::WAKES {
            let words = reason(&wake(ty), None, Some("Mira"));
            assert!(words.ends_with('.'), "{ty}: {words}");
            assert!(!words.contains("a place it follows"), "{ty}: {words}");
        }
        for because in [
            "direct",
            "named",
            "group",
            "follow_up",
            "joins_in",
            "note",
            "ready",
            "check",
            "notice",
        ] {
            assert!(Because::parse(because).is_some());
            assert!(reason(&wake("reply.requested"), Some(because), Some("Mira")).ends_with('.'));
        }
        assert_eq!(
            reason(&wake("message.created"), None, Some("Mira")),
            "Mira did something in a place it follows."
        );
    }
}
