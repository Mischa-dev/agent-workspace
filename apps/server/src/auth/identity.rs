//! K1.30, AWD-336: the identity provider seam.
//!
//! People sign in through the providers the operator configured
//! (`config::SignInConfig`): OpenID Connect issuers (`auth::oidc`) and
//! WorkOS (`auth::workos`). Each provider's own module runs its ceremony
//! and hands this module what the provider vouched for (`Verified`); from
//! there every provider goes the same way:
//!
//! - the provider's policy (allowed email domains, required claims) is
//!   checked on every sign-in;
//! - the identity, its issuer and subject, is found in `sign_in_identities`
//!   or linked there as `agent_workspace_kernel::sign_in::arrive` decides;
//! - the session remembers the issuer, so it ends when that provider is
//!   turned off or the identity unlinked, and the provider's own session
//!   reference, for its checks and its back-channel logout.
//!
//! With no provider configured a request makes no provider query at all.

use agent_workspace_kernel::sign_in::{self, Arrival, LinkedBy, Outcome, Refused};
use axum::http::HeaderMap;
use serde_json::Value;
use sqlx::{PgConnection, Postgres, Transaction};
use uuid::Uuid;

use super::{
    EstablishedSession, SessionIdentity, establish_session_in_transaction, normalize_login_name,
};
use crate::{
    AppState,
    config::{ClaimRule, Provider, ProviderKind},
    error::AppError,
};

/// Whether the browser session is still good with the provider it began
/// with. A session no provider started is good; one whose provider is no
/// longer configured is not.
pub async fn session_valid(
    state: &AppState,
    session_id: Uuid,
    issuer: Option<&str>,
) -> Result<bool, AppError> {
    let Some(issuer) = issuer else {
        return Ok(true);
    };
    match state.config.sign_in.by_issuer(issuer) {
        None => Ok(false),
        Some(provider) => match provider.kind {
            ProviderKind::WorkOs => super::workos::session_valid(state, session_id).await,
            // The issuer says when its sessions end, by back-channel logout.
            ProviderKind::Oidc(_) => Ok(true),
        },
    }
}

/// Whether the session a link began from can still vouch for it: what
/// every request checks of a session, beyond its being live (which
/// `resolve` checks under lock). A password session ends when passwords are
/// turned off, and a provider's session when that provider is.
pub(crate) async fn link_session_usable(
    state: &AppState,
    session_id: Uuid,
) -> Result<bool, AppError> {
    let row = crate::db::scoped_one(&state.pool, async |connection| {
        sqlx::query_as::<_, (Option<String>, Option<String>)>(
            "SELECT sign_in_method, identity_issuer FROM sessions WHERE id = $1",
        )
        .bind(session_id)
        .fetch_optional(connection)
        .await
    })
    .await?;
    let Some((method, issuer)) = row else {
        return Ok(false);
    };
    if method.as_deref() == Some("password") && !state.config.sign_in.password {
        return Ok(false);
    }
    session_valid(state, session_id, issuer.as_deref()).await
}

/// What a provider vouched for at one sign-in.
pub struct Verified {
    pub subject: String,
    /// Every claim the provider sent, merged: the ID token's first.
    pub claims: Value,
    /// Lowercased.
    pub email: Option<String>,
    /// Whether the provider says it verified that email.
    pub email_verified: bool,
    /// The provider's own reference to this sign-in session.
    pub provider_session_id: Option<String>,
}

/// A claim by its name, or by a dotted path into nested claims when no
/// claim has the whole name (`resource_access.workspace.roles`).
pub fn claim<'v>(claims: &'v Value, path: &str) -> Option<&'v Value> {
    if let Some(found) = claims.get(path) {
        return Some(found);
    }
    let mut at = claims;
    for part in path.split('.') {
        at = at.get(part)?;
    }
    Some(at)
}

fn text(value: Option<&Value>) -> Option<String> {
    value
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|text| !text.is_empty())
        .map(str::to_owned)
}

/// Whether the claim holds the value: equal to it, or a list holding it.
pub fn claim_holds(claims: &Value, rule: &ClaimRule) -> bool {
    let matches = |value: &Value| match value {
        Value::String(text) => text == &rule.value,
        Value::Bool(flag) => flag.to_string() == rule.value,
        Value::Number(number) => number.to_string() == rule.value,
        _ => false,
    };
    match claim(claims, &rule.claim) {
        Some(Value::Array(items)) => items.iter().any(matches),
        Some(value) => matches(value),
        None => false,
    }
}

/// The groups the claims put someone in.
pub fn groups(provider: &Provider, claims: &Value) -> Vec<String> {
    match claim(claims, &provider.claims.groups) {
        Some(Value::Array(items)) => items
            .iter()
            .filter_map(Value::as_str)
            .map(|group| group.trim_start_matches('/').to_owned())
            .collect(),
        Some(Value::String(group)) => vec![group.trim_start_matches('/').to_owned()],
        _ => Vec::new(),
    }
}

/// The email and whether it was verified, read where the provider's
/// claim map says.
pub fn email_of(provider: &Provider, claims: &Value) -> (Option<String>, bool) {
    let email = text(claim(claims, &provider.claims.email))
        .map(|email| email.to_lowercase())
        .filter(|email| email.len() <= 320 && email.contains('@'));
    let verified = match claim(claims, &provider.claims.email_verified) {
        Some(Value::Bool(value)) => *value,
        // Some issuers send it as a string.
        Some(Value::String(value)) => value == "true",
        _ => false,
    };
    (email, verified)
}

/// Whether the provider's policy lets this identity in: a verified email
/// in an allowed domain, when domains are set, and every required claim.
pub fn admitted(provider: &Provider, verified: &Verified) -> bool {
    let domain_ok = provider.email_domains.is_empty()
        || verified
            .email
            .as_deref()
            .filter(|_| verified.email_verified)
            .and_then(|email| email.rsplit_once('@'))
            .is_some_and(|(_, domain)| provider.email_domains.iter().any(|d| d == domain));
    domain_ok
        && provider
            .require
            .iter()
            .all(|rule| claim_holds(&verified.claims, rule))
}

/// How someone new gets an account.
pub enum SignUp<'a> {
    /// A login name from the claims, made unique.
    FromClaims,
    /// The login name they chose before going to the provider, and a
    /// workspace of their own.
    Chosen(Option<&'a str>),
}

/// The account a sign-in reaches: found, linked or made, as
/// `sign_in::arrive` decides, with the workspaces the provider's join rules
/// name joined on a first link. `true` beside it when the identity was
/// linked just now.
pub(crate) async fn resolve(
    transaction: &mut Transaction<'static, Postgres>,
    provider: &Provider,
    verified: &Verified,
    linking_session: Option<Uuid>,
    sign_up: SignUp<'_>,
) -> Result<Result<(Uuid, bool), Refused>, AppError> {
    // One arrival at a time for an identity: two callbacks racing can't
    // both link it.
    sqlx::query("SELECT pg_advisory_xact_lock(hashtextextended($1, 0))")
        .bind(format!("identity:{}:{}", provider.issuer, verified.subject))
        .execute(&mut **transaction)
        .await?;
    let linked_to = sqlx::query_scalar::<_, Uuid>(
        "SELECT user_id FROM sign_in_identities WHERE issuer = $1 AND subject = $2",
    )
    .bind(&provider.issuer)
    .bind(&verified.subject)
    .fetch_optional(&mut **transaction)
    .await?;
    let linking_for = match linking_session {
        Some(session) => Some(
            sqlx::query_scalar::<_, Uuid>(
                "SELECT session.user_id FROM sessions session \
                 JOIN users person ON person.id = session.user_id \
                 WHERE session.id = $1 AND session.revoked_at IS NULL \
                   AND session.absolute_expires_at > now() AND session.idle_expires_at > now() \
                   AND session.authentication_epoch = person.authentication_epoch \
                   AND person.status = 'active' \
                 FOR SHARE OF session, person",
            )
            .bind(session)
            .fetch_optional(&mut **transaction)
            .await?
            .ok_or(AppError::AuthenticationRequired)?,
        ),
        None => None,
    };
    let email_owner = match verified
        .email
        .as_deref()
        .filter(|_| verified.email_verified)
    {
        Some(email) => {
            sqlx::query_scalar::<_, Uuid>(
                "SELECT address.user_id FROM user_email_addresses address \
                 JOIN users person ON person.id = address.user_id \
                 WHERE lower(address.address) = $1 AND address.verified_at IS NOT NULL \
                   AND person.status = 'active'",
            )
            .bind(email)
            .fetch_optional(&mut **transaction)
            .await?
        }
        None => None,
    };
    // An operator can offer one account a link by its verified email, for
    // a provider that isn't trusted for that in general.
    let offered = match email_owner {
        Some(owner) if linked_to.is_none() && !provider.trust_email => {
            // Held until this sign-in commits, so an operator withdrawing
            // the offer meanwhile waits, and a withdrawal that came first
            // leaves nothing to find.
            sqlx::query_scalar::<_, i32>(
                "SELECT 1 FROM sign_in_link_offers \
                 WHERE issuer = $1 AND user_id = $2 AND expires_at > now() \
                 FOR UPDATE",
            )
            .bind(&provider.issuer)
            .bind(owner)
            .fetch_optional(&mut **transaction)
            .await?
            .is_some()
        }
        _ => false,
    };
    let outcome = sign_in::arrive(Arrival {
        admitted: admitted(provider, verified),
        linked_to,
        linking_for,
        email_verified: verified.email_verified,
        email_owner,
        trust_email: provider.trust_email || offered,
        allow_signup: provider.allow_signup,
    });
    let (user_id, linked_by) = match outcome {
        Outcome::Refused(refused) => return Ok(Err(refused)),
        Outcome::SignIn(user_id) => {
            let signed_in = sqlx::query(
                "UPDATE sign_in_identities SET last_sign_in_at = now(), \
                     email = COALESCE($3, email), \
                     email_verified = CASE WHEN $3 IS NULL THEN email_verified ELSE $4 END \
                 WHERE issuer = $1 AND subject = $2",
            )
            .bind(&provider.issuer)
            .bind(&verified.subject)
            .bind(verified.email.as_deref())
            .bind(verified.email_verified)
            .execute(&mut **transaction)
            .await?;
            // Unlinked since it was read: no session for an identity
            // that's gone.
            if signed_in.rows_affected() != 1 {
                return Ok(Err(Refused::Unlinked));
            }
            return Ok(Ok((user_id, false)));
        }
        Outcome::Link(user_id, by) => (user_id, by),
        Outcome::SignUp => {
            let Some(email) = verified.email.as_deref() else {
                return Ok(Err(Refused::Unlinked));
            };
            let user_id = match sign_up {
                SignUp::FromClaims => new_person(transaction, provider, verified, email).await?,
                SignUp::Chosen(None) => return Ok(Err(Refused::Unlinked)),
                SignUp::Chosen(Some(login)) => {
                    let user_id =
                        new_person_named(transaction, provider, verified, email, login).await?;
                    let account =
                        sqlx::query_scalar::<_, Uuid>("SELECT actor_id FROM users WHERE id = $1")
                            .bind(user_id)
                            .fetch_one(&mut **transaction)
                            .await?;
                    // A readable slug from the name, with a numeric suffix (K4.5).
                    let workspace = crate::workspace::lifecycle::create(
                        transaction,
                        account,
                        crate::workspace::lifecycle::NewWorkspace {
                            name: "My workspace".to_owned(),
                            slug: None,
                            id: None,
                        },
                    )
                    .await?;
                    crate::packages::first::start_in(
                        transaction,
                        &crate::roles::Auditor::Server {
                            account,
                            authentication_class: "provider_session",
                        },
                        workspace,
                        account,
                        crate::packages::first::default_shape()?,
                    )
                    .await?;
                    user_id
                }
            };
            (user_id, LinkedBy::SignUp)
        }
    };
    let taken = sqlx::query_scalar::<_, bool>(
        "SELECT EXISTS (SELECT 1 FROM sign_in_identities WHERE issuer = $1 AND user_id = $2)",
    )
    .bind(&provider.issuer)
    .bind(user_id)
    .fetch_one(&mut **transaction)
    .await?;
    if taken {
        // The account has another identity from this issuer already.
        return Ok(Err(Refused::LinkedElsewhere));
    }
    sqlx::query(
        "INSERT INTO sign_in_identities \
             (issuer, subject, user_id, provider_id, email, email_verified, linked_by, last_sign_in_at) \
         VALUES ($1, $2, $3, $4, $5, $6, $7, now())",
    )
    .bind(&provider.issuer)
    .bind(&verified.subject)
    .bind(user_id)
    .bind(&provider.id)
    .bind(verified.email.as_deref())
    .bind(verified.email_verified)
    .bind(match linked_by {
        LinkedBy::AccountSettings => "account_settings",
        LinkedBy::VerifiedEmail => "verified_email",
        LinkedBy::SignUp => "sign_up",
    })
    .execute(&mut **transaction)
    .await?;
    sqlx::query("DELETE FROM sign_in_link_offers WHERE issuer = $1 AND user_id = $2")
        .bind(&provider.issuer)
        .bind(user_id)
        .execute(&mut **transaction)
        .await?;
    join(transaction, provider, verified, user_id).await?;
    Ok(Ok((user_id, true)))
}

/// The workspaces the provider's join rules name for this identity.
async fn join(
    transaction: &mut Transaction<'_, Postgres>,
    provider: &Provider,
    verified: &Verified,
    user_id: Uuid,
) -> Result<(), AppError> {
    if provider.joins.is_empty() {
        return Ok(());
    }
    let groups = groups(provider, &verified.claims);
    let domain = verified
        .email
        .as_deref()
        .filter(|_| verified.email_verified)
        .and_then(|email| email.rsplit_once('@'))
        .map(|(_, domain)| domain.to_owned());
    let (account, name, login) = sqlx::query_as::<_, (Uuid, String, String)>(
        "SELECT actor_id, display_name, login_name FROM users WHERE id = $1",
    )
    .bind(user_id)
    .fetch_one(&mut **transaction)
    .await?;
    for rule in &provider.joins {
        let group_ok = rule
            .group
            .as_ref()
            .is_none_or(|group| groups.contains(group));
        let domain_ok = rule
            .email_domain
            .as_ref()
            .is_none_or(|wanted| domain.as_ref() == Some(wanted));
        if !(group_ok && domain_ok) {
            continue;
        }
        let Some(workspace) = sqlx::query_scalar::<_, Uuid>(
            "SELECT id FROM organizations WHERE slug = $1 AND lifecycle = 'active'",
        )
        .bind(&rule.workspace)
        .fetch_optional(&mut **transaction)
        .await?
        else {
            tracing::warn!(
                provider = %provider.id,
                workspace = %rule.workspace,
                "a sign-in join rule names no active workspace"
            );
            continue;
        };
        crate::invitations::engine::admit(
            transaction,
            crate::invitations::engine::Admission {
                workspace_id: workspace,
                account_id: account,
                role: &rule.role,
                role_id: None,
                display_name: &name,
                handle: &login,
            },
        )
        .await?;
        sqlx::query(
            "UPDATE users SET default_organization_id = COALESCE(default_organization_id, $2) \
             WHERE id = $1",
        )
        .bind(user_id)
        .bind(workspace)
        .execute(&mut **transaction)
        .await?;
    }
    Ok(())
}

/// A new person whose login name comes from the claims or the email, made
/// unique.
async fn new_person(
    transaction: &mut Transaction<'_, Postgres>,
    provider: &Provider,
    verified: &Verified,
    email: &str,
) -> Result<Uuid, AppError> {
    let wanted = text(claim(&verified.claims, &provider.claims.username))
        .and_then(|name| normalize_login_name(&name).ok())
        .or_else(|| {
            let local = email.split('@').next().unwrap_or_default();
            let cleaned = local
                .chars()
                .filter(|character| {
                    character.is_ascii_alphanumeric() || matches!(character, '.' | '_' | '-')
                })
                .collect::<String>();
            normalize_login_name(cleaned.trim_matches(|c: char| !c.is_ascii_alphanumeric())).ok()
        })
        .unwrap_or_else(|| "person".to_owned());
    let mut login = wanted.clone();
    for suffix in 2..1000 {
        let taken = sqlx::query_scalar::<_, bool>(
            "SELECT EXISTS (SELECT 1 FROM users WHERE login_name = $1)",
        )
        .bind(&login)
        .fetch_one(&mut **transaction)
        .await?;
        if !taken {
            break;
        }
        login = format!("{}{suffix}", wanted.chars().take(58).collect::<String>());
    }
    new_person_named(transaction, provider, verified, email, &login).await
}

/// A new person with this login name, named from the claims, holding the
/// verified email.
async fn new_person_named(
    transaction: &mut Transaction<'_, Postgres>,
    provider: &Provider,
    verified: &Verified,
    email: &str,
    login: &str,
) -> Result<Uuid, AppError> {
    let name = text(claim(&verified.claims, &provider.claims.name))
        .filter(|name| name.chars().count() <= 120 && !name.chars().any(char::is_control))
        .unwrap_or_else(|| login.to_owned());
    // One way to create a person (K1.29).
    let person = crate::accounts::create_person(
        transaction,
        crate::accounts::NewPerson {
            login_name: login,
            display_name: &name,
            default_workspace: None,
            created_by: None,
            claimed: true,
        },
    )
    .await?;
    // The provider verified the address; it is theirs here too.
    sqlx::query(
        "INSERT INTO user_email_addresses (user_id, address, verified_at) VALUES ($1, $2, now()) \
         ON CONFLICT DO NOTHING",
    )
    .bind(person.user_id)
    .bind(email)
    .execute(&mut **transaction)
    .await?;
    Ok(person.user_id)
}

/// Signs the account in: a session that remembers the provider and its own
/// session reference, with the sign-in method and an audit row. `None` when
/// the account can't sign in (disabled, or not a person's).
pub(crate) async fn establish(
    state: &AppState,
    headers: &HeaderMap,
    transaction: &mut Transaction<'_, Postgres>,
    provider: &Provider,
    verified: &Verified,
    user_id: Uuid,
) -> Result<Option<EstablishedSession>, AppError> {
    let row = sqlx::query_as::<_, (Uuid, String, String, i64)>(
        "SELECT person.actor_id, person.login_name, person.display_name, \
             person.authentication_epoch \
         FROM users person JOIN actors account ON account.id = person.actor_id \
         WHERE person.id = $1 AND person.status = 'active' AND account.status = 'active' \
           AND account.kind = 'human' -- // kind-check: mechanical (a browser session signs in a person)
         FOR SHARE OF person, account",
    )
    .bind(user_id)
    .fetch_optional(&mut **transaction)
    .await?;
    let Some((actor_id, login_name, display_name, authentication_epoch)) = row else {
        return Ok(None);
    };
    let established = establish_session_in_transaction(
        &state.config,
        headers,
        transaction,
        SessionIdentity {
            user_id,
            actor_id,
            actor_kind: "human".into(), // kind-check: mechanical (a person signing in with a browser)
            login_name,
            display_name,
            authentication_epoch,
        },
    )
    .await?;
    crate::account_security::record_sign_in_method(
        transaction,
        established.principal.session_id,
        provider.kind.key(),
    )
    .await?;
    sqlx::query(
        "UPDATE sessions SET identity_issuer = $2, provider_session_id = $3, \
             provider_checked_at = now() \
         WHERE id = $1",
    )
    .bind(established.principal.session_id)
    .bind(&provider.issuer)
    .bind(
        verified
            .provider_session_id
            .as_deref()
            .filter(|sid| !sid.is_empty() && sid.len() <= 255),
    )
    .execute(&mut **transaction)
    .await?;
    audit(
        transaction,
        actor_id,
        established.principal.session_id,
        "authentication.provider",
        user_id,
        &provider.id,
    )
    .await?;
    Ok(Some(established))
}

/// The audit row for something done to an account's sign-in: a sign-in
/// through a provider, a link or an unlink. Names the provider by its id,
/// never a token or an email.
pub(super) async fn audit(
    connection: &mut PgConnection,
    actor_id: Uuid,
    session_id: Uuid,
    action: &'static str,
    user_id: Uuid,
    provider_id: &str,
) -> Result<(), AppError> {
    sqlx::query(
        "INSERT INTO audit_events \
             (id, actor_id, session_id, authentication_class, action, target_kind, target_id, \
              outcome, metadata) \
         VALUES ($1, $2, $3, 'provider_session', $4, 'user', $5, \
                 'succeeded', jsonb_build_object('provider', $6::text))",
    )
    .bind(Uuid::now_v7())
    .bind(actor_id)
    .bind(session_id)
    .bind(action)
    .bind(user_id)
    .bind(provider_id)
    .execute(&mut *connection)
    .await?;
    Ok(())
}

/// Ends every live session `user_id` began through `issuer`, and tells the
/// live connections. Returns the sessions ended. With a provider session
/// too, only that one, and, for a named account, any of its sessions from
/// before sessions kept the provider's reference: those can't be told
/// apart, so a logout naming the account ends them all.
pub(crate) async fn end_sessions(
    connection: &mut PgConnection,
    issuer: &str,
    user_id: Option<Uuid>,
    provider_session_id: Option<&str>,
) -> Result<Vec<Uuid>, AppError> {
    Ok(sqlx::query_scalar::<_, Uuid>(
        "UPDATE sessions SET revoked_at = now(), updated_at = now() \
         WHERE identity_issuer = $1 AND revoked_at IS NULL \
           AND ($2::uuid IS NULL OR user_id = $2) \
           AND ($3::text IS NULL OR provider_session_id = $3 \
                OR ($2::uuid IS NOT NULL AND provider_session_id IS NULL)) \
         RETURNING id",
    )
    .bind(issuer)
    .bind(user_id)
    .bind(provider_session_id)
    .fetch_all(&mut *connection)
    .await?)
}

/// After the sign-in committed: a picture from the provider for an account
/// that has none, fetched over the network outside any transaction. Best
/// effort; nothing waits on it.
pub(crate) async fn take_picture(
    state: &AppState,
    provider: &Provider,
    claims: &Value,
    user_id: Uuid,
) {
    let Some(address) = text(claim(claims, &provider.claims.picture)) else {
        return;
    };
    let Ok(url) = url::Url::parse(&address) else {
        return;
    };
    if url.scheme() != "https" || address.len() > 2048 {
        return;
    }
    let result: Result<(), AppError> = async {
        let account = crate::db::scoped_one(&state.pool, async |connection| {
            sqlx::query_scalar::<_, Uuid>(
                "SELECT person.actor_id FROM users person \
                 WHERE person.id = $1 AND NOT EXISTS ( \
                     SELECT 1 FROM account_profiles profile \
                     WHERE profile.account_id = person.actor_id AND profile.avatar IS NOT NULL)",
            )
            .bind(user_id)
            .fetch_optional(connection)
            .await
        })
        .await?;
        let Some(account) = account else {
            return Ok(());
        };
        // Never a private address: whoever can edit their picture at the
        // provider names it, so the server's allowance for its own
        // integrations doesn't reach this (AWD-336 review).
        let client = crate::outbound::client_for(
            &url,
            false,
            crate::outbound::Timeouts {
                connect: std::time::Duration::from_secs(5),
                total: Some(std::time::Duration::from_secs(10)),
            },
            None,
        )
        .await
        .map_err(|_| AppError::Internal("picture unreachable"))?;
        let mut response = client
            .get(url.clone())
            .send()
            .await
            .map_err(|_| AppError::Internal("picture unreachable"))?;
        if !response.status().is_success() {
            return Ok(());
        }
        let mut bytes = Vec::new();
        while let Some(chunk) = response
            .chunk()
            .await
            .map_err(|_| AppError::Internal("picture unreachable"))?
        {
            bytes.extend_from_slice(&chunk);
            if bytes.len() > crate::profiles::MAX_AVATAR_BYTES {
                return Ok(());
            }
        }
        let Some(kind) = crate::profiles::avatar_type(&bytes) else {
            return Ok(());
        };
        crate::db::scoped_one(&state.pool, async |connection| {
            sqlx::query(
                "INSERT INTO account_profiles (account_id, avatar, avatar_type, avatar_version) \
                 VALUES ($1, $2, $3, 1) \
                 ON CONFLICT (account_id) DO UPDATE SET avatar = EXCLUDED.avatar, \
                     avatar_type = EXCLUDED.avatar_type, \
                     avatar_version = account_profiles.avatar_version + 1 \
                 WHERE account_profiles.avatar IS NULL",
            )
            .bind(account)
            .bind(&bytes)
            .bind(kind)
            .execute(connection)
            .await
        })
        .await?;
        Ok(())
    }
    .await;
    if result.is_err() {
        tracing::info!(provider = %provider.id, "a sign-in's picture wasn't taken");
    }
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::*;

    #[test]
    fn claims_are_found_by_name_or_path() {
        let claims = json!({
            "https://example.com/roles": ["a"],
            "resource_access": { "workspace": { "roles": ["user", "admin"] } },
            "email_verified": "true",
            "flag": true,
        });
        assert_eq!(
            claim(&claims, "https://example.com/roles"),
            Some(&json!(["a"]))
        );
        let rule = |claim: &str, value: &str| ClaimRule {
            claim: claim.into(),
            value: value.into(),
        };
        assert!(claim_holds(
            &claims,
            &rule("resource_access.workspace.roles", "user")
        ));
        assert!(!claim_holds(
            &claims,
            &rule("resource_access.workspace.roles", "owner")
        ));
        assert!(!claim_holds(
            &claims,
            &rule("resource_access.other.roles", "user")
        ));
        assert!(claim_holds(&claims, &rule("flag", "true")));
        assert!(!claim_holds(&claims, &rule("resource_access", "user")));
    }
}
