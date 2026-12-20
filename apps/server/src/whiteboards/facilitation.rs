//! Facilitation on a whiteboard (AWD-340): a voting session and a timer.
//!
//! Voting: whoever edits the board starts a session with a number of votes
//! each; everyone who may comment puts theirs on elements, at most one on
//! each, and takes them back while it is open. An open session shows a
//! person their own votes and how many people have voted, never anyone
//! else's; once it has ended the board's readers see the votes each
//! element got, and never who gave them.
//!
//! The timer is the moment it ends, kept on the board: every open board
//! counts down to the same instant and nothing on the server ticks for it.
//!
//! Both tell open boards with an event that names the board alone.

use rmcp::schemars::{self, JsonSchema};
use serde::{Deserialize, Serialize};
use serde_json::json;
use sqlx::PgConnection;
use uuid::Uuid;

use super::access;
use crate::{
    error::AppError,
    events::{self, NewEvent, catalog},
    mcp::whiteboard_commands,
    ops::{
        ConflictReason, Idempotency, OpCall, OpError, OpKind, Operation, Perm, Registry, Target,
        Targeted, refs::IdRef,
    },
};

/// The most votes a session gives each person.
pub const MAX_VOTES_EACH: i32 = 20;
/// The longest a timer runs: four hours.
pub const MAX_TIMER_SECONDS: i32 = 4 * 60 * 60;
/// How much of an element's words a tally line shows.
const LABEL_CHARS: usize = 80;
/// The elements a tally lists, most voted first.
const MAX_TALLY: i64 = 200;

pub fn register_ops(registry: &mut Registry) {
    registry
        .add::<WhiteboardFacilitationGet>()
        .add::<WhiteboardVotingStart>()
        .add::<WhiteboardVotingStop>()
        .add::<WhiteboardVoteSet>()
        .add::<WhiteboardTimerSet>();
}

/// A voting session as one account sees it.
#[derive(Debug, Serialize, JsonSchema)]
#[serde(rename_all = "camelCase")]
#[schemars(rename = "WhiteboardVoting")]
pub struct Voting {
    #[schemars(with = "String")]
    pub id: Uuid,
    pub title: String,
    /// How many votes each person has.
    pub votes_each: i32,
    /// Whether votes are still taken.
    pub open: bool,
    pub started_at: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub ended_at: Option<String>,
    /// The elements you voted for.
    pub mine: Vec<String>,
    /// How many votes you have left.
    pub votes_left: i32,
    /// How many accounts have voted. Never who.
    pub voters: i64,
    /// The votes each element got, most first: there once voting has ended,
    /// and absent while it is open.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub tally: Option<Vec<TallyLine>>,
}

/// The votes one element got.
#[derive(Debug, Serialize, JsonSchema)]
#[serde(rename_all = "camelCase")]
#[schemars(rename = "WhiteboardTallyLine")]
pub struct TallyLine {
    pub element_id: String,
    pub votes: i64,
    /// How the element reads now (its text or label), shortened.
    pub label: String,
    /// The element was removed from the board since.
    pub gone: bool,
}

/// A board's timer.
#[derive(Debug, Serialize, JsonSchema)]
#[serde(rename_all = "camelCase")]
#[schemars(rename = "WhiteboardTimer")]
pub struct Timer {
    /// How long it was set for.
    pub seconds: i32,
    pub ends_at: String,
    /// What is left by the server's clock, so a screen whose own clock is
    /// off still counts down right. Zero once it has run out.
    pub remaining_seconds: i64,
}

/// A board's voting and timer.
#[derive(Debug, Serialize, JsonSchema)]
#[serde(rename_all = "camelCase")]
#[schemars(rename = "WhiteboardFacilitation")]
pub struct Facilitation {
    /// The open session, or the last one that ended.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub voting: Option<Voting>,
    /// The running timer, or one that ran out in the last minute.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub timer: Option<Timer>,
    /// Whether you may start and end voting and set the timer.
    pub can_run: bool,
    /// Whether you may vote.
    pub can_vote: bool,
}

const STAMP: &str = r#"'YYYY-MM-DD"T"HH24:MI:SS.MS"Z"'"#;

async fn voting_row(
    connection: &mut PgConnection,
    whiteboard_id: Uuid,
) -> Result<Option<(Uuid, String, i32, String, Option<String>)>, AppError> {
    Ok(sqlx::query_as(&format!(
        "SELECT id, title, votes_each, \
                to_char(started_at AT TIME ZONE 'UTC', {STAMP}), \
                to_char(ended_at AT TIME ZONE 'UTC', {STAMP}) \
         FROM whiteboard_votings WHERE whiteboard_id = $1 \
         ORDER BY (ended_at IS NULL) DESC, started_at DESC LIMIT 1"
    ))
    .bind(whiteboard_id)
    .fetch_optional(&mut *connection)
    .await?)
}

/// The board's open session, or its last ended one, as `viewer` sees it.
pub async fn voting(
    connection: &mut PgConnection,
    whiteboard_id: Uuid,
    viewer: Uuid,
) -> Result<Option<Voting>, AppError> {
    let Some((id, title, votes_each, started_at, ended_at)) =
        voting_row(&mut *connection, whiteboard_id).await?
    else {
        return Ok(None);
    };
    let mine = sqlx::query_scalar::<_, String>(
        "SELECT element_id FROM whiteboard_votes \
         WHERE voting_id = $1 AND voter_actor_id = $2 ORDER BY cast_at, element_id",
    )
    .bind(id)
    .bind(viewer)
    .fetch_all(&mut *connection)
    .await?;
    let voters = sqlx::query_scalar::<_, i64>(
        "SELECT count(DISTINCT voter_actor_id) FROM whiteboard_votes WHERE voting_id = $1",
    )
    .bind(id)
    .fetch_one(&mut *connection)
    .await?;
    let open = ended_at.is_none();
    // Counts are for an ended session only: an open one would tell each
    // voter how the others are leaning.
    let tally = if open {
        None
    } else {
        Some(
            sqlx::query_as::<_, (String, i64, Option<String>, bool)>(
                "SELECT vote.element_id, count(*), \
                        left(COALESCE( \
                            (SELECT COALESCE(label.data->>'originalText', label.data->>'text') \
                             FROM whiteboard_elements label \
                             WHERE label.whiteboard_id = $2 AND NOT label.is_deleted \
                               AND label.data->>'containerId' = vote.element_id \
                               AND label.element_type = 'text' LIMIT 1), \
                            element.data->>'originalText', element.data->>'text', \
                            element.data->>'name', ''), $3), \
                        element.element_id IS NULL OR element.is_deleted \
                 FROM whiteboard_votes vote \
                 LEFT JOIN whiteboard_elements element \
                   ON element.whiteboard_id = $2 AND element.element_id = vote.element_id \
                 WHERE vote.voting_id = $1 \
                 GROUP BY vote.element_id, element.element_id, element.is_deleted, element.data \
                 ORDER BY count(*) DESC, vote.element_id LIMIT $4",
            )
            .bind(id)
            .bind(whiteboard_id)
            .bind(LABEL_CHARS as i32)
            .bind(MAX_TALLY)
            .fetch_all(&mut *connection)
            .await?
            .into_iter()
            .map(|(element_id, votes, label, gone)| TallyLine {
                element_id,
                votes,
                label: label
                    .unwrap_or_default()
                    .split_whitespace()
                    .collect::<Vec<_>>()
                    .join(" "),
                gone,
            })
            .collect(),
        )
    };
    Ok(Some(Voting {
        id,
        title,
        votes_each,
        open,
        started_at,
        ended_at,
        votes_left: (votes_each - mine.len() as i32).max(0),
        mine,
        voters,
        tally,
    }))
}

/// The board's timer while it runs, and for a minute after it runs out.
pub async fn timer(
    connection: &mut PgConnection,
    whiteboard_id: Uuid,
) -> Result<Option<Timer>, AppError> {
    Ok(sqlx::query_as::<_, (i32, String, f64)>(&format!(
        "SELECT seconds, to_char(ends_at AT TIME ZONE 'UTC', {STAMP}), \
                GREATEST(0, EXTRACT(EPOCH FROM ends_at - now()))::float8 \
         FROM whiteboard_timers \
         WHERE whiteboard_id = $1 AND stopped_at IS NULL \
           AND ends_at > now() - interval '1 minute'"
    ))
    .bind(whiteboard_id)
    .fetch_optional(&mut *connection)
    .await?
    .map(|(seconds, ends_at, remaining)| Timer {
        seconds,
        ends_at,
        remaining_seconds: remaining.ceil() as i64,
    }))
}

async fn holds(call: &mut OpCall<'_>, permission: Perm) -> Result<bool, OpError> {
    let caller = &call.ctx.caller;
    let at = call.ctx.lands();
    let tx = call.tx().await?;
    Ok(
        crate::access::check(tx, caller, crate::access::Need::permission(permission), at)
            .await?
            .is_ok(),
    )
}

/// The board, for a call that changes its voting or timer: one in the trash
/// takes neither.
async fn live_board(call: &mut OpCall<'_>, id: Uuid) -> Result<super::BoardAccess, OpError> {
    let caller = whiteboard_commands::caller_of(call.ctx);
    let tx = call.tx().await?;
    let board = access(tx, &caller, id, false).await?;
    if board.deleted {
        return Err(OpError::Conflict {
            reason: ConflictReason::State { code: "deleted" },
            message: "That whiteboard is in the trash. Restore it with whiteboard_update \
                      deleted: false first."
                .into(),
            current: None,
        });
    }
    Ok(board)
}

async fn announce(
    call: &mut OpCall<'_>,
    ty: &'static events::EventType,
    board: &super::BoardAccess,
    id: Uuid,
) -> Result<(), OpError> {
    let actor = call.account_id();
    let tx = call.tx().await?;
    events::emit(
        tx,
        NewEvent::thing(ty, board.project_id, "whiteboard", id)
            .actor(actor)
            .workspace(board.organization_id)
            .payload(json!({ "whiteboardId": id })),
    )
    .await?;
    Ok(())
}

async fn seen(call: &mut OpCall<'_>, id: Uuid) -> Result<Facilitation, OpError> {
    let viewer = call.account_id();
    let can_run = holds(call, Perm::WhiteboardsEdit).await?;
    let can_vote = holds(call, Perm::WhiteboardsComment).await?;
    let tx = call.tx().await?;
    Ok(Facilitation {
        voting: voting(tx, id, viewer).await?,
        timer: timer(tx, id).await?,
        can_run,
        can_vote,
    })
}

#[derive(Debug, Deserialize, Serialize, JsonSchema)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct WhiteboardFacilitationInput {
    /// The board: its id or a link to it.
    pub whiteboard_id: IdRef,
}

impl Targeted for WhiteboardFacilitationInput {
    fn target(&self) -> Target {
        Target::thing("whiteboard", self.whiteboard_id.id())
    }
}

// ---------------------------------------------------------------------------
// whiteboard_facilitation_get

pub struct WhiteboardFacilitationGet;

impl Operation for WhiteboardFacilitationGet {
    const NAME: &'static str = "whiteboard_facilitation_get";
    const KIND: OpKind = OpKind::Describe;
    const MODULE: &'static str = "whiteboards";
    const PERMISSION: Option<Perm> = None;
    const IDEMPOTENCY: Idempotency = Idempotency::None;
    const TITLE: &'static str = "Read a whiteboard's voting and timer";
    const DESCRIPTION: &'static str = "The board's voting session and timer as you see them. \
        While voting is open you are shown your own votes, how many you have left and how \
        many accounts have voted; once it has ended, the votes each element got. Nobody is \
        shown who voted for what. The timer says when it ends and what is left.";

    type Input = WhiteboardFacilitationInput;
    type Output = Facilitation;

    async fn run(
        call: &mut OpCall<'_>,
        input: WhiteboardFacilitationInput,
    ) -> Result<Facilitation, OpError> {
        seen(call, input.whiteboard_id.id()).await
    }
}

// ---------------------------------------------------------------------------
// whiteboard_voting_start

pub struct WhiteboardVotingStart;

#[derive(Debug, Deserialize, Serialize, JsonSchema)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct WhiteboardVotingStartInput {
    /// The board: its id or a link to it.
    pub whiteboard_id: IdRef,
    /// What is being voted on, in a few words. Left out, "Vote".
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub title: Option<String>,
    /// Votes each person gets, 1 to 20. Left out, 3.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub votes_each: Option<i32>,
}

impl Targeted for WhiteboardVotingStartInput {
    fn target(&self) -> Target {
        Target::thing("whiteboard", self.whiteboard_id.id())
    }
}

impl Operation for WhiteboardVotingStart {
    const NAME: &'static str = "whiteboard_voting_start";
    const KIND: OpKind = OpKind::Create;
    const MODULE: &'static str = "whiteboards";
    const PERMISSION: Option<Perm> = Some(Perm::WhiteboardsEdit);
    const IDEMPOTENCY: Idempotency = Idempotency::Dispatcher;
    const TITLE: &'static str = "Start voting on a whiteboard";
    const DESCRIPTION: &'static str = "Start a voting session on a board: everyone who may \
        comment on it gets votesEach votes to put on its elements with whiteboard_vote_set, \
        at most one on each. Nobody sees anyone else's votes until whiteboard_voting_stop \
        ends it and shows the count per element. A board has one open session at a time.";
    const EMITS: &'static [&'static str] = &["whiteboard.voting_changed"];

    type Input = WhiteboardVotingStartInput;
    type Output = Facilitation;

    async fn run(
        call: &mut OpCall<'_>,
        input: WhiteboardVotingStartInput,
    ) -> Result<Facilitation, OpError> {
        let id = input.whiteboard_id.id();
        let title = input
            .title
            .as_deref()
            .map(|title| title.split_whitespace().collect::<Vec<_>>().join(" "))
            .filter(|title| !title.is_empty())
            .unwrap_or_else(|| "Vote".to_owned());
        if title.chars().count() > 120 || title.chars().any(char::is_control) {
            return Err(OpError::invalid(
                "title",
                "Keep the title to one line of 120 characters.",
            ));
        }
        let votes_each = input.votes_each.unwrap_or(3);
        if !(1..=MAX_VOTES_EACH).contains(&votes_each) {
            return Err(OpError::invalid(
                "votesEach",
                "Give each person 1 to 20 votes.",
            ));
        }
        let board = live_board(call, id).await?;
        let actor = call.account_id();
        let tx = call.tx().await?;
        // One open session a board: the board's row is the lock two starts
        // at once wait on.
        super::store::lock(tx, id).await?;
        let open = sqlx::query_scalar::<_, bool>(
            "SELECT EXISTS (SELECT 1 FROM whiteboard_votings \
             WHERE whiteboard_id = $1 AND ended_at IS NULL)",
        )
        .bind(id)
        .fetch_one(&mut **tx)
        .await
        .map_err(AppError::from)?;
        if open {
            return Err(OpError::Conflict {
                reason: ConflictReason::State {
                    code: "voting_open",
                },
                message: "This board has a voting session open already. End it with \
                          whiteboard_voting_stop before starting another."
                    .into(),
                current: None,
            });
        }
        let voting_id = Uuid::now_v7();
        sqlx::query(
            "INSERT INTO whiteboard_votings \
               (id, workspace_id, whiteboard_id, title, votes_each, started_by_actor_id) \
             VALUES ($1, $2, $3, $4, $5, $6)",
        )
        .bind(voting_id)
        .bind(board.organization_id)
        .bind(id)
        .bind(&title)
        .bind(votes_each)
        .bind(actor)
        .execute(&mut **tx)
        .await
        .map_err(AppError::from)?;
        announce(call, &catalog::WHITEBOARD_VOTING_CHANGED, &board, id).await?;
        call.audit_target(
            "whiteboard",
            id,
            json!({ "voting": voting_id, "votesEach": votes_each }),
        );
        seen(call, id).await
    }
}

// ---------------------------------------------------------------------------
// whiteboard_voting_stop

pub struct WhiteboardVotingStop;

impl Operation for WhiteboardVotingStop {
    const NAME: &'static str = "whiteboard_voting_stop";
    const KIND: OpKind = OpKind::Change;
    const MODULE: &'static str = "whiteboards";
    const PERMISSION: Option<Perm> = Some(Perm::WhiteboardsEdit);
    const IDEMPOTENCY: Idempotency = Idempotency::Dispatcher;
    const TITLE: &'static str = "End voting on a whiteboard";
    const DESCRIPTION: &'static str = "End the board's open voting session. No more votes are \
        taken, and everyone who can open the board sees how many votes each element got \
        (never who gave them). Ending a session that has ended changes nothing.";
    const EMITS: &'static [&'static str] = &["whiteboard.voting_changed"];

    type Input = WhiteboardFacilitationInput;
    type Output = Facilitation;

    async fn run(
        call: &mut OpCall<'_>,
        input: WhiteboardFacilitationInput,
    ) -> Result<Facilitation, OpError> {
        let id = input.whiteboard_id.id();
        let board = live_board(call, id).await?;
        let actor = call.account_id();
        let tx = call.tx().await?;
        let ended = sqlx::query_scalar::<_, Uuid>(
            "UPDATE whiteboard_votings SET ended_at = now(), ended_by_actor_id = $2 \
             WHERE whiteboard_id = $1 AND ended_at IS NULL RETURNING id",
        )
        .bind(id)
        .bind(actor)
        .fetch_optional(&mut **tx)
        .await
        .map_err(AppError::from)?;
        if let Some(voting_id) = ended {
            announce(call, &catalog::WHITEBOARD_VOTING_CHANGED, &board, id).await?;
            call.audit_target(
                "whiteboard",
                id,
                json!({ "voting": voting_id, "ended": true }),
            );
        }
        seen(call, id).await
    }
}

// ---------------------------------------------------------------------------
// whiteboard_vote_set

pub struct WhiteboardVoteSet;

#[derive(Debug, Deserialize, Serialize, JsonSchema)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct WhiteboardVoteSetInput {
    /// The board: its id or a link to it.
    pub whiteboard_id: IdRef,
    /// The element the vote is for (an id from whiteboard_get).
    pub element_id: String,
    /// false takes your vote back. Left out, true.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub on: Option<bool>,
}

impl Targeted for WhiteboardVoteSetInput {
    fn target(&self) -> Target {
        Target::thing("whiteboard", self.whiteboard_id.id())
    }
}

impl Operation for WhiteboardVoteSet {
    const NAME: &'static str = "whiteboard_vote_set";
    const KIND: OpKind = OpKind::Change;
    const MODULE: &'static str = "whiteboards";
    const PERMISSION: Option<Perm> = Some(Perm::WhiteboardsComment);
    const IDEMPOTENCY: Idempotency = Idempotency::Dispatcher;
    // A vote is one account's own choice; a rule doesn't cast one.
    const AUTOMATION: bool = false;
    const TITLE: &'static str = "Vote for a whiteboard element";
    const DESCRIPTION: &'static str = "Put one of your votes on an element of a board while \
        its voting session is open, or take it back with on: false. Each account has the \
        session's votesEach votes and at most one on any element, however often it calls. \
        The answer is the session as you now see it: your votes and how many are left. \
        Nobody is shown who voted for what.";
    const EMITS: &'static [&'static str] = &["whiteboard.voting_changed"];

    type Input = WhiteboardVoteSetInput;
    type Output = Facilitation;

    async fn run(
        call: &mut OpCall<'_>,
        input: WhiteboardVoteSetInput,
    ) -> Result<Facilitation, OpError> {
        let id = input.whiteboard_id.id();
        if !super::elements::valid_id(&input.element_id) {
            return Err(OpError::invalid(
                "elementId",
                "That isn't an element's id. Read the board's elements with whiteboard_get.",
            ));
        }
        let on = input.on.unwrap_or(true);
        let board = live_board(call, id).await?;
        let actor = call.account_id();
        let tx = call.tx().await?;
        // The session's row is locked, so a vote and the session's end, or
        // two of one account's votes at once, take their turn.
        let Some((voting_id, votes_each)) = sqlx::query_as::<_, (Uuid, i32)>(
            "SELECT id, votes_each FROM whiteboard_votings \
             WHERE whiteboard_id = $1 AND ended_at IS NULL FOR UPDATE",
        )
        .bind(id)
        .fetch_optional(&mut **tx)
        .await
        .map_err(AppError::from)?
        else {
            return Err(OpError::Conflict {
                reason: ConflictReason::State {
                    code: "voting_closed",
                },
                message: "No voting is open on this board. Someone who edits it starts one \
                          with whiteboard_voting_start."
                    .into(),
                current: None,
            });
        };
        let changed = if on {
            let there = sqlx::query_scalar::<_, bool>(
                "SELECT EXISTS (SELECT 1 FROM whiteboard_elements \
                 WHERE whiteboard_id = $1 AND element_id = $2 AND NOT is_deleted)",
            )
            .bind(id)
            .bind(&input.element_id)
            .fetch_one(&mut **tx)
            .await
            .map_err(AppError::from)?;
            if !there {
                return Err(OpError::invalid(
                    "elementId",
                    "No such element is on the board now. Read it again with whiteboard_get.",
                ));
            }
            let cast = sqlx::query_scalar::<_, String>(
                "SELECT element_id FROM whiteboard_votes \
                 WHERE voting_id = $1 AND voter_actor_id = $2",
            )
            .bind(voting_id)
            .bind(actor)
            .fetch_all(&mut **tx)
            .await
            .map_err(AppError::from)?;
            if cast.contains(&input.element_id) {
                false
            } else if cast.len() as i32 >= votes_each {
                return Err(OpError::Conflict {
                    reason: ConflictReason::State {
                        code: "no_votes_left",
                    },
                    message: "You have used all your votes. Take one back with on: false to \
                              move it."
                        .into(),
                    current: None,
                });
            } else {
                sqlx::query(
                    "INSERT INTO whiteboard_votes \
                       (voting_id, workspace_id, voter_actor_id, element_id) \
                     VALUES ($1, $2, $3, $4) ON CONFLICT DO NOTHING",
                )
                .bind(voting_id)
                .bind(board.organization_id)
                .bind(actor)
                .bind(&input.element_id)
                .execute(&mut **tx)
                .await
                .map_err(AppError::from)?;
                true
            }
        } else {
            // A vote taken back is the voter's own row, while the session
            // is open; an ended session's votes stay as they were cast.
            sqlx::query(
                "DELETE FROM whiteboard_votes \
                 WHERE voting_id = $1 AND voter_actor_id = $2 AND element_id = $3",
            )
            .bind(voting_id)
            .bind(actor)
            .bind(&input.element_id)
            .execute(&mut **tx)
            .await
            .map_err(AppError::from)?
            .rows_affected()
                > 0
        };
        if changed {
            announce(call, &catalog::WHITEBOARD_VOTING_CHANGED, &board, id).await?;
        }
        // Which element is the voter's own business: the audit row says a
        // vote was cast or taken back, and no more.
        call.audit_target("whiteboard", id, json!({ "voting": voting_id, "on": on }));
        seen(call, id).await
    }
}

// ---------------------------------------------------------------------------
// whiteboard_timer_set

pub struct WhiteboardTimerSet;

#[derive(Debug, Deserialize, Serialize, JsonSchema)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct WhiteboardTimerSetInput {
    /// The board: its id or a link to it.
    pub whiteboard_id: IdRef,
    /// How long from now, in seconds, up to four hours. 0 stops the timer.
    pub seconds: i32,
}

impl Targeted for WhiteboardTimerSetInput {
    fn target(&self) -> Target {
        Target::thing("whiteboard", self.whiteboard_id.id())
    }
}

impl Operation for WhiteboardTimerSet {
    const NAME: &'static str = "whiteboard_timer_set";
    const KIND: OpKind = OpKind::Change;
    const MODULE: &'static str = "whiteboards";
    const PERMISSION: Option<Perm> = Some(Perm::WhiteboardsEdit);
    const IDEMPOTENCY: Idempotency = Idempotency::Dispatcher;
    const TITLE: &'static str = "Set a whiteboard's timer";
    const DESCRIPTION: &'static str = "Start the board's timer for a number of seconds from \
        now (it replaces one that is running), or stop it with seconds: 0. Everyone with the \
        board open sees the same countdown. Nothing happens by itself when it runs out: the \
        board shows that time is up.";
    const EMITS: &'static [&'static str] = &["whiteboard.timer_changed"];

    type Input = WhiteboardTimerSetInput;
    type Output = Facilitation;

    async fn run(
        call: &mut OpCall<'_>,
        input: WhiteboardTimerSetInput,
    ) -> Result<Facilitation, OpError> {
        let id = input.whiteboard_id.id();
        if !(0..=MAX_TIMER_SECONDS).contains(&input.seconds) {
            return Err(OpError::invalid(
                "seconds",
                "Set the timer for up to four hours (14400 seconds), or 0 to stop it.",
            ));
        }
        let board = live_board(call, id).await?;
        let actor = call.account_id();
        let tx = call.tx().await?;
        let changed = if input.seconds == 0 {
            sqlx::query(
                "UPDATE whiteboard_timers SET stopped_at = now() \
                 WHERE whiteboard_id = $1 AND stopped_at IS NULL \
                   AND ends_at > now() - interval '1 minute'",
            )
            .bind(id)
            .execute(&mut **tx)
            .await
            .map_err(AppError::from)?
            .rows_affected()
                > 0
        } else {
            sqlx::query(
                "INSERT INTO whiteboard_timers \
                   (whiteboard_id, workspace_id, seconds, ends_at, started_by_actor_id) \
                 VALUES ($1, $2, $3, now() + make_interval(secs => $3), $4) \
                 ON CONFLICT (whiteboard_id) DO UPDATE SET \
                   seconds = EXCLUDED.seconds, ends_at = EXCLUDED.ends_at, \
                   started_by_actor_id = EXCLUDED.started_by_actor_id, \
                   started_at = now(), stopped_at = NULL",
            )
            .bind(id)
            .bind(board.organization_id)
            .bind(input.seconds)
            .bind(actor)
            .execute(&mut **tx)
            .await
            .map_err(AppError::from)?;
            true
        };
        if changed {
            announce(call, &catalog::WHITEBOARD_TIMER_CHANGED, &board, id).await?;
        }
        call.audit_target("whiteboard", id, json!({ "timerSeconds": input.seconds }));
        seen(call, id).await
    }
}
