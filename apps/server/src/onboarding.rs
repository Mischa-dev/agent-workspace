//! P5: the first-run path, in three steps: say who you are, bring in your
//! first agent, say hi to it. Everything else a workspace can have
//! (projects, a repository, runs, roles) waits in the app until someone
//! wants it.
//!
//! `GET`/`PUT /api/v1/organizations/{organization_id}/onboarding`. It's the
//! person's own checklist, so there is no MCP tool: agents have the same
//! settings and tasks tools the path's steps use.
//!
//! Each step is read from what exists, as the person sees it, so doing one
//! anywhere in the app ticks it here: an agent that has been in touch, a
//! DM where it answered them. Only what can't be read is stored: the steps
//! they left for later, and whether they put the path away.

use axum::{Json, Router, extract::State, http::HeaderMap, routing::get};
use serde::{Deserialize, Serialize};
use sqlx::PgPool;
use uuid::Uuid;

use crate::{
    AppState,
    auth::{AuthenticatedActor, require_authenticated_write},
    error::{ApiJson, ApiPath, AppError},
    replies::reach::{Reach, reach_of},
};

pub fn router() -> Router<AppState> {
    Router::new().route(
        "/api/v1/organizations/{organization_id}/onboarding",
        get(read_http).put(update_http),
    )
}

/// The steps, in order.
pub const STEPS: [&str; 3] = ["name", "agent", "hello"];

/// Steps a person may leave for later. Saying hi needs an agent, so
/// leaving that one leaves both.
const OPTIONAL: [&str; 2] = ["agent", "hello"];

#[derive(Clone, Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Step {
    pub id: &'static str,
    pub done: bool,
    pub skipped: bool,
    pub optional: bool,
}

/// The agent the path is about: the one that answered them, else one that
/// is connected, else the newest here they may talk to.
#[derive(Clone, Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct FirstAgent {
    pub account_id: Uuid,
    pub name: String,
    pub handle: String,
    /// The ready-made teammate it was made as, for what to say to it first.
    pub teammate: Option<String>,
    /// It has been in touch, or starts by itself when asked something.
    pub connected: bool,
    /// Their DM with it, once there is one.
    pub conversation_id: Option<Uuid>,
}

#[derive(Clone, Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Onboarding {
    pub organization_id: Uuid,
    pub organization_name: String,
    pub steps: Vec<Step>,
    /// The first step neither done nor skipped.
    pub next_step: Option<&'static str>,
    pub complete: bool,
    pub dismissed: bool,
    pub agent: Option<FirstAgent>,
    /// Whether the person can add an agent here.
    pub can_add_agents: bool,
    /// Whether the person can change the workspace's settings.
    pub can_manage_workspace: bool,
}

#[derive(Default, sqlx::FromRow)]
struct Progress {
    skipped_steps: Vec<String>,
    dismissed: bool,
}

/// The workspace's name, while the person is an enabled member.
async fn membership(
    pool: &PgPool,
    organization_id: Uuid,
    actor_id: Uuid,
) -> Result<String, AppError> {
    sqlx::query_scalar::<_, String>(
        r#"
        SELECT organization.name
        FROM organization_memberships membership
        JOIN organizations organization ON organization.id = membership.organization_id
        WHERE membership.organization_id = $1 AND membership.actor_id = $2 AND membership.enabled
        "#,
    )
    .bind(organization_id)
    .bind(actor_id)
    .fetch_optional(crate::db::scoped(pool))
    .await?
    .ok_or(AppError::NotFound("organization"))
}

#[derive(sqlx::FromRow)]
struct Known {
    account_id: Uuid,
    name: String,
    handle: String,
    title: Option<String>,
    conversation_id: Option<Uuid>,
    answered: bool,
}

/// The agents here the person may talk to, with their DM and whether the
/// agent has answered something they said in it. A working note, a message
/// sent on the way to an answer and a removed one aren't answers, as in the
/// chat setup shows.
async fn known_agents(
    pool: &PgPool,
    organization_id: Uuid,
    actor_id: Uuid,
) -> Result<Vec<(Known, bool)>, AppError> {
    let mut connection = crate::db::scoped_tx(pool).await?;
    let accounts = sqlx::query_scalar::<_, Uuid>(
        r#"
        SELECT actor.id
        FROM organization_memberships membership
        JOIN actors actor ON actor.id = membership.actor_id
         AND actor.kind = 'external_agent' AND actor.status = 'active' -- // kind-check: mechanical (the step is bringing in an agent)
        WHERE membership.organization_id = $1 AND membership.enabled
        "#,
    )
    .bind(organization_id)
    .fetch_all(&mut *connection)
    .await?;
    // Asked of every agent before the list is cut short, so one that is
    // connected isn't lost behind newer ones that never were.
    let connected = reach_of(&mut connection, organization_id, &accounts)
        .await?
        .into_iter()
        .filter(|(_, reached)| !matches!(reached.reach, Reach::NeverConnected | Reach::Off))
        .map(|(account, _)| account)
        .collect::<Vec<_>>();
    let known = sqlx::query_as::<_, Known>(
        r#"
        SELECT actor.id AS account_id, profile.display_name AS name, profile.handle,
               about.title, dm.id AS conversation_id, COALESCE(dm.answered, false) AS answered
        FROM organization_memberships membership
        JOIN actors actor ON actor.id = membership.actor_id
         AND actor.kind = 'external_agent' AND actor.status = 'active' -- // kind-check: mechanical (the step is bringing in an agent)
        CROSS JOIN LATERAL account_profile(actor.id, $1) profile
        LEFT JOIN account_profiles about ON about.account_id = actor.id
        LEFT JOIN LATERAL (
            SELECT conversation.id, EXISTS (
                SELECT 1 FROM messages answer
                WHERE answer.conversation_id = conversation.id
                  AND answer.author_actor_id = actor.id
                  AND answer.removed_at IS NULL AND answer.register <> 'note' AND NOT answer.interim
                  AND EXISTS (
                      SELECT 1 FROM messages said
                      WHERE said.conversation_id = conversation.id
                        AND said.author_actor_id = $2 AND said.removed_at IS NULL
                        AND said.created_at < answer.created_at)
            ) AS answered
            FROM conversation_members mine
            JOIN conversation_members its
              ON its.conversation_id = mine.conversation_id AND its.actor_id = actor.id
            JOIN conversations conversation ON conversation.id = mine.conversation_id
            WHERE mine.actor_id = $2 AND conversation.kind = 'dm'
              AND conversation.archived_at IS NULL
              AND (NOT conversation.kept OR conversation.workspace_id = $1)
              AND conversation_visible_to(conversation.id, $2)
            ORDER BY answered DESC, conversation.next_entry_sequence DESC, conversation.id
            LIMIT 1
        ) dm ON true
        WHERE membership.organization_id = $1 AND membership.enabled
          AND (dm.id IS NOT NULL OR direct_may_start($2, actor.id))
        ORDER BY answered DESC, actor.id = ANY($3) DESC, membership.created_at DESC, actor.id
        LIMIT 25
        "#,
    )
    .bind(organization_id)
    .bind(actor_id)
    .bind(&connected)
    .fetch_all(&mut *connection)
    .await?;
    Ok(known
        .into_iter()
        .map(|one| {
            let connected = one.answered || connected.contains(&one.account_id);
            (one, connected)
        })
        .collect())
}

pub async fn onboarding_for(
    state: &AppState,
    organization_id: Uuid,
    actor_id: Uuid,
) -> Result<Onboarding, AppError> {
    let organization_name = membership(&state.pool, organization_id, actor_id).await?;
    let progress = sqlx::query_as::<_, Progress>(
        r#"
        SELECT skipped_steps, dismissed_at IS NOT NULL AS dismissed
        FROM onboarding_progress WHERE organization_id = $1 AND actor_id = $2
        "#,
    )
    .bind(organization_id)
    .bind(actor_id)
    .fetch_optional(crate::db::scoped(&state.pool))
    .await?
    .unwrap_or_default();
    let (can_manage_workspace, can_add_agents, modules) = {
        let mut connection = crate::db::scoped_tx(&state.pool).await?;
        let standing =
            crate::workspace::standing_of(&mut connection, actor_id, organization_id, false)
                .await?;
        (
            standing.may(crate::policy::Permission::SettingsManage),
            // Making its one-time setup message takes managing agents too.
            standing.may(crate::policy::Permission::AgentsCreate)
                && standing.may(crate::policy::Permission::AgentsManage),
            crate::modules::state::for_member(&mut connection, organization_id, actor_id).await?,
        )
    };
    let agents = known_agents(&state.pool, organization_id, actor_id).await?;
    let connected = agents.iter().any(|(_, connected)| *connected);
    let answered = agents.iter().any(|(agent, _)| agent.answered);
    let later = |id: &str| progress.skipped_steps.iter().any(|step| step == id);
    // Everyone gave a name to get here: with the first account, or with
    // the invitation they accepted.
    let steps = [
        ("name", true, false),
        ("agent", connected, later("agent")),
        (
            "hello",
            answered,
            later("hello") || (!connected && later("agent")),
        ),
    ]
    .into_iter()
    // AWD-75: steps of modules that are off don't show.
    .filter(|(id, _, _)| modules.allows_setup_step(id))
    .map(|(id, done, skipped)| Step {
        id,
        done,
        skipped: skipped && !done,
        optional: OPTIONAL.contains(&id),
    })
    .collect::<Vec<_>>();
    let next_step = steps
        .iter()
        .find(|step| !step.done && !step.skipped)
        .map(|step| step.id);
    // The one that answered comes first already; then one that can.
    let at = agents
        .iter()
        .position(|(agent, connected)| agent.answered || *connected)
        .unwrap_or(0);
    let agent = agents
        .into_iter()
        .nth(at)
        .map(|(agent, connected)| FirstAgent {
            account_id: agent.account_id,
            name: agent.name,
            handle: agent.handle,
            // It keeps the line its teammate's file gave it until someone
            // rewrites it, and then it is an agent of its own.
            teammate: agent.title.and_then(|title| {
                crate::external_agents::teammates::all()
                    .iter()
                    .find(|teammate| teammate.title == title)
                    .map(|teammate| teammate.id.clone())
            }),
            connected,
            conversation_id: agent.conversation_id,
        });
    Ok(Onboarding {
        organization_id,
        organization_name,
        complete: next_step.is_none(),
        next_step,
        steps,
        dismissed: progress.dismissed,
        agent,
        can_add_agents,
        can_manage_workspace,
    })
}

#[derive(Debug, Default, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct UpdateRequest {
    /// A step to leave for later, or to take back up with `unskip`.
    #[serde(default)]
    skip: Option<String>,
    #[serde(default)]
    unskip: Option<String>,
    /// Put the path away, or bring it back.
    #[serde(default)]
    dismissed: Option<bool>,
}

async fn read_http(
    State(state): State<AppState>,
    principal: AuthenticatedActor,
    ApiPath(organization_id): ApiPath<Uuid>,
) -> Result<Json<Onboarding>, AppError> {
    Ok(Json(
        onboarding_for(&state, organization_id, principal.actor_id).await?,
    ))
}

async fn update_http(
    State(state): State<AppState>,
    headers: HeaderMap,
    principal: AuthenticatedActor,
    ApiPath(organization_id): ApiPath<Uuid>,
    ApiJson(request): ApiJson<UpdateRequest>,
) -> Result<Json<Onboarding>, AppError> {
    require_authenticated_write(&state, &headers, &principal).await?;
    let actor_id = principal.actor_id;
    membership(&state.pool, organization_id, actor_id).await?;
    for step in [request.skip.as_deref(), request.unskip.as_deref()]
        .into_iter()
        .flatten()
    {
        if !OPTIONAL.contains(&step) {
            return Err(AppError::Validation("skip"));
        }
    }
    sqlx::query(
        r#"
        INSERT INTO onboarding_progress (organization_id, actor_id, skipped_steps, dismissed_at)
        VALUES ($1, $2,
                CASE WHEN $3::text IS NULL THEN '{}'::text[] ELSE ARRAY[$3::text] END,
                CASE WHEN $5::boolean THEN now() END)
        ON CONFLICT (organization_id, actor_id) DO UPDATE SET
            skipped_steps = array_remove(CASE
                WHEN $3::text IS NULL OR $3::text = ANY(onboarding_progress.skipped_steps)
                THEN onboarding_progress.skipped_steps
                ELSE array_append(onboarding_progress.skipped_steps, $3::text) END, $4::text),
            dismissed_at = CASE
                WHEN $5::boolean IS NULL THEN onboarding_progress.dismissed_at
                WHEN $5::boolean THEN COALESCE(onboarding_progress.dismissed_at, now())
                ELSE NULL END,
            updated_at = now()
        "#,
    )
    .bind(organization_id)
    .bind(actor_id)
    .bind(request.skip.as_deref())
    .bind(request.unskip.as_deref())
    .bind(request.dismissed)
    .execute(crate::db::scoped(&state.pool))
    .await?;
    Ok(Json(
        onboarding_for(&state, organization_id, actor_id).await?,
    ))
}
