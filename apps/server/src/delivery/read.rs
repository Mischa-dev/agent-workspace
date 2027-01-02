//! The one read path (A2 3.5): every transport reads a connection's events
//! with [`read_batch`], which re-checks access per event
//! (`delivery_visible`) and drops what is no longer true (a reply request
//! already answered), so poll, stream and webhook agree. An event of a
//! module that is off where it happened is not delivered (AWD-75, as rules
//! hear nothing of it either).
//!
//! A read looks at the log in two steps. The scan works out, for each
//! event, the cheap facts a subscription decides on (addressed, followed,
//! its own). Access is then checked only for the events some subscription
//! wants: the check costs about half a millisecond an event, and most of
//! what happens in a busy workspace is for somebody else.

use std::collections::{HashMap, HashSet};

use sqlx::{FromRow, PgConnection};
use uuid::Uuid;

use super::{
    catalogue,
    connections::Subscription,
    reason::{self, Facts, Level, Reason},
};
use crate::{
    error::AppError,
    events::{LOGGED_EVENT_COLUMNS, LoggedEvent},
    policy::{AgentLimits, Permission},
};

/// The most log rows one read looks at; a read that finds nothing for the
/// connection still moves its cursor past them.
pub const SCAN: i64 = 500;
/// The most events one read returns.
pub const MAX_LIMIT: i64 = 100;

/// Where a read looks.
#[derive(Clone, Debug)]
pub struct Scope {
    pub recipient: Uuid,
    pub workspaces: Vec<Uuid>,
    /// An older credential confined to one space.
    pub space: Option<Uuid>,
    /// The delegation limit of an app reading for a person: an event is
    /// heard only where the app may read what it is about.
    pub limits: Option<AgentLimits>,
    /// Apply start-call filters even when reading the events by cursor.
    pub start_call: Option<Uuid>,
}

/// One event for the connection, and why.
#[derive(Clone, Debug)]
pub struct Delivered {
    pub event: LoggedEvent,
    pub reason: Reason,
}

/// What one read found.
#[derive(Clone, Debug, Default)]
pub struct Batch {
    pub delivered: Vec<Delivered>,
    /// The position the next read starts after.
    pub next: i64,
    /// More may be waiting: read again now.
    pub has_more: bool,
    /// A2.10: the position before the first event held for a paused
    /// recipient in what was read; a read resumes from it once the recipient
    /// is resumed.
    pub held: Option<i64>,
    /// The fingerprint of the pauses that held them.
    pub paused: u64,
    /// The log's head as the read found it, before it looked: a wait for
    /// the log to move starts from here.
    pub head: i64,
}

#[derive(FromRow)]
struct Row {
    #[sqlx(flatten)]
    event: LoggedEvent,
    addressed: bool,
    own: bool,
    following: bool,
    ambient: bool,
    raiser: bool,
    for_you: bool,
    required: bool,
    direct: bool,
}

/// Events after `after` for the connection: at most `limit`, in log order.
pub async fn read_batch(
    connection: &mut PgConnection,
    subscriptions: &[Subscription],
    scope: &Scope,
    after: i64,
    limit: i64,
) -> Result<Batch, AppError> {
    let limit = usize::try_from(limit.clamp(1, MAX_LIMIT)).unwrap_or(1);
    if scope.workspaces.is_empty() {
        return Ok(Batch {
            next: after,
            head: crate::events::head(&mut *connection).await?,
            ..Batch::default()
        });
    }
    let columns = LOGGED_EVENT_COLUMNS
        .split(", ")
        .map(|column| format!("e.{}", column.trim()))
        .collect::<Vec<_>>()
        .join(", ");
    // The head before the scan: every event up to it is already in the log
    // (the sequencer numbers and moves the head in one transaction), so a
    // scan that reaches its end has seen all of them.
    let head = crate::events::head(&mut *connection).await?;
    let run_followed = crate::runs::sql::run_followed_by("e.thing_id", "$1");
    // The scan runs on the plan made the first time. Its plan is the same
    // for any values (the log by position, each fact a sub-query), and
    // making it, with the row rules of every table those sub-queries read,
    // takes 5 ms where running it takes 0.3. PostgreSQL would still make it
    // again on every read, because a plan for a position it knows looks
    // cheaper than one for any position. Every waiting connection runs this
    // each time the log moves: a hundred of them, hearing nothing, took the
    // database from everybody else. For the transaction only (rule 14) and
    // set back below, so nothing after the scan is planned this way.
    sqlx::query("SET LOCAL plan_cache_mode = force_generic_plan")
        .execute(&mut *connection)
        .await?;
    let rows = sqlx::query_as::<_, Row>(&format!(
        r#"
        SELECT {columns},
               COALESCE(e.audience_account_id = $1, false) AS addressed,
               COALESCE(e.actor_account_id = $1, false) AS own,
               CASE e.thing_kind::text
                   WHEN 'task' THEN EXISTS (
                           SELECT 1 FROM task_rows t
                           WHERE t.id = e.thing_id AND t.assignee_actor_id = $1)
                   WHEN 'run' THEN {run_followed}
                   ELSE false
               END
               -- A2.9: what it follows (the thing, its conversation or its
               -- space); the discussion only for 'everything'.
               OR EXISTS (
                   SELECT 1 FROM follows f
                   WHERE f.account_id = $1
                     AND f.target_id IN (e.thing_id, e.conversation_id, e.space_id)
                     AND (f.level = 'everything'
                          OR NOT (e.type LIKE '%.commented' OR e.type LIKE 'message.%'
                                  OR e.type LIKE 'comment.%'))) AS following,
               COALESCE(e.type = 'message.created' AND EXISTS (
                   SELECT 1 FROM conversation_agent_settings s
                   WHERE s.conversation_id = e.conversation_id AND s.account_id = $1
                     AND s.joins_in), false) AS ambient,
               COALESCE(e.thing_kind::text = 'request' AND EXISTS (
                   SELECT 1 FROM requests r
                   WHERE r.id = e.thing_id AND r.raised_by_account_id = $1), false) AS raiser,
               COALESCE(e.type = 'request.raised'
                   AND request_answerable_by(e.thing_id, $1), false) AS for_you,
               COALESCE(e.payload ->> 'required' = 'true', false) AS required,
               -- visibility: only the kind is read, to honour includes_dms
               COALESCE(e.conversation_id IS NOT NULL AND EXISTS (
                   SELECT 1 FROM conversations c
                   WHERE c.id = e.conversation_id AND c.kind IN ('dm', 'group')), false) AS direct
        FROM events e
        WHERE e.position > $2
          AND e.workspace_id = ANY($3)
          AND e.class = 'fact'
          AND e.type = ANY($4)
          AND (e.audience_account_id IS NULL OR e.audience_account_id = $1)
          AND ($5::uuid IS NULL OR e.space_id = $5)
        ORDER BY e.position
        LIMIT $6
        "#
    ))
    .bind(scope.recipient)
    .bind(after)
    .bind(&scope.workspaces)
    .bind(catalogue::kinds())
    .bind(scope.space)
    .bind(SCAN)
    .fetch_all(&mut *connection)
    .await?;
    sqlx::query("SET LOCAL plan_cache_mode TO DEFAULT")
        .execute(&mut *connection)
        .await?;
    let scanned = rows.len();
    let mut batch = Batch {
        next: after,
        head,
        ..Batch::default()
    };
    // Why each event would be heard, by a subscription that wants it and
    // within the app's limit; then, for those alone, whether the recipient
    // may see it and it still holds.
    let reasons: Vec<Option<Reason>> = rows
        .iter()
        .map(|row| {
            wanted(row, subscriptions, scope.start_call.is_some()).filter(|_| {
                scope
                    .limits
                    .as_ref()
                    .is_none_or(|limits| within_limits(limits, &row.event))
            })
        })
        .collect();
    let deliverable = deliverable(
        &mut *connection,
        scope.recipient,
        rows.iter()
            .zip(&reasons)
            .filter(|(_, reason)| reason.is_some())
            .map(|(row, _)| row.event.position)
            .collect(),
        rows.iter()
            .zip(&reasons)
            .filter(|(_, reason)| matches!(reason, Some(Reason::Following | Reason::Ambient)))
            .map(|(row, _)| row.event.position)
            .collect(),
    )
    .await?;
    // The modules on where each event happened, read once per place.
    let mut modules = HashMap::new();
    // A2.10: where the recipient is paused, what it would hear waits: the
    // read goes on past it (its pause, connections and stopped replies
    // still arrive) and says where the held events start, so a read after
    // it is resumed starts there.
    let paused = if scanned == 0 {
        Vec::new()
    } else {
        crate::statuses::paused_in(&mut *connection, scope.recipient).await?
    };
    batch.paused = super::cursor::paused_fingerprint(&paused);
    for (index, (row, reason)) in rows.into_iter().zip(reasons).enumerate() {
        let before = batch.next;
        batch.next = row.event.position;
        if let Some(reason) = reason
            && deliverable.contains(&row.event.position)
            && module_on(&mut *connection, &mut modules, &row).await?
        {
            if held(&paused, &row.event) {
                batch.held.get_or_insert(before);
                continue;
            }
            batch.delivered.push(Delivered {
                event: row.event,
                reason,
            });
            if batch.delivered.len() == limit {
                batch.has_more = index + 1 < scanned || scanned == SCAN as usize;
                return Ok(batch);
            }
        }
    }
    // Nothing more for this connection in what was read: the cursor still
    // moves past it, and past the rest of the log up to the head when the
    // scan reached its end, so a connection nothing is for stays caught up.
    batch.has_more = scanned == SCAN as usize;
    if !batch.has_more {
        batch.next = batch.next.max(head);
    }
    Ok(batch)
}

/// Whether a paused recipient waits for this event: everything but its own
/// pause, its connections and stopped replies, where it is paused.
fn held(paused: &[Option<Uuid>], event: &LoggedEvent) -> bool {
    let passes = event.event_type.starts_with("agent.")
        || event.event_type.starts_with("connection.")
        || event.event_type == "reply.cancelled";
    !passes
        && paused
            .iter()
            .any(|place| place.is_none_or(|workspace| workspace == event.workspace_id))
}

/// Whether the module an event belongs to is on where it happened: in its
/// space, or in its workspace for an event outside any space. A
/// conversation's event follows Messages in a DM or group and Channels
/// elsewhere, as rules do.
async fn module_on(
    connection: &mut PgConnection,
    known: &mut HashMap<(Uuid, Option<Uuid>), crate::modules::ModuleSet>,
    row: &Row,
) -> Result<bool, AppError> {
    let Some(module) = crate::automations::in_project_kind(
        crate::modules::manifest::of_event(&row.event.event_type),
        row.direct,
    ) else {
        return Ok(true);
    };
    // A DM's or group's event is in no workspace, so no workspace's
    // switches turn it off (K4.25).
    if row.event.workspace_id == crate::spaces::DIRECT {
        return Ok(true);
    }
    let place = (row.event.workspace_id, row.event.space_id);
    let set = match known.get(&place) {
        Some(set) => *set,
        None => {
            let set = match place {
                (workspace, Some(space)) => {
                    crate::modules::state::in_space(&mut *connection, workspace, space).await?
                }
                (workspace, None) => {
                    crate::modules::state::workspace(&mut *connection, workspace).await?
                }
            };
            known.insert(place, set);
            set
        }
    };
    Ok(set.contains(&module.id))
}

/// Whether an app held to `limits` may read what `event` is about: the
/// permission to see its space (and, for a task or a pull request, to see
/// those), in the space where the app's person holds it or else their
/// workspace, as a policy check under the same limit would find it. A
/// personal DM or group is in no workspace (its event names the direct
/// scope): there the limit is what it allows in any workspace, as it is
/// when the app opens that conversation (`access::holding`).
pub(crate) fn within_limits(limits: &AgentLimits, event: &LoggedEvent) -> bool {
    let allowed = match event.space_id {
        Some(space) => limits
            .projects
            .get(&space)
            .or_else(|| limits.organizations.get(&event.workspace_id))
            .copied(),
        // In no space: a workspace's own event, or a DM's or group's.
        None => limits.in_direct(event.workspace_id),
    }
    .unwrap_or(crate::policy::PermissionSet::EMPTY);
    let family = catalogue::get(&event.event_type).map(|entry| entry.family);
    let needed: &[Permission] = match family {
        Some("task") => &[Permission::ProjectsView, Permission::TasksView],
        Some("pull_request" | "workflow_run") => &[Permission::ProjectsView, Permission::CodeView],
        _ => &[Permission::ProjectsView],
    };
    needed
        .iter()
        .all(|permission| allowed.contains(*permission))
}

/// Whether an app held to `limits` may see the event at `position`; false
/// when there is no such event.
pub(crate) async fn within_limits_at(
    connection: &mut PgConnection,
    limits: &AgentLimits,
    position: i64,
) -> Result<bool, AppError> {
    let event = crate::events::logged_at(connection, position).await?;
    Ok(event.is_some_and(|event| within_limits(limits, &event)))
}

/// Of the events at `positions`, those the recipient may see
/// (`delivery_visible`) that still hold (`delivery_still_relevant`). Those
/// in `followed` are heard only because the recipient follows where they
/// happened, and not while someone has stopped their chain: following a
/// conversation wakes an agent as surely as being named in it.
async fn deliverable(
    connection: &mut PgConnection,
    recipient: Uuid,
    positions: Vec<i64>,
    followed: Vec<i64>,
) -> Result<HashSet<i64>, AppError> {
    if positions.is_empty() {
        return Ok(HashSet::new());
    }
    Ok(sqlx::query_scalar::<_, i64>(
        "SELECT e.position FROM events e \
         WHERE e.position = ANY($2) \
           AND delivery_visible($1, e) AND delivery_still_relevant($1, e) \
           AND NOT (e.position = ANY($3) AND chain_stopped(e.chain_id))",
    )
    .bind(recipient)
    .bind(positions)
    .bind(followed)
    .fetch_all(connection)
    .await?
    .into_iter()
    .collect())
}

/// Whether any subscription wants the row, and why; access is checked
/// after ([`deliverable`]).
fn wanted(row: &Row, subscriptions: &[Subscription], start_call: bool) -> Option<Reason> {
    let kind = row.event.event_type.as_str();
    let reason = reason::decide(
        kind,
        Facts {
            addressed: row.addressed,
            own: row.own,
            following: row.following,
            ambient: row.ambient,
            raiser: row.raiser,
            for_you: row.for_you,
            required: row.required,
        },
    );
    let heard = if start_call {
        start_call_wants(subscriptions, &row.event, reason)
    } else {
        subscriptions_want(subscriptions, &row.event, row.direct, reason)
    };
    heard.then_some(reason)
}

/// Uses the same filters when selecting events and when claiming queued calls.
pub(super) fn start_call_wants(
    subscriptions: &[Subscription],
    event: &LoggedEvent,
    reason: Reason,
) -> bool {
    // DMs, groups and their threads all have the direct workspace, even
    // when an account-addressed event has no conversation audience.
    subscriptions_want(
        subscriptions,
        event,
        event.workspace_id == crate::spaces::DIRECT,
        reason,
    )
}

/// Whether a start call's filters let through an event of `event_type`
/// for its account in a space, for `reason`: what a project's setup reads
/// to say whether a reply or an assignment there starts the call.
pub(crate) fn start_call_hears(
    subscriptions: &[Subscription],
    workspace_id: Uuid,
    space_id: Uuid,
    event_type: &str,
    reason: Reason,
) -> bool {
    let event = LoggedEvent {
        position: 0,
        id: Uuid::nil(),
        workspace_id,
        space_id: Some(space_id),
        thing_id: None,
        thing_kind: None,
        access_thing_id: None,
        thing_version: None,
        event_type: event_type.to_owned(),
        class: String::new(),
        changes: Vec::new(),
        audience: String::new(),
        conversation_id: None,
        conversation_restricted: None,
        audience_account_id: None,
        actor_account_id: None,
        via_credential_id: None,
        requested_by_account_id: None,
        run_id: None,
        request_id: None,
        payload: serde_json::Value::Null,
        created_at: chrono::Utc::now(),
        cause_event_id: None,
        chain_id: None,
        chain_depth: None,
        cause_guessed: None,
    };
    start_call_wants(subscriptions, &event, reason)
}

fn subscriptions_want(
    subscriptions: &[Subscription],
    event: &LoggedEvent,
    direct: bool,
    reason: Reason,
) -> bool {
    subscriptions
        .iter()
        .any(|subscription| wants(subscription, event, direct, reason))
}

fn wants(subscription: &Subscription, event: &LoggedEvent, direct: bool, reason: Reason) -> bool {
    // A subscription that names its reasons hears nothing for any other,
    // addressed or not: a start call that wakes only for what names the
    // account outright doesn't run for every optional reply in a group.
    if subscription
        .reasons
        .as_ref()
        .is_some_and(|reasons| !reasons.iter().any(|wanted| wanted == reason.key()))
    {
        return false;
    }
    if reason == Reason::Own {
        if !subscription.echoes {
            return false;
        }
    } else if reason.level() == Level::Addressed && !subscription.exact {
        // Ordinary subscriptions still hear what is addressed to the
        // account. An exact subscription only hears what it asked for.
        return true;
    }
    if subscription
        .workspace_ids
        .as_ref()
        .is_some_and(|ids| !ids.contains(&event.workspace_id))
    {
        return false;
    }
    if direct && !subscription.includes_dms {
        return false;
    }
    if !subscription
        .kinds
        .iter()
        .any(|pattern| catalogue::matches(pattern, &event.event_type))
    {
        return false;
    }
    if let Some(spaces) = &subscription.space_ids
        && !event.space_id.is_some_and(|space| spaces.contains(&space))
    {
        return false;
    }
    if let Some(conversations) = &subscription.conversation_ids
        && ![event.conversation_id, event.access_thing_id]
            .into_iter()
            .flatten()
            .any(|id| conversations.contains(&id))
    {
        return false;
    }
    let wanted = Level::parse(&subscription.min_reason).unwrap_or(Level::Following);
    reason == Reason::Own || reason.level() >= wanted
}
