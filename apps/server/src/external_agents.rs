pub mod check;
pub mod hello;
pub mod history;
pub mod ops;
pub mod scope;
pub mod setup;
pub mod teammates;

use axum::{
    Json, Router,
    extract::State,
    http::HeaderMap,
    routing::{get, post},
};
use base64::{Engine as _, engine::general_purpose::URL_SAFE_NO_PAD};
use rand_core::{OsRng, RngCore};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use sqlx::{FromRow, Postgres, Transaction};
use subtle::ConstantTimeEq as _;
use uuid::Uuid;

use crate::{
    AppState,
    auth::{AuthenticatedActor, require_authenticated_write},
    error::{ApiJson, ApiPath, AppError},
    policy::{Action, Permission, RoleGrant},
};

const TOKEN_BYTES: usize = 32;
const TOKEN_PREFIX_LENGTH: usize = 16;
// Long-lived because scheduled agents run unattended; rotate from Agents.
const CREDENTIAL_LIFETIME_DAYS: i32 = 365;
// Informational label; any client that speaks the MCP contract can connect.
const RUNTIME_KIND: &str = "mcp";
const RUNTIME_VERSION: &str = "1";
const ALLOWED_SCOPES: [&str; 4] = ["events", "read", "worker_request", "write"];

pub fn router() -> Router<AppState> {
    Router::new()
        .route(
            "/api/v1/projects/{project_id}/external-agents",
            get(list_connections).post(create_connection),
        )
        .route(
            "/api/v1/projects/{project_id}/external-agents/{connection_id}",
            axum::routing::patch(update_connection),
        )
        .route(
            "/api/v1/projects/{project_id}/external-agents/{connection_id}/credentials/rotate",
            post(rotate_credential),
        )
        .route(
            "/api/v1/projects/{project_id}/external-agents/{connection_id}/setup-link",
            post(create_setup_link),
        )
        .route(
            "/api/v1/projects/{project_id}/external-agents/{connection_id}/remove",
            post(remove_connection),
        )
        .route(
            "/api/v1/projects/{project_id}/external-agents/{connection_id}/webhook",
            post(set_webhook),
        )
        .route(
            "/api/v1/projects/{project_id}/external-agents/{connection_id}/webhook/test",
            post(test_webhook),
        )
}

#[derive(Debug, FromRow)]
struct AccessRow {
    organization_id: Uuid,
    project_archived: bool,
    organization_role: String,
    organization_role_permissions: Option<Vec<String>>,
    organization_enabled: bool,
    project_role: String,
    project_role_permissions: Option<Vec<String>>,
    /// What the manager's groups are given in the project (K1.27).
    project_group_permissions: Option<Vec<String>>,
    project_enabled: bool,
}

#[derive(Clone, Debug, FromRow)]
struct ConnectionRow {
    id: Uuid,
    project_id: Uuid,
    actor_id: Uuid,
    connection_name: String,
    display_name: String,
    handle: String,
    role: String,
    runtime_kind: String,
    runtime_version: String,
    scopes: Vec<String>,
    status: String,
    version: i64,
    last_used_at: Option<String>,
    last_error_category: Option<String>,
    disabled_at: Option<String>,
    removed_at: Option<String>,
    created_at: String,
    updated_at: String,
    webhook_url: Option<String>,
    last_wakeup_at: Option<String>,
    last_wakeup_error: Option<String>,
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct CreateConnectionRequest {
    connection_name: String,
    display_name: String,
    handle: String,
    role: String,
    scopes: Vec<String>,
    /// Optional: where to send wakeups, so a runner is set up in one form.
    #[serde(default)]
    webhook_url: Option<String>,
    /// AWD-63: hand the token to the agent through a one-time setup link
    /// for this app instead of showing it.
    #[serde(default)]
    setup_app: Option<String>,
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct UpdateConnectionRequest {
    expected_version: i64,
    role: Option<String>,
    enabled: Option<bool>,
    scopes: Option<Vec<String>>,
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct ExpectedVersionRequest {
    expected_version: i64,
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct SetupLinkRequest {
    expected_version: i64,
    app: String,
}

#[derive(Clone, Debug, Serialize)]
#[serde(rename_all = "camelCase")]
struct ConnectionView {
    id: Uuid,
    project_id: Uuid,
    actor_id: Uuid,
    connection_name: String,
    display_name: String,
    handle: String,
    role: String,
    runtime_kind: String,
    runtime_version: String,
    scopes: Vec<String>,
    status: String,
    version: i64,
    last_used_at: Option<String>,
    last_error_category: Option<String>,
    disabled_at: Option<String>,
    removed_at: Option<String>,
    created_at: String,
    updated_at: String,
    webhook_url: Option<String>,
    last_wakeup_at: Option<String>,
    last_wakeup_error: Option<String>,
}

#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
struct ConnectionsResponse {
    connections: Vec<ConnectionView>,
}

#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct OneTimeCredential {
    pub(crate) id: Uuid,
    pub(crate) token: String,
    pub(crate) token_prefix: String,
    pub(crate) expires_at: String,
}

#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
struct ConnectionMutationResponse {
    connection: ConnectionView,
    one_time_credential: Option<OneTimeCredential>,
    /// AWD-63: the one-time link that hands the new token to the agent.
    #[serde(skip_serializing_if = "Option::is_none")]
    setup_link: Option<crate::agent_setup_links::SetupLinkView>,
    /// Shown once, when the agent was created with a webhook.
    #[serde(skip_serializing_if = "Option::is_none")]
    webhook_secret: Option<String>,
}

async fn list_connections(
    State(state): State<AppState>,
    principal: AuthenticatedActor,
    ApiPath(project_id): ApiPath<Uuid>,
) -> Result<Json<ConnectionsResponse>, AppError> {
    let access = load_access(&state, principal.actor_id, project_id, false)
        .await?
        .ok_or(AppError::NotFound("project"))?;
    authorize_management(&principal, &access, project_id)?;
    let rows = sqlx::query_as::<_, ConnectionRow>(connection_query(false))
        .bind(project_id)
        .fetch_all(crate::db::scoped(&state.pool))
        .await?;
    Ok(Json(ConnectionsResponse {
        connections: rows.into_iter().map(ConnectionView::from).collect(),
    }))
}

async fn create_connection(
    State(state): State<AppState>,
    headers: HeaderMap,
    principal: AuthenticatedActor,
    ApiPath(project_id): ApiPath<Uuid>,
    ApiJson(request): ApiJson<CreateConnectionRequest>,
) -> Result<Json<ConnectionMutationResponse>, AppError> {
    require_authenticated_write(&state, &headers, &principal).await?;
    let webhook_url = validate_webhook_url(
        request.webhook_url.clone(),
        &state.config.webhook_trusted_origins,
    )?;
    let setup_app = request.setup_app.clone();
    if setup_app
        .as_deref()
        .is_some_and(|app| crate::agent_plugin::recipe(app).is_none())
    {
        return Err(AppError::Validation("app"));
    }
    let normalized = validate_create(request)?;
    let mut transaction = crate::db::scoped_tx(&state.pool).await?;
    lock_project(&mut transaction, project_id).await?;
    let access = load_access_tx(&mut transaction, principal.actor_id, project_id)
        .await?
        .ok_or(AppError::NotFound("project"))?;
    authorize_management(&principal, &access, project_id)?;
    if access.project_archived {
        return Err(AppError::ProjectArchived);
    }
    require_grantable(
        &mut transaction,
        access.organization_id,
        project_id,
        principal.actor_id,
        None,
        Some(&normalized.role),
    )
    .await?;
    let created = insert_agent(
        &mut transaction,
        access.organization_id,
        project_id,
        principal.actor_id,
        &normalized,
    )
    .await?;
    insert_audit(
        &mut transaction,
        &headers,
        &principal,
        project_id,
        created.connection_id,
        "external_agent.created",
        serde_json::json!({
            "actor_id": created.actor_id,
            "role": normalized.role,
            "runtime_kind": RUNTIME_KIND,
            "runtime_version": RUNTIME_VERSION,
            "scopes": normalized.scopes,
        }),
    )
    .await?;
    let webhook_secret = match &webhook_url {
        Some(url) => {
            // Pushes go through the connection's delivery side (A2).
            let delivery = crate::delivery::connections::for_source(
                &mut transaction,
                created.actor_id,
                created.connection_id,
            )
            .await?;
            let secret = crate::delivery::connections::set_webhook(
                &mut transaction,
                &state.config,
                &delivery,
                Some(url),
            )
            .await?;
            insert_audit(
                &mut transaction,
                &headers,
                &principal,
                project_id,
                created.connection_id,
                "external_agent.webhook_updated",
                serde_json::json!({ "enabled": true }),
            )
            .await?;
            secret
        }
        None => None,
    };
    let (one_time_credential, setup_link) = match setup_app.as_deref() {
        Some(app) => {
            let link = crate::agent_setup_links::store(
                &mut transaction,
                &state.config,
                &crate::events::public_origin(&state),
                access.organization_id,
                project_id,
                created.connection_id,
                principal.actor_id,
                app,
                &created.credential.token,
            )
            .await?;
            (None, Some(link))
        }
        None => (Some(created.credential), None),
    };
    let row = load_connection_tx(&mut transaction, project_id, created.connection_id).await?;
    transaction.commit().await?;
    Ok(Json(ConnectionMutationResponse {
        connection: row.into(),
        one_time_credential,
        setup_link,
        webhook_secret,
    }))
}

/// A trimmed webhook URL that passes the delivery checks, or None when empty.
fn validate_webhook_url(
    url: Option<String>,
    trusted_origins: &[String],
) -> Result<Option<String>, AppError> {
    let url = url
        .map(|url| url.trim().to_owned())
        .filter(|url| !url.is_empty());
    if let Some(url) = &url {
        crate::outbound::validate_webhook_url(url, trusted_origins)?;
    }
    Ok(url)
}

struct CreatedAgent {
    actor_id: Uuid,
    connection_id: Uuid,
    credential: OneTimeCredential,
}

/// Create the agent's Actor, memberships, connection, and first credential.
async fn insert_agent(
    transaction: &mut Transaction<'_, Postgres>,
    organization_id: Uuid,
    project_id: Uuid,
    created_by: Uuid,
    normalized: &NormalizedCreate,
) -> Result<CreatedAgent, AppError> {
    // K1.6: one way to make an agent account. The workspace owns it, and
    // its creator manages it. Its workspace role is the workspace's role for
    // new agents (K1.12).
    // Like every other way in, that is within what its creator may give.
    let (workspace_role, workspace_role_id) =
        crate::invitations::engine::agent_role(transaction, organization_id, None)
            .await?
            .unwrap_or_else(|| ("member".to_owned(), None));
    let creator_kind = crate::accounts::actor_kind(
        &sqlx::query_scalar::<_, String>("SELECT kind FROM actors WHERE id = $1")
            .bind(created_by)
            .fetch_one(&mut **transaction)
            .await?,
    )?;
    if !crate::invitations::engine::issuer_may_grant(
        transaction,
        &crate::access::Caller::person(created_by, creator_kind),
        crate::access::Scope::Workspace(organization_id),
        &workspace_role,
        workspace_role_id,
    )
    .await?
    {
        return Err(AppError::Forbidden);
    }
    let actor_id = crate::accounts::create_agent(
        transaction,
        crate::accounts::NewAgent {
            workspace_id: organization_id,
            role: &workspace_role,
            role_id: workspace_role_id,
            owner: crate::accounts::Owner::Workspace(organization_id),
            created_by,
        },
    )
    .await?;
    // Its workspace name comes first: writing it joins the workspace's own
    // space, where the membership then takes the asked role.
    sqlx::query(
        r#"
        INSERT INTO organization_actor_profiles (organization_id, actor_id, display_name, handle)
        VALUES ($1, $2, $3, $4)
        ON CONFLICT (organization_id, actor_id) DO NOTHING
        "#,
    )
    .bind(organization_id)
    .bind(actor_id)
    .bind(&normalized.display_name)
    .bind(&normalized.handle)
    .execute(&mut **transaction)
    .await
    .map_err(map_database_error)?;
    let updated = sqlx::query(
        r#"
        UPDATE project_memberships
        SET role = $3, display_name = $4, handle = $5, invited_by_actor_id = $6
        WHERE project_id = $1 AND actor_id = $2
        "#,
    )
    .bind(project_id)
    .bind(actor_id)
    .bind(&normalized.role)
    .bind(&normalized.display_name)
    .bind(&normalized.handle)
    .bind(created_by)
    .execute(&mut **transaction)
    .await
    .map_err(map_database_error)?
    .rows_affected();
    if updated == 0 {
        sqlx::query(
            r#"
            INSERT INTO project_memberships (
                id, project_id, actor_id, role, display_name, handle,
                invited_by_actor_id
            ) VALUES ($1, $2, $3, $4, $5, $6, $7)
            "#,
        )
        .bind(Uuid::now_v7())
        .bind(project_id)
        .bind(actor_id)
        .bind(&normalized.role)
        .bind(&normalized.display_name)
        .bind(&normalized.handle)
        .bind(created_by)
        .execute(&mut **transaction)
        .await
        .map_err(map_database_error)?;
    }
    crate::conversations::join_auto_channels(transaction, project_id, actor_id).await?;
    let (connection_id, credential) = connect(
        transaction,
        organization_id,
        project_id,
        actor_id,
        created_by,
        &normalized.connection_name,
        &normalized.scopes,
    )
    .await?;
    Ok(CreatedAgent {
        actor_id,
        connection_id,
        credential,
    })
}

/// An agent account's connection and its first credential (K1.6): shared by
/// the project routes and `agent_create`. `project_id` is where it was first
/// added (the workspace's own space for an agent made at workspace level).
pub(crate) async fn connect(
    transaction: &mut Transaction<'_, Postgres>,
    organization_id: Uuid,
    project_id: Uuid,
    actor_id: Uuid,
    created_by: Uuid,
    connection_name: &str,
    scopes: &[String],
) -> Result<(Uuid, OneTimeCredential), AppError> {
    let (token, token_prefix, token_digest) = generate_token();
    let connection_id = Uuid::now_v7();
    let credential_id = Uuid::now_v7();
    sqlx::query(
        r#"
        INSERT INTO external_agent_connections (
            id, project_id, actor_id, connection_name, runtime_kind,
            runtime_version, scopes, created_by_actor_id, updated_by_actor_id, workspace_id
        ) VALUES ($1, $2, $3, $4, $5, $6, $7, $8, $8, $9)
        "#,
    )
    .bind(connection_id)
    .bind(project_id)
    .bind(actor_id)
    .bind(connection_name)
    .bind(RUNTIME_KIND)
    .bind(RUNTIME_VERSION)
    .bind(scopes)
    .bind(created_by)
    .bind(organization_id)
    .execute(&mut **transaction)
    .await
    .map_err(map_database_error)?;
    let expires_at = insert_credential(
        transaction,
        credential_id,
        project_id,
        actor_id,
        connection_id,
        connection_name,
        scopes,
        &token_prefix,
        &token_digest,
    )
    .await?;
    // Its delivery side, reading from now (A2).
    crate::delivery::connections::for_source(transaction, actor_id, connection_id).await?;
    Ok((
        connection_id,
        OneTimeCredential {
            id: credential_id,
            token,
            token_prefix,
            expires_at,
        },
    ))
}

/// Another sign-in for an agent, for the computer that will run it
/// (`hosts::linked`): the ones it already has keep working. The caller has
/// asked [`may_act_as`].
pub(crate) async fn sign_in_on(
    transaction: &mut Transaction<'_, Postgres>,
    agent: ManagedAgent,
    computer: &str,
) -> Result<OneTimeCredential, AppError> {
    let scopes = sqlx::query_scalar::<_, Vec<String>>(
        "SELECT scopes FROM external_agent_connections WHERE id = $1 AND status = 'active'",
    )
    .bind(agent.connection_id)
    .fetch_optional(&mut **transaction)
    .await?
    .ok_or(AppError::NotFound("external agent connection"))?;
    let (token, token_prefix, token_digest) = generate_token();
    let id = Uuid::now_v7();
    let expires_at = insert_credential(
        transaction,
        id,
        agent.project_id,
        agent.agent_actor_id,
        agent.connection_id,
        &computer_label(computer),
        &scopes,
        &token_prefix,
        &token_digest,
    )
    .await?;
    Ok(OneTimeCredential {
        id,
        token,
        token_prefix,
        expires_at,
    })
}

/// A computer's name as a sign-in's label, which takes plain letters,
/// digits, spaces, `.`, `_` and `-`.
fn computer_label(name: &str) -> String {
    let plain: String = name
        .chars()
        .filter(|character| {
            character.is_ascii_alphanumeric() || matches!(character, '.' | '_' | '-' | ' ')
        })
        .take(80)
        .collect();
    let plain = plain.trim_start_matches(['.', '_', '-', ' ']).trim_end();
    if plain.is_empty() {
        "Linked computer".to_owned()
    } else {
        plain.to_owned()
    }
}

/// These sign-ins stop working. The agent's others don't.
pub(crate) async fn revoke_sign_ins(
    transaction: &mut Transaction<'_, Postgres>,
    credentials: &[Uuid],
) -> Result<(), AppError> {
    sqlx::query(
        "UPDATE account_credentials SET status = 'revoked', revoked_at = now(), \
                version = version + 1, updated_at = now() \
         WHERE id = ANY($1) AND status = 'active'",
    )
    .bind(credentials)
    .execute(&mut **transaction)
    .await?;
    Ok(())
}

/// The agent a token signs in as, while the token and its connection work.
pub(crate) async fn account_of_token(
    connection: &mut sqlx::PgConnection,
    token: &str,
) -> Result<Option<Uuid>, AppError> {
    let Some(prefix) = token.get(..TOKEN_PREFIX_LENGTH) else {
        return Ok(None);
    };
    let digest: [u8; 32] = Sha256::digest(token.as_bytes()).into();
    Ok(sqlx::query_as::<_, (Uuid, Vec<u8>)>(
        "SELECT credential.actor_id, credential.token_digest \
         FROM account_credentials credential \
         JOIN external_agent_connections connection \
           ON connection.id = credential.external_agent_connection_id \
          AND connection.status = 'active' \
         JOIN actors account ON account.id = credential.actor_id AND account.status = 'active' \
         WHERE credential.token_prefix = $1 AND credential.status = 'active' \
           AND credential.expires_at > now()",
    )
    .bind(prefix)
    .fetch_all(connection)
    .await?
    .into_iter()
    .find(|(_, stored)| {
        stored.len() == digest.len() && bool::from(stored.as_slice().ct_eq(&digest))
    })
    .map(|(account, _)| account))
}

/// Host command support: point a connection's pushes at `url` and return
/// the new signing secret.
pub async fn set_webhook_for_host(
    pool: &sqlx::PgPool,
    config: &crate::config::AppConfig,
    connection_id: Uuid,
    url: &str,
    trusted_origins: &[String],
) -> Result<String, AppError> {
    crate::outbound::validate_webhook_url(url, trusted_origins)?;
    let mut transaction = crate::db::scoped_tx(pool).await?;
    let account = sqlx::query_scalar::<_, Uuid>(
        "SELECT actor_id FROM external_agent_connections WHERE id = $1 AND status = 'active'",
    )
    .bind(connection_id)
    .fetch_optional(&mut *transaction)
    .await?
    .ok_or(AppError::NotFound("external agent connection"))?;
    let delivery =
        crate::delivery::connections::for_source(&mut transaction, account, connection_id).await?;
    // A new secret each time, as the command promises.
    crate::delivery::connections::clear_signing_secrets(&mut transaction, delivery.id, None)
        .await?;
    let secret =
        crate::delivery::connections::set_webhook(&mut transaction, config, &delivery, Some(url))
            .await?
            .ok_or(AppError::Internal("a new webhook has a secret"))?;
    transaction.commit().await?;
    Ok(secret)
}

/// An agent created from the host command line.
#[derive(Debug)]
pub struct ProvisionedAgent {
    pub actor_id: Uuid,
    pub connection_id: Uuid,
    pub token: String,
    pub expires_at: String,
}

/// Create an agent without a browser session, on behalf of `owner_actor_id`
/// (who must be able to manage agents in the Project). Used by the
/// `direct-agent-create` host command so tokens go straight to a file.
pub async fn provision(
    pool: &sqlx::PgPool,
    project_id: Uuid,
    owner_actor_id: Uuid,
    display_name: &str,
    handle: &str,
) -> Result<ProvisionedAgent, AppError> {
    let normalized = validate_create(CreateConnectionRequest {
        connection_name: display_name.to_owned(),
        display_name: display_name.to_owned(),
        handle: handle.to_owned(),
        role: "member".to_owned(),
        scopes: vec!["read".to_owned(), "write".to_owned(), "events".to_owned()],
        webhook_url: None,
        setup_app: None,
    })?;
    let mut transaction = crate::db::scoped_tx(pool).await?;
    lock_project(&mut transaction, project_id).await?;
    let (organization_id, owner_role, owner_role_permissions) =
        sqlx::query_as::<_, (Uuid, String, Option<Vec<String>>)>(
            r#"
        SELECT project.organization_id, membership.role,
               workspace_role_permissions(membership.role_id)
        FROM projects project
        JOIN project_memberships membership
          ON membership.project_id = project.id AND membership.actor_id = $2
        WHERE project.id = $1 AND project.archived_at IS NULL AND membership.enabled
        "#,
        )
        .bind(project_id)
        .bind(owner_actor_id)
        .fetch_optional(&mut *transaction)
        .await?
        .ok_or(AppError::NotFound("project"))?;
    if !RoleGrant::stored(&owner_role, owner_role_permissions.as_deref())
        .is_ok_and(|grant| grant.permissions().contains(Permission::AgentsManage))
    {
        return Err(AppError::Forbidden);
    }
    require_grantable(
        &mut transaction,
        organization_id,
        project_id,
        owner_actor_id,
        None,
        Some(&normalized.role),
    )
    .await?;
    let created = insert_agent(
        &mut transaction,
        organization_id,
        project_id,
        owner_actor_id,
        &normalized,
    )
    .await?;
    transaction.commit().await?;
    Ok(ProvisionedAgent {
        actor_id: created.actor_id,
        connection_id: created.connection_id,
        token: created.credential.token,
        expires_at: created.credential.expires_at,
    })
}

async fn update_connection(
    State(state): State<AppState>,
    headers: HeaderMap,
    principal: AuthenticatedActor,
    ApiPath((project_id, connection_id)): ApiPath<(Uuid, Uuid)>,
    ApiJson(request): ApiJson<UpdateConnectionRequest>,
) -> Result<Json<ConnectionMutationResponse>, AppError> {
    require_authenticated_write(&state, &headers, &principal).await?;
    if request.expected_version < 1
        || request.role.is_none() && request.enabled.is_none() && request.scopes.is_none()
    {
        return Err(AppError::Invalid("external_agent_update"));
    }
    if request
        .role
        .as_deref()
        .is_some_and(|role| !matches!(role, "admin" | "member" | "viewer"))
    {
        return Err(AppError::Validation("external_agent_role"));
    }
    let scopes = request.scopes.map(normalize_scopes).transpose()?;
    mutate_connection(
        &state,
        &headers,
        &principal,
        project_id,
        connection_id,
        request.expected_version,
        request.role,
        request.enabled,
        scopes,
        false,
        false,
        None,
    )
    .await
    .map(Json)
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct WebhookRequest {
    /// Where to send wakeups, or null to stop them.
    url: Option<String>,
}

#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
struct WebhookResponse {
    connection: ConnectionView,
    /// Shown once so the agent can verify signatures.
    webhook_secret: Option<String>,
}

/// Set or clear the connection's wakeup webhook. Each change issues a new
/// signing secret.
async fn set_webhook(
    State(state): State<AppState>,
    headers: HeaderMap,
    principal: AuthenticatedActor,
    ApiPath((project_id, connection_id)): ApiPath<(Uuid, Uuid)>,
    ApiJson(request): ApiJson<WebhookRequest>,
) -> Result<Json<WebhookResponse>, AppError> {
    require_authenticated_write(&state, &headers, &principal).await?;
    let url = validate_webhook_url(request.url, &state.config.webhook_trusted_origins)?;
    let mut transaction = crate::db::scoped_tx(&state.pool).await?;
    lock_project(&mut transaction, project_id).await?;
    let access = load_access_tx(&mut transaction, principal.actor_id, project_id)
        .await?
        .ok_or(AppError::NotFound("project"))?;
    authorize_management(&principal, &access, project_id)?;
    authorize_agent(&mut transaction, &principal, project_id, connection_id).await?;
    let account = sqlx::query_scalar::<_, Uuid>(
        "SELECT actor_id FROM external_agent_connections \
         WHERE project_id = $1 AND id = $2 AND status <> 'removed'",
    )
    .bind(project_id)
    .bind(connection_id)
    .fetch_optional(&mut *transaction)
    .await?
    .ok_or(AppError::NotFound("external agent connection"))?;
    let delivery =
        crate::delivery::connections::for_source(&mut transaction, account, connection_id).await?;
    if url.is_some() {
        // Each save issues a new signing secret.
        crate::delivery::connections::clear_signing_secrets(&mut transaction, delivery.id, None)
            .await?;
    }
    let secret = crate::delivery::connections::set_webhook(
        &mut transaction,
        &state.config,
        &delivery,
        url.as_deref(),
    )
    .await?;
    sqlx::query(
        "UPDATE external_agent_connections SET version = version + 1, updated_at = now() \
         WHERE id = $1",
    )
    .bind(connection_id)
    .execute(&mut *transaction)
    .await?;
    insert_audit(
        &mut transaction,
        &headers,
        &principal,
        project_id,
        connection_id,
        "external_agent.webhook_updated",
        serde_json::json!({ "enabled": url.is_some() }),
    )
    .await?;
    let row = load_connection_tx(&mut transaction, project_id, connection_id).await?;
    transaction.commit().await?;
    Ok(Json(WebhookResponse {
        connection: row.into(),
        webhook_secret: secret,
    }))
}

/// Send the runner a signed test wakeup now and say what it answered, so a
/// person setting one up sees at once whether the URL, the network path and
/// the signature check work. Only a project's managers can, like changing
/// the webhook.
async fn test_webhook(
    State(state): State<AppState>,
    headers: HeaderMap,
    principal: AuthenticatedActor,
    ApiPath((project_id, connection_id)): ApiPath<(Uuid, Uuid)>,
) -> Result<Json<crate::delivery::push::TestPing>, AppError> {
    require_authenticated_write(&state, &headers, &principal).await?;
    let mut transaction = crate::db::scoped_tx(&state.pool).await?;
    let access = load_access_tx(&mut transaction, principal.actor_id, project_id)
        .await?
        .ok_or(AppError::NotFound("project"))?;
    authorize_management(&principal, &access, project_id)?;
    authorize_agent(&mut transaction, &principal, project_id, connection_id).await?;
    let account = sqlx::query_scalar::<_, Uuid>(
        "SELECT actor_id FROM external_agent_connections \
         WHERE project_id = $1 AND id = $2 AND status <> 'removed'",
    )
    .bind(project_id)
    .bind(connection_id)
    .fetch_optional(&mut *transaction)
    .await?
    .ok_or(AppError::NotFound("external agent connection"))?;
    let delivery =
        crate::delivery::connections::for_source(&mut transaction, account, connection_id).await?;
    // Held while its secrets are read, so the address and what is sent to
    // it belong together.
    let delivery = crate::delivery::connections::load_shared(&mut transaction, delivery.id)
        .await?
        .ok_or(AppError::NotFound("external agent connection"))?;
    let Some(url) = delivery.webhook_url.clone() else {
        return Err(AppError::Conflict(
            "webhook_missing",
            "This agent has no webhook to test. Add its runner's URL first.",
        ));
    };
    let secrets =
        crate::delivery::push::signing_secrets(&mut transaction, &state, delivery.id).await?;
    if secrets.is_empty() {
        return Err(AppError::Conflict(
            "webhook_secret_missing",
            "This webhook has no signing secret. Save the webhook again to get one.",
        ));
    }
    insert_audit(
        &mut transaction,
        &headers,
        &principal,
        project_id,
        connection_id,
        "external_agent.webhook_tested",
        serde_json::json!({}),
    )
    .await?;
    // Commit before the network call: the runner may take seconds to answer.
    transaction.commit().await?;
    Ok(Json(
        crate::delivery::push::send_test(
            &delivery,
            &url,
            &secrets,
            &state.config.webhook_trusted_origins,
        )
        .await,
    ))
}

async fn rotate_credential(
    State(state): State<AppState>,
    headers: HeaderMap,
    principal: AuthenticatedActor,
    ApiPath((project_id, connection_id)): ApiPath<(Uuid, Uuid)>,
    ApiJson(request): ApiJson<ExpectedVersionRequest>,
) -> Result<Json<ConnectionMutationResponse>, AppError> {
    require_authenticated_write(&state, &headers, &principal).await?;
    mutate_connection(
        &state,
        &headers,
        &principal,
        project_id,
        connection_id,
        request.expected_version,
        None,
        None,
        None,
        true,
        false,
        None,
    )
    .await
    .map(Json)
}

/// AWD-63: issue the agent a new token behind a one-time setup link for the
/// app it runs in. It is a rotation: the old token stops working.
async fn create_setup_link(
    State(state): State<AppState>,
    headers: HeaderMap,
    principal: AuthenticatedActor,
    ApiPath((project_id, connection_id)): ApiPath<(Uuid, Uuid)>,
    ApiJson(request): ApiJson<SetupLinkRequest>,
) -> Result<Json<ConnectionMutationResponse>, AppError> {
    require_authenticated_write(&state, &headers, &principal).await?;
    mutate_connection(
        &state,
        &headers,
        &principal,
        project_id,
        connection_id,
        request.expected_version,
        None,
        None,
        None,
        true,
        false,
        Some(request.app.as_str()),
    )
    .await
    .map(Json)
}

async fn remove_connection(
    State(state): State<AppState>,
    headers: HeaderMap,
    principal: AuthenticatedActor,
    ApiPath((project_id, connection_id)): ApiPath<(Uuid, Uuid)>,
    ApiJson(request): ApiJson<ExpectedVersionRequest>,
) -> Result<Json<ConnectionMutationResponse>, AppError> {
    require_authenticated_write(&state, &headers, &principal).await?;
    mutate_connection(
        &state,
        &headers,
        &principal,
        project_id,
        connection_id,
        request.expected_version,
        None,
        None,
        None,
        false,
        true,
        None,
    )
    .await
    .map(Json)
}

#[allow(clippy::too_many_arguments)]
async fn mutate_connection(
    state: &AppState,
    headers: &HeaderMap,
    principal: &AuthenticatedActor,
    project_id: Uuid,
    connection_id: Uuid,
    expected_version: i64,
    requested_role: Option<String>,
    requested_enabled: Option<bool>,
    requested_scopes: Option<Vec<String>>,
    force_rotate: bool,
    remove: bool,
    setup_app: Option<&str>,
) -> Result<ConnectionMutationResponse, AppError> {
    if setup_app.is_some_and(|app| crate::agent_plugin::recipe(app).is_none()) {
        return Err(AppError::Validation("app"));
    }
    if expected_version < 1 {
        return Err(AppError::Invalid("expected_version"));
    }
    let mut transaction = crate::db::scoped_tx(&state.pool).await?;
    lock_project(&mut transaction, project_id).await?;
    let access = load_access_tx(&mut transaction, principal.actor_id, project_id)
        .await?
        .ok_or(AppError::NotFound("project"))?;
    authorize_management(principal, &access, project_id)?;
    if access.project_archived {
        return Err(AppError::ProjectArchived);
    }
    authorize_agent(&mut transaction, principal, project_id, connection_id).await?;
    let current = load_connection_tx(&mut transaction, project_id, connection_id).await?;
    if current.status == "removed" {
        return Err(AppError::Conflict("external_agent_connection", "removed"));
    }
    if current.version != expected_version {
        return Err(AppError::VersionConflict {
            resource: "external_agent_connection",
            current_version: current.version,
        });
    }
    let next_role = requested_role.as_deref().unwrap_or(&current.role);
    let next_enabled = if remove {
        false
    } else {
        requested_enabled.unwrap_or(current.status == "active")
    };
    let has_explicit_scopes = requested_scopes.is_some();
    let requested_scopes = requested_scopes.unwrap_or_else(|| current.scopes.clone());
    if sees_only(next_role)
        && has_explicit_scopes
        && requested_scopes
            .iter()
            .any(|scope| !matches!(scope.as_str(), "read" | "events"))
    {
        return Err(AppError::Validation("external_agent_scopes"));
    }
    let next_scopes = if sees_only(next_role) {
        requested_scopes
            .iter()
            .filter(|scope| matches!(scope.as_str(), "read" | "events"))
            .cloned()
            .collect::<Vec<_>>()
    } else {
        requested_scopes
    };
    if !next_scopes.iter().any(|scope| scope == "read") {
        return Err(AppError::Validation("external_agent_scopes"));
    }
    let restores = next_enabled && current.status != "active";
    let widens_scopes = next_scopes
        .iter()
        .any(|scope| !current.scopes.contains(scope));
    let role_changed = next_role != current.role;
    let scopes_changed = next_scopes != current.scopes;
    let contract_changed = role_changed || scopes_changed;
    let enabled_changed = next_enabled != (current.status == "active");
    let should_issue =
        !remove && next_enabled && (force_rotate || contract_changed || enabled_changed);
    // Changing the role, bringing a disabled connection back, giving it a
    // scope it didn't have, or issuing a new credential (a rotation hands
    // the caller a token for the agent) all hand the agent's role out again,
    // so the role must be within what the caller holds.
    if role_changed || restores || widens_scopes || should_issue {
        // A new built-in role is checked as asked; otherwise the agent keeps
        // the role it holds, custom ones included.
        require_grantable(
            &mut transaction,
            access.organization_id,
            current.project_id,
            principal.actor_id,
            Some(current.actor_id),
            role_changed.then_some(next_role),
        )
        .await?;
    }
    if force_rotate && !next_enabled {
        return Err(AppError::Conflict("external_agent_connection", "disabled"));
    }
    if !contract_changed && !enabled_changed && !force_rotate && !remove {
        transaction.commit().await?;
        return Ok(ConnectionMutationResponse {
            connection: current.into(),
            one_time_credential: None,
            setup_link: None,
            webhook_secret: None,
        });
    }

    if !next_enabled || contract_changed || force_rotate {
        revoke_credentials(&mut transaction, connection_id).await?;
    }
    if !next_enabled
        || remove
        || (current.scopes.iter().any(|scope| scope == "worker_request")
            && !next_scopes.iter().any(|scope| scope == "worker_request"))
    {
        cancel_pending_execution_requests(&mut transaction, project_id, connection_id).await?;
    }
    if enabled_changed || remove {
        sqlx::query(
            r#"
            UPDATE actors
            SET status = CASE WHEN $2 THEN 'active' ELSE 'disabled' END, updated_at = now()
            WHERE id = $1 AND kind = 'external_agent' -- // kind-check: mechanical (the agent's own account row)
            "#,
        )
        .bind(current.actor_id)
        .bind(next_enabled)
        .execute(&mut *transaction)
        .await?;
        sqlx::query(
            r#"
            UPDATE organization_memberships
            SET enabled = $3, version = version + 1, updated_at = now()
            WHERE organization_id = $1 AND actor_id = $2
            "#,
        )
        .bind(access.organization_id)
        .bind(current.actor_id)
        .bind(next_enabled)
        .execute(&mut *transaction)
        .await?;
    }
    if enabled_changed || role_changed || remove {
        sqlx::query(
            r#"
            UPDATE project_memberships
            SET role = $3, enabled = $4,
                disabled_by_actor_id = CASE WHEN $4 THEN NULL ELSE $5 END,
                disabled_at = CASE WHEN $4 THEN NULL ELSE now() END,
                version = version + 1, updated_at = now()
            WHERE project_id = $1 AND actor_id = $2
            "#,
        )
        .bind(project_id)
        .bind(current.actor_id)
        .bind(next_role)
        .bind(next_enabled)
        .bind(principal.actor_id)
        .execute(&mut *transaction)
        .await
        .map_err(map_database_error)?;
    }
    let updated = sqlx::query(
        r#"
        UPDATE external_agent_connections
        SET scopes = $3,
            status = CASE
                WHEN $7 THEN 'removed'
                WHEN $4 THEN 'active'
                ELSE 'disabled'
            END,
            disabled_at = CASE WHEN $4 THEN NULL ELSE now() END,
            removed_at = CASE WHEN $7 THEN now() ELSE removed_at END,
            version = version + 1, updated_by_actor_id = $5, updated_at = now()
        WHERE project_id = $1 AND id = $2 AND version = $6
        "#,
    )
    .bind(project_id)
    .bind(connection_id)
    .bind(&next_scopes)
    .bind(next_enabled)
    .bind(principal.actor_id)
    .bind(expected_version)
    .bind(remove)
    .execute(&mut *transaction)
    .await?;
    if updated.rows_affected() != 1 {
        return Err(AppError::Conflict(
            "external_agent_connection",
            "stale version",
        ));
    }
    // K4.9: a retired agent's personal space is archived with it, its notes
    // and pages kept.
    if remove {
        crate::spaces::personal::archive_for(
            &mut transaction,
            access.organization_id,
            current.actor_id,
            principal.actor_id,
        )
        .await?;
    }

    let one_time_credential = if should_issue {
        let (token, token_prefix, token_digest) = generate_token();
        let credential_id = Uuid::now_v7();
        let expires_at = insert_credential(
            &mut transaction,
            credential_id,
            project_id,
            current.actor_id,
            connection_id,
            &current.connection_name,
            &next_scopes,
            &token_prefix,
            &token_digest,
        )
        .await?;
        Some(OneTimeCredential {
            id: credential_id,
            token,
            token_prefix,
            expires_at,
        })
    } else {
        None
    };
    let action = if remove {
        "external_agent.removed"
    } else if force_rotate {
        "external_agent.credential_rotated"
    } else if next_enabled {
        "external_agent.updated"
    } else {
        "external_agent.disabled"
    };
    insert_audit(
        &mut transaction,
        headers,
        principal,
        project_id,
        connection_id,
        action,
        serde_json::json!({
            "previous_status": current.status,
            "status": if remove { "removed" } else if next_enabled { "active" } else { "disabled" },
            "previous_role": current.role,
            "role": next_role,
            "previous_version": current.version,
            "version": current.version + 1,
        }),
    )
    .await?;
    // A setup link holds the new token for the agent to fetch once, so the
    // person never sees it.
    let (one_time_credential, setup_link) = match (setup_app, one_time_credential) {
        (Some(app), Some(credential)) => {
            let link = crate::agent_setup_links::store(
                &mut transaction,
                &state.config,
                &crate::events::public_origin(state),
                access.organization_id,
                project_id,
                connection_id,
                principal.actor_id,
                app,
                &credential.token,
            )
            .await?;
            (None, Some(link))
        }
        (_, credential) => (credential, None),
    };
    let row = load_connection_tx(&mut transaction, project_id, connection_id).await?;
    transaction.commit().await?;
    Ok(ConnectionMutationResponse {
        connection: row.into(),
        one_time_credential,
        setup_link,
        webhook_secret: None,
    })
}

struct NormalizedCreate {
    connection_name: String,
    display_name: String,
    handle: String,
    role: String,
    scopes: Vec<String>,
}

fn validate_create(request: CreateConnectionRequest) -> Result<NormalizedCreate, AppError> {
    let connection_name = request.connection_name.trim().to_owned();
    let display_name = request.display_name.trim().to_owned();
    let handle = request.handle.trim().to_ascii_lowercase().replace(' ', "_");
    if connection_name.is_empty()
        || connection_name.chars().count() > 80
        || !connection_name
            .chars()
            .enumerate()
            .all(|(index, character)| {
                character.is_ascii_alphanumeric()
                    || (index > 0 && matches!(character, '.' | '_' | '-' | ' '))
            })
        || display_name.is_empty()
        || display_name.chars().count() > 80
        || display_name.chars().any(char::is_control)
        || !(2..=32).contains(&handle.len())
        || !handle.chars().enumerate().all(|(index, character)| {
            character.is_ascii_lowercase()
                || character.is_ascii_digit()
                || (index > 0 && matches!(character, '_' | '-'))
        })
        || !matches!(request.role.as_str(), "admin" | "member" | "viewer")
    {
        return Err(AppError::Validation("external_agent_identity"));
    }
    let scopes = normalize_scopes(request.scopes)?;
    if scopes.is_empty()
        || (sees_only(&request.role)
            && scopes
                .iter()
                .any(|scope| !matches!(scope.as_str(), "read" | "events")))
    {
        return Err(AppError::Validation("external_agent_scopes"));
    }
    Ok(NormalizedCreate {
        connection_name,
        display_name,
        handle,
        role: request.role,
        scopes,
    })
}

pub(crate) fn normalize_scopes(mut scopes: Vec<String>) -> Result<Vec<String>, AppError> {
    scopes.sort();
    scopes.dedup();
    if scopes.is_empty()
        || !scopes.iter().any(|scope| scope == "read")
        || !scopes
            .iter()
            .all(|scope| ALLOWED_SCOPES.contains(&scope.as_str()))
    {
        return Err(AppError::Validation("external_agent_scopes"));
    }
    Ok(scopes)
}

/// Refuses handing out an agent's role (making the agent, changing its
/// role, bringing it back, widening its scopes, or issuing a token for it)
/// to someone who holds less than it does where the two stand together:
/// the one rule for running an agent (`access::may_run_agent`, ruling R60).
/// So a narrowed admin can't win back what their role leaves out through an
/// agent, their own or one someone else raised. `agent` is the account,
/// `None` while it is being made; `given` is a built-in role it is being
/// given in `project_id`, `None` for the role it holds there, custom ones
/// included.
async fn require_grantable(
    transaction: &mut Transaction<'_, Postgres>,
    organization_id: Uuid,
    project_id: Uuid,
    caller_actor_id: Uuid,
    agent: Option<Uuid>,
    given: Option<&str>,
) -> Result<(), AppError> {
    let running = crate::access::Running {
        workspace: organization_id,
        home: project_id,
        agent,
        given: given.map(|role| (role, None)),
    };
    if crate::access::may_run_agent(transaction, caller_actor_id, running).await? {
        Ok(())
    } else {
        Err(AppError::Forbidden)
    }
}

/// The one rule for this connection's agent (K1.4): the web's project check
/// says the caller manages agents here; this says they may manage this one
/// (its owner, `agents.manage_any` in its workspace, or a named manager).
async fn authorize_agent(
    connection: &mut sqlx::PgConnection,
    principal: &AuthenticatedActor,
    project_id: Uuid,
    connection_id: Uuid,
) -> Result<(), AppError> {
    let Some(agent) = sqlx::query_scalar::<_, Uuid>(
        "SELECT actor_id FROM external_agent_connections WHERE project_id = $1 AND id = $2",
    )
    .bind(project_id)
    .bind(connection_id)
    .fetch_optional(&mut *connection)
    .await?
    else {
        return Err(AppError::NotFound("external agent connection"));
    };
    // The caller sees the connection through the project already, so a
    // refusal here is a refusal, never "not found".
    match crate::access::may_manage_account(connection, &principal.caller()?, agent).await? {
        Ok(_) => Ok(()),
        Err(_) => Err(AppError::Forbidden),
    }
}

fn authorize_management(
    principal: &AuthenticatedActor,
    access: &AccessRow,
    project_id: Uuid,
) -> Result<(), AppError> {
    if management_allowed(principal.actor_id, true, access, project_id) {
        Ok(())
    } else {
        Err(AppError::NotFound("project"))
    }
}

/// Whether a role only lets its holder see things (the built-in Viewer):
/// a connection holding it gets read scopes only.
fn sees_only(role: &str) -> bool {
    RoleGrant::stored(role, None::<&[String]>).is_ok_and(|grant| !crate::access::writes(grant))
}

/// The one rule for managing an agent, and so for acting as it (P0.6): an
/// active manager whose roles in the agent's workspace and in its home
/// project both manage agents, whatever kind of account they are.
fn management_allowed(
    manager: Uuid,
    manager_active: bool,
    access: &AccessRow,
    project_id: Uuid,
) -> bool {
    let permission = Action::ExternalAgentManage.permission();
    let Ok(workspace_grant) = RoleGrant::stored(
        &access.organization_role,
        access.organization_role_permissions.as_deref(),
    ) else {
        return false;
    };
    let Ok(project_grant) = RoleGrant::stored(
        &access.project_role,
        access.project_role_permissions.as_deref(),
    ) else {
        return false;
    };
    let project_grant = project_grant.with_groups(crate::access::group_permissions(
        access.project_group_permissions.as_deref(),
    ));
    manager_active
        && crate::access::workspace_membership_allows(
            manager,
            access.organization_id,
            workspace_grant,
            access.organization_enabled,
            permission,
        )
        && crate::access::membership_allows(
            manager,
            project_id,
            project_grant,
            access.project_enabled,
            permission,
        )
}

/// An agent connection someone may manage, with where it lives.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(crate) struct ManagedAgent {
    pub(crate) connection_id: Uuid,
    pub(crate) project_id: Uuid,
    pub(crate) agent_actor_id: Uuid,
    pub(crate) organization_id: Uuid,
}

/// [`may_manage`], and `manager` holds what the agent holds where the two
/// stand together: the rule for acting as the agent, whether by connecting
/// an app as it or by letting one's own app act as it (R59). Managing an
/// agent is not holding its role: a named manager with less than the agent
/// holds would take the difference by acting as it, so this asks the one
/// rule for running an agent (`access::may_run_agent`, ruling R60), as
/// giving an agent its role or credentials does (`require_grantable`). What
/// the agent was given in other spaces comes with it.
pub(crate) async fn may_act_as(
    connection: &mut sqlx::PgConnection,
    manager: Uuid,
    connection_id: Uuid,
) -> Result<Option<ManagedAgent>, AppError> {
    let Some(managed) = may_manage(connection, manager, connection_id).await? else {
        return Ok(None);
    };
    let running = crate::access::Running {
        workspace: managed.organization_id,
        home: managed.project_id,
        agent: Some(managed.agent_actor_id),
        given: None,
    };
    if !crate::access::may_run_agent(connection, manager, running).await? {
        return Ok(None);
    }
    Ok(Some(managed))
}

/// The active agent connection `connection_id` and its home project, when
/// `manager` may manage its agent (`access::may_manage_account`, K1.4). The
/// consent screen, the connected-apps list and revocation, and the web all
/// decide by this rule.
pub(crate) async fn may_manage(
    connection: &mut sqlx::PgConnection,
    manager: Uuid,
    connection_id: Uuid,
) -> Result<Option<ManagedAgent>, AppError> {
    let Some((project_id, agent_actor_id, organization_id)) =
        sqlx::query_as::<_, (Uuid, Uuid, Uuid)>(
            r#"
            SELECT connection.project_id, connection.actor_id, project.organization_id
            FROM external_agent_connections connection
            JOIN projects project ON project.id = connection.project_id
            JOIN actors agent ON agent.id = connection.actor_id AND agent.status = 'active'
            JOIN project_memberships agent_membership
              ON agent_membership.project_id = connection.project_id
             AND agent_membership.actor_id = connection.actor_id
             AND agent_membership.enabled
            WHERE connection.id = $1 AND connection.status = 'active'
              AND project.archived_at IS NULL
            "#,
        )
        .bind(connection_id)
        .fetch_optional(&mut *connection)
        .await?
    else {
        return Ok(None);
    };
    // The one rule (K1.4): the agent's owner, `agents.manage_any` in its
    // owning workspace, or a named manager holding `agents.manage`.
    let Some(kind) = sqlx::query_scalar::<_, String>(
        "SELECT kind FROM actors WHERE id = $1 AND status = 'active'",
    )
    .bind(manager)
    .fetch_optional(&mut *connection)
    .await?
    else {
        return Ok(None);
    };
    let caller = crate::access::Caller::person(manager, crate::accounts::actor_kind(&kind)?);
    if crate::access::may_manage_account(connection, &caller, agent_actor_id)
        .await?
        .is_err()
    {
        return Ok(None);
    }
    Ok(Some(ManagedAgent {
        connection_id,
        project_id,
        agent_actor_id,
        organization_id,
    }))
}

async fn lock_project(
    transaction: &mut Transaction<'_, Postgres>,
    project_id: Uuid,
) -> Result<(), AppError> {
    sqlx::query("SELECT pg_advisory_xact_lock(hashtextextended($1, 0))")
        .bind(format!("m9-external-agent:{project_id}"))
        .execute(&mut **transaction)
        .await?;
    Ok(())
}

async fn load_access(
    state: &AppState,
    actor_id: Uuid,
    project_id: Uuid,
    lock: bool,
) -> Result<Option<AccessRow>, AppError> {
    debug_assert!(!lock);
    Ok(sqlx::query_as::<_, AccessRow>(access_sql(false))
        .bind(actor_id)
        .bind(project_id)
        .fetch_optional(crate::db::scoped(&state.pool))
        .await?)
}

async fn load_access_tx(
    transaction: &mut Transaction<'_, Postgres>,
    actor_id: Uuid,
    project_id: Uuid,
) -> Result<Option<AccessRow>, AppError> {
    Ok(sqlx::query_as::<_, AccessRow>(access_sql(true))
        .bind(actor_id)
        .bind(project_id)
        .fetch_optional(&mut **transaction)
        .await?)
}

fn access_sql(lock: bool) -> &'static str {
    if lock {
        r#"
        SELECT p.organization_id, p.archived_at IS NOT NULL AS project_archived,
               om.role AS organization_role, om.enabled AS organization_enabled,
               workspace_role_permissions(om.role_id) AS organization_role_permissions,
               pm.role AS project_role,
               workspace_role_permissions(pm.role_id) AS project_role_permissions,
               space_group_permissions(pm.actor_id, p.id) AS project_group_permissions,
               pm.enabled AS project_enabled
        FROM projects p
        JOIN organization_memberships om
          ON om.organization_id = p.organization_id AND om.actor_id = $1
        JOIN project_memberships pm
          ON pm.project_id = p.id AND pm.actor_id = $1
        WHERE p.id = $2
        FOR UPDATE OF p, om, pm
        "#
    } else {
        r#"
        SELECT p.organization_id, p.archived_at IS NOT NULL AS project_archived,
               om.role AS organization_role, om.enabled AS organization_enabled,
               workspace_role_permissions(om.role_id) AS organization_role_permissions,
               pm.role AS project_role,
               workspace_role_permissions(pm.role_id) AS project_role_permissions,
               space_group_permissions(pm.actor_id, p.id) AS project_group_permissions,
               pm.enabled AS project_enabled
        FROM projects p
        JOIN organization_memberships om
          ON om.organization_id = p.organization_id AND om.actor_id = $1
        JOIN project_memberships pm
          ON pm.project_id = p.id AND pm.actor_id = $1
        WHERE p.id = $2
        "#
    }
}

fn connection_query(lock: bool) -> &'static str {
    if lock {
        r#"
        SELECT c.id, c.project_id, c.actor_id, c.connection_name,
               pm.display_name, pm.handle, pm.role, c.runtime_kind,
               c.runtime_version, c.scopes, c.status, c.version,
               c.last_used_at::text AS last_used_at,
               c.last_error_category, c.disabled_at::text AS disabled_at,
               c.removed_at::text AS removed_at, c.created_at::text AS created_at,
               c.updated_at::text AS updated_at, d.webhook_url,
               d.last_delivered_at::text AS last_wakeup_at, d.last_error AS last_wakeup_error
        FROM external_agent_connections c
        JOIN project_memberships pm
          ON pm.project_id = c.project_id AND pm.actor_id = c.actor_id
        LEFT JOIN agent_connections d
          ON d.source_connection_id = c.id AND d.state <> 'removed'
        WHERE c.project_id = $1 AND c.id = $2
        FOR UPDATE OF c, pm
        "#
    } else {
        r#"
        SELECT c.id, c.project_id, c.actor_id, c.connection_name,
               pm.display_name, pm.handle, pm.role, c.runtime_kind,
               c.runtime_version, c.scopes, c.status, c.version,
               c.last_used_at::text AS last_used_at,
               c.last_error_category, c.disabled_at::text AS disabled_at,
               c.removed_at::text AS removed_at, c.created_at::text AS created_at,
               c.updated_at::text AS updated_at, d.webhook_url,
               d.last_delivered_at::text AS last_wakeup_at, d.last_error AS last_wakeup_error
        FROM external_agent_connections c
        JOIN project_memberships pm
          ON pm.project_id = c.project_id AND pm.actor_id = c.actor_id
        LEFT JOIN agent_connections d
          ON d.source_connection_id = c.id AND d.state <> 'removed'
        WHERE c.project_id = $1
        ORDER BY c.created_at DESC, c.id DESC
        LIMIT 100
        "#
    }
}

async fn load_connection_tx(
    transaction: &mut Transaction<'_, Postgres>,
    project_id: Uuid,
    connection_id: Uuid,
) -> Result<ConnectionRow, AppError> {
    sqlx::query_as::<_, ConnectionRow>(connection_query(true))
        .bind(project_id)
        .bind(connection_id)
        .fetch_optional(&mut **transaction)
        .await?
        .ok_or(AppError::NotFound("external_agent_connection"))
}

#[allow(clippy::too_many_arguments)]
async fn insert_credential(
    transaction: &mut Transaction<'_, Postgres>,
    credential_id: Uuid,
    project_id: Uuid,
    actor_id: Uuid,
    connection_id: Uuid,
    client_name: &str,
    scopes: &[String],
    token_prefix: &str,
    token_digest: &[u8; 32],
) -> Result<String, AppError> {
    Ok(sqlx::query_scalar::<_, String>(
        r#"
        INSERT INTO account_credentials (
            id, project_id, actor_id, client_name, token_prefix, token_digest,
            scopes, expires_at, external_agent_connection_id
        ) VALUES (
            $1, $2, $3, $4, $5, $6, $7,
            now() + make_interval(days => $8), $9
        )
        RETURNING expires_at::text
        "#,
    )
    .bind(credential_id)
    .bind(project_id)
    .bind(actor_id)
    .bind(client_name)
    .bind(token_prefix)
    .bind(token_digest.as_slice())
    .bind(scopes)
    .bind(CREDENTIAL_LIFETIME_DAYS)
    .bind(connection_id)
    .fetch_one(&mut **transaction)
    .await?)
}

async fn revoke_credentials(
    transaction: &mut Transaction<'_, Postgres>,
    connection_id: Uuid,
) -> Result<(), AppError> {
    sqlx::query(
        r#"
        UPDATE account_credentials
        SET status = 'revoked', revoked_at = now(), version = version + 1,
            updated_at = now()
        WHERE external_agent_connection_id = $1 AND status = 'active'
        "#,
    )
    .bind(connection_id)
    .execute(&mut **transaction)
    .await?;
    // Open setup links hold a token that is no longer the agent's.
    crate::agent_setup_links::close_for_connection(transaction, connection_id).await?;
    Ok(())
}

async fn cancel_pending_execution_requests(
    transaction: &mut Transaction<'_, Postgres>,
    project_id: Uuid,
    connection_id: Uuid,
) -> Result<(), AppError> {
    let request_ids = sqlx::query_scalar::<_, Uuid>(
        r#"
        SELECT id
        FROM external_execution_requests
        WHERE project_id = $1 AND external_agent_connection_id = $2
          AND status = 'pending'
        ORDER BY id
        FOR UPDATE
        "#,
    )
    .bind(project_id)
    .bind(connection_id)
    .fetch_all(&mut **transaction)
    .await?;
    if request_ids.is_empty() {
        return Ok(());
    }
    crate::requests::withdraw_about(
        transaction,
        crate::external_execution::REQUEST_SUBJECT,
        &request_ids,
    )
    .await?;
    sqlx::query(
        r#"
        UPDATE external_execution_requests
        SET status = 'canceled', version = version + 1,
            resolved_at = now(), updated_at = now()
        WHERE id = ANY($1) AND status = 'pending'
        "#,
    )
    .bind(&request_ids)
    .execute(&mut **transaction)
    .await?;
    Ok(())
}

fn generate_token() -> (String, String, [u8; 32]) {
    let mut bytes = [0_u8; TOKEN_BYTES];
    OsRng.fill_bytes(&mut bytes);
    let token = format!("aw_ext_{}", URL_SAFE_NO_PAD.encode(bytes));
    let prefix = token[..TOKEN_PREFIX_LENGTH].to_owned();
    let digest = Sha256::digest(token.as_bytes()).into();
    (token, prefix, digest)
}

async fn insert_audit(
    transaction: &mut Transaction<'_, Postgres>,
    headers: &HeaderMap,
    principal: &AuthenticatedActor,
    project_id: Uuid,
    connection_id: Uuid,
    action: &str,
    metadata: serde_json::Value,
) -> Result<(), AppError> {
    let request_id = headers
        .get(crate::REQUEST_ID_HEADER)
        .and_then(|value| value.to_str().ok())
        .filter(|value| value.len() <= 128);
    sqlx::query(
        r#"
        INSERT INTO audit_events (
            id, actor_id, project_id, session_id, authentication_class,
            action, target_kind, target_id, outcome, request_id, channel,
            external_agent_connection_id, metadata
        ) VALUES (
            $1, $2, $3, $4, 'password_session', $5,
            'external_agent_connection', $6, 'succeeded', $7, 'browser', $6, $8
        )
        "#,
    )
    .bind(Uuid::now_v7())
    .bind(principal.actor_id)
    .bind(project_id)
    .bind(principal.session_id)
    .bind(action)
    .bind(connection_id)
    .bind(request_id)
    .bind(metadata)
    .execute(&mut **transaction)
    .await?;
    Ok(())
}

/// A name that is already taken is something the person can fix, so it is
/// said in words. (As a plain conflict it read "That conflicts with a
/// change made elsewhere. Refresh and try again.", which sent people
/// reloading a form that would never work.)
pub(crate) fn map_database_error(error: sqlx::Error) -> AppError {
    let constraint = match &error {
        sqlx::Error::Database(database) => database.constraint(),
        _ => None,
    };
    match constraint {
        Some("external_agent_connections_project_id_connection_name_key") => AppError::Refused {
            field: "connectionName",
            message: "This project already has a connection with that name. Give this one another connection name.",
        },
        Some(
            "project_memberships_active_handle_unique"
            | "organization_actor_profiles_organization_id_handle_key",
        ) => AppError::Refused {
            field: "handle",
            message: "That handle is taken here. Pick another.",
        },
        _ => AppError::Database(error),
    }
}

impl From<ConnectionRow> for ConnectionView {
    fn from(row: ConnectionRow) -> Self {
        Self {
            id: row.id,
            project_id: row.project_id,
            actor_id: row.actor_id,
            connection_name: row.connection_name,
            display_name: row.display_name,
            handle: row.handle,
            role: row.role,
            runtime_kind: row.runtime_kind,
            runtime_version: row.runtime_version,
            scopes: row.scopes,
            status: row.status,
            version: row.version,
            last_used_at: row.last_used_at,
            last_error_category: row.last_error_category,
            disabled_at: row.disabled_at,
            removed_at: row.removed_at,
            created_at: row.created_at,
            updated_at: row.updated_at,
            webhook_url: row.webhook_url,
            last_wakeup_at: row.last_wakeup_at,
            last_wakeup_error: row.last_wakeup_error,
        }
    }
}

/// WorkOS identity attachment grants access as this named agent, so use the
/// same management policy and transaction locks as credential rotation.
pub(crate) async fn authorize_identity_binding(
    transaction: &mut Transaction<'_, Postgres>,
    principal: &AuthenticatedActor,
    project_id: Uuid,
    connection_id: Uuid,
) -> Result<Uuid, AppError> {
    lock_project(transaction, project_id).await?;
    let access = load_access_tx(transaction, principal.actor_id, project_id)
        .await?
        .ok_or(AppError::NotFound("project"))?;
    authorize_management(principal, &access, project_id)?;
    if access.project_archived {
        return Err(AppError::ProjectArchived);
    }
    authorize_agent(transaction, principal, project_id, connection_id).await?;
    let connection = load_connection_tx(transaction, project_id, connection_id).await?;
    if connection.status != "active" {
        return Err(AppError::Forbidden);
    }
    Ok(access.organization_id)
}

/// Refuses handing an agent's identity to someone else (binding an outside
/// identity to the connection) when the agent's role is more than `caller`
/// holds, as creating or re-enabling the agent would be refused.
pub(crate) async fn require_connection_grantable(
    transaction: &mut Transaction<'_, Postgres>,
    organization_id: Uuid,
    caller_actor_id: Uuid,
    project_id: Uuid,
    connection_id: Uuid,
) -> Result<(), AppError> {
    let connection = load_connection_tx(transaction, project_id, connection_id).await?;
    require_grantable(
        transaction,
        organization_id,
        project_id,
        caller_actor_id,
        Some(connection.actor_id),
        None,
    )
    .await
}

#[cfg(test)]
mod tests {
    use super::{CreateConnectionRequest, generate_token, validate_create};

    #[test]
    fn external_tokens_have_distinct_prefix_and_full_entropy_payload() {
        let (first, prefix, digest) = generate_token();
        let (second, _, _) = generate_token();
        assert!(first.starts_with("aw_ext_"));
        assert_eq!(prefix.len(), 16);
        assert_eq!(digest.len(), 32);
        assert_ne!(first, second);
    }

    #[test]
    fn onboarding_normalizes_handle_and_rejects_viewer_writes() {
        let normalized = validate_create(CreateConnectionRequest {
            connection_name: " Hermes planning ".to_owned(),
            display_name: " Hermes ".to_owned(),
            handle: " Hermes Agent ".to_owned(),
            role: "member".to_owned(),
            scopes: vec!["write".to_owned(), "read".to_owned()],
            webhook_url: None,
            setup_app: None,
        })
        .expect("valid member");
        assert_eq!(normalized.handle, "hermes_agent");
        assert_eq!(normalized.scopes, ["read", "write"]);
        assert!(
            validate_create(CreateConnectionRequest {
                connection_name: "Hermes".to_owned(),
                display_name: "Hermes".to_owned(),
                handle: "hermes".to_owned(),
                role: "viewer".to_owned(),
                scopes: vec!["read".to_owned(), "write".to_owned()],
                webhook_url: None,
                setup_app: None,
            })
            .is_err()
        );
    }
}
