//! Connected apps: the MCP clients (Claude Code, Codex, ChatGPT, ...) a
//! person has connected to their account. People can see what's connected,
//! turn the "via <app>" label on or off, and revoke access. `/connect.md` is
//! the setup guide a person sends to an agent or app so it can connect itself.

use axum::{
    Json, Router,
    extract::State,
    http::{HeaderMap, header},
    response::IntoResponse,
    routing::{get, patch, post},
};
use serde::{Deserialize, Serialize};
use sqlx::FromRow;
use uuid::Uuid;

use crate::{
    AppState,
    auth::{AuthenticatedActor, require_authenticated_write},
    error::{ApiJson, ApiPath, AppError},
    mcp::MCP_PATH,
};

pub(crate) mod acts_as;
pub mod agents;
pub mod ops;

pub fn router() -> Router<AppState> {
    Router::new()
        .route("/api/v1/account/connected-apps", get(list))
        .route("/api/v1/account/connected-apps/{id}", patch(update))
        .route("/api/v1/account/connected-apps/{id}/revoke", post(revoke))
        .route("/connect.md", get(setup_guide))
}

fn public_origin(state: &AppState) -> String {
    state
        .config
        .public_origin
        .clone()
        .unwrap_or_else(|| format!("http://{}", state.config.server_addr))
}

/// Plain-text setup instructions written for the agent or app itself.
async fn setup_guide(State(state): State<AppState>) -> impl IntoResponse {
    (
        [
            (header::CONTENT_TYPE, "text/markdown; charset=utf-8"),
            (header::CACHE_CONTROL, "public, max-age=300"),
        ],
        include_str!("connect.md").replace("{origin}", &public_origin(&state)),
    )
}

#[derive(Debug, FromRow, Serialize)]
#[serde(rename_all = "camelCase")]
struct ConnectedApp {
    id: Uuid,
    client_name: String,
    /// "full" or "read"
    access: String,
    /// Who the app acts as: "you", or the agent's name.
    acting_as: String,
    account_wide: bool,
    show_via: bool,
    created_at: String,
    last_used_at: Option<String>,
    /// Whether you connected it, so who it works as is yours to change.
    yours: bool,
    /// The agent's account, when it works as one.
    agent_id: Option<Uuid>,
    /// The agent connection the app acts as, for the management check.
    #[serde(skip)]
    agent_connection_id: Option<Uuid>,
}

#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
struct ConnectedAppsResponse {
    /// The address to give an MCP client.
    mcp_url: String,
    /// Setup instructions to send to an agent or app.
    guide_url: String,
    apps: Vec<ConnectedApp>,
}

const APP_SELECT: &str = r#"
    SELECT grant_row.id, client.client_name,
           CASE WHEN grant_row.scopes @> ARRAY['write']::text[] THEN 'full' ELSE 'read' END AS access,
           CASE WHEN grant_row.external_agent_connection_id IS NULL THEN 'you'
                ELSE COALESCE(agent.display_name, 'an agent') END AS acting_as,
           grant_row.account_wide, grant_row.show_via,
           grant_row.created_at::text AS created_at,
           COALESCE(grant_row.approved_by_account_id = $1, false) AS yours,
           CASE WHEN grant_row.external_agent_connection_id IS NOT NULL
                THEN grant_row.actor_id END AS agent_id,
           grant_row.external_agent_connection_id AS agent_connection_id,
           (SELECT max(access.last_used_at) FROM mcp_oauth_access_tokens access
            WHERE access.grant_id = grant_row.id)::text AS last_used_at
    FROM mcp_oauth_grants grant_row
    JOIN mcp_oauth_clients client ON client.id = grant_row.client_id
    LEFT JOIN external_agent_connections connection
      ON connection.id = grant_row.external_agent_connection_id
    LEFT JOIN project_memberships agent
      ON agent.project_id = connection.project_id AND agent.actor_id = connection.actor_id
"#;

async fn list(
    State(state): State<AppState>,
    principal: AuthenticatedActor,
) -> Result<Json<ConnectedAppsResponse>, AppError> {
    // A person sees apps connected as themselves, plus apps they connected as
    // one of the agents they manage.
    let apps = sqlx::query_as::<_, ConnectedApp>(&format!(
        r#"{APP_SELECT}
        WHERE grant_row.revoked_at IS NULL
          AND (grant_row.actor_id = $1 OR grant_row.approved_by_account_id = $1
               OR (grant_row.external_agent_connection_id IS NOT NULL
                   AND EXISTS (
                       SELECT 1 FROM project_memberships manager
                       WHERE manager.project_id = connection.project_id
                         AND manager.actor_id = $1 AND manager.enabled)))
        ORDER BY grant_row.created_at DESC
        LIMIT 100
        "#
    ))
    .bind(principal.actor_id)
    .fetch_all(crate::db::scoped(&state.pool))
    .await?;
    // Apps connected as an agent show only to those who may manage it
    // (external_agents::may_manage, the one rule; P0.6).
    let mut connection = crate::db::scoped_tx(&state.pool).await?;
    let mut managed = Vec::with_capacity(apps.len());
    for app in apps {
        let mine = match app.agent_connection_id {
            None => true,
            Some(_) if app.yours => true,
            Some(connection_id) => crate::external_agents::may_manage(
                &mut connection,
                principal.actor_id,
                connection_id,
            )
            .await?
            .is_some(),
        };
        if mine {
            managed.push(app);
        }
    }
    let apps = managed;
    let origin = public_origin(&state);
    Ok(Json(ConnectedAppsResponse {
        mcp_url: format!("{origin}{MCP_PATH}"),
        guide_url: format!("{origin}/connect.md"),
        apps,
    }))
}

/// The grant, if this person may manage it.
async fn owned_grant(
    transaction: &mut sqlx::Transaction<'_, sqlx::Postgres>,
    actor_id: Uuid,
    grant_id: Uuid,
) -> Result<(), AppError> {
    let grant = sqlx::query_as::<_, (Uuid, Option<Uuid>, Option<Uuid>)>(
        r#"
        SELECT actor_id, approved_by_account_id, external_agent_connection_id
        FROM mcp_oauth_grants
        WHERE id = $1 AND revoked_at IS NULL
        FOR UPDATE
        "#,
    )
    .bind(grant_id)
    .fetch_optional(&mut **transaction)
    .await?;
    let allowed = match grant {
        None => false,
        Some((grant_actor, _, _)) if grant_actor == actor_id => true,
        // Whoever connected it can always disconnect it.
        Some((_, Some(approved_by), _)) if approved_by == actor_id => true,
        Some((_, _, None)) => false,
        // An app acting as an agent: whoever may manage the agent (P0.6).
        Some((_, _, Some(connection_id))) => {
            crate::external_agents::may_manage(transaction, actor_id, connection_id)
                .await?
                .is_some()
        }
    };
    if allowed {
        Ok(())
    } else {
        Err(AppError::NotFound("connected app"))
    }
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct UpdateRequest {
    show_via: bool,
}

async fn update(
    State(state): State<AppState>,
    headers: HeaderMap,
    principal: AuthenticatedActor,
    ApiPath(grant_id): ApiPath<Uuid>,
    ApiJson(request): ApiJson<UpdateRequest>,
) -> Result<Json<ConnectedApp>, AppError> {
    require_authenticated_write(&state, &headers, &principal).await?;
    let mut transaction = crate::db::scoped_tx(&state.pool).await?;
    owned_grant(&mut transaction, principal.actor_id, grant_id).await?;
    sqlx::query("UPDATE mcp_oauth_grants SET show_via = $2 WHERE id = $1")
        .bind(grant_id)
        .bind(request.show_via)
        .execute(&mut *transaction)
        .await?;
    let app = sqlx::query_as::<_, ConnectedApp>(&format!("{APP_SELECT} WHERE grant_row.id = $2"))
        .bind(principal.actor_id)
        .bind(grant_id)
        .fetch_one(&mut *transaction)
        .await?;
    transaction.commit().await?;
    Ok(Json(app))
}

#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
struct RevokeResponse {
    id: Uuid,
    revoked: bool,
}

async fn revoke(
    State(state): State<AppState>,
    headers: HeaderMap,
    principal: AuthenticatedActor,
    ApiPath(grant_id): ApiPath<Uuid>,
) -> Result<Json<RevokeResponse>, AppError> {
    require_authenticated_write(&state, &headers, &principal).await?;
    let mut transaction = crate::db::scoped_tx(&state.pool).await?;
    owned_grant(&mut transaction, principal.actor_id, grant_id).await?;
    // Same effect as the client revoking its own token: the grant and every
    // access and refresh token issued from it stop working at once.
    sqlx::query(
        "UPDATE mcp_oauth_grants SET revoked_at = COALESCE(revoked_at, now()) WHERE id = $1",
    )
    .bind(grant_id)
    .execute(&mut *transaction)
    .await?;
    // The agents it could also act as go with it.
    agents::release(&mut transaction, grant_id).await?;
    sqlx::query(
        "UPDATE mcp_oauth_access_tokens SET revoked_at = COALESCE(revoked_at, now()) WHERE grant_id = $1",
    )
    .bind(grant_id)
    .execute(&mut *transaction)
    .await?;
    sqlx::query(
        "UPDATE mcp_oauth_refresh_tokens SET revoked_at = COALESCE(revoked_at, now()) WHERE grant_id = $1",
    )
    .bind(grant_id)
    .execute(&mut *transaction)
    .await?;
    sqlx::query(
        r#"
        INSERT INTO audit_events (
            id, actor_id, session_id, authentication_class, action,
            target_kind, target_id, outcome, metadata, mcp_oauth_grant_id
        ) VALUES ($1, $2, $3, 'password_session', 'connected_app.revoked',
                  'mcp_oauth_grant', $4, 'succeeded', '{}'::jsonb, $4)
        "#,
    )
    .bind(Uuid::now_v7())
    .bind(principal.actor_id)
    .bind(principal.session_id)
    .bind(grant_id)
    .execute(&mut *transaction)
    .await?;
    transaction.commit().await?;
    Ok(Json(RevokeResponse {
        id: grant_id,
        revoked: true,
    }))
}
