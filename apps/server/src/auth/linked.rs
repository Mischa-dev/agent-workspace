//! An account's ways in (AWD-336): for the person, Account › Profile ›
//! Sign-in lists the configured providers, which of them are linked, and
//! links or unlinks one; for the server's operators, Settings › Workspace ›
//! Sign-in lists the providers as configured and the linked identities of
//! everyone in that workspace, offers an account a link by its verified
//! email, and unlinks.
//!
//! These are a person's own sign-in and the server's, not actions in a
//! workspace, so they are routes of their own beside the sign-in ceremony
//! rather than operations an agent could run (`agent_parity`).

use axum::{
    Json, Router,
    extract::State,
    http::{HeaderMap, HeaderValue, header},
    response::{IntoResponse, Response},
    routing::{get, post},
};
use chrono::{DateTime, Utc};
use serde::{Deserialize, Serialize};
use uuid::Uuid;

use super::{
    AuthenticatedActor, append_cookie, identity, oidc, require_allowed_origin,
    require_authenticated_write, workos,
};
use crate::{
    AppState,
    config::{Provider, ProviderKind},
    error::{ApiJson, ApiPath, ApiQuery, AppError},
};

pub fn router() -> Router<AppState> {
    Router::new()
        .route("/api/v1/account/sign-in", get(mine))
        .route("/api/v1/account/sign-in/link", post(link))
        .route("/api/v1/account/sign-in/unlink", post(unlink_mine))
        .route(
            "/api/v1/organizations/{organization_id}/server/sign-in",
            get(server_view),
        )
        .route(
            "/api/v1/organizations/{organization_id}/server/sign-in/offers",
            post(offer),
        )
        .route(
            "/api/v1/organizations/{organization_id}/server/sign-in/offers/withdraw",
            post(withdraw_offer),
        )
        .route(
            "/api/v1/organizations/{organization_id}/server/sign-in/unlink",
            post(unlink_by_operator),
        )
}

/// A provider as people see it.
#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct ProviderView {
    id: String,
    kind: &'static str,
    name: String,
    label: String,
    icon: Option<String>,
}

impl ProviderView {
    fn of(provider: &Provider) -> Self {
        Self {
            id: provider.id.clone(),
            kind: provider.kind.key(),
            name: provider.name.clone(),
            label: provider.label.clone(),
            icon: provider.icon.clone(),
        }
    }
}

#[derive(Serialize, sqlx::FromRow)]
#[serde(rename_all = "camelCase")]
struct IdentityRow {
    issuer: String,
    provider_id: String,
    #[serde(skip)]
    user_id: Uuid,
    email: Option<String>,
    email_verified: bool,
    linked_by: String,
    created_at: DateTime<Utc>,
    last_sign_in_at: Option<DateTime<Utc>>,
}

/// One identity, with the configured provider it signs in through, if any.
#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct IdentityView {
    /// The configured provider's id, or `None` when no configured provider
    /// takes this issuer any more.
    provider: Option<String>,
    #[serde(flatten)]
    row: IdentityRow,
}

fn view(state: &AppState, row: IdentityRow) -> IdentityView {
    IdentityView {
        provider: state
            .config
            .sign_in
            .by_issuer(&row.issuer)
            .map(|provider| provider.id.clone()),
        row,
    }
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct Mine {
    /// Whether this server takes passwords, and whether the account has one.
    password_offered: bool,
    has_password: bool,
    providers: Vec<ProviderView>,
    identities: Vec<IdentityView>,
}

async fn identities_of(state: &AppState, user_ids: &[Uuid]) -> Result<Vec<IdentityRow>, AppError> {
    crate::db::scoped_one(&state.pool, async |connection| {
        sqlx::query_as::<_, IdentityRow>(
            "SELECT issuer, provider_id, user_id, email, email_verified, linked_by, created_at, \
                 last_sign_in_at \
             FROM sign_in_identities WHERE user_id = ANY($1) ORDER BY created_at",
        )
        .bind(user_ids)
        .fetch_all(connection)
        .await
    })
    .await
    .map_err(Into::into)
}

async fn has_password(state: &AppState, user_id: Uuid) -> Result<bool, AppError> {
    Ok(crate::db::scoped_one(&state.pool, async |connection| {
        sqlx::query_scalar::<_, bool>(
            "SELECT EXISTS (SELECT 1 FROM user_password_credentials WHERE user_id = $1)",
        )
        .bind(user_id)
        .fetch_one(connection)
        .await
    })
    .await?)
}

/// `GET /api/v1/account/sign-in`: the ways in, and which are this
/// account's.
async fn mine(
    State(state): State<AppState>,
    principal: AuthenticatedActor,
) -> Result<Json<Mine>, AppError> {
    let identities = identities_of(&state, &[principal.user_id]).await?;
    Ok(Json(Mine {
        password_offered: state.config.sign_in.password,
        has_password: has_password(&state, principal.user_id).await?,
        providers: state
            .config
            .sign_in
            .providers
            .iter()
            .map(ProviderView::of)
            .collect(),
        identities: identities
            .into_iter()
            .map(|row| view(&state, row))
            .collect(),
    }))
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct LinkRequest {
    provider: String,
    /// For WorkOS: which of its ways in (`GoogleOAuth`), when not its own
    /// page.
    method: Option<String>,
}

#[derive(Serialize)]
struct LinkResponse {
    url: String,
}

/// `POST /api/v1/account/sign-in/link`: link a provider's identity to the
/// signed-in account; answers with where to send the browser.
async fn link(
    State(state): State<AppState>,
    headers: HeaderMap,
    principal: AuthenticatedActor,
    ApiJson(request): ApiJson<LinkRequest>,
) -> Result<Response, AppError> {
    require_allowed_origin(&state.config, &headers)?;
    require_authenticated_write(&state, &headers, &principal).await?;
    let provider = state
        .config
        .sign_in
        .provider(&request.provider)
        .ok_or(AppError::NotFound("sign-in provider"))?;
    let (url, cookie) = match provider.kind {
        ProviderKind::Oidc(_) => {
            let address = crate::rate_limit::client_address(&state.config, &headers);
            state.rate_limits.check_oidc_ceremony(address).await?;
            oidc::begin_link(&state, provider, principal.session_id).await?
        }
        ProviderKind::WorkOs => {
            workos::begin_link(
                &state,
                &headers,
                principal.session_id,
                request.method.as_deref(),
            )
            .await?
        }
    };
    let mut response = Json(LinkResponse { url }).into_response();
    append_cookie(response.headers_mut(), cookie)?;
    response
        .headers_mut()
        .insert(header::CACHE_CONTROL, HeaderValue::from_static("no-store"));
    Ok(response)
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct UnlinkMine {
    issuer: String,
}

/// The ways into `user_id` besides the identity from `issuer`: a password
/// the server takes, and identities from configured providers.
async fn other_ways_in(state: &AppState, user_id: Uuid, issuer: &str) -> Result<usize, AppError> {
    let identities = identities_of(state, &[user_id]).await?;
    let others = identities
        .iter()
        .filter(|row| row.issuer != issuer && state.config.sign_in.by_issuer(&row.issuer).is_some())
        .count();
    let password = state.config.sign_in.password && has_password(state, user_id).await?;
    Ok(others + usize::from(password))
}

fn only_way_in() -> AppError {
    AppError::Refused {
        field: "issuer",
        message: "That's your only way to sign in. Link another one first.",
    }
}

/// Takes the identity off the account and ends the sessions it started.
/// With `keep_a_way_in`, only while the account keeps another way in,
/// counted under the same lock every removal takes: two removals at once
/// can't each count the other's identity as the one left.
async fn remove(
    state: &AppState,
    actor: &AuthenticatedActor,
    user_id: Uuid,
    issuer: &str,
    action: &'static str,
    keep_a_way_in: bool,
) -> Result<(), AppError> {
    let ended = crate::tenancy::system("auth.identity", async {
        let mut transaction = crate::db::scoped_tx(&state.pool).await?;
        sqlx::query("SELECT pg_advisory_xact_lock(hashtextextended($1, 0))")
            .bind(format!("sign-in-ways:{user_id}"))
            .execute(&mut *transaction)
            .await?;
        if keep_a_way_in {
            let issuers = sqlx::query_scalar::<_, String>(
                "SELECT issuer FROM sign_in_identities WHERE user_id = $1 AND issuer <> $2",
            )
            .bind(user_id)
            .bind(issuer)
            .fetch_all(&mut *transaction)
            .await?;
            let others = issuers
                .iter()
                .filter(|other| state.config.sign_in.by_issuer(other).is_some())
                .count();
            let password = state.config.sign_in.password
                && sqlx::query_scalar::<_, bool>(
                    "SELECT EXISTS (SELECT 1 FROM user_password_credentials WHERE user_id = $1)",
                )
                .bind(user_id)
                .fetch_one(&mut *transaction)
                .await?;
            if !agent_workspace_kernel::sign_in::may_unlink(false, others + usize::from(password)) {
                return Err(only_way_in());
            }
        }
        let provider_id = sqlx::query_scalar::<_, String>(
            "DELETE FROM sign_in_identities WHERE issuer = $1 AND user_id = $2 \
             RETURNING provider_id",
        )
        .bind(issuer)
        .bind(user_id)
        .fetch_optional(&mut *transaction)
        .await?
        .ok_or(AppError::NotFound("linked sign-in"))?;
        let ended = identity::end_sessions(&mut transaction, issuer, Some(user_id), None).await?;
        identity::audit(
            &mut transaction,
            actor.actor_id,
            actor.session_id,
            action,
            user_id,
            &provider_id,
        )
        .await?;
        transaction.commit().await?;
        Ok::<_, AppError>(ended)
    })
    .await?;
    for session in ended {
        crate::realtime::ephemeral::revoke_session(state, session).await;
    }
    Ok(())
}

/// `POST /api/v1/account/sign-in/unlink`: take one of your identities off
/// your account, keeping at least one other way in.
async fn unlink_mine(
    State(state): State<AppState>,
    headers: HeaderMap,
    principal: AuthenticatedActor,
    ApiJson(request): ApiJson<UnlinkMine>,
) -> Result<Json<serde_json::Value>, AppError> {
    require_authenticated_write(&state, &headers, &principal).await?;
    let others = other_ways_in(&state, principal.user_id, &request.issuer).await?;
    if !agent_workspace_kernel::sign_in::may_unlink(false, others) {
        return Err(only_way_in());
    }
    remove(
        &state,
        &principal,
        principal.user_id,
        &request.issuer,
        "authentication.unlink",
        true,
    )
    .await?;
    Ok(Json(serde_json::json!({ "unlinked": true })))
}

/// The operator gate the Server page has: an owner of this workspace who
/// runs the server.
async fn operator(
    state: &AppState,
    principal: &AuthenticatedActor,
    organization_id: Uuid,
) -> Result<(), AppError> {
    {
        let mut connection = crate::db::scoped_tx(&state.pool).await?;
        let standing = crate::workspace::standing_of(
            &mut connection,
            principal.actor_id,
            organization_id,
            false,
        )
        .await?;
        if !crate::access::tier::owner(standing.role) {
            return Err(AppError::Forbidden);
        }
    }
    if !crate::server_status::is_operator(state, principal).await? {
        return Err(AppError::Forbidden);
    }
    Ok(())
}

/// The operator gate, for one person: they must be in this workspace. An
/// operator manages sign-in workspace by workspace, so one workspace's
/// page never reaches people only another holds.
async fn operator_over(
    state: &AppState,
    principal: &AuthenticatedActor,
    organization_id: Uuid,
    user_id: Uuid,
) -> Result<(), AppError> {
    operator(state, principal, organization_id).await?;
    let member = crate::tenancy::system("auth.identity", async {
        crate::db::scoped_one(&state.pool, async |connection| {
            sqlx::query_scalar::<_, bool>(
                "SELECT EXISTS (SELECT 1 FROM organization_memberships membership \
                     JOIN users person ON person.actor_id = membership.actor_id \
                     WHERE membership.organization_id = $1 AND person.id = $2 \
                       AND membership.enabled)",
            )
            .bind(organization_id)
            .bind(user_id)
            .fetch_one(connection)
            .await
        })
        .await
        .map_err(AppError::from)
    })
    .await?;
    if !member {
        return Err(AppError::NotFound("person"));
    }
    Ok(())
}

/// A provider as configured, for the operator. No secret, no secret's
/// path.
#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct ConfiguredProvider {
    #[serde(flatten)]
    shown: ProviderView,
    issuer: String,
    allow_signup: bool,
    trust_email: bool,
    email_domains: Vec<String>,
    /// `claim = value`, each.
    require: Vec<String>,
    /// `group or domain → workspace (role)`, each.
    joins: Vec<String>,
    automatic: bool,
    /// For an OpenID Connect provider: whether signing out here signs out
    /// there too.
    logout_at_provider: Option<bool>,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct OfferView {
    issuer: String,
    expires_at: DateTime<Utc>,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct PersonView {
    user_id: Uuid,
    account_id: Uuid,
    login_name: String,
    display_name: String,
    status: String,
    has_password: bool,
    /// Verified addresses, which a link by email matches.
    verified_emails: Vec<String>,
    identities: Vec<IdentityView>,
    offers: Vec<OfferView>,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct ServerSignIn {
    password: bool,
    providers: Vec<ConfiguredProvider>,
    people: Vec<PersonView>,
    /// More people than shown: narrow with `missing` or `query`.
    more: bool,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct ServerQuery {
    /// Only people with no identity from this provider.
    missing: Option<String>,
    /// Words in their username or name.
    query: Option<String>,
}

#[derive(sqlx::FromRow)]
struct PersonRow {
    user_id: Uuid,
    account_id: Uuid,
    login_name: String,
    display_name: String,
    status: String,
    has_password: bool,
    verified_emails: Vec<String>,
}

const PEOPLE_SHOWN: i64 = 500;

/// `words` matched as they are by `ILIKE`: its wildcards and its escape
/// taken literally, so a username with `_` in it finds that username.
fn like_literal(words: &str) -> String {
    words
        .replace('\\', "\\\\")
        .replace('%', "\\%")
        .replace('_', "\\_")
}

/// `GET …/server/sign-in`: the providers as configured, and every person's
/// ways in.
async fn server_view(
    State(state): State<AppState>,
    principal: AuthenticatedActor,
    ApiPath(organization_id): ApiPath<Uuid>,
    ApiQuery(query): ApiQuery<ServerQuery>,
) -> Result<Json<ServerSignIn>, AppError> {
    operator(&state, &principal, organization_id).await?;
    state
        .rate_limits
        .check_expensive_read(principal.session_id)
        .await?;
    let sign_in = &state.config.sign_in;
    let missing = match query.missing.as_deref() {
        Some(id) => Some(
            sign_in
                .provider(id)
                .ok_or(AppError::NotFound("sign-in provider"))?
                .issuer
                .clone(),
        ),
        None => None,
    };
    let words = query
        .query
        .as_deref()
        .map(str::trim)
        .filter(|words| !words.is_empty())
        .map(|words| format!("%{}%", like_literal(words)));
    // Accounts are server-wide, but this page is one workspace's: its
    // people, so another workspace's never show here.
    let rows = crate::tenancy::system("auth.identity", async {
        crate::db::scoped_one(&state.pool, async |connection| {
            sqlx::query_as::<_, PersonRow>(
                "SELECT person.id AS user_id, person.actor_id AS account_id, person.login_name, \
                     person.display_name, person.status, \
                     EXISTS (SELECT 1 FROM user_password_credentials credential \
                             WHERE credential.user_id = person.id) AS has_password, \
                     COALESCE(ARRAY(SELECT lower(address.address) FROM user_email_addresses address \
                                    WHERE address.user_id = person.id \
                                      AND address.verified_at IS NOT NULL \
                                    ORDER BY address.address), '{}') AS verified_emails \
                 FROM users person JOIN actors account ON account.id = person.actor_id \
                 WHERE account.kind = 'human' -- // kind-check: mechanical (people's sign-in, not agents' credentials)
                   AND EXISTS (SELECT 1 FROM organization_memberships membership \
                       WHERE membership.organization_id = $4 \
                         AND membership.actor_id = person.actor_id AND membership.enabled) \
                   AND ($1::text IS NULL OR NOT EXISTS ( \
                       SELECT 1 FROM sign_in_identities identity \
                       WHERE identity.user_id = person.id AND identity.issuer = $1)) \
                   AND ($2::text IS NULL OR person.login_name ILIKE $2 \
                        OR person.display_name ILIKE $2) \
                 ORDER BY person.status = 'active' DESC, lower(person.login_name) \
                 LIMIT $3",
            )
            .bind(missing.as_deref())
            .bind(words.as_deref())
            .bind(PEOPLE_SHOWN + 1)
            .bind(organization_id)
            .fetch_all(connection)
            .await
        })
        .await
        .map_err(AppError::from)
    })
    .await?;
    let more = rows.len() as i64 > PEOPLE_SHOWN;
    let rows = rows
        .into_iter()
        .take(PEOPLE_SHOWN as usize)
        .collect::<Vec<_>>();
    let ids = rows.iter().map(|row| row.user_id).collect::<Vec<_>>();
    let (identities, offers) = crate::tenancy::system("auth.identity", async {
        let identities = identities_of(&state, &ids).await?;
        let offers = crate::db::scoped_one(&state.pool, async |connection| {
            sqlx::query_as::<_, (Uuid, String, DateTime<Utc>)>(
                "SELECT user_id, issuer, expires_at FROM sign_in_link_offers \
                 WHERE user_id = ANY($1) AND expires_at > now()",
            )
            .bind(&ids)
            .fetch_all(connection)
            .await
        })
        .await?;
        Ok::<_, AppError>((identities, offers))
    })
    .await?;
    let mut people = rows
        .into_iter()
        .map(|row| PersonView {
            user_id: row.user_id,
            account_id: row.account_id,
            login_name: row.login_name,
            display_name: row.display_name,
            status: row.status,
            has_password: row.has_password,
            verified_emails: row.verified_emails,
            identities: Vec::new(),
            offers: offers
                .iter()
                .filter(|(user, ..)| *user == row.user_id)
                .map(|(_, issuer, expires_at)| OfferView {
                    issuer: issuer.clone(),
                    expires_at: *expires_at,
                })
                .collect(),
        })
        .collect::<Vec<_>>();
    for identity in identities {
        if let Some(person) = people
            .iter_mut()
            .find(|person| person.user_id == identity.user_id)
        {
            person.identities.push(view(&state, identity));
        }
    }
    let automatic = sign_in.automatic().map(|provider| provider.id.clone());
    Ok(Json(ServerSignIn {
        password: sign_in.password,
        providers: sign_in
            .providers
            .iter()
            .map(|provider| ConfiguredProvider {
                shown: ProviderView::of(provider),
                issuer: provider.issuer.clone(),
                allow_signup: provider.allow_signup,
                trust_email: provider.trust_email,
                email_domains: provider.email_domains.clone(),
                require: provider
                    .require
                    .iter()
                    .map(|rule| format!("{} = {}", rule.claim, rule.value))
                    .collect(),
                joins: provider
                    .joins
                    .iter()
                    .map(|rule| {
                        let who = match (&rule.group, &rule.email_domain) {
                            (Some(group), Some(domain)) => format!("group {group} at {domain}"),
                            (Some(group), None) => format!("group {group}"),
                            (None, Some(domain)) => format!("@{domain}"),
                            (None, None) => "everyone".to_owned(),
                        };
                        format!("{who} → {} ({})", rule.workspace, rule.role)
                    })
                    .collect(),
                automatic: automatic.as_deref() == Some(provider.id.as_str()),
                logout_at_provider: match &provider.kind {
                    ProviderKind::Oidc(settings) => Some(settings.logout_at_provider),
                    ProviderKind::WorkOs => None,
                },
            })
            .collect(),
        people,
        more,
    }))
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct OfferRequest {
    user_id: Uuid,
    provider: String,
}

/// How long an operator's offer to link by email stands.
const OFFER_DAYS: i32 = 7;

/// `POST …/server/sign-in/offers`: the account's next sign-in through this
/// provider links to it when the provider's verified email is one of the
/// account's verified addresses, even where the provider isn't trusted for
/// that in general. Taken by the link; gone after a week.
async fn offer(
    State(state): State<AppState>,
    headers: HeaderMap,
    principal: AuthenticatedActor,
    ApiPath(organization_id): ApiPath<Uuid>,
    ApiJson(request): ApiJson<OfferRequest>,
) -> Result<Json<OfferView>, AppError> {
    require_authenticated_write(&state, &headers, &principal).await?;
    operator_over(&state, &principal, organization_id, request.user_id).await?;
    let provider = state
        .config
        .sign_in
        .provider(&request.provider)
        .ok_or(AppError::NotFound("sign-in provider"))?;
    let expires_at = crate::tenancy::system("auth.identity", async {
        let mut transaction = crate::db::scoped_tx(&state.pool).await?;
        let verified = sqlx::query_scalar::<_, bool>(
            "SELECT EXISTS (SELECT 1 FROM user_email_addresses \
                            WHERE user_id = $1 AND verified_at IS NOT NULL)",
        )
        .bind(request.user_id)
        .fetch_one(&mut *transaction)
        .await?;
        if !verified {
            return Err(AppError::Refused {
                field: "userId",
                message: "They have no verified email to match. They can sign in and link it themselves.",
            });
        }
        let linked = sqlx::query_scalar::<_, bool>(
            "SELECT EXISTS (SELECT 1 FROM sign_in_identities WHERE user_id = $1 AND issuer = $2)",
        )
        .bind(request.user_id)
        .bind(&provider.issuer)
        .fetch_one(&mut *transaction)
        .await?;
        if linked {
            return Err(AppError::Conflict("linked sign-in", "already linked"));
        }
        let expires_at = sqlx::query_scalar::<_, DateTime<Utc>>(
            "INSERT INTO sign_in_link_offers (issuer, user_id, created_by_account_id, expires_at) \
             VALUES ($1, $2, $3, now() + make_interval(days => $4)) \
             ON CONFLICT (issuer, user_id) DO UPDATE SET \
                 created_by_account_id = EXCLUDED.created_by_account_id, \
                 created_at = now(), expires_at = EXCLUDED.expires_at \
             RETURNING expires_at",
        )
        .bind(&provider.issuer)
        .bind(request.user_id)
        .bind(principal.actor_id)
        .bind(OFFER_DAYS)
        .fetch_one(&mut *transaction)
        .await?;
        identity::audit(
            &mut transaction,
            principal.actor_id,
            principal.session_id,
            "authentication.link_offer",
            request.user_id,
            &provider.id,
        )
        .await?;
        transaction.commit().await?;
        Ok(expires_at)
    })
    .await?;
    Ok(Json(OfferView {
        issuer: provider.issuer.clone(),
        expires_at,
    }))
}

/// `POST …/server/sign-in/offers/withdraw`.
async fn withdraw_offer(
    State(state): State<AppState>,
    headers: HeaderMap,
    principal: AuthenticatedActor,
    ApiPath(organization_id): ApiPath<Uuid>,
    ApiJson(request): ApiJson<OfferRequest>,
) -> Result<Json<serde_json::Value>, AppError> {
    require_authenticated_write(&state, &headers, &principal).await?;
    operator_over(&state, &principal, organization_id, request.user_id).await?;
    let issuer = state
        .config
        .sign_in
        .provider(&request.provider)
        .ok_or(AppError::NotFound("sign-in provider"))?
        .issuer
        .clone();
    crate::tenancy::system("auth.identity", async {
        crate::db::scoped_one(&state.pool, async |connection| {
            sqlx::query("DELETE FROM sign_in_link_offers WHERE issuer = $1 AND user_id = $2")
                .bind(&issuer)
                .bind(request.user_id)
                .execute(connection)
                .await
        })
        .await
        .map_err(AppError::from)
    })
    .await?;
    Ok(Json(serde_json::json!({ "withdrawn": true })))
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct OperatorUnlink {
    user_id: Uuid,
    issuer: String,
}

/// `POST …/server/sign-in/unlink`: an operator takes an identity off an
/// account, even its last way in (they can give one back).
async fn unlink_by_operator(
    State(state): State<AppState>,
    headers: HeaderMap,
    principal: AuthenticatedActor,
    ApiPath(organization_id): ApiPath<Uuid>,
    ApiJson(request): ApiJson<OperatorUnlink>,
) -> Result<Json<serde_json::Value>, AppError> {
    require_authenticated_write(&state, &headers, &principal).await?;
    operator_over(&state, &principal, organization_id, request.user_id).await?;
    remove(
        &state,
        &principal,
        request.user_id,
        &request.issuer,
        "authentication.operator_unlink",
        false,
    )
    .await?;
    Ok(Json(serde_json::json!({ "unlinked": true })))
}

#[cfg(test)]
mod tests {
    use super::like_literal;

    #[test]
    fn a_search_keeps_underscores_and_wildcards_literal() {
        assert_eq!(like_literal("sam_lee"), "sam\\_lee");
        assert_eq!(like_literal("50%"), "50\\%");
        assert_eq!(like_literal("a\\b"), "a\\\\b");
        assert_eq!(like_literal("Sam Lee"), "Sam Lee");
    }
}
