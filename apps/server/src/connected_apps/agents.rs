//! Several accounts through one connected app (AWD-251, ruling R59).
//!
//! A person's app acts as that person. The person can also let it act as
//! agents they manage; each call then says which account it acts as
//! (`actAs`), and runs with that account's own roles, narrowed by what the
//! app was given. Three things stay apart:
//!
//! - *Signing in* is the app's grant, the person's. Nothing else is proved.
//! - *The account a call acts as* is the person, or one of the agents bound
//!   to the grant, as the call names it. An agent that is not bound can't be
//!   named, and a call under one never gets the person's access.
//! - *Who did it* is that account, recorded with the grant it came through
//!   and marked as named by the app ([`CLAIMED_CLASS`]), not proved by a
//!   sign-in of the agent's own.
//!
//! Nothing here separates the agents that share one app: whatever holds the
//! app's credential can name any of them, or the person. It tells accounts
//! apart for access and attribution; it is not isolation between them.
//!
//! Every call reads the binding afresh, and that the person may still act
//! as the agent (`external_agents::may_act_as`: they manage it, and hold
//! what it holds in its workspace and its home space, the bound on issuing
//! its token, ruling R60), so removing either stops the next call.

use sqlx::{FromRow, PgConnection};
use uuid::Uuid;

use crate::{error::AppError, mcp::McpPrincipal, policy::ActorKind};

/// What a call says to act as the app's own person.
pub const ME: &str = "me";

/// The argument a call names its account with.
pub const ARGUMENT: &str = "actAs";

/// How a call under a bound agent signed in: through a person's app, which
/// named the agent itself. Audit rows carry it, with the grant and the
/// agent's connection, so a reader can tell it from an agent's own sign-in.
pub const CLAIMED_CLASS: &str = "mcp_oauth_claimed";

/// How many agents one app may also act as.
pub const MAX_AGENTS: i64 = 20;

/// An agent an app may also act as.
#[derive(Clone, Debug, FromRow)]
pub struct Bound {
    pub connection_id: Uuid,
    pub account_id: Uuid,
    pub space_id: Uuid,
    pub workspace_id: Uuid,
    /// The agent's handle where it lives: what a call names it by.
    pub handle: String,
    pub display_name: String,
    /// What the agent's own connection may do.
    pub scopes: Vec<String>,
    /// The agent credential a call as this agent carries. Its secret was
    /// never issued; it is what the agent's conversation and credential
    /// checks look up.
    pub credential_id: Uuid,
}

/// The agents bound to `grant` that can be acted as now: the agent, its
/// connection and the binding's credential are active where it lives. Whether the grant's person still
/// manages each is [`resolve`]'s to check, call by call.
const LIVE: &str = r#"
    SELECT bound.agent_connection_id AS connection_id, bound.account_id, bound.space_id,
           bound.workspace_id, membership.handle, membership.display_name, connection.scopes,
           bound.backing_credential_id AS credential_id
    FROM connected_app_agents bound
    JOIN external_agent_connections connection
      ON connection.id = bound.agent_connection_id AND connection.status = 'active'
    JOIN account_credentials backing
      ON backing.id = bound.backing_credential_id AND backing.status = 'active'
     AND backing.revoked_at IS NULL AND backing.expires_at > now()
    JOIN actors agent ON agent.id = bound.account_id AND agent.status = 'active'
    JOIN projects space ON space.id = bound.space_id AND space.archived_at IS NULL
    JOIN project_memberships membership
      ON membership.project_id = bound.space_id AND membership.actor_id = bound.account_id
     AND membership.enabled
    JOIN organization_memberships workspace_membership
      ON workspace_membership.organization_id = bound.workspace_id
     AND workspace_membership.actor_id = bound.account_id AND workspace_membership.enabled
    WHERE bound.grant_id = $1
"#;

/// A grant that agents can be bound to: a person's own, for their whole
/// account, not revoked. The person, when it is one. An app the person
/// connected for one project stays in that project, so it acts as nobody
/// whose reach is wider.
pub async fn person_of(
    connection: &mut PgConnection,
    grant: Uuid,
) -> Result<Option<Uuid>, AppError> {
    Ok(sqlx::query_scalar::<_, Uuid>(
        "SELECT actor_id FROM mcp_oauth_grants \
         WHERE id = $1 AND revoked_at IS NULL AND external_agent_connection_id IS NULL \
           AND account_wide",
    )
    .bind(grant)
    .fetch_optional(&mut *connection)
    .await?)
}

/// The agents `grant` can act as now, in the order a list shows them.
pub async fn list(connection: &mut PgConnection, grant: Uuid) -> Result<Vec<Bound>, AppError> {
    Ok(sqlx::query_as::<_, Bound>(&format!(
        "{LIVE} ORDER BY lower(membership.handle), bound.agent_connection_id"
    ))
    .bind(grant)
    .fetch_all(&mut *connection)
    .await?)
}

/// The bound agent a call names, by handle (with or without `@`) or by
/// account id, if `person` (the grant's) still manages it.
pub async fn resolve(
    connection: &mut PgConnection,
    grant: Uuid,
    person: Uuid,
    named: &str,
) -> Result<Option<Bound>, AppError> {
    let named = named.trim().trim_start_matches('@');
    let account = Uuid::parse_str(named).ok();
    // A handle may itself read as an id, so a name that parses as one
    // still names the agent whose handle it is.
    let mut matching = list(connection, grant).await?.into_iter().filter(|bound| {
        account == Some(bound.account_id) || bound.handle.eq_ignore_ascii_case(named)
    });
    // A handle two of its agents share (one switched off while the other
    // was added, or one renamed since) names neither: the call says which
    // by account id, as `choices` lists them.
    let (Some(found), None) = (matching.next(), matching.next()) else {
        return Ok(None);
    };
    let managed = crate::external_agents::may_act_as(connection, person, found.connection_id)
        .await?
        .is_some();
    Ok(managed.then_some(found))
}

/// Whether `grant` may still act as `account`: the account is the grant's
/// own, or an agent bound to it that its person still manages.
pub async fn stands_for(
    connection: &mut PgConnection,
    grant: Uuid,
    account: Uuid,
) -> Result<bool, AppError> {
    let Some(holder) = sqlx::query_scalar::<_, Uuid>(
        "SELECT actor_id FROM mcp_oauth_grants WHERE id = $1 AND revoked_at IS NULL",
    )
    .bind(grant)
    .fetch_optional(&mut *connection)
    .await?
    else {
        return Ok(false);
    };
    if holder == account {
        return Ok(true);
    }
    Ok(resolve(connection, grant, holder, &account.to_string())
        .await?
        .is_some())
}

/// Whether a call kept for later, made through `grant` with `credential`
/// as `account`, may still run: one made as a bound agent (its credential
/// is the binding's own) runs only while the app may still act as that
/// agent, as a fresh call would be asked. Any other call isn't this
/// module's to judge.
pub async fn kept_call_stands(
    connection: &mut PgConnection,
    grant: Uuid,
    credential: Uuid,
    account: Uuid,
) -> Result<bool, AppError> {
    let claimed = sqlx::query_scalar::<_, bool>(
        "SELECT EXISTS (SELECT 1 FROM connected_app_agents \
         WHERE grant_id = $1 AND backing_credential_id = $2)",
    )
    .bind(grant)
    .bind(credential)
    .fetch_one(&mut *connection)
    .await?;
    if !claimed {
        return Ok(true);
    }
    stands_for(connection, grant, account).await
}

/// The caller of a call that acts as `bound` through `through`, the
/// person's own sign-in: the agent's account, in the space its connection
/// lives in, with what that connection may do narrowed by what the person
/// gave the app. It has the shape of an app connected as the agent: the
/// binding's own agent credential, and the grant it came through (so what
/// it writes says which app). What marks it as named by the app, with no
/// sign-in of the agent's own, is [`CLAIMED_CLASS`].
pub fn principal(through: &McpPrincipal, bound: &Bound) -> McpPrincipal {
    McpPrincipal {
        credential_id: bound.credential_id,
        mcp_credential_id: Some(bound.credential_id),
        oauth_grant_id: through.oauth_grant_id,
        actor_id: bound.account_id,
        actor_kind: ActorKind::ExternalAgent,
        project_id: bound.space_id,
        external_agent_connection_id: Some(bound.connection_id),
        client_name: through.client_name.clone(),
        // The one rule for acting as an account through a sign-in that
        // isn't its own; the kernel holds it.
        scopes: agent_workspace_kernel::decide::scopes_through(
            bound.scopes.iter().cloned(),
            &through.scopes,
        ),
        authentication_class: CLAIMED_CLASS,
        account_wide: false,
        project_explicit: false,
        workspace_id: None,
    }
}

/// Whether agents can be bound to what `principal` signed in with: a
/// person's own app, connected for their whole account and signed in with
/// its grant. One connected for a single project is held to that project,
/// which an agent's own reach would step outside.
pub fn can_bind(principal: &McpPrincipal) -> bool {
    principal.oauth_grant_id.is_some()
        && principal.external_agent_connection_id.is_none()
        && principal.account_wide
        && principal.authentication_class == "mcp_oauth"
}

/// The accounts a request's sign-in can act as besides its own, by the name
/// a call uses for each. Left on the request by the MCP edge, for the tool
/// list and the events list to show.
#[derive(Clone, Debug, Default, Eq, PartialEq)]
pub struct Choices(pub Vec<String>);

impl Choices {
    /// What `actAs` may be: the person, then each agent.
    pub fn names(&self) -> Vec<String> {
        std::iter::once(ME.to_owned())
            .chain(self.0.iter().cloned())
            .collect()
    }

    fn quoted(&self) -> String {
        self.names()
            .iter()
            .map(|name| format!("\"{name}\""))
            .collect::<Vec<_>>()
            .join(", ")
    }

    /// The schema of the argument, where there is a choice to make.
    pub fn schema(&self) -> Option<serde_json::Value> {
        (!self.0.is_empty()).then(|| {
            serde_json::json!({
                "type": "string",
                "enum": self.names(),
                "description": "Who this call acts as: \"me\" for the person who connected \
                    this app, or one of its agents by handle. Say who you are on every call \
                    and keep to it; what you write is shown as that account's.",
            })
        })
    }
}

/// Why a call's `actAs` was refused, in words for whoever sent it.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct Refused(pub String);

/// Whom a call acts as.
#[derive(Debug)]
pub enum Chosen {
    /// The account that signed in.
    Own,
    Agent(Box<Bound>),
}

/// Decides whom a call through `principal` acts as, from what it named.
/// Where the app has agents, every call says; where it has none, a call may
/// say "me" or nothing.
pub async fn choose(
    connection: &mut PgConnection,
    principal: &McpPrincipal,
    choices: &Choices,
    named: Option<&str>,
) -> Result<Result<Chosen, Refused>, AppError> {
    let named = named.map(str::trim);
    if choices.0.is_empty() {
        return Ok(match named {
            None => Ok(Chosen::Own),
            Some(named) if named.eq_ignore_ascii_case(ME) => Ok(Chosen::Own),
            Some(_) => Err(Refused(
                "This connection acts as one account only, so leave actAs out. The person \
                 who connected it can let it act as an agent they manage, in Account \
                 settings under Connected apps."
                    .to_owned(),
            )),
        });
    }
    let Some(named) = named else {
        return Ok(Err(Refused(format!(
            "This connection can act as more than one account, so say which on every call: \
             actAs is one of {}. If your tool list shows no actAs argument, load the tools \
             again.",
            choices.quoted()
        ))));
    };
    if named.eq_ignore_ascii_case(ME) {
        return Ok(Ok(Chosen::Own));
    }
    let Some(grant) = principal.oauth_grant_id else {
        return Ok(Ok(Chosen::Own));
    };
    Ok(
        match resolve(connection, grant, principal.actor_id, named).await? {
            Some(bound) => Ok(Chosen::Agent(Box::new(bound))),
            // One that isn't bound and one that doesn't exist read the same.
            None => Err(Refused(format!(
                "This connection can't act as that account. actAs is one of {}.",
                choices.quoted()
            ))),
        },
    )
}

/// The names a sign-in can act as besides its own: the handles of the
/// agents bound to it that its person still manages (the account id of
/// one whose handle another shares).
pub async fn choices(
    connection: &mut PgConnection,
    principal: &McpPrincipal,
) -> Result<Choices, AppError> {
    let Some(grant) = principal.oauth_grant_id.filter(|_| can_bind(principal)) else {
        return Ok(Choices::default());
    };
    let bound = list(connection, grant).await?;
    let mut names = Vec::new();
    for agent in &bound {
        if crate::external_agents::may_act_as(connection, principal.actor_id, agent.connection_id)
            .await?
            .is_some()
        {
            names.push(name_among(agent, &bound));
        }
    }
    Ok(Choices(names))
}

/// What a call names `agent` by, among the agents bound beside it: its
/// handle, or its account id when another of them has the same handle.
pub fn name_among(agent: &Bound, all: &[Bound]) -> String {
    let shared = all
        .iter()
        .filter(|other| other.handle.eq_ignore_ascii_case(&agent.handle))
        .count()
        > 1;
    if shared {
        agent.account_id.to_string()
    } else {
        agent.handle.clone()
    }
}

/// Binds the agent behind `agent_connection` to `grant`, for `person`, who
/// must hold the grant and manage the agent. Answers the workspace the
/// agent lives in.
pub async fn add(
    connection: &mut PgConnection,
    grant: Uuid,
    person: Uuid,
    agent_connection: Uuid,
) -> Result<Result<Uuid, &'static str>, AppError> {
    if person_of(connection, grant).await? != Some(person) {
        return Ok(Err("not_found"));
    }
    // One person's changes to one app, one at a time.
    sqlx::query("SELECT pg_advisory_xact_lock(hashtextextended($1, 0))")
        .bind(format!("connected-app.agents:{grant}"))
        .execute(&mut *connection)
        .await?;
    let Some(managed) =
        crate::external_agents::may_act_as(connection, person, agent_connection).await?
    else {
        return Ok(Err("not_found"));
    };
    let existing = list(connection, grant).await?;
    if existing
        .iter()
        .any(|bound| bound.connection_id == agent_connection)
    {
        return Ok(Ok(managed.organization_id));
    }
    let handle = sqlx::query_scalar::<_, String>(
        "SELECT handle FROM project_memberships WHERE project_id = $1 AND actor_id = $2",
    )
    .bind(managed.project_id)
    .bind(managed.agent_actor_id)
    .fetch_one(&mut *connection)
    .await?;
    if handle.eq_ignore_ascii_case(ME)
        || existing
            .iter()
            .any(|bound| bound.handle.eq_ignore_ascii_case(&handle))
    {
        return Ok(Err("handle_taken"));
    }
    // A row left by an agent that has since gone quiet (off, its token
    // rotated, or left its space) gives way to the agent's connection as it
    // is now.
    let stale = sqlx::query_scalar::<_, Uuid>(
        "DELETE FROM connected_app_agents \
         WHERE grant_id = $1 AND (agent_connection_id = $2 OR account_id = $3) \
         RETURNING backing_credential_id",
    )
    .bind(grant)
    .bind(agent_connection)
    .bind(managed.agent_actor_id)
    .fetch_all(&mut *connection)
    .await?;
    retire(connection, &stale).await?;
    // What counts toward the most one app may act as: the agents it can
    // act as now, and any that could come back as they are (an agent
    // switched off for a while). One whose token was rotated never does,
    // so it holds no place.
    let held = sqlx::query_scalar::<_, i64>(
        "SELECT count(*) FROM connected_app_agents bound \
         JOIN account_credentials backing \
           ON backing.id = bound.backing_credential_id AND backing.status = 'active' \
          AND backing.revoked_at IS NULL AND backing.expires_at > now() \
         WHERE bound.grant_id = $1",
    )
    .bind(grant)
    .fetch_one(&mut *connection)
    .await?;
    if held >= MAX_AGENTS {
        return Ok(Err("too_many"));
    }
    let scopes = sqlx::query_scalar::<_, Vec<String>>(
        "SELECT scopes FROM external_agent_connections \
         WHERE id = $1 AND status = 'active' FOR SHARE",
    )
    .bind(agent_connection)
    .fetch_optional(&mut *connection)
    .await?;
    let Some(scopes) = scopes else {
        return Ok(Err("not_found"));
    };
    let credential = crate::mcp::agent_backing_credential(
        connection,
        managed.project_id,
        managed.agent_actor_id,
        agent_connection,
        &scopes,
    )
    .await?;
    sqlx::query(
        "INSERT INTO connected_app_agents ( \
             id, workspace_id, space_id, grant_id, agent_connection_id, account_id, \
             backing_credential_id, bound_by_account_id) \
         VALUES ($1, $2, $3, $4, $5, $6, $7, $8)",
    )
    .bind(Uuid::now_v7())
    .bind(managed.organization_id)
    .bind(managed.project_id)
    .bind(grant)
    .bind(agent_connection)
    .bind(managed.agent_actor_id)
    .bind(credential)
    .bind(person)
    .execute(&mut *connection)
    .await?;
    Ok(Ok(managed.organization_id))
}

/// Unbinds an agent from `grant`. The workspace the agent lives in, when a
/// row went.
pub async fn remove(
    connection: &mut PgConnection,
    grant: Uuid,
    agent_connection: Uuid,
) -> Result<Option<Uuid>, AppError> {
    let gone = sqlx::query_as::<_, (Uuid, Uuid)>(
        "DELETE FROM connected_app_agents WHERE grant_id = $1 AND agent_connection_id = $2 \
         RETURNING backing_credential_id, workspace_id",
    )
    .bind(grant)
    .bind(agent_connection)
    .fetch_optional(&mut *connection)
    .await?;
    let Some((credential, workspace)) = gone else {
        return Ok(None);
    };
    retire(connection, &[credential]).await?;
    Ok(Some(workspace))
}

/// Tells the person's other tabs and sessions, and whatever follows their
/// events, that who `grant` may act as changed.
pub async fn changed(
    transaction: &mut sqlx::Transaction<'_, sqlx::Postgres>,
    grant: Uuid,
    person: Uuid,
    workspace: Uuid,
) -> Result<(), AppError> {
    crate::events::emit(
        transaction,
        crate::events::NewEvent {
            id: Uuid::now_v7(),
            ty: &crate::events::catalog::CONNECTED_APP_AGENTS_CHANGED,
            workspace_id: Some(workspace),
            space_id: None,
            thing: None,
            access_thing: None,
            version: None,
            changes: &[],
            audience: crate::events::Audience::Account(person),
            payload: serde_json::json!({ "appId": grant }),
            actor: Some(person),
            cause: None,
        },
    )
    .await?;
    Ok(())
}

/// Unbinds every agent from `grant`, as the app is disconnected.
pub async fn release(connection: &mut PgConnection, grant: Uuid) -> Result<(), AppError> {
    let gone = sqlx::query_scalar::<_, Uuid>(
        "DELETE FROM connected_app_agents WHERE grant_id = $1 RETURNING backing_credential_id",
    )
    .bind(grant)
    .fetch_all(&mut *connection)
    .await?;
    retire(connection, &gone).await
}

/// Revokes the credentials of bindings that are gone.
pub(super) async fn retire(
    connection: &mut PgConnection,
    credentials: &[Uuid],
) -> Result<(), AppError> {
    if credentials.is_empty() {
        return Ok(());
    }
    sqlx::query(
        "UPDATE account_credentials \
         SET status = 'revoked', revoked_at = now(), version = version + 1, updated_at = now() \
         WHERE id = ANY($1) AND status = 'active'",
    )
    .bind(credentials)
    .execute(&mut *connection)
    .await?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_argument_is_shown_only_where_there_is_a_choice() {
        assert_eq!(Choices::default().schema(), None);
        let schema = Choices(vec!["rook".into()]).schema().expect("a choice");
        assert_eq!(schema["enum"], serde_json::json!(["me", "rook"]));
    }

    #[test]
    fn agents_sharing_a_handle_are_named_by_account() {
        let agent = |account: u128, handle: &str| Bound {
            connection_id: Uuid::from_u128(account + 100),
            account_id: Uuid::from_u128(account),
            space_id: Uuid::from_u128(6),
            workspace_id: Uuid::from_u128(7),
            handle: handle.into(),
            display_name: handle.into(),
            scopes: Vec::new(),
            credential_id: Uuid::from_u128(account + 200),
        };
        let all = [agent(1, "rook"), agent(2, "Rook"), agent(3, "pike")];
        let names = all
            .iter()
            .map(|one| name_among(one, &all))
            .collect::<Vec<_>>();
        assert_eq!(
            names,
            [
                Uuid::from_u128(1).to_string(),
                Uuid::from_u128(2).to_string(),
                "pike".to_owned()
            ]
        );
    }

    #[test]
    fn a_call_as_an_agent_keeps_the_app_and_drops_the_persons_reach() {
        let person = McpPrincipal {
            credential_id: Uuid::from_u128(1),
            mcp_credential_id: None,
            oauth_grant_id: Some(Uuid::from_u128(1)),
            actor_id: Uuid::from_u128(2),
            actor_kind: ActorKind::Human,
            project_id: Uuid::from_u128(3),
            external_agent_connection_id: None,
            client_name: "Desk".into(),
            scopes: vec!["read".into()],
            authentication_class: "mcp_oauth",
            account_wide: true,
            project_explicit: false,
            workspace_id: None,
        };
        let bound = Bound {
            connection_id: Uuid::from_u128(4),
            account_id: Uuid::from_u128(5),
            space_id: Uuid::from_u128(6),
            workspace_id: Uuid::from_u128(7),
            handle: "rook".into(),
            display_name: "Rook".into(),
            scopes: vec!["read".into(), "write".into(), "events".into()],
            credential_id: Uuid::from_u128(8),
        };
        assert!(can_bind(&person));
        assert!(
            !can_bind(&McpPrincipal {
                account_wide: false,
                ..person.clone()
            }),
            "an app for one project acts as nobody else"
        );
        let acting = principal(&person, &bound);
        assert_eq!(acting.actor_id, bound.account_id);
        assert_eq!(acting.oauth_grant_id, person.oauth_grant_id);
        assert_eq!(acting.credential_id, bound.credential_id);
        assert_eq!(acting.mcp_credential_id, Some(bound.credential_id));
        assert_eq!(acting.authentication_class, CLAIMED_CLASS);
        assert!(!acting.account_wide);
        // The app was given read only, so the agent's own write is dropped.
        assert_eq!(acting.scopes, vec!["read".to_owned(), "events".to_owned()]);
        // And nothing can be bound through the agent in turn.
        assert!(!can_bind(&acting));
    }
}
