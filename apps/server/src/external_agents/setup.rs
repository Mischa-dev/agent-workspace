//! How an agent is set up to answer (AWD-351): on a computer someone linked
//! (`hosts::linked`), which signs it in by itself, or in an app it already
//! runs in, by a one-time link pasted there (`agent_setup_links`).
//!
//! `agent_create` takes a setup with the new agent, so one press makes it
//! and starts it. `agent_place_set` changes it later. Setting an agent up again
//! replaces how it was: its earlier sign-ins stop, and it leaves the
//! computer it was on, so one agent never answers from two places.

use rmcp::schemars::{self, JsonSchema};
use serde::{Deserialize, Serialize};
use serde_json::json;
use sqlx::{PgConnection, Postgres, Transaction};
use uuid::Uuid;

use crate::{
    AppState,
    error::AppError,
    hosts,
    ops::{Idempotency, OpCall, OpError, OpKind, Operation, Perm, Target, Targeted, refs::IdRef},
};

/// Where an agent runs: give one of the two.
#[derive(Clone, Debug, Deserialize, Serialize, JsonSchema)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct AgentSetup {
    /// On a linked computer, which signs it in by itself.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub computer: Option<OnComputer>,
    /// In an app it already runs in, by its id (agent_recipe_list): the
    /// answer has a one-time link to paste there.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub app: Option<String>,
}

#[derive(Clone, Debug, Deserialize, Serialize, JsonSchema)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct OnComputer {
    /// The computer (its id, from host_list).
    pub host_id: IdRef,
    /// Its own name for what the agent runs in, from its describedAgents.
    pub host_agent_ref: String,
}

/// A link that sets the agent up in its app, once.
#[derive(Clone, Debug, Serialize, JsonSchema)]
#[serde(rename_all = "camelCase")]
pub struct SetupLink {
    /// Paste it to the agent: it reads its steps and its sign-in there. It
    /// works once, for 30 minutes.
    pub url: String,
    pub app: String,
    pub expires_at: String,
}

/// Set the agent up, once the caller is known to be allowed to see it.
/// Returns the link, for an app.
pub(crate) async fn apply(
    transaction: &mut Transaction<'_, Postgres>,
    state: &AppState,
    caller: Uuid,
    workspace_id: Uuid,
    account_id: Uuid,
    setup: &AgentSetup,
) -> Result<Option<SetupLink>, OpError> {
    let place = match (&setup.computer, &setup.app) {
        (Some(computer), None) => Ok(computer),
        (None, Some(app)) => Err(app),
        _ => {
            return Err(OpError::invalid(
                "setup",
                "Say where it runs: a computer or an app, one of the two.",
            ));
        }
    };
    let Some(managed) = hosts::linked::may_run(transaction, caller, account_id).await? else {
        return Err(OpError::invalid(
            "agent",
            "You can't set this agent up: it takes managing it and holding what it may do.",
        ));
    };
    let staying = place.ok().map(|computer| computer.host_id.id());
    hosts::linked::take_off(transaction, account_id, staying, workspace_id).await?;
    super::revoke_credentials(transaction, managed.connection_id).await?;
    let app = match place {
        Ok(computer) => {
            let host_id = computer.host_id.id();
            // A computer that belongs to another workspace is as good as none.
            let host = hosts::get(transaction, host_id)
                .await?
                .filter(|host| match host.owner() {
                    hosts::Owner::Account(_) => true,
                    hosts::Owner::Workspace(owner) => owner == workspace_id,
                })
                .ok_or_else(|| OpError::not_found("That computer"))?;
            hosts::bind(
                transaction,
                caller,
                host_id,
                account_id,
                &computer.host_agent_ref,
            )
            .await?;
            hosts::linked::tell(transaction, &host, workspace_id).await?;
            return Ok(None);
        }
        Err(app) => app,
    };
    if crate::agent_plugin::recipe(app).is_none() {
        return Err(OpError::invalid(
            "app",
            "There are no steps for that app. agent_recipe_list has the ones there are.",
        ));
    }
    let credential = super::sign_in_on(transaction, managed, app).await?;
    let link = crate::agent_setup_links::store(
        transaction,
        &state.config,
        &crate::events::public_origin(state),
        workspace_id,
        managed.project_id,
        managed.connection_id,
        caller,
        app,
        &credential.token,
    )
    .await?;
    Ok(Some(SetupLink {
        url: link.url,
        app: link.app,
        expires_at: link.expires_at,
    }))
}

/// Where an agent runs now, and whether it said hello from there. For its
/// owner, its managers and itself.
#[derive(Clone, Debug, Serialize, JsonSchema)]
#[serde(rename_all = "camelCase")]
pub struct AgentRunsOn {
    /// computer (one someone linked, which signs it in), host (another host
    /// starts it for each request), app (it signs in from an app by itself)
    /// or nothing (it was never set up, or that was undone).
    pub kind: String,
    /// The computer's or host's name, or the app's.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub name: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    #[schemars(with = "Option<String>")]
    pub host_id: Option<Uuid>,
    /// The computer's own name for what it runs in.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub host_agent_ref: Option<String>,
    /// The program it runs in there, as the computer names it.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub program: Option<String>,
    /// What is wrong there, in the computer's words.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub problem: Option<String>,
    /// Whether the computer or host is in touch now.
    pub in_touch: bool,
    /// Whether its settings there can be read and changed from here
    /// (agent_action_run with controls_get and controls_set).
    pub has_controls: bool,
    /// The sign-in's own settings: its access, wakeups and token
    /// (external agents of that space). None for an agent without one.
    #[serde(skip_serializing_if = "Option::is_none")]
    #[schemars(with = "Option<String>")]
    pub connection_id: Option<Uuid>,
    #[serde(skip_serializing_if = "Option::is_none")]
    #[schemars(with = "Option<String>")]
    pub connection_space_id: Option<Uuid>,
    /// When it was last asked to say hello.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub hello_asked_at: Option<String>,
    /// When it answered: it hears, reads and writes. None: not yet.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub hello_answered_at: Option<String>,
    /// For an app that only runs when it's called: the start call that does
    /// it. Left out for one that keeps itself running.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub start_call: Option<AppStartCall>,
}

/// The start call of an app that only runs when it's called.
#[derive(Clone, Debug, Serialize, JsonSchema)]
#[serde(rename_all = "camelCase")]
pub struct AppStartCall {
    /// Where the app shows the address and the key to call it with.
    pub help: String,
    /// Whether one is set and on. Without one the agent hears nothing while
    /// it isn't running.
    pub set: bool,
    /// Whether it answered its last hello after a call went through, and not
    /// before one: the call starts it. Known for as long as deliveries are
    /// kept.
    pub proven: bool,
    /// Why the last call didn't go through.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub problem: Option<String>,
}

/// The start call of the app the agent was set up in, or `None` when that
/// app doesn't need one. The sign-in its setup link made has the app's id
/// as its name, before it was ever used.
pub(super) async fn start_call(
    connection: &mut PgConnection,
    workspace_id: Uuid,
    account_id: Uuid,
) -> Result<Option<AppStartCall>, AppError> {
    let apps = sqlx::query_scalar::<_, String>(
        "SELECT client_name FROM account_credentials \
         WHERE actor_id = $1 AND status = 'active' ORDER BY created_at DESC, id DESC",
    )
    .bind(account_id)
    .fetch_all(&mut *connection)
    .await?;
    let Some(help) = apps
        .iter()
        .find_map(|app| crate::agent_plugin::recipe(app)?.start_call)
    else {
        return Ok(None);
    };
    let call = sqlx::query_as::<_, (bool, bool, Option<String>)>(
        r#"
        SELECT call.state = 'active' AND (call.expires_at IS NULL OR call.expires_at > now()),
               call.last_delivered_at >= hello.asked_at IS TRUE AND EXISTS (
                   -- Made between the two: an answer from before it came from
                   -- someone using the app. A call counts from when it went
                   -- out, as the app may answer here before it answers that.
                   SELECT 1 FROM deliveries made
                   WHERE made.connection_id = call.id AND made.state = 'delivered'
                     AND made.delivered_at >= hello.asked_at
                     AND made.delivered_at - make_interval(secs => COALESCE(made.elapsed_ms, 0) / 1000.0)
                         <= hello.answered_at
                     -- A new address always comes with its secret: a call
                     -- from before that went to the one it replaced.
                     AND made.delivered_at - make_interval(secs => COALESCE(made.elapsed_ms, 0) / 1000.0)
                         >= (SELECT secret.created_at FROM connection_signing_secrets secret
                             WHERE secret.connection_id = call.id AND secret.state = 'active')
               ),
               COALESCE(call.last_error, call.disabled_reason)
        FROM agent_connections call
        LEFT JOIN agent_hellos hello ON hello.account_id = call.account_id
        WHERE call.account_id = $1 AND call.state <> 'removed' AND call.push_shape = 'call'
          AND call.webhook_url IS NOT NULL
          AND (call.reaches_all OR call.home_workspace_id = $2)
        ORDER BY call.state = 'active' DESC, call.created_at DESC, call.id LIMIT 1
        "#,
    )
    .bind(account_id)
    .bind(workspace_id)
    .fetch_optional(connection)
    .await?;
    let (set, proven, problem) = call.unwrap_or((false, false, None));
    Ok(Some(AppStartCall {
        help,
        set,
        proven: set && proven,
        problem,
    }))
}

#[derive(sqlx::FromRow)]
struct PlaceRow {
    host_id: Uuid,
    name: String,
    in_touch: bool,
    host_agent_ref: String,
    hears: String,
    actions: serde_json::Value,
    described_agents: serde_json::Value,
}

/// Where the agent runs. The caller has checked who is reading.
pub(crate) async fn runs_on(
    connection: &mut PgConnection,
    workspace_id: Uuid,
    account_id: Uuid,
) -> Result<AgentRunsOn, AppError> {
    let seconds =
        |at: chrono::DateTime<chrono::Utc>| at.to_rfc3339_opts(chrono::SecondsFormat::Secs, true);
    let hello = super::hello::of(connection, account_id).await?;
    let connection_row = sqlx::query_as::<_, (Uuid, Uuid)>(
        "SELECT id, project_id FROM external_agent_connections \
         WHERE actor_id = $1 AND status <> 'removed' \
         ORDER BY status = 'active' DESC, created_at, id LIMIT 1",
    )
    .bind(account_id)
    .fetch_optional(&mut *connection)
    .await?;
    let mut runs_on = AgentRunsOn {
        kind: "nothing".to_owned(),
        name: None,
        host_id: None,
        host_agent_ref: None,
        program: None,
        problem: None,
        in_touch: false,
        has_controls: false,
        connection_id: connection_row.map(|(id, _)| id),
        connection_space_id: connection_row.map(|(_, space)| space),
        hello_asked_at: hello.and_then(|hello| hello.asked_at).map(seconds),
        hello_answered_at: hello.and_then(|hello| hello.answered_at).map(seconds),
        start_call: None,
    };
    // A linked computer first: it holds the agent's only sign-in.
    let place = sqlx::query_as::<_, PlaceRow>(
        "SELECT machine.id AS host_id, machine.name, machine.status = 'active' AS in_touch, \
                binding.host_agent_ref, binding.hears, binding.actions, \
                machine.described_agents \
         FROM host_agents binding JOIN hosts machine ON machine.id = binding.host_id \
         WHERE binding.account_id = $1 AND machine.status <> 'revoked' \
         ORDER BY binding.hears = 'requests' DESC, binding.created_at DESC LIMIT 1",
    )
    .bind(account_id)
    .fetch_optional(&mut *connection)
    .await?;
    if let Some(place) = place {
        let described = place
            .described_agents
            .as_array()
            .into_iter()
            .flatten()
            .find(|agent| agent["hostAgentRef"].as_str() == Some(&place.host_agent_ref));
        let said = |value: Option<&serde_json::Value>| {
            value
                .and_then(serde_json::Value::as_str)
                .filter(|text| !text.is_empty())
                .map(str::to_owned)
        };
        runs_on.kind = if place.hears == hosts::linked::Hears::Requests.key() {
            "computer".to_owned()
        } else {
            "host".to_owned()
        };
        runs_on.program = said(described.map(|agent| &agent["program"]["title"]));
        runs_on.problem = said(described.map(|agent| &agent["problem"]));
        runs_on.has_controls = place.actions.as_array().is_some_and(|actions| {
            hosts::linked::CONTROL_ACTIONS.iter().all(|control| {
                actions
                    .iter()
                    .any(|action| action["id"].as_str() == Some(control))
            })
        });
        runs_on.name = Some(place.name);
        runs_on.host_id = Some(place.host_id);
        runs_on.host_agent_ref = Some(place.host_agent_ref);
        runs_on.in_touch = place.in_touch;
        return Ok(runs_on);
    }
    runs_on.start_call = start_call(connection, workspace_id, account_id).await?;
    // The sign-in it used last, by the name it was made with. One made by
    // signing in through the app goes by the app's own name.
    let sign_in = sqlx::query_as::<_, (String, bool)>(
        "SELECT COALESCE(( \
                    SELECT client.client_name FROM mcp_oauth_grants signed \
                    JOIN mcp_oauth_clients client ON client.id = signed.client_id \
                    WHERE signed.backing_credential_id = credential.id LIMIT 1 \
                ), credential.client_name), \
                COALESCE(credential.last_used_at > now() - interval '10 minutes', false) \
         FROM account_credentials credential \
         WHERE credential.actor_id = $1 AND credential.status = 'active' \
           AND credential.last_used_at IS NOT NULL \
         ORDER BY credential.last_used_at DESC LIMIT 1",
    )
    .bind(account_id)
    .fetch_optional(connection)
    .await?;
    if let Some((label, in_touch)) = sign_in {
        let app =
            crate::agent_plugin::recipe(&label).map_or(label, |recipe| recipe.title.to_owned());
        runs_on.kind = "app".to_owned();
        runs_on.name = Some(app);
        runs_on.in_touch = in_touch;
    }
    Ok(runs_on)
}

/// Set up where an agent runs, or change it.
pub struct AgentPlaceSet;

#[derive(Debug, Deserialize, Serialize, JsonSchema)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct AgentPlaceSetInput {
    /// The agent: its id or a link to it.
    pub agent: IdRef,
    /// Where it runs from now on: a linked computer or an app.
    pub setup: AgentSetup,
}

impl Targeted for AgentPlaceSetInput {
    fn target(&self) -> Target {
        Target::Workspace(None)
    }
}

#[derive(Debug, Serialize, JsonSchema)]
#[serde(rename_all = "camelCase")]
pub struct AgentPlaceSetView {
    #[schemars(with = "String")]
    pub agent: Uuid,
    /// For an app: the link to paste there. Shown in this answer only.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub link: Option<SetupLink>,
}

impl Operation for AgentPlaceSet {
    const NAME: &'static str = "agent_place_set";
    const KIND: OpKind = OpKind::Change;
    const MODULE: &'static str = "agents";
    const PERMISSION: Option<Perm> = None;
    const IDEMPOTENCY: Idempotency = Idempotency::Dispatcher;
    // The link signs the agent in, so a replay leaves it out.
    const SHOWN_ONCE: &'static [&'static str] = &["link"];
    const EMITS: &'static [&'static str] = &["account.profile_changed"];
    const TITLE: &'static str = "Set up where an agent runs";
    const DESCRIPTION: &'static str = "Move an agent you manage to a linked computer, or get a \
        one-time link that sets it up in an app. Its earlier sign-ins stop at once. Say hello \
        after (agent_hello_ask): its setup is done when it answers.";

    type Input = AgentPlaceSetInput;
    type Output = AgentPlaceSetView;

    async fn run(
        call: &mut OpCall<'_>,
        input: AgentPlaceSetInput,
    ) -> Result<AgentPlaceSetView, OpError> {
        let agent = input.agent.id();
        let workspace_id = call.ctx.workspace_id;
        let caller = call.account_id();
        let state = call.state;
        let tx = call.tx().await?;
        let here = sqlx::query_scalar::<_, bool>(
            "SELECT EXISTS (SELECT 1 FROM organization_memberships \
             WHERE organization_id = $1 AND actor_id = $2 AND enabled)",
        )
        .bind(workspace_id)
        .bind(agent)
        .fetch_one(&mut **tx)
        .await
        .map_err(AppError::from)?;
        if !here {
            return Err(OpError::not_found("That agent"));
        }
        let link = apply(tx, state, caller, workspace_id, agent, &input.setup).await?;
        let space = crate::spaces::workspace::ensure(tx, workspace_id).await?;
        crate::events::notice::send(
            tx,
            space,
            crate::events::notice::Notice::AccountProfileChanged(
                crate::events::notice::AccountProfileChangedPayload {
                    account_id: agent,
                    renamed: false,
                },
            ),
        )
        .await?;
        call.audit_target(
            "account",
            agent,
            json!({
                "computer": input.setup.computer.map(|computer| computer.host_id.id()),
                "app": input.setup.app,
            }),
        );
        Ok(AgentPlaceSetView { agent, link })
    }
}
