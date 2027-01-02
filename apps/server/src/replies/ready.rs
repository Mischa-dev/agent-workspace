//! Which agents can answer you now, what each is for, and why one can't
//! (AWD-363).
//!
//! Someone about to tag an agent needs three things: what it is for,
//! whether anything will come back, and if not, why. Each was known, in a
//! different place: its reach (`reach`), whom it answers (`who_can_ask`),
//! whether it picked up what it was asked lately, and for one the
//! workspace runs itself, whether the person asking has an account to run
//! it on. This read puts them in one answer, for the person asking.

use agent_workspace_kernel::wakes::{self, WhoCanAsk};
use chrono::{DateTime, Utc};
use rmcp::schemars::{self, JsonSchema};
use serde::{Deserialize, Serialize};
use sqlx::{FromRow, PgConnection};
use uuid::Uuid;

use super::reach::{Reach, Reached, reach_of};
use crate::{
    AppState, access,
    error::AppError,
    harness_catalog::Harnesses,
    launch,
    ops::{Idempotency, OpCall, OpError, OpKind, Operation, Perm, Target, Targeted, refs::IdRef},
};

/// The most agents one call describes.
const MOST: usize = 50;

/// Which agents can answer you now.
pub struct AgentReadyList;

#[derive(Debug, Deserialize, Serialize, JsonSchema)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct AgentReadyListInput {
    /// Only these agents, at most 50. Accounts that aren't agents here are
    /// left out of the answer. Left out: every agent in `spaceId`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub accounts: Option<Vec<IdRef>>,
    /// Only agents that work in this space.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub space_id: Option<IdRef>,
}

impl Targeted for AgentReadyListInput {
    fn target(&self) -> Target {
        match self.space_id {
            Some(space) => Target::Space(space.id()),
            None => Target::Workspace(None),
        }
    }
}

/// Why an agent won't answer you now.
#[derive(Clone, Copy, Debug, Eq, PartialEq, Serialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum NotReady {
    /// It is paused or turned off.
    TurnedOff,
    /// It has never been in touch.
    NeverConnected,
    /// It isn't in touch and nothing here can wake it.
    NotRunning,
    /// It doesn't answer messages.
    TakesNoRequests,
    /// Its settings don't let you ask it.
    NotForYou,
    /// It starts a run, and your role here can't start runs.
    CantStartRuns,
    /// It starts a run, and there is no signed-in account of yours to
    /// run it on.
    NoAccount,
    /// It starts a run, and its space has no code repository to work in.
    NoRepository,
    /// It was told of its latest messages and picked none of them up.
    NotPickingUp,
}

/// One agent, as the caller could ask it now.
#[derive(Debug, Serialize, JsonSchema)]
#[serde(rename_all = "camelCase")]
pub struct ReadyAgent {
    #[schemars(with = "String")]
    pub account_id: Uuid,
    pub name: String,
    pub handle: String,
    /// What it is for, in a few words.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub about: Option<String>,
    /// online, asleep (it starts when asked), offline, never_connected or off.
    pub reach: Reach,
    /// Whether tagging it now should get you an answer.
    pub can_answer: bool,
    /// Why not.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub why: Option<NotReady>,
    /// Why not, in words.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub reason: Option<String>,
    /// When it was last in touch, to within five minutes.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub last_seen_at: Option<DateTime<Utc>>,
}

#[derive(Debug, Serialize, JsonSchema)]
#[serde(rename_all = "camelCase")]
pub struct AgentReadyListOutput {
    /// Those that can answer you first, each part by name.
    pub agents: Vec<ReadyAgent>,
}

#[derive(FromRow)]
struct AgentRow {
    account_id: Uuid,
    name: String,
    handle: String,
    takes_requests: bool,
    who_can_ask: String,
    chosen: bool,
    /// The space whose built-in worker it is.
    worker_space: Option<Uuid>,
    worker_space_name: Option<String>,
    worker_enabled: Option<bool>,
    /// Nobody has signed in an account for its runs yet.
    worker_pending: Option<bool>,
    /// A host starts a run for it when it is named.
    host_starts: bool,
    missed: i64,
    missed_lately: i64,
}

impl Operation for AgentReadyList {
    const NAME: &'static str = "agent_ready_list";
    const KIND: OpKind = OpKind::Query;
    const MODULE: &'static str = "agents";
    const PERMISSION: Option<Perm> = None;
    const IDEMPOTENCY: Idempotency = Idempotency::None;
    const TITLE: &'static str = "See which agents can answer you now";
    const DESCRIPTION: &'static str = "Before you ask or tag an agent: what each one is for, \
        whether it can answer you now, and in words why not (it isn't running, it is set to \
        answer only some people, it hasn't picked up its latest messages, or you have no \
        signed-in account to run it on). Pass spaceId for every agent in a space, or accounts \
        for the ones you name.";

    type Input = AgentReadyListInput;
    type Output = AgentReadyListOutput;

    async fn run(
        call: &mut OpCall<'_>,
        input: AgentReadyListInput,
    ) -> Result<AgentReadyListOutput, OpError> {
        let accounts = input.accounts.map(|accounts| {
            let mut accounts: Vec<Uuid> = accounts.into_iter().map(IdRef::id).collect();
            accounts.sort_unstable();
            accounts.dedup();
            accounts
        });
        if accounts
            .as_ref()
            .is_some_and(|accounts| accounts.len() > MOST)
        {
            return Err(OpError::invalid("accounts", "Name at most 50 agents."));
        }
        let space = input.space_id.map(IdRef::id);
        if accounts.is_none() && space.is_none() {
            return Err(OpError::invalid(
                "spaceId",
                "Pass spaceId, accounts or both.",
            ));
        }
        let state = call.state;
        let viewer = call.account_id();
        let workspace = call.ctx.workspace_id;
        let tx = call.tx().await?;
        let rows = agents(tx, workspace, viewer, space, accounts.as_deref()).await?;
        let ids: Vec<Uuid> = rows.iter().map(|row| row.account_id).collect();
        let reached = reach_of(tx, workspace, &ids).await?;
        let mut about = about_of(tx, &ids).await?;
        let asker_answers = super::author_answers(tx, viewer).await?;
        let mut agents = Vec::with_capacity(rows.len());
        for row in rows {
            let Some((_, reached)) = reached
                .iter()
                .find(|(account, _)| *account == row.account_id)
            else {
                continue;
            };
            let not_ready =
                why_not(state, tx, viewer, asker_answers, space, &row, *reached).await?;
            let about = about.remove(&row.account_id).or_else(|| {
                row.worker_space_name
                    .map(|space| format!("Starts a coding run in {space}"))
            });
            let (why, reason) = not_ready.unzip();
            agents.push(ReadyAgent {
                account_id: row.account_id,
                name: row.name,
                handle: row.handle,
                about,
                reach: reached.reach,
                can_answer: why.is_none(),
                why,
                reason,
                last_seen_at: reached.seen_at,
            });
        }
        // They come by name; the sort keeps that within each part.
        agents.sort_by_key(|agent| !agent.can_answer);
        Ok(AgentReadyListOutput { agents })
    }
}

/// What each of these agents is for, in a few words, where someone said.
pub(crate) async fn about_of(
    connection: &mut PgConnection,
    accounts: &[Uuid],
) -> Result<std::collections::HashMap<Uuid, String>, AppError> {
    Ok(sqlx::query_as::<_, (Uuid, String)>(
        r#"
        SELECT said.account_id, said.about
        FROM (
            SELECT actor.id AS account_id,
                   COALESCE(NULLIF(btrim(own.title), ''),
                            NULLIF(btrim(kind_of.description), '')) AS about
            FROM actors actor
            LEFT JOIN account_profiles own ON own.account_id = actor.id
            LEFT JOIN agent_profiles kind_of
              ON kind_of.actor_id = actor.id AND kind_of.enabled
            WHERE actor.id = ANY($1)
        ) said
        WHERE said.about IS NOT NULL
        "#,
    )
    .bind(accounts)
    .fetch_all(connection)
    .await?
    .into_iter()
    .collect())
}

async fn agents(
    connection: &mut PgConnection,
    workspace: Uuid,
    viewer: Uuid,
    space: Option<Uuid>,
    accounts: Option<&[Uuid]>,
) -> Result<Vec<AgentRow>, AppError> {
    Ok(sqlx::query_as::<_, AgentRow>(
        r#"
        SELECT actor.id AS account_id, named.display_name AS name, named.handle,
               actor.accepts_reply_requests AS takes_requests, actor.who_can_ask,
               EXISTS (SELECT 1 FROM account_askers chosen
                       WHERE chosen.account_id = actor.id AND chosen.asker_account_id = $2)
                   AS chosen,
               worker.project_id AS worker_space, worker.space_name AS worker_space_name,
               worker.enabled AS worker_enabled, worker.pending_setup AS worker_pending,
               EXISTS (SELECT 1 FROM host_agents binding
                       JOIN hosts machine ON machine.id = binding.host_id
                       WHERE binding.account_id = actor.id AND binding.status = 'active'
                         AND binding.hears = 'starts' AND machine.status <> 'revoked')
                   AS host_starts,
               missed.known AS missed, missed.lately AS missed_lately
        FROM actors actor
        LEFT JOIN LATERAL (
            SELECT worker.project_id, worker.enabled, worker.pending_setup, place.name AS space_name
            FROM execution_workers worker
            JOIN projects place ON place.id = worker.project_id
            WHERE worker.actor_id = actor.id AND ($3::uuid IS NULL OR worker.project_id = $3)
              AND place.organization_id = $1
              -- It is its space's own: known to those who know the space.
              AND space_readable_by(worker.project_id, $2)
              AND ($6::uuid[] IS NULL OR worker.project_id = ANY($6))
            ORDER BY worker.enabled DESC, worker.project_id
            LIMIT 1
        ) worker ON true
        -- A worker goes by its name in its space, any other agent by its
        -- name in the workspace.
        CROSS JOIN LATERAL (
            SELECT * FROM place_profile(worker.project_id, actor.id)
            WHERE worker.project_id IS NOT NULL
            UNION ALL
            SELECT * FROM account_profile(actor.id, $1) WHERE worker.project_id IS NULL
        ) named
        -- Messages that asked it and that it never picked up, since the last
        -- one it did, in conversations the viewer can see.
        CROSS JOIN LATERAL (
            SELECT count(*) AS known,
                   count(*) FILTER (WHERE request.created_at > now() - interval '2 days')
                       AS lately
            FROM reply_requests request
            JOIN conversations place ON place.id = request.conversation_id
            WHERE request.agent_actor_id = actor.id AND request.required
              AND request.created_at > now() - interval '14 days'
              AND (request.status = 'expired' AND request.claimed_at IS NULL
                   OR request.status = 'pending' AND request.unresponsive_at IS NOT NULL)
              AND NOT EXISTS (
                  SELECT 1 FROM reply_requests picked_up
                  WHERE picked_up.agent_actor_id = actor.id
                    AND picked_up.claimed_at >= request.created_at)
              AND place.workspace_id IN ($1, direct_scope_id())
              AND conversation_visible_to(place.id, $2)
        ) missed
        WHERE actor.kind IN ('external_agent', 'execution_worker') -- // kind-check: mechanical (which accounts the word agent covers)
          AND (worker.project_id IS NOT NULL OR EXISTS (
              SELECT 1 FROM organization_memberships member
              WHERE member.organization_id = $1 AND member.actor_id = actor.id
                AND member.enabled))
          AND ($4::uuid[] IS NULL OR actor.id = ANY($4))
          AND ($3::uuid IS NULL OR EXISTS (
              SELECT 1 FROM project_memberships here
              WHERE here.project_id = $3 AND here.actor_id = actor.id AND here.enabled))
        ORDER BY lower(named.display_name), actor.id
        LIMIT $5
        "#,
    )
    .bind(workspace)
    .bind(viewer)
    .bind(space)
    .bind(accounts)
    .bind(i64::try_from(MOST).unwrap_or(i64::MAX))
    .bind(access::Bounds::current(viewer, None).spaces)
    .fetch_all(connection)
    .await?)
}

/// Why tagging the agent now gets the viewer nothing, the first thing to
/// put right first. `None`: it can answer.
async fn why_not(
    state: &AppState,
    connection: &mut PgConnection,
    viewer: Uuid,
    asker_answers: bool,
    space: Option<Uuid>,
    row: &AgentRow,
    reached: Reached,
) -> Result<Option<(NotReady, String)>, AppError> {
    let said = |why, words: &str| Ok(Some((why, words.to_owned())));
    match reached.reach {
        Reach::Off => return said(NotReady::TurnedOff, "Turned off"),
        _ if row.worker_pending == Some(true) => {
            return said(
                NotReady::NoAccount,
                "Not set up: nobody has signed in an account for it",
            );
        }
        _ if row.worker_enabled == Some(false) => {
            return said(NotReady::TurnedOff, "Turned off");
        }
        Reach::NeverConnected => return said(NotReady::NeverConnected, "Never connected yet"),
        Reach::Offline => return said(NotReady::NotRunning, "Not running"),
        Reach::Online | Reach::Asleep => {}
    }
    // One that answers by a run needs no request to claim.
    let runs = row.worker_space.is_some() || (row.host_starts && !row.takes_requests);
    if !runs && !row.takes_requests {
        return said(NotReady::TakesNoRequests, "Doesn’t answer messages");
    }
    let who = WhoCanAsk::parse(&row.who_can_ask).unwrap_or_default();
    // Whether the viewer manages it matters only where the setting asks.
    let manages = matches!(who, WhoCanAsk::Chosen | WhoCanAsk::Owner)
        && super::manages(&mut *connection, viewer, row.account_id).await?;
    if !wakes::may_ask(who, asker_answers, manages, row.chosen) {
        return said(
            NotReady::NotForYou,
            match who {
                WhoCanAsk::Owner => "Answers only the people who manage it",
                WhoCanAsk::People => "Answers people, not other agents",
                _ => "Answers only chosen people",
            },
        );
    }
    if runs {
        if let Some(place) = row.worker_space.or(space)
            && !may_start_runs(&mut *connection, viewer, place).await?
        {
            return said(NotReady::CantStartRuns, "Your role here can’t start runs");
        }
        return match row.worker_space {
            Some(place) => no_run(state, connection, viewer, place, row.account_id).await,
            None => Ok(None),
        };
    }
    let missed = match reached.reach {
        // Back in touch, it may only just have started: one is no pattern.
        Reach::Online => row.missed_lately.max(1) - 1,
        _ => row.missed,
    };
    if missed == 0 {
        return Ok(None);
    }
    Ok(Some((
        NotReady::NotPickingUp,
        if row.missed == 1 {
            "Didn’t pick up its last message".to_owned()
        } else {
            format!("Didn’t pick up its last {} messages", row.missed)
        },
    )))
}

/// Whether the account may start runs in the space, through the app it is
/// calling from.
async fn may_start_runs(
    connection: &mut PgConnection,
    account: Uuid,
    space: Uuid,
) -> Result<bool, AppError> {
    if access::limit_hides(account, space, Perm::RunsLaunch) {
        return Ok(false);
    }
    Ok(
        sqlx::query_scalar::<_, bool>("SELECT space_seat_allows($1, $2, $3)")
            .bind(account)
            .bind(space)
            .bind(Perm::RunsLaunch.key())
            .fetch_one(connection)
            .await?,
    )
}

/// Why a tag of the space's own worker could start no run for the viewer.
/// As `launch::start_launch` picks: a connected runner or a host needs
/// neither a repository here nor an account of theirs.
async fn no_run(
    state: &AppState,
    connection: &mut PgConnection,
    viewer: Uuid,
    space: Uuid,
    worker: Uuid,
) -> Result<Option<(NotReady, String)>, AppError> {
    if crate::hosts::dispatch::binding_of(&mut *connection, worker)
        .await?
        .is_some()
    {
        return Ok(None);
    }
    let harness = launch::tag_harness(&mut *connection, space, viewer, worker).await?;
    let known = Harnesses::visible_on(state, &mut *connection).await?;
    if harness
        .as_deref()
        .is_some_and(|harness| known.runner_for(harness).is_some())
    {
        return Ok(None);
    }
    let has_repository = sqlx::query_scalar::<_, bool>(
        "SELECT EXISTS (SELECT 1 FROM repositories WHERE project_id = $1 AND enabled \
         AND trusted AND archived_at IS NULL AND preparation_state = 'ready')",
    )
    .bind(space)
    .fetch_one(&mut *connection)
    .await?;
    if !has_repository {
        return Ok(Some((
            NotReady::NoRepository,
            "This project has no code repository to work in".to_owned(),
        )));
    }
    if launch::launch_account(&mut *connection, space, viewer, harness.as_deref(), None)
        .await?
        .is_some()
    {
        return Ok(None);
    }
    Ok(Some((
        NotReady::NoAccount,
        match harness {
            Some(harness) => format!("You have no signed-in {} account", known.name(&harness)),
            None => "You have no signed-in account to run it on".to_owned(),
        },
    )))
}
