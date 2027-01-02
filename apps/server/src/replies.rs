//! Reply requests: which accounts are asked to answer, how they claim the
//! work, and how they are woken up.
//!
//! - Who a message asks, and why, is one decision (`kernel::wakes::decide`)
//!   over each account's two settings: when it speaks up and who can ask
//!   it. The reason is stored on the request, and every transport only
//!   carries the request.
//! - A DM asks the other member for a required answer. In a group, a
//!   person's message asks every agent member for an optional one unless it
//!   names some; an answerer's message asks only who it names.
//! - A newer message never cancels an older request. Any post by the
//!   account closes the requests there it hasn't picked up; nobody picking
//!   one up lets it lapse (a day for a required one, an hour for others).
//! - Claiming starts a lease. A lapsed lease becomes "expired" and waits for
//!   a person to retry it, rather than being handed out again silently.

pub mod agents;
pub mod asker;
mod chains;
pub(crate) mod live;
pub mod ops;
pub(crate) mod place;
pub mod reach;
pub mod ready;
pub(crate) mod room;
pub(crate) mod working;

use std::{collections::BTreeSet, time::Duration};

use agent_workspace_kernel::wakes;
use axum::{Router, extract::State, http::header, response::IntoResponse, routing::get};
use rmcp::schemars;
use serde::{Deserialize, Serialize};
use sqlx::{FromRow, PgConnection, PgPool, Postgres, Transaction};
use tokio::sync::watch;
use uuid::Uuid;

use crate::{
    AppState,
    conversations::{ActorView, enqueue_event, lock_seen_conversation_for},
    error::AppError,
    events::{
        chain,
        notice::{Notice, ReplyRequestsUpdatedPayload},
    },
    policy::Action,
};

/// Replies allowed in a conversation, after a message that starts a chain,
/// before someone has to say Continue; the `replies.turn_allowance` setting
/// changes it per workspace or space (A2.8).
pub(crate) const TURN_ALLOWANCE: i32 = 40;
pub(crate) const LEASE_MINUTES: i32 = 15;
const WORKER_INTERVAL: Duration = Duration::from_secs(3);

pub fn router() -> Router<AppState> {
    Router::new().route("/agent-runner.md", get(runner_guide))
}

/// The runner contract (docs/agent-runner.md), for the people and agents
/// setting a runner up.
async fn runner_guide(State(state): State<AppState>) -> impl IntoResponse {
    let origin = state
        .config
        .public_origin
        .clone()
        .unwrap_or_else(|| format!("http://{}", state.config.server_addr));
    (
        [
            (header::CONTENT_TYPE, "text/markdown; charset=utf-8"),
            (header::CACHE_CONTROL, "public, max-age=300"),
        ],
        include_str!("../../../docs/agent-runner.md").replace("{origin}", &origin),
    )
}

/// A message that was just written, as seen by the reply rules.
pub(crate) struct NewMessage<'a> {
    pub project_id: Uuid,
    pub conversation_id: Uuid,
    /// Where the member list lives: the conversation itself, or the DM or
    /// group a thread belongs to.
    pub members_conversation_id: Uuid,
    /// The kind whose rules apply. A thread under a DM or group follows the
    /// DM or group rules.
    pub conversation_kind: &'a str,
    pub message_id: Uuid,
    pub author_actor_id: Uuid,
    pub mentioned_actor_ids: &'a [Uuid],
    /// A working note (AWD-220): it asks only the accounts it addresses.
    pub note: bool,
    /// The message this one answers, if any. A note addresses its author.
    pub reply_to_message_id: Option<Uuid>,
    /// Sent from the account's own sign-in, not through a connected app, a
    /// credential or a run. Only such a message opens a round in a casual
    /// room (AWD-269): what an app sends for a person is in the room and
    /// sets nobody going, so an agent that holds a person's connection
    /// can't keep a room talking by answering as them.
    pub by_hand: bool,
    /// Who asks, where that isn't the author: a person pressing Continue
    /// asks about another account's message. Who can ask is judged by them.
    pub asker: Option<Uuid>,
    /// What the sender wants of an agent that is at work here already.
    pub while_working: Option<WhileWorking>,
    /// A launch's own message to its runner: it never starts a launch.
    pub hand_off: bool,
}

/// What a message sent while an agent works is for (AWD-350). Left out, the
/// agent hears it as a follow-up and decides.
#[derive(Clone, Copy, Debug, Deserialize, Eq, PartialEq, Serialize, schemars::JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum WhileWorking {
    /// Take it into the work being done now.
    Steer,
    /// Answer it once that work is done.
    Queue,
}

impl WhileWorking {
    pub(crate) const fn key(self) -> &'static str {
        match self {
            Self::Steer => "steer",
            Self::Queue => "queue",
        }
    }
}

/// The loop limits that apply in a space: the deepest chain of asks
/// (`replies.max_chain_depth`) and the replies allowed before someone says
/// Continue (`replies.turn_allowance`).
struct Limits {
    max_chain_depth: i32,
    turn_allowance: i32,
}

async fn limits(
    connection: &mut PgConnection,
    project_id: Uuid,
    conversation_id: Uuid,
) -> Result<Limits, AppError> {
    // A DM or group is in no space: its workspace's settings apply.
    let read = async |connection: &mut PgConnection, key: &str| {
        if project_id == crate::spaces::DIRECT {
            crate::settings::direct_integer(connection, conversation_id, key).await
        } else {
            crate::settings::space_integer(connection, project_id, key).await
        }
    };
    Ok(Limits {
        max_chain_depth: read(&mut *connection, "replies.max_chain_depth")
            .await?
            .try_into()
            .unwrap_or(i32::MAX),
        turn_allowance: read(&mut *connection, "replies.turn_allowance")
            .await?
            .try_into()
            .unwrap_or(TURN_ALLOWANCE),
    })
}

/// How deep in a chain of asks a message is: one more than the deepest ask
/// its author is answering here (the one this message answered, or one
/// still open), and 0 when nobody asked them (a fresh start, whoever wrote
/// it). Mentions and replies by anyone ask, so this, not the kind of
/// account, is what ends a loop.
async fn chain_depth(
    connection: &mut PgConnection,
    message: &NewMessage<'_>,
) -> Result<i32, AppError> {
    Ok(sqlx::query_scalar::<_, i32>(
        r#"
        SELECT COALESCE(max(request.chain_depth)::integer + 1, 0)
        FROM reply_requests request
        WHERE request.agent_actor_id = $2
          AND (request.conversation_id = $1 OR request.thread_id = $1)
          AND (request.reply_message_id = $3 OR request.status IN ('pending', 'claimed'))
        "#,
    )
    .bind(message.conversation_id)
    .bind(message.author_actor_id)
    .bind(message.message_id)
    .fetch_one(connection)
    .await?)
}

/// Ask the right accounts to reply. Runs in the message's own transaction.
///
/// Who is asked is decided once, by `kernel::wakes::decide`, for every
/// account the message could ask: the members of a DM or group, the
/// accounts it names, and in a channel or thread everyone who works in the
/// space. Nobody is picked over another: each that hears a message judges
/// for itself (`crate::team`). The reason is stored on each request. Loops end by depth and
/// turns, never by who wrote it: a message that answers an ask is one
/// deeper than it, nothing past `replies.max_chain_depth` asks anyone,
/// every message past the start of a chain uses up a turn, and a fresh
/// start gives the turns back (A2.8).
pub(crate) async fn ask_for_replies(
    transaction: &mut Transaction<'_, Postgres>,
    message: NewMessage<'_>,
) -> Result<(), AppError> {
    let Some(place) = place_of(message.conversation_kind) else {
        return Ok(());
    };
    // A casual room (AWD-269) asks by its own rules, notes included: a few
    // of its agents notice after a person speaks. Not the threads under it.
    if message.conversation_kind == "group"
        && message.conversation_id == message.members_conversation_id
        && let Some(room) = room::load(transaction, message.conversation_id).await?
    {
        return room::message_written(transaction, &message, room).await;
    }
    let (depth, within_limits) = if message.note {
        // A note taps nobody in front of people, so it doesn't count turns.
        (0, true)
    } else {
        take_turn(transaction, &message).await?
    };
    let shape = shape_of(transaction, &message, place, depth == 0, within_limits).await?;
    let asked = decide_and_ask(transaction, &message, shape, depth).await?;
    // A run of its own would start now what was sent to wait its turn.
    let asked = if message.while_working == Some(WhileWorking::Queue) {
        let waiting = waiting_their_turn(transaction, message.message_id).await?;
        asked
            .into_iter()
            .filter(|entry| !waiting.contains(&entry.account))
            .collect()
    } else {
        asked
    };
    launch_asked(transaction, &message, &asked, depth).await?;
    notify(transaction, message.project_id, message.conversation_id).await
}

/// What the decision reads about the message.
async fn shape_of(
    connection: &mut PgConnection,
    message: &NewMessage<'_>,
    place: wakes::Place,
    fresh: bool,
    within_limits: bool,
) -> Result<wakes::Message, AppError> {
    let answers = author_answers(&mut *connection, message.author_actor_id).await?;
    let in_the_open = matches!(place, wakes::Place::Channel | wakes::Place::Thread)
        && message.project_id != crate::spaces::DIRECT;
    let names_anyone = !message.mentioned_actor_ids.is_empty();
    // Only what may be said to everyone asks for the rest.
    let (everyone_hears, just_answered, on_a_taken_task) =
        if in_the_open && fresh && !names_anyone && !message.note {
            let (just_answered, on_a_taken_task) = sqlx::query_as::<_, (bool, bool)>(
                r#"
                -- visibility: about the conversation the author just posted in; no text
                SELECT EXISTS (
                    SELECT 1 FROM reply_requests answered
                    WHERE answered.agent_actor_id = $2
                      AND (answered.conversation_id = $1 OR answered.thread_id = $1)
                      AND answered.status IN ('replied', 'passed')
                      AND answered.updated_at > now() - make_interval(mins => $3)
                ), EXISTS (
                    SELECT 1 FROM conversations place
                    LEFT JOIN conversations parent
                      ON parent.id = place.parent_channel_id AND parent.kind = 'comments'
                    JOIN task_rows task ON task.id = COALESCE(parent.subject_id, place.subject_id)
                    LEFT JOIN work_item_claims claim
                      ON claim.work_item_id = task.id AND claim.expires_at > now()
                    WHERE place.id = $1
                      AND COALESCE(parent.subject_kind, place.subject_kind) = 'task'
                      AND (task.assignee_actor_id <> $2 OR task.delegate_actor_id <> $2
                           OR claim.actor_id <> $2)
                )
                "#,
            )
            .bind(message.conversation_id)
            .bind(message.author_actor_id)
            .bind(STILL_ANSWERING_MINUTES)
            .fetch_one(&mut *connection)
            .await?;
            (
                crate::settings::space_flag(connection, message.project_id, "team.messages")
                    .await?,
                just_answered,
                on_a_taken_task,
            )
        } else {
            (in_the_open, false, false)
        };
    Ok(wakes::Message {
        place,
        note: message.note,
        fresh,
        within_limits,
        author_answers: answers,
        asker_answers: answers,
        names_anyone,
        by_hand: message.by_hand,
        just_answered,
        everyone_hears,
        on_a_taken_task,
        stopped: {
            let cause = chain::current(&mut *connection).await?;
            chain::stopped(connection, cause.chain).await?
        },
    })
}

/// How long after an agent answered somewhere what it posts there still
/// carries that on, rather than starting something everyone hears.
const STILL_ANSWERING_MINUTES: i32 = 10;

/// The accounts a message waits for: asked, and to be told once what they
/// do here now is done.
async fn waiting_their_turn(
    transaction: &mut Transaction<'_, Postgres>,
    message_id: Uuid,
) -> Result<Vec<Uuid>, AppError> {
    Ok(sqlx::query_scalar::<_, Uuid>(
        "SELECT agent_actor_id FROM reply_requests \
         WHERE message_id = $1 AND while_working = 'queue' AND woken_at IS NULL",
    )
    .bind(message_id)
    .fetch_all(&mut **transaction)
    .await?)
}

/// The rules for a kind of conversation, or `None` where nobody is asked.
fn place_of(kind: &str) -> Option<wakes::Place> {
    match kind {
        "dm" => Some(wakes::Place::Dm),
        "group" => Some(wakes::Place::Group),
        "channel" => Some(wakes::Place::Channel),
        "thread" => Some(wakes::Place::Thread),
        _ => None,
    }
}

/// Count the message against the conversation's turns: a fresh start gives
/// them back, a message deeper in a chain uses one. Gives its depth and
/// whether it may still ask anyone.
async fn take_turn(
    transaction: &mut Transaction<'_, Postgres>,
    message: &NewMessage<'_>,
) -> Result<(i32, bool), AppError> {
    let limits = limits(transaction, message.project_id, message.conversation_id).await?;
    let depth = chain_depth(transaction, message).await?;
    if depth == 0 {
        sqlx::query("UPDATE conversations SET agent_turns_remaining = $2 WHERE id = $1")
            .bind(message.conversation_id)
            .bind(limits.turn_allowance)
            .execute(&mut **transaction)
            .await?;
        return Ok((0, true));
    }
    let remaining = sqlx::query_scalar::<_, i32>(
        r#"
        UPDATE conversations
        SET agent_turns_remaining = GREATEST(agent_turns_remaining - 1, 0)
        WHERE id = $1
        RETURNING agent_turns_remaining
        "#,
    )
    .bind(message.conversation_id)
    .fetch_one(&mut **transaction)
    .await?;
    // Past either limit the chain waits for someone to start afresh or say
    // Continue.
    Ok((depth, remaining > 0 && depth < limits.max_chain_depth))
}

/// Whether the author takes reply requests itself: an answerer's message
/// asks fewer accounts than a person's (`kernel::wakes`).
pub(crate) async fn author_answers(
    connection: &mut PgConnection,
    author: Uuid,
) -> Result<bool, AppError> {
    Ok(
        sqlx::query_scalar::<_, bool>("SELECT accepts_reply_requests FROM actors WHERE id = $1")
            .bind(author)
            .fetch_optional(connection)
            .await?
            .unwrap_or(false),
    )
}

/// One account the decision was made for.
#[derive(Clone, Copy, Debug)]
pub(crate) struct Considered {
    pub account: Uuid,
    pub outcome: wakes::Outcome,
    /// The same decision for starting a run on the account's host: an agent
    /// a host runs answers by a run, not by claiming a request, so whether
    /// it takes requests doesn't stop a run.
    pub starts: wakes::Outcome,
    /// This channel or thread was set to have it hear everything here.
    listed: bool,
}

impl Considered {
    fn new(account: Uuid, shape: &wakes::Message, candidate: &wakes::Candidate) -> Self {
        Self {
            account,
            outcome: wakes::decide(shape, candidate),
            starts: wakes::decide(
                shape,
                &wakes::Candidate {
                    takes_requests: true,
                    ..*candidate
                },
            ),
            listed: candidate.joins_in_here == Some(true),
        }
    }
}

/// The accounts a message could ask, before any rule: the members of a DM
/// or group, or in a channel or thread everyone who works in the space (only
/// those it names, when it names someone). A note looks at those it names and
/// the author of the message it answers.
async fn candidate_accounts(
    transaction: &mut Transaction<'_, Postgres>,
    message: &NewMessage<'_>,
    place: wakes::Place,
) -> Result<Vec<Uuid>, AppError> {
    let mut accounts = message.mentioned_actor_ids.to_vec();
    if message.note {
        if let Some(answered) = message.reply_to_message_id {
            accounts.extend(
                sqlx::query_scalar::<_, Uuid>(
                    r#"
                    -- visibility: the author of a message in the conversation the sender just posted in
                    SELECT author_actor_id FROM messages
                    WHERE id = $1 AND conversation_id = $2 AND removed_at IS NULL
                    "#,
                )
                .bind(answered)
                .bind(message.conversation_id)
                .fetch_optional(&mut **transaction)
                .await?,
            );
        }
    } else if matches!(place, wakes::Place::Dm | wakes::Place::Group) {
        accounts.extend(
            sqlx::query_scalar::<_, Uuid>(
                "SELECT actor_id FROM conversation_members WHERE conversation_id = $1",
            )
            .bind(message.members_conversation_id)
            .fetch_all(&mut **transaction)
            .await?,
        );
    } else if message.mentioned_actor_ids.is_empty() {
        accounts.extend(
            sqlx::query_scalar::<_, Uuid>(
                r#"
                SELECT membership.actor_id
                FROM project_memberships membership
                JOIN actors actor ON actor.id = membership.actor_id
                WHERE membership.project_id = $1 AND membership.enabled
                  AND actor.status = 'active'
                  AND (actor.accepts_reply_requests
                       -- One only a host starts, where this place lists it.
                       OR EXISTS (SELECT 1 FROM conversation_agent_settings setting
                                  WHERE setting.conversation_id = $2 AND setting.joins_in
                                    AND setting.account_id = actor.id))
                "#,
            )
            .bind(message.project_id)
            .bind(message.conversation_id)
            .fetch_all(&mut **transaction)
            .await?,
        );
    }
    accounts.sort_unstable();
    accounts.dedup();
    Ok(accounts)
}

#[derive(FromRow)]
struct CandidateRow {
    id: Uuid,
    active: bool,
    takes_requests: bool,
    can_see: bool,
    works_here: bool,
    answers_its_message: bool,
    working_in_thread: bool,
    has_the_task: bool,
    stepped_out: bool,
    joins_in_here: Option<bool>,
    speaks_up: String,
    who_can_ask: String,
    sender_manages_it: bool,
    sender_chosen: bool,
}

/// What the decision reads about each account, in one query.
pub(crate) async fn candidates(
    connection: &mut PgConnection,
    message: &NewMessage<'_>,
    place: wakes::Place,
    accounts: &[Uuid],
) -> Result<Vec<(Uuid, wakes::Candidate)>, AppError> {
    if accounts.is_empty() {
        return Ok(Vec::new());
    }
    let rows = sqlx::query_as::<_, CandidateRow>(
        r#"
        SELECT actor.id,
               actor.status = 'active' AS active,
               actor.accepts_reply_requests AS takes_requests,
               conversation_visible_to($2, actor.id) AS can_see,
               CASE WHEN $4 THEN EXISTS (
                        SELECT 1 FROM conversation_members member
                        WHERE member.conversation_id = $3 AND member.actor_id = actor.id)
                    ELSE EXISTS (
                        SELECT 1 FROM project_memberships membership
                        WHERE membership.project_id = $5 AND membership.actor_id = actor.id
                          AND membership.enabled)
               END AS works_here,
               EXISTS (
                   SELECT 1 FROM messages answered
                   WHERE answered.id = $7 AND answered.conversation_id = $2
                     AND answered.author_actor_id = actor.id AND answered.removed_at IS NULL
               ) OR (NOT $11 AND EXISTS (
                   -- The answer to what it asked, here or from the channel.
                   -- In a channel an answer quotes what it answers.
                   SELECT 1 FROM reply_requests request
                   JOIN messages asked ON asked.id = request.message_id
                   WHERE request.reply_message_id = $9
                     AND asked.author_actor_id = actor.id
               )) OR ($11 AND $7 IS NULL AND EXISTS (
                   -- In a channel, what someone writes right after it
                   -- answered them there: it carries that on.
                   SELECT 1 FROM messages said
                   CROSS JOIN LATERAL (
                       SELECT entry.message_id FROM conversation_entries entry
                       WHERE entry.conversation_id = $2 AND entry.message_id <> $9
                         AND entry.sequence < (SELECT this.sequence FROM conversation_entries this
                                               WHERE this.message_id = $9)
                       ORDER BY entry.sequence DESC LIMIT 1
                   ) before
                   JOIN reply_requests request ON request.reply_message_id = before.message_id
                   JOIN messages answer ON answer.id = before.message_id
                   JOIN messages asked ON asked.id = request.message_id
                   WHERE said.id = $9 AND request.agent_actor_id = actor.id
                     AND asked.author_actor_id = said.author_actor_id
                     AND answer.removed_at IS NULL
                     AND answer.created_at > said.created_at - make_interval(mins => $12)
               )) AS answers_its_message,
               $8 AND (
                   EXISTS (
                       SELECT 1 FROM reply_requests request
                       WHERE request.agent_actor_id = actor.id
                         AND (request.conversation_id = $2 OR request.thread_id = $2)
                         AND request.status IN ('pending', 'claimed'))
                   OR actor.id IN (
                       SELECT recent.author_actor_id FROM (
                           SELECT message.author_actor_id
                           FROM conversation_entries entry
                           JOIN messages message ON message.id = entry.message_id
                           WHERE entry.conversation_id = $2 AND message.id <> $9
                             AND message.removed_at IS NULL
                           ORDER BY entry.sequence DESC
                           LIMIT $10
                       ) recent)
               ) AS working_in_thread,
               $8 AND EXISTS (
                   SELECT 1 FROM conversations place
                   LEFT JOIN conversations parent
                     ON parent.id = place.parent_channel_id AND parent.kind = 'comments'
                   JOIN task_rows task ON task.id = COALESCE(parent.subject_id, place.subject_id)
                   LEFT JOIN work_item_claims claim
                     ON claim.work_item_id = task.id AND claim.expires_at > now()
                   WHERE place.id = $2
                     AND COALESCE(parent.subject_kind, place.subject_kind) = 'task'
                     AND actor.id IN (task.assignee_actor_id, task.delegate_actor_id,
                                      claim.actor_id)
               ) AS has_the_task,
               -- The last thing it did about this thread was to step out of
               -- it; being named and answering brings it back.
               $8 AND COALESCE((
                   SELECT latest.stepped_out FROM reply_requests latest
                   WHERE latest.agent_actor_id = actor.id
                     AND (latest.conversation_id = $2 OR latest.thread_id = $2
                          OR latest.message_id = (SELECT place.origin_message_id
                                                  FROM conversations place WHERE place.id = $2))
                   ORDER BY latest.created_at DESC LIMIT 1), false) AS stepped_out,
               setting.joins_in AS joins_in_here,
               actor.speaks_up,
               actor.who_can_ask,
               -- Who manages it, as `access::may_manage_account` says: its
               -- owner, a named manager, or for one a workspace owns,
               -- whoever manages every agent there.
               (actor.owner_account_id IS NOT DISTINCT FROM $6 OR EXISTS (
                   -- A named manager still holding `agents.manage` in a
                   -- workspace the agent is in.
                   SELECT 1 FROM account_managers manager
                   JOIN organization_memberships agent_in
                     ON agent_in.actor_id = manager.account_id
                   JOIN organization_memberships holder
                     ON holder.organization_id = agent_in.organization_id
                    AND holder.actor_id = manager.manager_account_id AND holder.enabled
                    AND role_allows(holder.role, holder.role_id, 'agents.manage')
                   WHERE manager.account_id = actor.id AND manager.manager_account_id = $6
               ) OR EXISTS (
                   SELECT 1 FROM organization_memberships holder
                   WHERE holder.organization_id = actor.owner_workspace_id
                     AND holder.actor_id = $6 AND holder.enabled
                     AND role_allows(holder.role, holder.role_id, 'agents.manage_any')
               )) AS sender_manages_it,
               EXISTS (
                   SELECT 1 FROM account_askers chosen
                   WHERE chosen.account_id = actor.id AND chosen.asker_account_id = $6
               ) AS sender_chosen
        FROM actors actor
        LEFT JOIN conversation_agent_settings setting
          ON setting.conversation_id = $2 AND setting.account_id = actor.id
        WHERE actor.id = ANY($1)
        ORDER BY actor.id
        "#,
    )
    .bind(accounts)
    .bind(message.conversation_id)
    .bind(message.members_conversation_id)
    .bind(matches!(place, wakes::Place::Dm | wakes::Place::Group))
    .bind(message.project_id)
    .bind(message.asker.unwrap_or(message.author_actor_id))
    // A quote says who it is for where nobody else would: in a note, and in
    // a channel.
    .bind(
        message
            .reply_to_message_id
            .filter(|_| message.note || place == wakes::Place::Channel),
    )
    .bind(place == wakes::Place::Thread)
    .bind(message.message_id)
    .bind(FOLLOW_UP_WINDOW)
    .bind(place == wakes::Place::Channel)
    .bind(CARRIES_ON_MINUTES)
    .fetch_all(connection)
    .await?;
    Ok(rows
        .into_iter()
        .map(|row| {
            (
                row.id,
                wakes::Candidate {
                    is_author: row.id == message.author_actor_id,
                    active: row.active,
                    takes_requests: row.takes_requests,
                    can_see: row.can_see,
                    works_here: row.works_here,
                    named: message.mentioned_actor_ids.contains(&row.id),
                    answers_its_message: row.answers_its_message,
                    working_in_thread: row.working_in_thread,
                    has_the_task: row.has_the_task,
                    stepped_out: row.stepped_out,
                    joins_in_here: row.joins_in_here,
                    speaks_up: wakes::SpeaksUp::parse(&row.speaks_up).unwrap_or_default(),
                    who_can_ask: wakes::WhoCanAsk::parse(&row.who_can_ask).unwrap_or_default(),
                    sender_manages_it: row.sender_manages_it,
                    sender_chosen: row.sender_chosen,
                },
            )
        })
        .collect())
}

/// Decide for every account the message could ask, and ask those the
/// decision picks. Gives what was decided for each.
async fn decide_and_ask(
    transaction: &mut Transaction<'_, Postgres>,
    message: &NewMessage<'_>,
    shape: wakes::Message,
    depth: i32,
) -> Result<Vec<Considered>, AppError> {
    let accounts = candidate_accounts(transaction, message, shape.place).await?;
    let considered = candidates(transaction, message, shape.place, &accounts)
        .await?
        .into_iter()
        .map(|(account, candidate)| Considered::new(account, &shape, &candidate))
        .collect::<Vec<_>>();
    insert_requests(transaction, message, &considered, depth).await?;
    Ok(considered)
}

/// What the decision says about one account and a message already sent,
/// on the facts as they are now: "Why didn't it answer?". `None` where
/// nobody is asked about this kind of conversation.
pub(crate) async fn explain(
    connection: &mut PgConnection,
    message: &NewMessage<'_>,
    account: Uuid,
) -> Result<Option<wakes::Outcome>, AppError> {
    let Some(place) = place_of(message.conversation_kind) else {
        return Ok(None);
    };
    let (fresh, within_limits) = if message.note {
        (true, true)
    } else {
        let limits = limits(
            &mut *connection,
            message.project_id,
            message.conversation_id,
        )
        .await?;
        let depth = chain_depth(&mut *connection, message).await?;
        // The turn allowance as it stands: a chain that used it up waits for
        // a new message or Continue (`take_turn`). It is this message's
        // only while nothing was said after it (a working note doesn't
        // count); a later reply has moved the counter, so an older message
        // isn't judged by it.
        let turns_left = depth == 0
            || sqlx::query_scalar::<_, i32>(
                "SELECT conversation.agent_turns_remaining FROM conversations conversation \
                 WHERE conversation.id = $1 AND NOT EXISTS ( \
                   SELECT 1 FROM messages later JOIN messages this ON this.id = $2 \
                   WHERE later.conversation_id = $1 AND later.created_at > this.created_at \
                     AND later.register = 'message') \
                 -- visibility: the conversation whose message the caller can see\n",
            )
            .bind(message.conversation_id)
            .bind(message.message_id)
            .fetch_optional(&mut *connection)
            .await?
            .is_none_or(|remaining| remaining > 0);
        (depth == 0, turns_left && depth < limits.max_chain_depth)
    };
    let mut shape = shape_of(&mut *connection, message, place, fresh, within_limits).await?;
    // The message's own chain, not the one of whoever asks about it.
    shape.stopped = match chain::of_message(&mut *connection, message.message_id).await? {
        Some(cause) => chain::stopped(&mut *connection, cause.chain).await?,
        None => false,
    };
    Ok(candidates(connection, message, place, &[account])
        .await?
        .first()
        .map(|(_, candidate)| wakes::decide(&shape, candidate)))
}

/// Start the agents a host runs that the message asked directly (a DM, a
/// name, a note), as a tag does (A8, A1.25), or that this place was set to
/// have hear everything. A run is work on someone's machine, so what names
/// nobody starts none by itself: agents that are connected hear it, and can
/// name one that needs a run. Only a fresh message starts runs. A built-in worker is started only by a name in a
/// channel or thread.
async fn launch_asked(
    transaction: &mut Transaction<'_, Postgres>,
    message: &NewMessage<'_>,
    considered: &[Considered],
    depth: i32,
) -> Result<(), AppError> {
    if depth != 0 || message.hand_off {
        return Ok(());
    }
    let in_channel = matches!(message.conversation_kind, "channel" | "thread");
    let mut named = Vec::new();
    let mut hosts_only = Vec::new();
    for entry in considered {
        let wakes::Outcome::Ask { because, .. } = entry.starts else {
            continue;
        };
        match because {
            wakes::Because::Named if in_channel && !message.note => named.push(entry.account),
            wakes::Because::Direct | wakes::Because::Named | wakes::Because::Note => {
                hosts_only.push(entry.account)
            }
            wakes::Because::JoinsIn if entry.listed => hosts_only.push(entry.account),
            _ => {}
        }
    }
    for (accounts, only_hosts) in [(named, false), (hosts_only, true)] {
        if !accounts.is_empty() {
            crate::launch::queue_tag_launches(
                transaction,
                message.project_id,
                message.conversation_id,
                message.message_id,
                &accounts,
                only_hosts,
            )
            .await?;
        }
    }
    Ok(())
}

/// Ask the accounts newly @mentioned by editing a message. Nothing is
/// superseded and turns don't change; the edit is as deep in its chain as a
/// new message from its author would be. Only the newly named are looked
/// at: everyone else was decided for when it was sent.
pub(crate) async fn ask_after_edit(
    transaction: &mut Transaction<'_, Postgres>,
    message: NewMessage<'_>,
) -> Result<(), AppError> {
    let Some(place) = place_of(message.conversation_kind) else {
        return Ok(());
    };
    if message.mentioned_actor_ids.is_empty() {
        return Ok(());
    }
    // In a casual room an edit asks nobody: only a new message from a
    // person sets its agents going.
    if message.conversation_kind == "group"
        && message.conversation_id == message.members_conversation_id
        && room::load(transaction, message.conversation_id)
            .await?
            .is_some()
    {
        return Ok(());
    }
    let (depth, within_limits) = if message.note {
        (0, true)
    } else {
        let limits = limits(transaction, message.project_id, message.conversation_id).await?;
        let depth = chain_depth(transaction, &message).await?;
        (depth, depth < limits.max_chain_depth)
    };
    let shape = shape_of(transaction, &message, place, depth == 0, within_limits).await?;
    let considered = candidates(transaction, &message, place, message.mentioned_actor_ids)
        .await?
        .into_iter()
        .map(|(account, candidate)| Considered::new(account, &shape, &candidate))
        .collect::<Vec<_>>();
    insert_requests(transaction, &message, &considered, depth).await?;
    // A name added to a working note starts an agent a host runs, as the
    // same name in a new note would; an edited message only asks. Each
    // launch is one per message and agent, so nobody is started twice.
    if message.note {
        launch_asked(transaction, &message, &considered, depth).await?;
    }
    notify(transaction, message.project_id, message.conversation_id).await
}

/// How many of a thread's latest messages count when deciding which agents are
/// still part of it.
const FOLLOW_UP_WINDOW: i64 = 20;
/// How long after an agent answered in a channel the next thing its asker
/// writes there is still about that.
const CARRIES_ON_MINUTES: i32 = 30;

/// Make a request for each account the decision asked, waking it, and give
/// how many were made. An account already asked about this message keeps
/// the request it has, whatever its status.
///
/// A newer message never cancels an older request: each stays open until
/// the account answers, passes or posts here (any post closes its
/// requests, `close_answered`), or it lapses. Outside a channel's own
/// timeline (where each tag gets its own thread), when the account already
/// has a request open here, the new one says which it follows, and it is
/// woken again only when it is working on that one or this one asks more of
/// it, so a busy group doesn't start it once per message. In a channel's own
/// timeline the same holds for what names nobody, until the first is picked
/// up: whoever claims it reads what was said since with it.
async fn insert_requests(
    transaction: &mut Transaction<'_, Postgres>,
    message: &NewMessage<'_>,
    considered: &[Considered],
    depth: i32,
) -> Result<usize, AppError> {
    let asked = considered
        .iter()
        .filter_map(|entry| match entry.outcome {
            wakes::Outcome::Ask { required, because } => Some((entry.account, required, because)),
            wakes::Outcome::Skip(_) => None,
        })
        .collect::<Vec<_>>();
    if asked.is_empty() {
        return Ok(0);
    }
    // A2.10: a required request is due to be picked up within the space's
    // claim window; the sweep marks it unresponsive after that.
    let claim_window = crate::settings::space_integer(
        transaction,
        message.project_id,
        "replies.claim_window_seconds",
    )
    .await?;
    let mut made = 0;
    for (agent, required, because) in asked {
        let inserted = sqlx::query_as::<_, (Uuid, Option<Uuid>, Option<String>, bool)>(
            r#"
            WITH open AS (
                SELECT open.id, open.status, open.required FROM reply_requests open
                WHERE open.agent_actor_id = $5
                  AND CASE WHEN $11
                           THEN (open.conversation_id = $3 OR open.thread_id = $3)
                                AND open.status IN ('pending', 'claimed')
                           ELSE $10 = 'joins_in' AND open.asked_because = 'joins_in'
                                AND open.conversation_id = $3 AND open.status = 'pending'
                      END
                  AND open.message_id <> $4
                ORDER BY (open.status = 'claimed') DESC, open.created_at DESC
                LIMIT 1
            )
            INSERT INTO reply_requests (
                id, project_id, conversation_id, message_id, agent_actor_id,
                required, mentioned, chain_depth, claim_due_at, follows_request_id,
                asked_because, while_working
            )
            VALUES (
                $1, NULLIF($2, direct_scope_id()), $3, $4, $5, $6, $7, $8,
                -- One that waits its turn is due once it is told (`tell_waiting`).
                CASE WHEN $6 AND NOT (EXISTS (SELECT 1 FROM open) AND $12::text IS NOT DISTINCT FROM 'queue')
                     THEN now() + make_interval(secs => $9) END,
                (SELECT id FROM open), $10,
                CASE WHEN EXISTS (SELECT 1 FROM open) THEN $12::text END
            )
            ON CONFLICT (message_id, agent_actor_id) DO NOTHING
            RETURNING id, follows_request_id, (SELECT status FROM open),
                      COALESCE((SELECT required FROM open), false)
            "#,
        )
        .bind(Uuid::now_v7())
        .bind(message.project_id)
        .bind(message.conversation_id)
        .bind(message.message_id)
        .bind(agent)
        .bind(required)
        .bind(message.mentioned_actor_ids.contains(&agent))
        .bind(i16::try_from(depth).unwrap_or(i16::MAX))
        .bind(claim_window as f64)
        .bind(because.key())
        // A tag in a channel is answered in a thread of its own, so it
        // queues behind nothing; elsewhere answers land in one place.
        .bind(message.conversation_kind != "channel")
        .bind(message.while_working.map(WhileWorking::key))
        .fetch_optional(&mut **transaction)
        .await?;
        let Some((request_id, follows, open_status, open_required)) = inserted else {
            continue;
        };
        made += 1;
        let wakeup = match open_status.as_deref() {
            // It waits its turn: told when what is open here has ended.
            Some(_) if message.while_working == Some(WhileWorking::Queue) => None,
            // Working here already: it hears the follow-up.
            Some("claimed") => Some(Wakeup::FollowUp),
            // A wake is out already that it hasn't picked up; only a
            // stronger ask wakes it again.
            Some(_) if open_required || !required => None,
            _ => Some(Wakeup::Requested),
        };
        debug_assert!(follows.is_some() == open_status.is_some());
        if let Some(wakeup) = wakeup {
            wake(
                transaction,
                message.project_id,
                message.conversation_id,
                agent,
                request_id,
                wakeup,
            )
            .await?;
        }
    }
    Ok(made)
}

/// Any post closes the author's own requests here that it hasn't picked
/// up: it spoke here, so nothing waits on it any more. A claimed request is
/// left to its claim: the work goes on until `reply_send` says it is done
/// (status messages in between must not end it). The caller leaves out
/// working notes and interim messages. Runs in the message's transaction,
/// before the message asks anyone, so its depth still counts the asks it
/// answered (`chain_depth` reads `reply_message_id`).
pub(crate) async fn close_answered(
    transaction: &mut Transaction<'_, Postgres>,
    author: Uuid,
    conversation_id: Uuid,
    message_id: Uuid,
) -> Result<(), AppError> {
    let closed = sqlx::query_as::<_, (Uuid, Uuid, Uuid, Option<Uuid>)>(
        r#"
        UPDATE reply_requests
        SET status = 'replied', reply_message_id = $3, lease_expires_at = NULL,
            updated_at = now()
        WHERE agent_actor_id = $1
          AND (conversation_id = $2 OR thread_id = $2)
          AND status = 'pending'
          AND message_id <> $3
          -- One queued to be answered next still waits for its turn.
          AND (while_working IS DISTINCT FROM 'queue' OR woken_at IS NOT NULL)
        RETURNING id, COALESCE(project_id, direct_scope_id()), conversation_id, thread_id
        "#,
    )
    .bind(author)
    .bind(conversation_id)
    .bind(message_id)
    .fetch_all(&mut **transaction)
    .await?;
    if !closed.is_empty() {
        crate::external_agents::hello::answered(transaction, author).await?;
    }
    let mut places = BTreeSet::new();
    for (request_id, project_id, conversation_id, thread_id) in closed {
        // What waited behind it has its turn, unless a claim still holds it.
        wake_queued(transaction, author, request_id).await?;
        places.insert((project_id, conversation_id, thread_id));
    }
    for (project_id, conversation_id, thread_id) in places {
        notify_request(transaction, project_id, conversation_id, thread_id).await?;
    }
    Ok(())
}

/// Which open reply requests `withdraw_requests` takes back.
pub(crate) enum Withdraw<'a> {
    /// Every request about one message, for example because it was removed.
    Message {
        conversation_id: Uuid,
        message_id: Uuid,
    },
    /// These agents' requests in a group and the threads under it that
    /// `editor_actor_id` can see, for example because they left the group.
    AgentsInGroup {
        group_id: Uuid,
        agent_actor_ids: &'a [Uuid],
        editor_actor_id: Uuid,
    },
}

/// The only way reply requests are withdrawn. Every open request the filter
/// matches (pending, claimed, expired or released) becomes superseded, with
/// `reason` in plain words, so it can't be answered (`complete_with_reply`
/// needs a claim), handed out, or retried (`retry_request` takes only
/// expired or released ones). Answered requests keep 'replied'. Browsers
/// watching each affected conversation are told once. Returns how many were
/// withdrawn.
///
/// The caller holds the conversation's lock, taken through a helper that
/// checks `conversation_visible_to` (the lock order is the conversation, then
/// these rows).
pub(crate) async fn withdraw_requests(
    transaction: &mut Transaction<'_, Postgres>,
    filter: Withdraw<'_>,
    reason: &str,
) -> Result<i64, AppError> {
    let withdrawn = match filter {
        Withdraw::Message {
            conversation_id,
            message_id,
        } => {
            sqlx::query_as::<_, (Uuid, Uuid, Uuid, Uuid)>(
                r#"
                UPDATE reply_requests
                SET status = 'superseded', lease_expires_at = NULL, reason = $3,
                    updated_at = now()
                WHERE conversation_id = $1
                  AND message_id = $2
                  AND status IN ('pending', 'claimed', 'expired', 'released')
                RETURNING COALESCE(project_id, direct_scope_id()), conversation_id,
                          id, agent_actor_id
                "#,
            )
            .bind(conversation_id)
            .bind(message_id)
            .bind(reason)
            .fetch_all(&mut **transaction)
            .await?
        }
        Withdraw::AgentsInGroup {
            group_id,
            agent_actor_ids,
            editor_actor_id,
        } => {
            sqlx::query_as::<_, (Uuid, Uuid, Uuid, Uuid)>(
                r#"
                UPDATE reply_requests request
                SET status = 'superseded', lease_expires_at = NULL, reason = $4,
                    updated_at = now()
                FROM conversations conversation
                WHERE conversation.id = request.conversation_id
                  AND (conversation.id = $1
                       OR (conversation.parent_channel_id = $1 AND conversation.kind = 'thread'))
                  AND conversation_visible_to(conversation.id, $3)
                  AND request.agent_actor_id = ANY($2)
                  AND request.status IN ('pending', 'claimed', 'expired', 'released')
                RETURNING COALESCE(request.project_id, direct_scope_id()), request.conversation_id,
                          request.id, request.agent_actor_id
                "#,
            )
            .bind(group_id)
            .bind(agent_actor_ids)
            .bind(editor_actor_id)
            .bind(reason)
            .fetch_all(&mut **transaction)
            .await?
        }
    };
    let count = i64::try_from(withdrawn.len()).unwrap_or(i64::MAX);
    let mut conversations = BTreeSet::new();
    for (project_id, conversation_id, request_id, agent) in withdrawn {
        // An ask held back behind a withdrawn one is told now. (An agent
        // taken out of a group has nothing left here to be told.)
        wake_queued(transaction, agent, request_id).await?;
        conversations.insert((project_id, conversation_id));
    }
    for (project_id, conversation_id) in conversations {
        notify(transaction, project_id, conversation_id).await?;
    }
    Ok(count)
}

/// What a wakeup tells the agent happened to a reply request.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Wakeup {
    /// Someone asked the agent for a reply.
    Requested,
    /// A person followed up in a thread where the agent is working; the
    /// request names the claim it follows.
    FollowUp,
    /// A person pressed Stop.
    Cancelled,
}

impl Wakeup {
    fn event_type(self) -> &'static crate::events::EventType {
        match self {
            Self::Requested => &crate::events::catalog::REPLY_REQUESTED,
            Self::FollowUp => &crate::events::catalog::REPLY_FOLLOWUP,
            Self::Cancelled => &crate::events::catalog::REPLY_CANCELLED,
        }
    }
}

/// A reply request as its wake tells of it.
#[derive(FromRow)]
struct Told {
    thread_id: Option<Uuid>,
    message_id: Uuid,
    generation: i32,
    follows_request_id: Option<Uuid>,
    required: bool,
    while_working: Option<String>,
    cause_event_id: Option<Uuid>,
    cause_chain_id: Option<Uuid>,
    cause_depth: Option<i16>,
    cause_guessed: Option<bool>,
}

impl Told {
    /// What the message it asks about was written in answer to. Kept when it
    /// was asked: the wake itself may go out later, in the call of whoever
    /// let go of what it waited behind (`wake_queued`).
    fn cause(&self) -> Option<chain::Cause> {
        Some(chain::Cause {
            event: self.cause_event_id,
            chain: self.cause_chain_id?,
            depth: self.cause_depth.unwrap_or(0),
            guessed: self.cause_guessed.unwrap_or(false),
        })
    }
}

/// Tells the agent what happened to a reply request: one event heard by
/// that agent alone, which its connections read or are pushed (A2.5).
pub(crate) async fn wake(
    transaction: &mut Transaction<'_, Postgres>,
    project_id: Uuid,
    conversation_id: Uuid,
    agent_actor_id: Uuid,
    request_id: Uuid,
    wakeup: Wakeup,
) -> Result<(), AppError> {
    let Some(told) = sqlx::query_as::<_, Told>(
        "UPDATE reply_requests \
         SET woken_at = CASE WHEN $2 THEN now() ELSE woken_at END \
         WHERE id = $1 \
         RETURNING thread_id, message_id, generation, follows_request_id, required, \
                   while_working, cause_event_id, cause_chain_id, cause_depth, cause_guessed",
    )
    .bind(request_id)
    .bind(wakeup != Wakeup::Cancelled)
    .fetch_optional(&mut **transaction)
    .await?
    else {
        return Ok(());
    };
    crate::events::emit(
        transaction,
        crate::events::NewEvent::thing(
            wakeup.event_type(),
            project_id,
            "reply_request",
            request_id,
        )
        .access_thing(told.thread_id.unwrap_or(conversation_id))
        .audience(crate::events::Audience::Account(agent_actor_id))
        .cause(told.cause())
        .payload(serde_json::json!({
            "replyRequestId": request_id,
            "conversationId": conversation_id,
            "threadId": told.thread_id,
            "messageId": told.message_id,
            "generation": told.generation,
            "followsRequestId": told.follows_request_id,
            "required": told.required,
            "whileWorking": told.while_working.filter(|_| wakeup == Wakeup::FollowUp),
        })),
    )
    .await?;
    Ok(())
}

/// Tell the agent of a request it was not told of when it was asked. One
/// queued on purpose is asked afresh: it follows nothing any more, its time
/// starts now, and an agent whose runs a host starts gets its run.
async fn tell_waiting(
    transaction: &mut Transaction<'_, Postgres>,
    project_id: Uuid,
    conversation_id: Uuid,
    agent_actor_id: Uuid,
    request_id: Uuid,
) -> Result<(), AppError> {
    let claim_window =
        crate::settings::space_integer(transaction, project_id, "replies.claim_window_seconds")
            .await?;
    let queued = sqlx::query_as::<_, (Uuid, bool, String, i16)>(
        r#"
        UPDATE reply_requests request
        SET follows_request_id = NULL, asked_at = now(), updated_at = now(),
            claim_due_at = CASE WHEN request.required
                THEN now() + make_interval(secs => $2) END
        -- visibility: the kind of place an ask already made waits in
        FROM conversations place
        WHERE request.id = $1 AND request.while_working = 'queue'
          AND place.id = request.conversation_id
        RETURNING request.message_id, request.mentioned, place.kind, request.chain_depth
        "#,
    )
    .bind(request_id)
    .bind(claim_window as f64)
    .fetch_optional(&mut **transaction)
    .await?;
    wake(
        transaction,
        project_id,
        conversation_id,
        agent_actor_id,
        request_id,
        Wakeup::Requested,
    )
    .await?;
    if let Some((message_id, mentioned, kind, 0)) = queued {
        let named_in_channel = mentioned && matches!(kind.as_str(), "channel" | "thread");
        crate::launch::queue_tag_launches(
            transaction,
            project_id,
            conversation_id,
            message_id,
            &[agent_actor_id],
            !named_in_channel,
        )
        .await?;
    }
    Ok(())
}

/// A request ended: the agent's newest request still waiting in the same
/// place that was queued behind it untold (`insert_requests`) is woken now,
/// or nothing would tell the agent it is still asked. One told already
/// isn't told twice. Those queued on purpose go one at a time, oldest first.
pub(crate) async fn wake_queued(
    transaction: &mut Transaction<'_, Postgres>,
    agent_actor_id: Uuid,
    ended_request_id: Uuid,
) -> Result<(), AppError> {
    let queued = sqlx::query_as::<_, (Uuid, Uuid, Uuid)>(
        r#"
        SELECT waiting.id, COALESCE(waiting.project_id, direct_scope_id()), waiting.conversation_id
        FROM reply_requests ended
        JOIN reply_requests waiting
          ON waiting.agent_actor_id = ended.agent_actor_id
         -- Matched where answers land: a thread's own asks and a
         -- channel ask answered in that thread queue together.
         AND COALESCE(waiting.thread_id, waiting.conversation_id) = COALESCE(ended.thread_id, ended.conversation_id)
        WHERE ended.id = $1 AND ended.agent_actor_id = $2
          AND waiting.id <> ended.id AND waiting.status = 'pending'
          -- Only one held back untold: one woken already was told.
          AND waiting.woken_at IS NULL
          -- And only once nothing it was told of is still open here: an
          -- ask held back behind another live one stays behind it.
          AND NOT EXISTS (
              SELECT 1 FROM reply_requests live
              WHERE live.agent_actor_id = ended.agent_actor_id
                AND COALESCE(live.thread_id, live.conversation_id) = COALESCE(ended.thread_id, ended.conversation_id)
                AND live.id <> ended.id AND live.id <> waiting.id
                AND (live.status = 'claimed'
                     OR (live.status = 'pending' AND live.woken_at IS NOT NULL)))
        ORDER BY (waiting.while_working IS NOT DISTINCT FROM 'queue'),
                 CASE WHEN waiting.while_working = 'queue' THEN waiting.created_at END,
                 waiting.required DESC, waiting.created_at DESC
        LIMIT 1
        "#,
    )
    .bind(ended_request_id)
    .bind(agent_actor_id)
    .fetch_optional(&mut **transaction)
    .await?;
    if let Some((request_id, project_id, conversation_id)) = queued {
        tell_waiting(
            transaction,
            project_id,
            conversation_id,
            agent_actor_id,
            request_id,
        )
        .await?;
    }
    Ok(())
}

/// Push a refresh to browsers watching this conversation.
pub(crate) async fn notify(
    transaction: &mut Transaction<'_, Postgres>,
    project_id: Uuid,
    conversation_id: Uuid,
) -> Result<(), AppError> {
    // The conversation's own place: a DM's is the direct scope, whatever
    // space the caller acts from.
    let place = sqlx::query_scalar::<_, Uuid>(
        "SELECT COALESCE(project_id, direct_scope_id()) FROM conversations \
         -- visibility: the place of an event, which carries no content\n \
         WHERE id = $1",
    )
    .bind(conversation_id)
    .fetch_optional(&mut **transaction)
    .await?
    .unwrap_or(project_id);
    enqueue_event(
        transaction,
        place,
        Notice::ReplyRequestsUpdated(ReplyRequestsUpdatedPayload { conversation_id }),
    )
    .await
}

/// Push a refresh to browsers watching a request's conversation and, for a
/// channel tag answered in a thread, that thread.
pub(crate) async fn notify_request(
    transaction: &mut Transaction<'_, Postgres>,
    project_id: Uuid,
    conversation_id: Uuid,
    thread_id: Option<Uuid>,
) -> Result<(), AppError> {
    notify(transaction, project_id, conversation_id).await?;
    if let Some(thread_id) = thread_id.filter(|thread_id| *thread_id != conversation_id) {
        notify(transaction, project_id, thread_id).await?;
    }
    Ok(())
}

/// Mark the agent's claimed request answered by `reply_message_id`. Fails when
/// the claim is gone (expired, superseded, or already answered), so the
/// caller's transaction rolls the message back.
pub(crate) async fn complete_with_reply(
    transaction: &mut Transaction<'_, Postgres>,
    request_id: Uuid,
    generation: i32,
    agent_actor_id: Uuid,
    conversation_id: Uuid,
    reply_message_id: Uuid,
) -> Result<(), AppError> {
    let updated = sqlx::query_as::<_, (Uuid, Uuid, Option<Uuid>)>(
        r#"
        UPDATE reply_requests
        SET status = 'replied', reply_message_id = $5, lease_expires_at = NULL,
            updated_at = now()
        WHERE id = $1 AND generation = $2 AND agent_actor_id = $3
          AND $4 IN (thread_id, conversation_id) AND status = 'claimed'
          AND lease_expires_at > clock_timestamp()
        RETURNING COALESCE(project_id, direct_scope_id()), conversation_id, thread_id
        "#,
    )
    .bind(request_id)
    .bind(generation)
    .bind(agent_actor_id)
    .bind(conversation_id)
    .bind(reply_message_id)
    .fetch_optional(&mut **transaction)
    .await?;
    if let Some((project_id, request_conversation_id, thread_id)) = updated {
        crate::external_agents::hello::answered(transaction, agent_actor_id).await?;
        // Work handed in on the way is in this message now.
        crate::requests::results::hold_in(transaction, request_id, reply_message_id).await?;
        // What was queued to be answered next has its turn.
        wake_queued(transaction, agent_actor_id, request_id).await?;
        notify_request(transaction, project_id, request_conversation_id, thread_id).await
    } else {
        Err(AppError::Conflict(
            "reply request",
            "not claimed by this agent any more",
        ))
    }
}

/// Close more of the agent's requests in a conversation with a reply it
/// already sent there (reply_send's alsoAnswers): follow-ups it took into
/// that answer. Only requests still open, claimed with a live lease or not
/// yet claimed, and only in that same conversation or thread. Gives each one
/// closed with its generation; any other id is left as it was.
pub(crate) async fn complete_also_answered(
    transaction: &mut Transaction<'_, Postgres>,
    request_ids: &[Uuid],
    agent_actor_id: Uuid,
    conversation_id: Uuid,
    reply_message_id: Uuid,
) -> Result<Vec<(Uuid, i32)>, AppError> {
    if request_ids.is_empty() {
        return Ok(Vec::new());
    }
    let updated = sqlx::query_as::<_, (Uuid, i32, Uuid, Uuid, Option<Uuid>)>(
        r#"
        UPDATE reply_requests
        SET status = 'replied', reply_message_id = $4, lease_expires_at = NULL,
            updated_at = now()
        WHERE id = ANY($1) AND agent_actor_id = $2
          AND $3 IN (thread_id, conversation_id)
          AND (status = 'pending'
               OR (status = 'claimed' AND lease_expires_at > clock_timestamp())
               -- Closed a moment ago by this same reply (`close_answered`).
               OR (status = 'replied' AND reply_message_id = $4))
        RETURNING id, generation, COALESCE(project_id, direct_scope_id()), conversation_id,
                  thread_id
        "#,
    )
    .bind(request_ids)
    .bind(agent_actor_id)
    .bind(conversation_id)
    .bind(reply_message_id)
    .fetch_all(&mut **transaction)
    .await?;
    if let Some(&(_, _, project_id, request_conversation_id, thread_id)) = updated.first() {
        notify_request(transaction, project_id, request_conversation_id, thread_id).await?;
    }
    Ok(updated
        .into_iter()
        .map(|(id, generation, ..)| (id, generation))
        .collect())
}

/// Keep the agent's claimed request open after an interim message, renewing
/// its lease. Fails like `complete_with_reply` when the claim is gone, so the
/// caller's transaction rolls the message back.
pub(crate) async fn renew_claim(
    transaction: &mut Transaction<'_, Postgres>,
    request_id: Uuid,
    generation: i32,
    agent_actor_id: Uuid,
    conversation_id: Uuid,
) -> Result<(), AppError> {
    let updated = sqlx::query_as::<_, (Uuid, Uuid, Option<Uuid>)>(
        r#"
        UPDATE reply_requests
        SET lease_expires_at = now() + make_interval(mins => $5), updated_at = now()
        WHERE id = $1 AND generation = $2 AND agent_actor_id = $3
          AND $4 IN (thread_id, conversation_id) AND status = 'claimed'
          AND lease_expires_at > clock_timestamp()
        RETURNING COALESCE(project_id, direct_scope_id()), conversation_id, thread_id
        "#,
    )
    .bind(request_id)
    .bind(generation)
    .bind(agent_actor_id)
    .bind(conversation_id)
    .bind(LEASE_MINUTES)
    .fetch_optional(&mut **transaction)
    .await?;
    if let Some((project_id, request_conversation_id, thread_id)) = updated {
        // What puts a thread in use moves the work there from the channel.
        notify_request(transaction, project_id, request_conversation_id, thread_id).await
    } else {
        Err(AppError::Conflict(
            "reply request",
            "not claimed by this agent any more",
        ))
    }
}

#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ReplyRequestView {
    pub id: Uuid,
    pub message_id: Uuid,
    pub agent: ActorView,
    pub required: bool,
    pub mentioned: bool,
    /// Why it was asked (`wakes::Because`).
    pub because: Option<String>,
    pub status: String,
    pub reason: Option<String>,
    /// What the agent says it is doing, while it holds the claim.
    pub progress: Option<String>,
    pub progress_at: Option<String>,
    pub updated_at: String,
    /// When the agent last used any of its connections.
    pub agent_last_seen_at: Option<String>,
    /// While it waits: whether the agent can pick it up at all (`reach`).
    pub agent_reach: Option<reach::Reach>,
    /// Where the agent answers a channel tag: the thread started from the
    /// message, once the agent picked it up.
    pub thread_id: Option<Uuid>,
    /// Where its work shows and its answer goes, as things stand
    /// (`replies::place`).
    pub answers_in: Uuid,
    /// Set on a follow-up queued behind a request the agent is working on.
    pub follows_request_id: Option<Uuid>,
    /// When a required request still waiting to be picked up passed the
    /// claim window (A2.10): the agent hasn't picked it up.
    pub unresponsive_at: Option<String>,
    /// steer or queue: what the sender chose, for one sent while the agent
    /// worked on another.
    pub while_working: Option<String>,
    /// It waits its turn: the agent hears of it once its work here is done.
    pub queued: bool,
    /// Which claim of the request this is; a new one starts the work again.
    pub generation: i32,
    /// When the agent took it up, and when that ended, however it ended.
    pub claimed_at: Option<String>,
    pub settled_at: Option<String>,
    /// The message that answered it.
    pub reply_message_id: Option<Uuid>,
    /// The answer as far as it is written, while the agent works
    /// (`replies::live`).
    pub draft: Option<String>,
    /// How many steps the work took so far, and the latest of them.
    pub step_count: i32,
    pub steps: serde_json::Value,
}

#[derive(Debug, FromRow)]
struct ReplyRequestRow {
    id: Uuid,
    message_id: Uuid,
    agent_actor_id: Uuid,
    agent_name: String,
    agent_handle: String,
    required: bool,
    mentioned: bool,
    because: Option<String>,
    status: String,
    reason: Option<String>,
    progress_text: Option<String>,
    progress_at: Option<String>,
    updated_at: String,
    agent_last_seen_at: Option<String>,
    thread_id: Option<Uuid>,
    answers_in: Uuid,
    follows_request_id: Option<Uuid>,
    unresponsive_at: Option<String>,
    while_working: Option<String>,
    queued: bool,
    generation: i32,
    claimed_at: Option<String>,
    settled_at: Option<String>,
    reply_message_id: Option<Uuid>,
    draft: Option<String>,
    step_count: i32,
    steps: serde_json::Value,
}

/// Recent requests for a conversation's timeline, newest first. A thread also
/// shows the channel tags answered in it.
/// The reply requests a conversation's timeline shows. The viewer's
/// visibility is checked in these same queries, not only before them, so a
/// reader removed from a private conversation in between sees nothing.
pub(crate) async fn timeline_requests(
    pool: &PgPool,
    conversation_id: Uuid,
    viewer_actor_id: Uuid,
) -> Result<(Vec<ReplyRequestView>, i32), AppError> {
    let rows = sqlx::query_as::<_, ReplyRequestRow>(&format!(
        r#"
        SELECT request.id, request.message_id, request.agent_actor_id,
               agent_name.display_name AS agent_name,
               agent_name.handle AS agent_handle,
               request.required, request.mentioned, request.asked_because AS because,
               request.status, request.reason,
               -- A status describes work in progress, so only a live claim shows one.
               CASE WHEN request.status = 'claimed' THEN request.progress_text END
                   AS progress_text,
               CASE WHEN request.status = 'claimed' THEN request.progress_at::text END
                   AS progress_at,
               request.updated_at::text AS updated_at,
               (
                   SELECT max(connection.last_used_at)::text
                   FROM external_agent_connections connection
                   WHERE agent_connection_can_reach(connection.id, request.project_id)
                     AND connection.actor_id = request.agent_actor_id
               ) AS agent_last_seen_at,
               request.thread_id, {answers_in} AS answers_in,
               -- Behind an ask that is still open; one that ended is past.
               (SELECT followed.id FROM reply_requests followed
                WHERE followed.id = request.follows_request_id
                  AND followed.status IN ('pending', 'claimed')) AS follows_request_id,
               CASE WHEN request.status = 'pending' THEN request.unresponsive_at::text END
                   AS unresponsive_at,
               request.while_working,
               request.status = 'pending' AND request.woken_at IS NULL
                   AND request.while_working IS NOT DISTINCT FROM 'queue' AS queued,
               request.generation, request.claimed_at::text AS claimed_at,
               request.settled_at::text AS settled_at, request.reply_message_id,
               draft.body AS draft, COALESCE(work.step_count, 0) AS step_count,
               -- The steps under way come whole but for their details; those
               -- of work that is over are read when someone opens it.
               COALESCE(steps.latest, '[]'::jsonb) AS steps
        FROM reply_requests request
        LEFT JOIN reply_drafts draft
          ON request.status = 'claimed' AND draft.request_id = request.id
         AND draft.generation = request.generation
        LEFT JOIN reply_work work
          ON work.request_id = request.id AND work.generation = request.generation
        LEFT JOIN LATERAL (
            SELECT jsonb_agg(step.value - 'detail' ORDER BY step.place) AS latest
            FROM jsonb_array_elements(work.steps) WITH ORDINALITY step (value, place)
            WHERE request.status = 'claimed'
        ) steps ON true
        CROSS JOIN LATERAL place_profile(request.project_id, request.agent_actor_id) agent_name
        WHERE (request.conversation_id = $1 OR request.thread_id = $1)
          AND request.status <> 'superseded'
          -- What everyone heard shows once somebody does something about it:
          -- reading is nobody's news, and who stayed quiet is `team`'s.
          AND (request.asked_because IS NULL
               OR request.asked_because NOT IN ('joins_in', 'ready', 'check', 'notice')
               OR request.status IN ('replied', 'released', 'cancelled')
               OR (request.status = 'claimed'
                   AND (request.progress_text IS NOT NULL OR COALESCE(draft.body, '') <> ''
                        OR COALESCE(work.step_count, 0) > 0)))
          AND conversation_visible_to($1, $2)
        ORDER BY request.created_at DESC, request.id
        LIMIT 60
        "#,
        answers_in = place::ANSWERS_IN,
    ))
    .bind(conversation_id)
    .bind(viewer_actor_id)
    .fetch_all(crate::db::scoped(pool))
    .await?;
    let remaining = sqlx::query_scalar::<_, i32>(
        "SELECT agent_turns_remaining FROM conversations WHERE id = $1 AND conversation_visible_to(id, $2)",
    )
    .bind(conversation_id)
    .bind(viewer_actor_id)
    .fetch_optional(crate::db::scoped(pool))
    .await?
    .ok_or(AppError::NotFound("conversation"))?;
    let mut views: Vec<ReplyRequestView> = rows
        .into_iter()
        .map(|row| ReplyRequestView {
            id: row.id,
            message_id: row.message_id,
            agent: ActorView {
                id: row.agent_actor_id,
                kind: "external_agent".to_owned(),
                display_name: row.agent_name,
                handle: row.agent_handle,
                avatar_url: None,
            },
            required: row.required,
            mentioned: row.mentioned,
            because: row.because,
            status: row.status,
            reason: row.reason,
            progress: row.progress_text,
            progress_at: row.progress_at,
            updated_at: row.updated_at,
            agent_last_seen_at: row.agent_last_seen_at,
            agent_reach: None,
            thread_id: row.thread_id,
            answers_in: row.answers_in,
            follows_request_id: row.follows_request_id,
            unresponsive_at: row.unresponsive_at,
            while_working: row.while_working,
            queued: row.queued,
            generation: row.generation,
            claimed_at: row.claimed_at,
            settled_at: row.settled_at,
            reply_message_id: row.reply_message_id,
            draft: row.draft,
            step_count: row.step_count,
            steps: row.steps,
        })
        .collect();
    add_reach(pool, conversation_id, &mut views).await?;
    views.extend(unstarted(pool, conversation_id, viewer_actor_id).await?);
    Ok((views, remaining))
}

/// Say on each request still waiting whether its agent can pick it up.
async fn add_reach(
    pool: &PgPool,
    conversation_id: Uuid,
    views: &mut [ReplyRequestView],
) -> Result<(), AppError> {
    let mut waiting: Vec<Uuid> = views
        .iter()
        .filter(|view| view.status == "pending")
        .map(|view| view.agent.id)
        .collect();
    waiting.sort_unstable();
    waiting.dedup();
    if waiting.is_empty() {
        return Ok(());
    }
    let (workspace, reached) = crate::db::scoped_one(pool, async |connection| {
        // `None` for a DM or group kept in no workspace.
        let workspace = sqlx::query_scalar::<_, Option<Uuid>>(
            "SELECT NULLIF(workspace_id, direct_scope_id()) FROM conversations \
             -- visibility: where the conversation just read for the viewer is kept\n \
             WHERE id = $1",
        )
        .bind(conversation_id)
        .fetch_optional(&mut *connection)
        .await?
        .flatten();
        Ok::<_, AppError>((
            workspace,
            reach::reach_of(connection, workspace, &waiting).await?,
        ))
    })
    .await?;
    for view in views.iter_mut().filter(|view| view.status == "pending") {
        view.agent_reach = reached
            .iter()
            .find(|(account, _)| *account == view.agent.id)
            .map(|(_, reached)| reached.reach)
            // Outside any workspace, only some of its connections are seen
            // from here: none of them having been in touch proves nothing.
            .filter(|reach| workspace.is_some() || *reach != reach::Reach::NeverConnected);
    }
    Ok(())
}

#[derive(FromRow)]
struct UnstartedRow {
    id: Uuid,
    message_id: Uuid,
    agent_id: Uuid,
    agent_name: String,
    agent_handle: String,
    reason: Option<String>,
    updated_at: String,
    thread_id: Option<Uuid>,
}

/// Runs a tag here asked for that never started, each shown like a request
/// with the status `not_started` and the reason: a tag is never met with
/// silence (AWD-363).
async fn unstarted(
    pool: &PgPool,
    conversation_id: Uuid,
    viewer_actor_id: Uuid,
) -> Result<Vec<ReplyRequestView>, AppError> {
    let rows = sqlx::query_as::<_, UnstartedRow>(
        r#"
        SELECT launch.id, tagged.id AS message_id, agent.id AS agent_id,
               named.display_name AS agent_name, named.handle AS agent_handle,
               launch.status_reason AS reason, launch.updated_at::text AS updated_at,
               NULLIF(launch.conversation_id, tagged.conversation_id) AS thread_id
        FROM launches launch
        JOIN messages tagged ON tagged.id = launch.source_message_id
        LEFT JOIN agent_profiles profile ON profile.id = launch.agent_profile_id
        JOIN actors agent ON agent.id = COALESCE(launch.agent_account_id, profile.actor_id)
        CROSS JOIN LATERAL place_profile(tagged.project_id, agent.id) named
        WHERE launch.source = 'tag' AND launch.state IN ('failed', 'cancelled')
          AND (tagged.conversation_id = $1 OR launch.conversation_id = $1)
          AND tagged.removed_at IS NULL
          AND conversation_visible_to($1, $2)
        ORDER BY launch.created_at DESC, launch.id
        LIMIT 20
        "#,
    )
    .bind(conversation_id)
    .bind(viewer_actor_id)
    .fetch_all(crate::db::scoped(pool))
    .await?;
    Ok(rows
        .into_iter()
        .map(|row| ReplyRequestView {
            id: row.id,
            message_id: row.message_id,
            agent: ActorView {
                id: row.agent_id,
                kind: "execution_worker".to_owned(),
                display_name: row.agent_name,
                handle: row.agent_handle,
                avatar_url: None,
            },
            required: true,
            mentioned: true,
            because: None,
            status: "not_started".to_owned(),
            reason: row.reason,
            progress: None,
            progress_at: None,
            settled_at: Some(row.updated_at.clone()),
            updated_at: row.updated_at,
            agent_last_seen_at: None,
            agent_reach: None,
            answers_in: row.thread_id.unwrap_or(conversation_id),
            thread_id: row.thread_id,
            follows_request_id: None,
            unresponsive_at: None,
            while_working: None,
            queued: false,
            generation: 0,
            claimed_at: None,
            reply_message_id: None,
            draft: None,
            step_count: 0,
            steps: serde_json::json!([]),
        })
        .collect())
}

/// What `continue_conversation_in` did.
pub(crate) struct ContinueOutcome {
    pub project_id: Uuid,
    pub conversation_id: Uuid,
    pub agent_turns_remaining: i32,
    /// The newest message that wasn't removed, if any.
    pub latest_message_id: Option<Uuid>,
    /// Agents with an open request about that message, after continuing.
    pub asked: Vec<ActorView>,
}

/// Let the agents in a group (or a thread under one) take another round:
/// reset its turn allowance and, when the newest message is an agent's, ask
/// the group's other agents to answer it. Needs `replies.steer`
/// (roles decide who may keep a conversation going). Run by its operation;
/// callers record their own audit rows.
///
/// A removed message is never asked about: the newest message that wasn't
/// removed counts. Asking about the same message again leaves each agent
/// exactly one open request (`insert_requests` never supersedes the request
/// about the message being asked about).
pub(crate) async fn continue_conversation_in(
    transaction: &mut Transaction<'_, Postgres>,
    actor_id: Uuid,
    conversation_id: Uuid,
) -> Result<ContinueOutcome, AppError> {
    let conversation =
        lock_seen_conversation_for(transaction, actor_id, conversation_id, Action::ReplySteer)
            .await?;
    let allowance = limits(transaction, conversation.place(), conversation_id)
        .await?
        .turn_allowance;
    // In a casual room Continue is "anyone else?": two more may look.
    let is_room = room::more(transaction, conversation_id, actor_id).await?;
    if !is_room {
        sqlx::query("UPDATE conversations SET agent_turns_remaining = $2 WHERE id = $1")
            .bind(conversation_id)
            .bind(allowance)
            .execute(&mut **transaction)
            .await?;
    }
    let latest = sqlx::query_as::<_, (Uuid, Uuid, bool)>(
        r#"
        SELECT message.id, message.author_actor_id, actor.accepts_reply_requests
        FROM conversation_entries entry
        JOIN messages message ON message.id = entry.message_id
        JOIN actors actor ON actor.id = message.author_actor_id
        WHERE entry.conversation_id = $1
          AND message.removed_at IS NULL
          -- A working note isn't part of the exchange that stopped.
          AND message.register = 'message'
        ORDER BY entry.sequence DESC
        LIMIT 1
        "#,
    )
    .bind(conversation_id)
    .fetch_optional(&mut **transaction)
    .await?;
    let effective_kind = conversation.effective_kind();
    if let Some((message_id, author_actor_id, true)) = &latest
        && matches!(effective_kind, "dm" | "group")
        && !is_room
    {
        // Continue is a person asking the room to go on: the other members
        // are decided for as for a person's message nobody prompted, so the
        // agents that answer only who they're named by are asked too.
        let message = NewMessage {
            project_id: conversation.place(),
            conversation_id,
            members_conversation_id: conversation.membership_conversation_id(),
            conversation_kind: effective_kind,
            message_id: *message_id,
            author_actor_id: *author_actor_id,
            mentioned_actor_ids: &[],
            note: false,
            reply_to_message_id: None,
            asker: Some(actor_id),
            while_working: None,
            hand_off: false,
            by_hand: false,
        };
        let shape = wakes::Message {
            place: place_of(effective_kind).unwrap_or(wakes::Place::Group),
            note: false,
            fresh: true,
            within_limits: true,
            // Continue asks the room to go on, as a person's message nobody
            // prompted would; Who can ask is judged by who pressed it.
            author_answers: false,
            asker_answers: author_answers(transaction, actor_id).await?,
            names_anyone: false,
            by_hand: true,
            just_answered: false,
            everyone_hears: true,
            on_a_taken_task: false,
            stopped: false,
        };
        decide_and_ask(transaction, &message, shape, 0).await?;
    }
    notify(transaction, conversation.place(), conversation_id).await?;
    let latest_message_id = latest.map(|(message_id, _, _)| message_id);
    let asked = match latest_message_id {
        Some(message_id) => sqlx::query_as::<_, (Uuid, String, String, String)>(
            r#"
            SELECT actor.id, actor.kind, agent_name.display_name, agent_name.handle
            FROM reply_requests request
            JOIN actors actor ON actor.id = request.agent_actor_id
            CROSS JOIN LATERAL place_profile(request.project_id, request.agent_actor_id) agent_name
            WHERE request.conversation_id = $1
              AND request.message_id = $2
              AND request.status IN ('pending', 'claimed')
            ORDER BY lower(agent_name.display_name), actor.id
            "#,
        )
        .bind(conversation_id)
        .bind(message_id)
        .fetch_all(&mut **transaction)
        .await?
        .into_iter()
        .map(|(id, kind, display_name, handle)| ActorView {
            id,
            kind,
            display_name,
            handle,
            avatar_url: None,
        })
        .collect(),
        None => Vec::new(),
    };
    Ok(ContinueOutcome {
        project_id: conversation.place(),
        conversation_id,
        agent_turns_remaining: allowance,
        latest_message_id,
        asked,
    })
}

/// What retrying a reply request did, for the caller's audit row.
pub(crate) struct RetryOutcome {
    pub(crate) project_id: Uuid,
    pub(crate) agent_actor_id: Uuid,
}

/// Whether someone manages an agent, as `access::may_manage_account` says and
/// `candidates` reads for many at once: its owner, a named manager, or for one
/// a workspace owns, whoever manages every agent there.
pub(crate) async fn manages(
    connection: &mut PgConnection,
    manager: Uuid,
    agent: Uuid,
) -> Result<bool, AppError> {
    Ok(sqlx::query_scalar::<_, bool>(
        r#"
        SELECT actor.owner_account_id IS NOT DISTINCT FROM $2 OR EXISTS (
                   -- A named manager still holding `agents.manage` in a
                   -- workspace the agent is in.
                   SELECT 1 FROM account_managers manager
                   JOIN organization_memberships agent_in
                     ON agent_in.actor_id = manager.account_id
                   JOIN organization_memberships holder
                     ON holder.organization_id = agent_in.organization_id
                    AND holder.actor_id = manager.manager_account_id AND holder.enabled
                    AND role_allows(holder.role, holder.role_id, 'agents.manage')
                   WHERE manager.account_id = actor.id AND manager.manager_account_id = $2
               ) OR EXISTS (
                   SELECT 1 FROM organization_memberships holder
                   WHERE holder.organization_id = actor.owner_workspace_id
                     AND holder.actor_id = $2 AND holder.enabled
                     AND role_allows(holder.role, holder.role_id, 'agents.manage_any')
               )
        FROM actors actor WHERE actor.id = $1
        "#,
    )
    .bind(agent)
    .bind(manager)
    .fetch_optional(connection)
    .await?
    .unwrap_or(false))
}

/// A DM an agent has with someone who manages it, its owner first: where it
/// asks for a permission that whoever asked can't give, and reports work
/// nobody asked for in a conversation.
pub(crate) async fn manager_conversation(
    connection: &mut PgConnection,
    agent: Uuid,
) -> Result<Option<Uuid>, AppError> {
    let dms = sqlx::query_as::<_, (Uuid, Uuid)>(
        r#"
        SELECT dm.id, other.actor_id
        FROM conversations dm
        JOIN conversation_members own ON own.conversation_id = dm.id AND own.actor_id = $1
        JOIN conversation_members other
          ON other.conversation_id = dm.id AND other.actor_id <> $1
        JOIN actors agent ON agent.id = $1
        JOIN actors account ON account.id = other.actor_id AND account.status = 'active'
        WHERE dm.kind = 'dm' AND conversation_visible_to(dm.id, $1)
        ORDER BY other.actor_id IS NOT DISTINCT FROM agent.owner_account_id DESC, dm.id
        LIMIT 20
        "#,
    )
    .bind(agent)
    .fetch_all(&mut *connection)
    .await?;
    for (dm, other) in dms {
        if manages(&mut *connection, other, agent).await? {
            return Ok(Some(dm));
        }
    }
    Ok(None)
}

/// Put an expired, released or stopped request back in the agent's inbox
/// and wake it, for someone who may post in its conversation. Someone who
/// can't see the conversation gets the same answer as for a request that
/// doesn't exist. Run by its operation; callers record their
/// own audit rows.
pub(crate) async fn retry_request_in(
    transaction: &mut Transaction<'_, Postgres>,
    actor_id: Uuid,
    request_id: Uuid,
) -> Result<RetryOutcome, AppError> {
    let (conversation_id, agent_actor_id, thread_id) =
        sqlx::query_as::<_, (Uuid, Uuid, Option<Uuid>)>(
            "SELECT conversation_id, agent_actor_id, thread_id FROM reply_requests WHERE id = $1",
        )
        .bind(request_id)
        .fetch_optional(&mut **transaction)
        .await?
        .ok_or(AppError::NotFound("reply request"))?;
    let conversation =
        lock_seen_conversation_for(transaction, actor_id, conversation_id, Action::ReplySteer)
            .await?;
    // Retrying asks the agent again, so it has to be able to answer: still
    // active, still in the project, and able to see the conversation. An
    // agent removed from a group would otherwise hold a pending request it
    // can never see. Requests about a removed message were withdrawn when it
    // was removed; the update below refuses them anyway.
    let (answerable, who_can_ask, asker_chosen) = sqlx::query_as::<_, (bool, String, bool)>(
        r#"
        SELECT actor.status = 'active'
               AND (request.project_id IS NULL OR COALESCE(membership.enabled, false))
               AND conversation_visible_to(request.conversation_id, request.agent_actor_id),
               actor.who_can_ask,
               EXISTS (SELECT 1 FROM account_askers chosen
                       WHERE chosen.account_id = actor.id AND chosen.asker_account_id = $2)
        FROM reply_requests request
        JOIN actors actor ON actor.id = request.agent_actor_id
        LEFT JOIN project_memberships membership
          ON membership.project_id = request.project_id
         AND membership.actor_id = request.agent_actor_id
        WHERE request.id = $1
        "#,
    )
    .bind(request_id)
    .bind(actor_id)
    .fetch_one(&mut **transaction)
    .await?;
    if !answerable {
        return Err(AppError::Conflict(
            "reply request",
            "the agent can no longer answer in this conversation",
        ));
    }
    // Asking again is asking: the agent's own Who can ask setting holds for
    // the person who presses it, as for a message they send.
    if !wakes::may_ask(
        wakes::WhoCanAsk::parse(&who_can_ask).unwrap_or_default(),
        author_answers(transaction, actor_id).await?,
        manages(transaction, actor_id, agent_actor_id).await?,
        asker_chosen,
    ) {
        return Err(AppError::Conflict(
            "reply request",
            "this agent's settings don't let you ask it",
        ));
    }
    let window = crate::settings::space_integer(
        transaction,
        conversation.place(),
        "replies.claim_window_seconds",
    )
    .await?;
    let updated = sqlx::query(
        r#"
        UPDATE reply_requests request
        SET status = 'pending', reason = NULL, updated_at = now(), asked_at = now(),
            -- A2.10: asked again, it has a new window to pick it up in.
            unresponsive_at = NULL,
            claim_due_at = CASE WHEN request.required
                THEN now() + make_interval(secs => $2) END,
            -- Whoever asks again is what wakes it now (AWD-394).
            cause_event_id = DEFAULT, cause_chain_id = DEFAULT, cause_depth = DEFAULT,
            cause_guessed = DEFAULT
        FROM messages message
        WHERE request.id = $1
          AND (request.status IN ('expired', 'released', 'cancelled')
               OR (request.status = 'pending' AND request.unresponsive_at IS NOT NULL))
          AND message.id = request.message_id AND message.removed_at IS NULL
        "#,
    )
    .bind(request_id)
    .bind(window as f64)
    .execute(&mut **transaction)
    .await?;
    if updated.rows_affected() != 1 {
        return Err(AppError::Conflict(
            "reply request",
            "only expired, released, stopped or unanswered requests can be asked again",
        ));
    }
    wake(
        transaction,
        conversation.place(),
        conversation_id,
        agent_actor_id,
        request_id,
        Wakeup::Requested,
    )
    .await?;
    notify_request(
        transaction,
        conversation.place(),
        conversation_id,
        thread_id,
    )
    .await?;
    Ok(RetryOutcome {
        project_id: conversation.place(),
        agent_actor_id,
    })
}

/// What `stop_request_in` did.
pub(crate) struct StopOutcome {
    pub project_id: Uuid,
    pub agent_actor_id: Uuid,
    /// The requests stopped, the asked one first.
    pub stopped: Vec<Uuid>,
}

/// Stop an agent's pending or claimed request, and the follow-ups queued
/// behind it where it answers. Needs `replies.steer` where the conversation
/// is, and only those who can see the conversation. The agent's next call on any of them is refused with the
/// reason, and its connections get a `reply.cancelled` wakeup at once.
/// Run by its operation; callers record their own audit rows.
pub(crate) async fn stop_request_in(
    transaction: &mut Transaction<'_, Postgres>,
    actor_id: Uuid,
    request_id: Uuid,
) -> Result<StopOutcome, AppError> {
    let Some((conversation_id, answer_conversation_id, agent_actor_id)) =
        sqlx::query_as::<_, (Uuid, Uuid, Uuid)>(
            r#"
            SELECT conversation_id, COALESCE(thread_id, conversation_id), agent_actor_id
            FROM reply_requests WHERE id = $1
            "#,
        )
        .bind(request_id)
        .fetch_optional(&mut **transaction)
        .await?
    else {
        return Err(AppError::NotFound("reply request"));
    };
    // The conversation's lock first, then the request rows (the order
    // `withdraw_requests` documents). Someone who can't see the conversation
    // gets the same answer as for a request that doesn't exist.
    let conversation = match lock_seen_conversation_for(
        transaction,
        actor_id,
        conversation_id,
        Action::ReplySteer,
    )
    .await
    {
        Ok(conversation) => conversation,
        Err(AppError::NotFound(_)) => return Err(AppError::NotFound("reply request")),
        Err(error) => return Err(error),
    };
    let name = sqlx::query_scalar::<_, String>(
        "SELECT display_name FROM place_profile(NULLIF($1, direct_scope_id()), $2)",
    )
    .bind(conversation.place())
    .bind(actor_id)
    .fetch_optional(&mut **transaction)
    .await?
    .unwrap_or_else(|| "someone".to_owned());
    let stopped = sqlx::query_as::<_, (Uuid, Uuid, Option<Uuid>)>(
        r#"
        UPDATE reply_requests
        SET status = 'cancelled', lease_expires_at = NULL, reason = $4, updated_at = now()
        WHERE agent_actor_id = $2
          AND status IN ('pending', 'claimed')
          AND (id = $1 OR (COALESCE(thread_id, conversation_id) = $3 AND status = 'pending'))
        RETURNING id, conversation_id, thread_id
        "#,
    )
    .bind(request_id)
    .bind(agent_actor_id)
    .bind(answer_conversation_id)
    .bind(format!("Stopped by {name}."))
    .fetch_all(&mut **transaction)
    .await?;
    if !stopped.iter().any(|(id, _, _)| *id == request_id) {
        return Err(AppError::Conflict(
            "reply request",
            "only a waiting or working request can be stopped",
        ));
    }
    // The agent's session in that conversation stops too (A5 with A3).
    crate::agent_sessions::cancel_for_request(transaction, request_id).await?;
    // A1.4: a launched run behind any of them is asked to stop.
    let stopped_ids = stopped.iter().map(|(id, _, _)| *id).collect::<Vec<_>>();
    crate::runs::launch_paths::stopped(transaction, actor_id, agent_actor_id, &stopped_ids, None)
        .await?;
    let mut conversations = BTreeSet::new();
    for (id, request_conversation_id, thread_id) in &stopped {
        wake(
            transaction,
            conversation.place(),
            *request_conversation_id,
            agent_actor_id,
            *id,
            Wakeup::Cancelled,
        )
        .await?;
        conversations.insert(*request_conversation_id);
        conversations.extend(*thread_id);
    }
    for conversation_id in conversations {
        notify(transaction, conversation.place(), conversation_id).await?;
    }
    let mut ids = stopped.into_iter().map(|(id, _, _)| id).collect::<Vec<_>>();
    ids.sort_by_key(|id| *id != request_id);
    Ok(StopOutcome {
        project_id: conversation.place(),
        agent_actor_id,
        stopped: ids,
    })
}

/// C2.35: Stop all. Every agent's waiting or working request in a
/// conversation (and its threads) stops, each as its own Stop does. Needs
/// `replies.steer` there, whatever kind of account asks; someone who can't
/// see the conversation is told it isn't there. Returns the requests
/// stopped; none is not an error.
pub(crate) async fn stop_all_in(
    transaction: &mut Transaction<'_, Postgres>,
    actor_id: Uuid,
    conversation_id: Uuid,
) -> Result<Vec<Uuid>, AppError> {
    lock_seen_conversation_for(transaction, actor_id, conversation_id, Action::ReplySteer).await?;
    // A casual room's round ends here: nobody else is told to look.
    room::stopped(transaction, conversation_id).await?;
    let open = sqlx::query_scalar::<_, Uuid>(
        r#"
        SELECT id FROM reply_requests
        WHERE (conversation_id = $1 OR thread_id = $1
               -- A request a message inside one of its threads started
               -- names that thread, not the conversation above it. Not an
               -- archived thread's: a request there can't be stopped, and
               -- trying would undo the rest.
               OR conversation_id IN (
                   SELECT thread.id FROM conversations thread
                   WHERE thread.parent_channel_id = $1 AND thread.kind = 'thread'
                     AND thread.archived_at IS NULL
                     AND conversation_visible_to(thread.id, $2)))
          AND status IN ('pending', 'claimed')
        ORDER BY created_at, id
        "#,
    )
    .bind(conversation_id)
    .bind(actor_id)
    .fetch_all(&mut **transaction)
    .await?;
    let mut stopped = Vec::new();
    for request_id in open {
        // A request stopped already as a follow-up of an earlier one.
        if stopped.contains(&request_id) {
            continue;
        }
        let still_open = sqlx::query_scalar::<_, bool>(
            "SELECT status IN ('pending', 'claimed') FROM reply_requests WHERE id = $1",
        )
        .bind(request_id)
        .fetch_one(&mut **transaction)
        .await?;
        if still_open {
            let outcome = stop_request_in(transaction, actor_id, request_id).await?;
            stopped.extend(outcome.stopped);
        }
    }
    Ok(stopped)
}

/// A1.4: someone stopped a launched run from the run itself (`run_cancel`).
/// Its reply request stops the way the request's own Stop does, so a runner
/// that only knows the reply tools hears `reply.cancelled` and its claim is
/// revoked. The caller has already checked that `by` may stop the run.
/// Returns whether the request was still open to stop.
pub(crate) async fn stop_for_run(
    transaction: &mut Transaction<'_, Postgres>,
    by: Uuid,
    request_id: Uuid,
    reason: Option<String>,
) -> Result<bool, AppError> {
    let Some((project_id, conversation_id)) = sqlx::query_as::<_, (Uuid, Uuid)>(
        "SELECT COALESCE(project_id, direct_scope_id()), conversation_id FROM reply_requests WHERE id = $1",
    )
    .bind(request_id)
    .fetch_optional(&mut **transaction)
    .await?
    else {
        return Ok(false);
    };
    // The conversation's lock first, then the request, then the run: the
    // order the request's own Stop takes.
    sqlx::query(
        "SELECT id FROM conversations WHERE id = $1 FOR UPDATE -- visibility: a lock only, on the request's own conversation",
    )
        .bind(conversation_id)
        .execute(&mut **transaction)
        .await?;
    let name = sqlx::query_scalar::<_, String>(
        "SELECT display_name FROM place_profile(NULLIF($1, direct_scope_id()), $2)",
    )
    .bind(project_id)
    .bind(by)
    .fetch_optional(&mut **transaction)
    .await?
    .unwrap_or_else(|| "someone".to_owned());
    let Some((agent_actor_id, thread_id)) = sqlx::query_as::<_, (Uuid, Option<Uuid>)>(
        r#"
        UPDATE reply_requests
        SET status = 'cancelled', lease_expires_at = NULL, reason = $2, updated_at = now()
        WHERE id = $1 AND status IN ('pending', 'claimed')
        RETURNING agent_actor_id, thread_id
        "#,
    )
    .bind(request_id)
    .bind(format!("Stopped by {name}."))
    .fetch_optional(&mut **transaction)
    .await?
    else {
        return Ok(false);
    };
    crate::agent_sessions::cancel_for_request(transaction, request_id).await?;
    crate::runs::launch_paths::stopped(transaction, by, agent_actor_id, &[request_id], reason)
        .await?;
    wake(
        transaction,
        project_id,
        conversation_id,
        agent_actor_id,
        request_id,
        Wakeup::Cancelled,
    )
    .await?;
    notify(transaction, project_id, conversation_id).await?;
    if let Some(thread_id) = thread_id {
        notify(transaction, project_id, thread_id).await?;
    }
    Ok(true)
}

/// Background loop: expire lapsed claims. Wakeups are deliveries now
/// (`crate::delivery`).
pub async fn run(state: AppState, mut shutdown: watch::Receiver<bool>) {
    loop {
        round(&state).await;
        tokio::select! {
            _ = tokio::time::sleep(WORKER_INTERVAL) => {}
            _ = shutdown.changed() => return,
        }
        if *shutdown.borrow() {
            return;
        }
    }
}

/// One pass: expire lapsed claims. A failure is logged; the next pass
/// tries again.
/// The name the reply sweep is alerted under.
pub(crate) const SWEEP: &str = "replies.sweep";

pub async fn round(state: &AppState) {
    if let Err(error) = expire_leases(&state.pool).await {
        tracing::warn!(category = error.log_category(), "reply lease sweep failed");
        // This sweep isn't a job, so nothing else tells the operator that
        // it keeps failing.
        let problem = crate::metrics::Alert {
            key: "sweep_failing",
            subject: SWEEP.to_owned(),
            detail: format!(
                "The reply sweep failed ({}). While it does, replies that are overdue or whose \
                 agent stopped checking in aren't marked.",
                error.log_category()
            ),
        };
        crate::tenancy::system(SWEEP, crate::server_problems::report(&state.pool, problem)).await;
    }
    if let Err(error) = crate::tenancy::system(
        SWEEP,
        Box::pin(crate::team::tasks::sweep_lapsed(&state.pool)),
    )
    .await
    {
        tracing::warn!(category = error.log_category(), "lapsed claim sweep failed");
    }
    // Casual rooms in every workspace whose timer is due (AWD-269).
    if let Err(error) = crate::tenancy::system(SWEEP, Box::pin(room::sweep_here(&state.pool))).await
    {
        tracing::warn!(category = error.log_category(), "room sweep failed");
    }
}

/// Ends claims whose lease ran out and asks nobody picked up in time,
/// waking any ask held back behind one. Public for tests.
pub async fn expire_leases(pool: &PgPool) -> Result<(), AppError> {
    // Expires reply leases in every workspace.
    crate::tenancy::system(SWEEP, Box::pin(expire_leases_here(pool))).await
}

async fn expire_leases_here(pool: &PgPool) -> Result<(), AppError> {
    let mut transaction = crate::db::scoped_tx(pool).await?;
    let mut expired = crate::team::said_their_piece(&mut transaction).await?;
    expired.extend(
        sqlx::query_as::<_, (Uuid, Uuid, Uuid, Uuid)>(
            r#"
        UPDATE reply_requests
        SET status = 'expired', lease_expires_at = NULL, updated_at = now(),
            reason = 'The agent stopped checking in before replying.'
        WHERE status = 'claimed' AND lease_expires_at < now()
        RETURNING COALESCE(project_id, direct_scope_id()), conversation_id, id, agent_actor_id
        "#,
        )
        .fetch_all(&mut *transaction)
        .await?,
    );
    // Nobody picked these up: a required one waits a day, any other an
    // hour, and then it lapses, so nothing waits on it forever. A person
    // can still retry it.
    let lapsed = sqlx::query_as::<_, (Uuid, Uuid, Uuid, Uuid)>(
        r#"
        UPDATE reply_requests
        SET status = 'expired', lease_expires_at = NULL, updated_at = now(),
            reason = CASE WHEN required
                THEN 'Nobody picked this up within a day.'
                ELSE 'Nobody picked this up within an hour.' END
        WHERE id IN (
            SELECT id FROM reply_requests
            WHERE status = 'pending'
              AND asked_at < now() - interval '1 hour'
              -- One waiting its turn wasn't put to the agent yet.
              AND (while_working IS DISTINCT FROM 'queue' OR woken_at IS NOT NULL)
              AND (NOT required OR asked_at < now() - interval '1 day')
            ORDER BY asked_at
            LIMIT 500
            FOR UPDATE SKIP LOCKED
        )
        RETURNING COALESCE(project_id, direct_scope_id()), conversation_id, id, agent_actor_id
        "#,
    )
    .fetch_all(&mut *transaction)
    .await?;
    // An ask held back behind one that ended in another transaction at the
    // same moment (each saw the other's as still open) is told here: one
    // never told, with nothing it was told of still open beside it.
    let stranded = sqlx::query_as::<_, (Uuid, Uuid, Uuid, Uuid)>(
        r#"
        SELECT DISTINCT ON (waiting.agent_actor_id, COALESCE(waiting.thread_id, waiting.conversation_id))
               waiting.id, COALESCE(waiting.project_id, direct_scope_id()),
               waiting.conversation_id, waiting.agent_actor_id
        FROM reply_requests waiting
        WHERE waiting.status = 'pending' AND waiting.woken_at IS NULL
          AND (waiting.follows_request_id IS NOT NULL OR waiting.while_working = 'queue')
          AND waiting.created_at < now() - interval '5 seconds'
          AND NOT EXISTS (
              SELECT 1 FROM reply_requests live
              WHERE live.agent_actor_id = waiting.agent_actor_id
                AND COALESCE(live.thread_id, live.conversation_id) = COALESCE(waiting.thread_id, waiting.conversation_id)
                AND live.id <> waiting.id
                AND (live.status = 'claimed'
                     OR (live.status = 'pending' AND live.woken_at IS NOT NULL)))
        ORDER BY waiting.agent_actor_id, COALESCE(waiting.thread_id, waiting.conversation_id),
                 (waiting.while_working IS NOT DISTINCT FROM 'queue'),
                 CASE WHEN waiting.while_working = 'queue' THEN waiting.created_at END,
                 waiting.required DESC, waiting.created_at DESC
        LIMIT 100
        "#,
    )
    .fetch_all(&mut *transaction)
    .await?;
    // Another instance's sweep may have picked the same ones: only the one
    // whose update still finds it untold tells it.
    let ids: Vec<Uuid> = stranded.iter().map(|row| row.0).collect();
    let mine = sqlx::query_scalar::<_, Uuid>(
        "UPDATE reply_requests SET woken_at = now() \
         WHERE id = ANY($1) AND status = 'pending' AND woken_at IS NULL RETURNING id",
    )
    .bind(&ids)
    .fetch_all(&mut *transaction)
    .await?;
    for (request_id, project_id, conversation_id, agent) in
        stranded.into_iter().filter(|row| mine.contains(&row.0))
    {
        tell_waiting(
            &mut transaction,
            project_id,
            conversation_id,
            agent,
            request_id,
        )
        .await?;
    }
    let mut seen = std::collections::HashSet::new();
    for (project_id, conversation_id, request_id, agent) in expired.into_iter().chain(lapsed) {
        // An ask held back behind this one is told now, as after a pass.
        wake_queued(&mut transaction, agent, request_id).await?;
        if seen.insert(conversation_id) {
            notify(&mut transaction, project_id, conversation_id).await?;
        }
    }
    transaction.commit().await?;
    mark_unresponsive(pool).await
}

/// A2.10: required requests nobody picked up within the claim window. The
/// conversation shows it, and the people who manage the account and can see
/// the conversation hear about it once an hour at most.
pub async fn mark_unresponsive(pool: &PgPool) -> Result<(), AppError> {
    // Marks unresponsive agents in every workspace.
    crate::tenancy::system(SWEEP, Box::pin(mark_unresponsive_here(pool))).await
}

async fn mark_unresponsive_here(pool: &PgPool) -> Result<(), AppError> {
    let mut transaction = crate::db::scoped_tx(pool).await?;
    let lapsed = sqlx::query_as::<_, (Uuid, Uuid, Uuid, Uuid, Uuid)>(
        r#"
        UPDATE reply_requests
        SET unresponsive_at = now(), updated_at = now()
        WHERE id IN (
            SELECT id FROM reply_requests
            WHERE status = 'pending' AND unresponsive_at IS NULL
              AND claim_due_at IS NOT NULL AND claim_due_at < now()
            ORDER BY claim_due_at
            LIMIT 200
            FOR UPDATE SKIP LOCKED
        )
        -- A DM or group is in no space: its scope is the direct one.
        RETURNING id, COALESCE(project_id, direct_scope_id()), conversation_id, message_id,
                  agent_actor_id
        "#,
    )
    .fetch_all(&mut *transaction)
    .await?;
    let mut seen = std::collections::HashSet::new();
    let hour = chrono::Utc::now().timestamp() / 3600;
    // The requests are marked whatever happens next: one whose alert can't
    // be made is left out of the alerts and doesn't hold the others back.
    for (request_id, project_id, conversation_id, message_id, agent) in lapsed {
        let first = !seen.contains(&conversation_id);
        let told = crate::jobs::row_apart(&mut transaction, SWEEP, request_id, async |row| {
            if first {
                notify(row, project_id, conversation_id).await?;
            }
            // Its owner and named managers who are in the space and can see
            // the conversation. A DM or group is in no space, so there it is
            // the ones who can see it: those taking part.
            let managers = sqlx::query_scalar::<_, Uuid>(
                r#"
                SELECT DISTINCT manager.id
                FROM actors agent
                JOIN actors manager
                  ON manager.id = agent.owner_account_id
                  OR manager.id IN (
                      SELECT manager_account_id FROM account_managers
                      WHERE account_id = agent.id
                  )
                WHERE agent.id = $1 AND manager.status = 'active'
                  AND ($2 = direct_scope_id() OR EXISTS (
                      SELECT 1 FROM project_memberships membership
                      WHERE membership.project_id = $2 AND membership.actor_id = manager.id
                        AND membership.enabled))
                  AND conversation_visible_to($3, manager.id)
                "#,
            )
            .bind(agent)
            .bind(project_id)
            .bind(conversation_id)
            .fetch_all(&mut **row)
            .await?;
            let workspace = sqlx::query_scalar::<_, Uuid>(
                "SELECT workspace_id FROM conversations WHERE id = $1 -- visibility: by the ask's own id, for the agent's connections there",
            )
            .bind(conversation_id)
            .fetch_one(&mut **row)
            .await?;
            let reach = reach::reach(row, workspace, agent)
                .await?
                .map(|reached| reached.reach.key());
            for manager in managers {
                let notification = crate::notifications::NewNotification {
                    project_id,
                    recipient_actor_id: manager,
                    kind: crate::notifications::kind::AGENT_UNRESPONSIVE,
                    subject_kind: "conversation",
                    subject_id: conversation_id,
                    actor_id: Some(agent),
                    conversation_id: Some(conversation_id),
                    message_id: Some(message_id),
                    work_item_id: None,
                    agent_run_id: None,
                    pull_request_id: None,
                    // How it could be reached then, so the alert says what
                    // to do about it.
                    detail: serde_json::json!({ "reach": reach }),
                    // One alert per conversation, so it opens the place the
                    // agent left unanswered; at most one per agent an hour.
                    group_key: format!("agent_unresponsive:{agent}:{conversation_id}"),
                    dedupe_key: format!("agent_unresponsive:{agent}:{hour}"),
                };
                if crate::notifications::deliver(row, &notification).await? {
                    crate::notifications::announce(row, project_id, manager).await?;
                }
            }
            Ok(())
        })
        .await?;
        if told.is_some() {
            seen.insert(conversation_id);
        }
    }
    transaction.commit().await?;
    Ok(())
}
