//! The chain of cause (AWD-394): which event each account was acting on when
//! it did something, back to whoever started it.
//!
//! An event that wakes an account (someone named it, asked it, gave it a
//! task) is a *wake*. What the account then does carries that wake as its
//! [`Cause`], the wakes that makes carry it on, and all of them share one
//! chain. What a person writes by hand starts a chain of its own. So "why
//! did this agent wake?" is read back wake by wake, and agents that keep
//! waking each other are a chain that keeps getting deeper.
//!
//! The cause is known from what the call says it acts on (`context`, a
//! reply request, a run), or else worked out from the wakes the account had
//! in the same place, and then marked as worked out. It rides on each
//! transaction as `aw.cause` (`db::scoped_tx`); the log's columns read it
//! from there, so nothing that writes an event has to pass it on.
//!
//! Recording never refuses anything: a cause that can't be read leaves the
//! call starting a chain of its own.

use std::collections::{HashMap, HashSet};

use chrono::{DateTime, Utc};
use sqlx::{FromRow, PgConnection};
use uuid::Uuid;

use super::LoggedEvent;
use crate::error::AppError;

/// The events that wake the account they are addressed to.
pub const WAKES: &[&str] = &[
    "reply.requested",
    "reply.followup",
    "message.mentioned",
    "comment.mentioned",
    "task.assigned",
    "task.delegated",
    "task.snooze_ended",
    "run.start",
    "schedule.due",
    "pull_request.checks_changed",
    "workflow_run.completed",
];

/// How long after a wake what an account does in the same place is still
/// taken to be about it, when it doesn't say.
const STILL_ABOUT_MINUTES: i32 = 30;

/// The most of one chain that is read: past it, the latest part.
const MOST_READ: i64 = 2_000;

/// What a call acts on.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct Cause {
    /// The event that woke the account; `None` at the start of a chain.
    pub event: Option<Uuid>,
    pub chain: Uuid,
    /// How many wakes deep: 0 at the start.
    pub depth: i16,
    /// Worked out from the account's latest wakes, not said by it.
    pub guessed: bool,
}

impl Cause {
    /// A new chain: nobody woke whoever acts.
    pub fn start() -> Self {
        Self {
            event: None,
            chain: Uuid::now_v7(),
            depth: 0,
            guessed: false,
        }
    }

    /// Acting on `event`. What was logged before chains were kept starts
    /// one of its own.
    pub fn after(event: &LoggedEvent) -> Self {
        Self::woken(event.id, event.chain_id, event.chain_depth)
    }

    fn woken(event: Uuid, chain: Option<Uuid>, depth: Option<i16>) -> Self {
        Self {
            event: Some(event),
            chain: chain.unwrap_or(event),
            depth: depth.unwrap_or(0).saturating_add(1),
            guessed: false,
        }
    }

    /// As `aw.cause` carries it: `<event or empty>:<chain>:<depth>:<t or f>`.
    pub fn setting(&self) -> String {
        format!(
            "{}:{}:{}:{}",
            self.event
                .map(|event| event.to_string())
                .unwrap_or_default(),
            self.chain,
            self.depth,
            if self.guessed { 't' } else { 'f' }
        )
    }

    /// A stored [`Cause::setting`], or `None` for anything else.
    pub fn parse(stored: &str) -> Option<Self> {
        let mut parts = stored.split(':');
        let event = parts.next()?;
        let cause = Self {
            event: if event.is_empty() {
                None
            } else {
                Some(event.parse().ok()?)
            },
            chain: parts.next()?.parse().ok()?,
            depth: parts.next()?.parse().ok()?,
            guessed: parts.next()? == "t",
        };
        parts.next().is_none().then_some(cause)
    }

    /// Whether the account said what it acts on.
    pub const fn said(&self) -> bool {
        self.event.is_some() && !self.guessed
    }
}

/// `aw.cause` for the transaction about to begin: what the current call
/// acts on, or the start of a chain.
pub(crate) fn setting() -> String {
    crate::access::acting::current()
        .cause
        .unwrap_or_else(Cause::start)
        .setting()
}

/// How a job acts that carries on what queued it: `stored` is the
/// [`Cause::setting`] kept in its payload.
pub(crate) fn carried(stored: Option<&str>) -> crate::access::acting::Acting {
    crate::access::acting::Acting {
        cause: stored.and_then(Cause::parse),
        ..crate::access::acting::current()
    }
}

/// What this transaction acts on.
pub async fn current(connection: &mut PgConnection) -> Result<Cause, AppError> {
    Ok(
        sqlx::query_scalar::<_, Option<String>>("SELECT current_setting('aw.cause', true)")
            .fetch_one(connection)
            .await?
            .as_deref()
            .and_then(Cause::parse)
            .unwrap_or_else(Cause::start),
    )
}

#[derive(FromRow)]
struct Waking {
    id: Uuid,
    chain_id: Option<Uuid>,
    chain_depth: Option<i16>,
}

impl From<Waking> for Cause {
    fn from(row: Waking) -> Self {
        Self::woken(row.id, row.chain_id, row.chain_depth)
    }
}

/// Acting on event `event`, which the caller has checked the account may
/// hear.
pub async fn of_event(
    connection: &mut PgConnection,
    event: Uuid,
) -> Result<Option<Cause>, AppError> {
    Ok(sqlx::query_as::<_, Waking>(
        "SELECT id, chain_id, chain_depth FROM events WHERE id = $1 LIMIT 1",
    )
    .bind(event)
    .fetch_optional(connection)
    .await?
    .map(Cause::from))
}

/// Acting on a reply request: the last time it woke `account`. Its inbox
/// can show one before the log has it, so what is still on its way in
/// counts.
pub async fn of_request(
    connection: &mut PgConnection,
    account: Uuid,
    request: Uuid,
) -> Result<Option<Cause>, AppError> {
    Ok(sqlx::query_as::<_, Waking>(
        r#"
        SELECT woke.id, woke.chain_id, woke.chain_depth FROM (
            SELECT id, chain_id, chain_depth, created_at FROM events
            WHERE thing_id = $1 AND audience_account_id = $2
              AND type IN ('reply.requested', 'reply.followup')
            UNION ALL
            SELECT id, chain_id, chain_depth, created_at FROM event_staging
            WHERE thing_id = $1 AND audience_account_id = $2
              AND type IN ('reply.requested', 'reply.followup')
        ) woke
        ORDER BY woke.created_at DESC
        LIMIT 1
        "#,
    )
    .bind(request)
    .bind(account)
    .fetch_optional(connection)
    .await?
    .map(Cause::from))
}

/// Acting as a run: what started it. The word that asked its account to
/// start, or the first thing said about it.
pub async fn of_run(connection: &mut PgConnection, run: Uuid) -> Result<Option<Cause>, AppError> {
    Ok(sqlx::query_as::<_, Waking>(
        r#"
        SELECT id, chain_id, chain_depth FROM events
        WHERE thing_id = $1
        ORDER BY (type = 'run.start') DESC, position
        LIMIT 1
        "#,
    )
    .bind(run)
    .fetch_optional(connection)
    .await?
    .map(Cause::from))
}

/// What the message was written in answer to, as its own event says.
pub async fn of_message(
    connection: &mut PgConnection,
    message: Uuid,
) -> Result<Option<Cause>, AppError> {
    #[derive(FromRow)]
    struct Written {
        cause_event_id: Option<Uuid>,
        chain_id: Uuid,
        chain_depth: Option<i16>,
        cause_guessed: Option<bool>,
    }
    Ok(sqlx::query_as::<_, Written>(
        r#"
        SELECT cause_event_id, chain_id, chain_depth, cause_guessed FROM events
        WHERE thing_id = $1 AND type = 'message.created' AND chain_id IS NOT NULL
        UNION ALL
        SELECT cause_event_id, chain_id, chain_depth, cause_guessed FROM event_staging
        WHERE thing_id = $1 AND type = 'message.created' AND chain_id IS NOT NULL
        LIMIT 1
        "#,
    )
    .bind(message)
    .fetch_optional(connection)
    .await?
    .map(|row| Cause {
        event: row.cause_event_id,
        chain: row.chain_id,
        depth: row.chain_depth.unwrap_or(0),
        guessed: row.cause_guessed.unwrap_or(false),
    }))
}

/// Works out what `account` acts on when it doesn't say: the latest wake it
/// had in the last half hour where it is writing now (`places`: the
/// conversations, tasks and messages the call names, and a task named by its
/// key), or else the request
/// it is working on. Only for an account that takes reply requests: anyone
/// else is taken to start something.
pub async fn guess(
    connection: &mut PgConnection,
    account: Uuid,
    places: &[Uuid],
    task_key: Option<(&str, i64)>,
) -> Result<Option<Cause>, AppError> {
    let wakes = WAKES
        .iter()
        .map(|wake| (*wake).to_owned())
        .collect::<Vec<_>>();
    let found = sqlx::query_as::<_, Waking>(
        r#"
        -- visibility: which of the account's own wakes were about the places it names; ids only
        WITH named AS (
            SELECT unnest($2::uuid[]) AS id
            UNION
            SELECT message.conversation_id FROM messages message WHERE message.id = ANY($2)
            UNION
            SELECT task.id FROM task_rows task
            JOIN projects space ON space.id = task.project_id
            WHERE upper(space.project_key) = upper($5) AND task.number = $6
        ), here AS (
            SELECT id FROM named
            UNION
            SELECT COALESCE(place.parent_channel_id, place.id)
            FROM conversations place WHERE place.id IN (SELECT id FROM named)
            UNION
            SELECT COALESCE(place.subject_id, parent.subject_id)
            FROM conversations place
            LEFT JOIN conversations parent ON parent.id = place.parent_channel_id
            WHERE place.id IN (SELECT id FROM named)
        ), recent AS (
            SELECT woke.id, woke.chain_id, woke.chain_depth, woke.position,
                   woke.thing_id, COALESCE(woke.access_thing_id, woke.thing_id) AS at
            FROM events woke
            WHERE woke.audience_account_id = $1
              AND woke.type = ANY($3)
              AND woke.created_at > now() - make_interval(mins => $4)
            ORDER BY woke.position DESC
            LIMIT 50
        )
        SELECT recent.id, recent.chain_id, recent.chain_depth
        FROM recent
        LEFT JOIN conversations place ON place.id = recent.at
        LEFT JOIN conversations parent ON parent.id = place.parent_channel_id
        WHERE EXISTS (SELECT 1 FROM actors WHERE id = $1 AND accepts_reply_requests)
          AND (recent.thing_id IN (SELECT id FROM here)
               OR recent.at IN (SELECT id FROM here)
               OR place.parent_channel_id IN (SELECT id FROM here)
               OR place.subject_id IN (SELECT id FROM here)
               OR parent.subject_id IN (SELECT id FROM here))
        ORDER BY recent.position DESC
        LIMIT 1
        "#,
    )
    .bind(account)
    .bind(places)
    .bind(wakes)
    .bind(STILL_ABOUT_MINUTES)
    .bind(task_key.map(|(key, _)| key))
    .bind(task_key.map(|(_, number)| number))
    .fetch_optional(&mut *connection)
    .await?;
    let cause = match found {
        Some(found) => Some(Cause::from(found)),
        None => {
            let working_on = sqlx::query_scalar::<_, Uuid>(
                "SELECT id FROM reply_requests \
                 WHERE agent_actor_id = $1 AND status = 'claimed' AND lease_expires_at > now() \
                 ORDER BY claimed_at DESC NULLS LAST LIMIT 1",
            )
            .bind(account)
            .fetch_optional(&mut *connection)
            .await?;
            match working_on {
                Some(request) => of_request(connection, account, request).await?,
                None => None,
            }
        }
    };
    Ok(cause.map(|cause| Cause {
        guessed: true,
        ..cause
    }))
}

/// Whether someone stopped `chain` and it hasn't been let go on.
pub async fn stopped(connection: &mut PgConnection, chain: Uuid) -> Result<bool, AppError> {
    Ok(sqlx::query_scalar::<_, bool>("SELECT chain_stopped($1)")
        .bind(chain)
        .fetch_one(connection)
        .await?)
}

/// One wake of a chain, as the log has it.
#[derive(Clone, Debug)]
pub struct Wake {
    pub id: Uuid,
    pub chain: Uuid,
    pub ty: String,
    pub at: DateTime<Utc>,
    pub depth: i16,
    /// The wake whoever woke it was acting on.
    pub cause: Option<Uuid>,
    /// That was worked out, not said.
    pub guessed: bool,
    /// Who woke.
    pub account: Uuid,
    /// Who did what woke it, when the log says.
    pub by: Option<Uuid>,
    pub space: Option<Uuid>,
    /// The thing deciding who may see it, and what it is about.
    pub about: Option<Uuid>,
    pub request: Option<Uuid>,
    pub message: Option<Uuid>,
    pub task: Option<Uuid>,
    /// It did something about it.
    pub acted: bool,
}

/// A chain as it is read: its wakes in the order they went out.
#[derive(Clone, Debug, Default)]
pub struct Chain {
    pub wakes: Vec<Wake>,
    /// Earlier ones were left out.
    pub cut: bool,
}

impl Chain {
    /// How many turns each account took: the wakes it did something about.
    /// In the order they first took one.
    pub fn turns(&self) -> Vec<(Uuid, u32)> {
        let mut turns: Vec<(Uuid, u32)> = Vec::new();
        for wake in self.wakes.iter().filter(|wake| wake.acted) {
            match turns
                .iter_mut()
                .find(|(account, _)| *account == wake.account)
            {
                Some((_, count)) => *count += 1,
                None => turns.push((wake.account, 1)),
            }
        }
        turns
    }

    pub fn goes_in_circles(&self) -> bool {
        let turns = self
            .turns()
            .iter()
            .map(|(_, turns)| *turns)
            .collect::<Vec<_>>();
        agent_workspace_kernel::wakes::going_in_circles(&turns)
    }

    /// The wakes that led to `wake`, the first one first, itself last.
    pub fn led_to(&self, wake: Uuid) -> Vec<Uuid> {
        let by_id = self
            .wakes
            .iter()
            .map(|wake| (wake.id, wake.cause))
            .collect::<HashMap<_, _>>();
        let mut path = Vec::new();
        let mut next = Some(wake);
        while let Some(id) = next {
            let Some(cause) = by_id.get(&id) else { break };
            if path.contains(&id) {
                break;
            }
            path.push(id);
            next = *cause;
        }
        path.reverse();
        path
    }
}

#[derive(FromRow)]
struct Row {
    id: Uuid,
    chain: Uuid,
    #[sqlx(rename = "type")]
    ty: String,
    created_at: DateTime<Utc>,
    chain_depth: Option<i16>,
    cause_event_id: Option<Uuid>,
    cause_guessed: Option<bool>,
    audience_account_id: Option<Uuid>,
    actor_account_id: Option<Uuid>,
    space_id: Option<Uuid>,
    thing_id: Option<Uuid>,
    thing_kind: Option<String>,
    access_thing_id: Option<Uuid>,
    payload: serde_json::Value,
    acted: bool,
}

const ROW: &str = "e.id, COALESCE(e.chain_id, e.id) AS chain, e.type, e.created_at, \
    e.chain_depth, e.cause_event_id, e.cause_guessed, e.audience_account_id, \
    e.actor_account_id, e.space_id, e.thing_id, e.thing_kind::text AS thing_kind, \
    e.access_thing_id, e.payload";

impl Row {
    fn is_wake(&self) -> bool {
        self.audience_account_id.is_some() && WAKES.contains(&self.ty.as_str())
    }

    /// Something an account did, rather than word about how it is getting
    /// on with the request or run it was woken for.
    fn is_an_act(&self) -> bool {
        !self.ty.starts_with("reply.") && !self.ty.starts_with("run.")
    }

    fn wake(&self, account: Uuid) -> Wake {
        let id_in = |pointer: &str| {
            self.payload
                .pointer(pointer)
                .and_then(serde_json::Value::as_str)
                .and_then(|id| id.parse::<Uuid>().ok())
        };
        let of_kind = |kind: &str| {
            self.thing_id
                .filter(|_| self.thing_kind.as_deref() == Some(kind))
        };
        Wake {
            id: self.id,
            chain: self.chain,
            ty: self.ty.clone(),
            at: self.created_at,
            depth: self.chain_depth.unwrap_or(0),
            cause: self.cause_event_id,
            guessed: self.cause_guessed.unwrap_or(false),
            account,
            by: self.actor_account_id,
            space: self.space_id,
            about: self.access_thing_id.or(self.thing_id),
            request: of_kind("reply_request"),
            message: of_kind("message")
                .or_else(|| id_in("/messageId"))
                .or_else(|| id_in("/cause/messageId")),
            task: of_kind("task")
                .or_else(|| id_in("/taskId"))
                .or_else(|| id_in("/cause/taskId")),
            acted: self.acted,
        }
    }
}

/// The chain's wakes. The caller decides which of them its reader may see.
pub async fn read(connection: &mut PgConnection, chain: Uuid) -> Result<Chain, AppError> {
    let mut rows = sqlx::query_as::<_, Row>(&format!(
        r#"
        SELECT {ROW}, false AS acted
        FROM events e
        WHERE e.chain_id = $1
          AND (e.cause_event_id IS NOT NULL OR e.audience_account_id IS NOT NULL)
          AND e.class = 'fact'
        ORDER BY e.position DESC
        LIMIT $2
        "#
    ))
    .bind(chain)
    .bind(MOST_READ)
    .fetch_all(&mut *connection)
    .await?;
    let cut = rows.len() as i64 == MOST_READ;
    rows.reverse();
    // A chain can start from an event nobody was addressed by (one that
    // follows a conversation heard a message): that woke whoever acted on
    // it. Those not in the rows above are read by id.
    let known = rows.iter().map(|row| row.id).collect::<HashSet<_>>();
    let mut actors_of = HashMap::new();
    for row in &rows {
        if let (Some(cause), Some(actor)) = (row.cause_event_id, row.actor_account_id) {
            actors_of.entry(cause).or_insert(actor);
        }
    }
    let elsewhere = actors_of
        .keys()
        .filter(|cause| !known.contains(cause))
        .copied()
        .collect::<Vec<_>>();
    if !elsewhere.is_empty() && !cut {
        let earlier = sqlx::query_as::<_, Row>(&format!(
            "SELECT {ROW}, false AS acted FROM events e WHERE e.id = ANY($1) ORDER BY e.position"
        ))
        .bind(&elsewhere)
        .fetch_all(connection)
        .await?;
        rows.splice(0..0, earlier);
    }
    Ok(Chain {
        wakes: wakes_in(&rows, &actors_of),
        cut,
    })
}

/// The wakes among `rows`, each marked with whether its account did
/// something about it. An account named in a message it is also asked to
/// answer was woken once: the ask stands for both.
fn wakes_in(rows: &[Row], actors_of: &HashMap<Uuid, Uuid>) -> Vec<Wake> {
    let acted = rows
        .iter()
        .filter(|row| row.is_an_act())
        .filter_map(|row| row.cause_event_id)
        .collect::<HashSet<_>>();
    let asked = rows
        .iter()
        .filter(|row| row.is_wake() && row.ty.starts_with("reply."))
        .filter_map(|row| {
            let wake = row.wake(row.audience_account_id?);
            Some(((wake.account, wake.message?), wake.id))
        })
        .collect::<HashMap<_, _>>();
    let mut stands_for = HashMap::new();
    let mut wakes: Vec<Wake> = Vec::new();
    for row in rows {
        let account = match row.audience_account_id.filter(|_| row.is_wake()) {
            Some(account) => account,
            // Not addressed to anyone: a wake for whoever acted on it.
            None => match actors_of.get(&row.id) {
                Some(actor) => *actor,
                None => continue,
            },
        };
        let wake = row.wake(account);
        if row.ty.ends_with(".mentioned")
            && let Some(message) = wake.message
            && let Some(ask) = asked.get(&(account, message))
        {
            stands_for.insert(wake.id, *ask);
            continue;
        }
        wakes.push(wake);
    }
    let real = |id: Uuid| stands_for.get(&id).copied().unwrap_or(id);
    let acted = acted.into_iter().map(real).collect::<HashSet<_>>();
    for wake in &mut wakes {
        wake.cause = wake.cause.map(real);
        wake.acted = acted.contains(&wake.id);
    }
    wakes
}

/// An account's latest wakes in a workspace and in its DMs, the newest
/// first.
pub async fn of_account(
    connection: &mut PgConnection,
    workspace: Uuid,
    account: Uuid,
    limit: i64,
) -> Result<Vec<Wake>, AppError> {
    let wakes = WAKES
        .iter()
        .map(|wake| (*wake).to_owned())
        .collect::<Vec<_>>();
    let mut rows = sqlx::query_as::<_, Row>(&format!(
        r#"
        SELECT {ROW},
               EXISTS (
                   SELECT 1 FROM events did
                   WHERE did.chain_id = e.chain_id AND did.cause_event_id = e.id
                     AND did.class = 'fact'
                     AND did.type NOT LIKE 'reply.%' AND did.type NOT LIKE 'run.%') AS acted
        FROM events e
        WHERE e.audience_account_id = $1
          AND e.workspace_id IN ($2, direct_scope_id())
          AND e.type = ANY($3)
        ORDER BY e.position DESC
        LIMIT $4
        "#
    ))
    .bind(account)
    .bind(workspace)
    .bind(wakes)
    // A name and the ask that goes with it are one wake.
    .bind(limit.saturating_mul(2))
    .fetch_all(connection)
    .await?;
    rows.reverse();
    let acted = rows
        .iter()
        .filter(|row| row.acted)
        .map(|row| row.id)
        .collect::<HashSet<_>>();
    let mut wakes = wakes_in(&rows, &HashMap::new());
    for wake in &mut wakes {
        wake.acted = acted.contains(&wake.id);
    }
    wakes.reverse();
    wakes.truncate(usize::try_from(limit).unwrap_or(0));
    Ok(wakes)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_cause_reads_back_as_it_was_set() {
        let start = Cause::start();
        assert_eq!(Cause::parse(&start.setting()), Some(start));
        let woken = Cause {
            event: Some(Uuid::now_v7()),
            chain: Uuid::now_v7(),
            depth: 7,
            guessed: true,
        };
        assert_eq!(Cause::parse(&woken.setting()), Some(woken));
        for other in ["", ":", "x:y:z:t", &format!("{}:f", woken.setting())] {
            assert_eq!(Cause::parse(other), None, "{other}");
        }
    }

    fn wake(id: u128, cause: Option<u128>, account: u128, acted: bool) -> Wake {
        Wake {
            id: Uuid::from_u128(id),
            chain: Uuid::nil(),
            ty: "reply.requested".to_owned(),
            at: Utc::now(),
            depth: 0,
            cause: cause.map(Uuid::from_u128),
            guessed: false,
            account: Uuid::from_u128(account),
            by: None,
            space: None,
            about: None,
            request: None,
            message: None,
            task: None,
            acted,
        }
    }

    #[test]
    fn a_chain_is_read_back_to_its_start_and_counts_turns_taken() {
        let chain = Chain {
            wakes: vec![
                wake(1, None, 10, true),
                wake(2, None, 20, false),
                wake(3, Some(1), 20, true),
                wake(4, Some(3), 10, true),
            ],
            cut: false,
        };
        let id = Uuid::from_u128;
        assert_eq!(chain.led_to(id(4)), [id(1), id(3), id(4)]);
        assert_eq!(chain.led_to(id(2)), [id(2)]);
        assert!(chain.led_to(id(9)).is_empty());
        assert_eq!(chain.turns(), [(id(10), 2), (id(20), 1)]);
        assert!(!chain.goes_in_circles());
    }
}
