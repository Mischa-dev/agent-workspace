//! Delivery operations (A2.2, A2.3): reading events, and managing the
//! connections an account is told through.

pub mod assignment_wakes;
pub mod project_setup;
pub mod wake_rules;

use std::time::Duration;

use rmcp::schemars::{self, JsonSchema};
use serde::{Deserialize, Serialize};
use serde_json::json;
use uuid::Uuid;

use super::{
    catalogue,
    connections::{self, Connection, Subscription},
};
use crate::{
    access,
    error::AppError,
    ops::{
        Idempotency, OpCall, OpError, OpKind, Operation, Perm, Registry, Target, Targeted,
        refs::IdRef,
    },
};

pub fn register_ops(registry: &mut Registry) {
    registry
        .add::<EventList>()
        .add::<EventKindList>()
        .add::<ConnectionList>()
        .add::<ConnectionCreate>()
        .add::<ConnectionUpdate>()
        .add::<ConnectionSecretRotate>()
        .add::<ConnectionRemove>()
        .add::<ConnectionDeliveryList>()
        .add::<ConnectionRedeliver>()
        .add::<ConnectionTest>()
        .add::<assignment_wakes::StartCallAssignmentsSet>()
        .add::<wake_rules::AgentWakeGet>()
        .add::<wake_rules::AgentWakeSet>()
        .add::<wake_rules::AgentWakeClaim>()
        .add::<project_setup::AgentSetupSet>()
        .add::<project_setup::AgentSetupReport>()
        .add::<project_setup::AgentSetupGet>()
        .add::<super::consent::AppConsentSet>();
}

// --- event_list --------------------------------------------------------------

/// Read what happened, for you.
pub struct EventList;

#[derive(Debug, Deserialize, Serialize, JsonSchema)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct EventListInput {
    /// Where the last read stopped (its nextCursor). Left out: where this
    /// connection last read.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub cursor: Option<String>,
    /// How many events at most (default and limit 100).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub limit: Option<u16>,
    /// Seconds to wait for the first event when none is waiting (at most 30).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub wait_seconds: Option<u8>,
    /// Read through this connection of yours instead of your default.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub connection_id: Option<IdRef>,
}

impl Targeted for EventListInput {
    fn target(&self) -> Target {
        Target::Account
    }
}

impl Operation for EventList {
    const NAME: &'static str = "event_list";
    const KIND: OpKind = OpKind::Query;
    const MODULE: &'static str = "agents";
    const PERMISSION: Option<Perm> = None;
    const IDEMPOTENCY: Idempotency = Idempotency::None;
    const TITLE: &'static str = "List events";
    const DESCRIPTION: &'static str = "What happened that concerns you, oldest first, across \
        every workspace you are in: reply requests, mentions, tasks assigned to you, requests you \
        may answer or raised, follow-ups due, and what you follow. Each event says why you hear \
        it (reason) and carries ids only: open what it names to read it. Pass nextCursor back as \
        cursor to read on; waitSeconds waits for the next event. event_kind_list lists the kinds.";

    type Input = EventListInput;
    type Output = super::Page;

    async fn run(call: &mut OpCall<'_>, input: EventListInput) -> Result<super::Page, OpError> {
        let page = super::poll(
            call.state,
            &call.ctx.caller,
            input.connection_id.map(IdRef::id),
            input.cursor.as_deref(),
            i64::from(input.limit.unwrap_or(100)),
            Duration::from_secs(u64::from(input.wait_seconds.unwrap_or(0))),
        )
        .await
        .map_err(|error| match error {
            AppError::Validation("cursor") => OpError::invalid(
                "cursor",
                "That cursor isn't this connection's. Pass the nextCursor of your last read, or none.",
            ),
            other => other.into(),
        })?;
        Ok(page)
    }
}

// --- event_kind_list ---------------------------------------------------------

/// The kinds of events you can hear.
pub struct EventKindList;

#[derive(Debug, Default, Deserialize, Serialize, JsonSchema)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct EventKindListInput {}

impl Targeted for EventKindListInput {
    fn target(&self) -> Target {
        Target::Account
    }
}

#[derive(Debug, Serialize, JsonSchema)]
#[serde(rename_all = "camelCase")]
pub struct EventKindListView {
    pub events: Vec<catalogue::Entry>,
}

impl Operation for EventKindList {
    const NAME: &'static str = "event_kind_list";
    const KIND: OpKind = OpKind::Query;
    const MODULE: &'static str = "agents";
    const PERMISSION: Option<Perm> = None;
    const IDEMPOTENCY: Idempotency = Idempotency::None;
    const TITLE: &'static str = "Event kinds";
    const DESCRIPTION: &'static str = "Every kind of event event_list and connections can \
        deliver: its family, whether it is addressed to one account (always heard), and what it \
        means. Subscriptions name kinds, families (task.*) or *.";

    type Input = EventKindListInput;
    type Output = EventKindListView;

    async fn run(
        _call: &mut OpCall<'_>,
        _input: EventKindListInput,
    ) -> Result<EventKindListView, OpError> {
        Ok(EventKindListView {
            events: catalogue::ENTRIES.to_vec(),
        })
    }
}

// --- connections -------------------------------------------------------------

/// A connection, as its account and its managers see it.
#[derive(Debug, Serialize, JsonSchema)]
#[serde(rename_all = "camelCase")]
pub struct ConnectionView {
    #[schemars(with = "String")]
    pub id: Uuid,
    #[schemars(with = "String")]
    pub account_id: Uuid,
    pub name: String,
    /// Reaches every workspace the account is in; else only its home.
    pub reaches_all: bool,
    #[schemars(with = "String")]
    pub home_workspace_id: Uuid,
    /// The default the account reads through when it names none.
    pub is_default: bool,
    /// Made for an older project credential.
    pub for_credential: bool,
    pub webhook_url: Option<String>,
    /// How the address is posted to: signed (a Standard Webhooks post) or
    /// call (a start call: one secret header, a small body).
    pub webhook_shape: String,
    /// For a start call: its secret's header and its plain headers. The
    /// secret itself is never shown.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub start_call: Option<StartCallView>,
    /// active, push_disabled (pushes stopped after failing; saving the
    /// webhook again turns them back on) or removed.
    pub state: String,
    pub disabled_reason: Option<String>,
    pub consecutive_failures: i32,
    pub last_delivered_at: Option<String>,
    pub last_seen_at: Option<String>,
    pub last_error: Option<String>,
    pub subscriptions: Vec<Subscription>,
    /// A person's app set it up: it is pushed to within that app's limit.
    pub made_through_app: bool,
    /// What the webhook answered to the last test ping (connection_test).
    pub last_test: Option<LastTest>,
    /// Set when an app subscribed to an event over the MCP endpoint
    /// (events/subscribe): the app keeps the address and the secret and
    /// renews it. It can be removed here, not changed.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub event_subscription: Option<EventSubscription>,
    pub version: i64,
}

/// How a start call is made, without its secret.
#[derive(Debug, Serialize, JsonSchema)]
#[serde(rename_all = "camelCase")]
pub struct StartCallView {
    /// The header that carries the kept secret.
    pub auth_header: String,
    /// The plain headers sent with it, by name.
    pub headers: std::collections::BTreeMap<String, String>,
}

/// An app's event subscription.
#[derive(Debug, Serialize, JsonSchema)]
#[serde(rename_all = "camelCase")]
pub struct EventSubscription {
    /// The id the app knows it by, sent with every push
    /// (X-MCP-Subscription-Id).
    pub id: String,
    /// When it lapses unless the app renews it.
    pub expires_at: Option<String>,
}

/// The last test ping's answer.
#[derive(Clone, Debug, Serialize, JsonSchema)]
#[serde(rename_all = "camelCase")]
pub struct LastTest {
    pub at: String,
    pub ok: bool,
    /// The HTTP status it answered with, if it answered.
    pub status: Option<i32>,
    pub error: Option<String>,
}

async fn view(
    connection: &mut sqlx::PgConnection,
    delivery: Connection,
) -> Result<ConnectionView, AppError> {
    let subscriptions = sqlx::query_as::<_, Subscription>(
        "SELECT id, kinds, workspace_ids, space_ids, conversation_ids, includes_dms, echoes, \
         min_reason, exact, reasons FROM event_subscriptions WHERE connection_id = $1 \
         ORDER BY created_at, id",
    )
    .bind(delivery.id)
    .fetch_all(&mut *connection)
    .await?;
    let time = |value: Option<chrono::DateTime<chrono::Utc>>| value.map(|value| value.to_rfc3339());
    let start_call =
        (delivery.is_call() && delivery.webhook_url.is_some()).then(|| StartCallView {
            auth_header: delivery
                .call_auth_header
                .clone()
                .unwrap_or_else(|| connections::DEFAULT_AUTH_HEADER.to_owned()),
            headers: delivery.plain_headers().into_iter().collect(),
        });
    Ok(ConnectionView {
        id: delivery.id,
        account_id: delivery.account_id,
        name: delivery.name,
        reaches_all: delivery.reaches_all,
        home_workspace_id: delivery.home_workspace_id,
        is_default: delivery.is_default,
        for_credential: delivery.source_connection_id.is_some(),
        start_call,
        webhook_shape: delivery.push_shape.clone(),
        webhook_url: delivery.webhook_url,
        state: delivery.state,
        disabled_reason: delivery.disabled_reason,
        consecutive_failures: delivery.consecutive_failures,
        last_delivered_at: time(delivery.last_delivered_at),
        last_seen_at: time(delivery.last_seen_at),
        last_error: delivery.last_error,
        subscriptions,
        made_through_app: delivery.made_through_app,
        last_test: delivery.last_test_at.map(|at| LastTest {
            at: at.to_rfc3339(),
            ok: delivery.last_test_error.is_none(),
            status: delivery.last_test_status,
            error: delivery.last_test_error.clone(),
        }),
        event_subscription: delivery.subscription_key.map(|id| EventSubscription {
            id,
            expires_at: time(delivery.expires_at),
        }),
        version: delivery.version,
    })
}

/// The account a call acts on: the caller's own, or one it manages.
async fn account_for(call: &mut OpCall<'_>, account: Option<Uuid>) -> Result<Uuid, OpError> {
    let caller = call.ctx.caller.clone();
    let Some(account) = account.filter(|id| *id != caller.account_id) else {
        return Ok(caller.account_id);
    };
    let tx = call.tx().await?;
    match access::may_manage_account(tx, &caller, account).await? {
        Ok(_) => Ok(account),
        Err(access::Denied::NotFound) => Err(OpError::not_found("That account")),
        Err(_) => Err(OpError::invalid(
            "account",
            "You can't manage that account. Ask its owner or one of its managers.",
        )),
    }
}

/// A connection the call may manage.
async fn managed_connection(call: &mut OpCall<'_>, id: Uuid) -> Result<Connection, OpError> {
    let tx = call.tx().await?;
    let found = sqlx::query_as::<_, Connection>(&format!(
        "SELECT {} FROM agent_connections WHERE id = $1 AND state <> 'removed' FOR UPDATE",
        connections::COLUMNS
    ))
    .bind(id)
    .fetch_optional(&mut **tx)
    .await
    .map_err(AppError::from)?
    .ok_or_else(|| OpError::not_found("That connection"))?;
    let account = account_for(call, Some(found.account_id)).await;
    match account {
        Ok(_) => Ok(found),
        // Someone who can't manage it doesn't learn it exists.
        Err(_) => Err(OpError::not_found("That connection")),
    }
}

/// An app's event subscription keeps the address and secret the app gave
/// it, and lapses or renews on the app's say: it is removed here, never
/// changed.
fn not_an_apps_subscription(delivery: &Connection) -> Result<(), OpError> {
    if delivery.subscription_key.is_some() {
        return Err(OpError::invalid(
            "connectionId",
            "An app set this up as an event subscription and keeps its address and secret. \
             Remove it here, or change it from the app.",
        ));
    }
    Ok(())
}

/// List the connections of an account.
pub struct ConnectionList;

#[derive(Debug, Deserialize, Serialize, JsonSchema)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct ConnectionListInput {
    /// Whose: an agent or app you manage. Left out: yours.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub account: Option<IdRef>,
}

impl Targeted for ConnectionListInput {
    fn target(&self) -> Target {
        Target::Account
    }
}

#[derive(Debug, Serialize, JsonSchema)]
#[serde(rename_all = "camelCase")]
pub struct ConnectionListView {
    pub connections: Vec<ConnectionView>,
}

impl Operation for ConnectionList {
    const NAME: &'static str = "connection_list";
    const KIND: OpKind = OpKind::Query;
    const MODULE: &'static str = "agents";
    const PERMISSION: Option<Perm> = None;
    const IDEMPOTENCY: Idempotency = Idempotency::None;
    const TITLE: &'static str = "List connections";
    const DESCRIPTION: &'static str = "The connections an account is told through: each one's \
        webhook, format, whether pushes are working, and what it subscribes to. Yours, or an \
        agent's you manage (account).";

    type Input = ConnectionListInput;
    type Output = ConnectionListView;

    async fn run(
        call: &mut OpCall<'_>,
        input: ConnectionListInput,
    ) -> Result<ConnectionListView, OpError> {
        let account = account_for(call, input.account.map(IdRef::id)).await?;
        let own = call.ctx.caller.connection_id;
        let tx = call.tx().await?;
        // The one the caller reads through comes first (as `for_caller`
        // picks it: the credential's own, else the default): an agent's
        // credential connection and its default one are made in the same
        // transaction, so by time alone their order was a coin toss weighted
        // by their ids, and "update the first one" changed the wrong one
        // about once in 150 tries.
        let found = sqlx::query_as::<_, Connection>(&format!(
            "SELECT {} FROM agent_connections WHERE account_id = $1 AND state <> 'removed' \
             ORDER BY COALESCE(CASE WHEN $2::uuid IS NULL \
                 THEN is_default AND source_connection_id IS NULL \
                 ELSE source_connection_id = $2 END, false) DESC, created_at, id",
            connections::COLUMNS
        ))
        .bind(account)
        .bind(own)
        .fetch_all(&mut **tx)
        .await
        .map_err(AppError::from)?;
        let mut views = Vec::with_capacity(found.len());
        for delivery in found {
            views.push(view(tx, delivery).await?);
        }
        Ok(ConnectionListView { connections: views })
    }
}

/// What a subscription asks for.
#[derive(Debug, Deserialize, Serialize, JsonSchema)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct SubscriptionInput {
    /// Kinds (task.assigned), families (task.*) or * (default).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub kinds: Option<Vec<String>>,
    /// Only these workspaces (ids). Left out: every one the connection reaches.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub workspace_ids: Option<Vec<IdRef>>,
    /// Only events in these spaces.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub space_ids: Option<Vec<IdRef>>,
    /// Only events in these conversations.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub conversation_ids: Option<Vec<IdRef>>,
    /// Direct messages and groups too (default true).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub includes_dms: Option<bool>,
    /// What you did yourself too (default false).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub echoes: Option<bool>,
    /// The least a reason must be: addressed (only what names you),
    /// following (default: also what you follow) or visible (everything you
    /// can see).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub min_reason: Option<String>,
    /// Only events heard for one of these reasons, even of what names you:
    /// reply_required (a reply you must give, as in a DM), reply_welcome
    /// (an optional one, as in a group), mentioned, assigned, watched (a
    /// watch you set, such as code_watch_set), and the rest an event's
    /// reason can be. Left out: any reason.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub reasons: Option<Vec<String>>,
}

/// How a start call is made.
#[derive(Debug, Deserialize, Serialize, JsonSchema)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct StartCallInput {
    /// The call's secret, kept encrypted and never shown again. Under
    /// Authorization a secret with no scheme is sent as a Bearer token.
    /// Needed when the call is first set and whenever its address changes;
    /// left out otherwise, the one kept stays.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub secret: Option<String>,
    /// The header the secret goes in (default Authorization).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub auth_header: Option<String>,
    /// Other headers the receiver asks for, by name (at most 8). They hold
    /// no secret: whoever manages the connection sees them.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub headers: Option<std::collections::BTreeMap<String, String>>,
}

/// Create or change a connection.
pub struct ConnectionCreate;
pub struct ConnectionUpdate;

/// What the two operations ask of `write`.
struct ConnectionWriteInput {
    connection_id: Option<IdRef>,
    account: Option<IdRef>,
    name: Option<String>,
    reaches_all: Option<bool>,
    webhook_url: Option<String>,
    webhook_shape: Option<String>,
    start_call: Option<StartCallInput>,
    subscriptions: Option<Vec<SubscriptionInput>>,
    expected_version: Option<i64>,
}

/// What creating a connection takes.
#[derive(Debug, Deserialize, Serialize, JsonSchema)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct ConnectionCreateInput {
    /// An agent or app you manage; left out, your own account.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub account: Option<IdRef>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub name: Option<String>,
    /// Every workspace the account is in (default), or only this one.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub reaches_all: Option<bool>,
    /// Where events are pushed (a public https address).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub webhook_url: Option<String>,
    /// How the address is posted to: signed (default: a Standard Webhooks
    /// post the receiver checks) or call (a start call, for a service that
    /// starts work on an authenticated POST; give startCall).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub webhook_shape: Option<String>,
    /// For a start call: its secret and headers. Giving it makes the shape
    /// call.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub start_call: Option<StartCallInput>,
    /// What to hear; left out, what concerns the account (following and
    /// above), or for a start call a reply it must give and a mention (a
    /// task given to it starts the call only where
    /// start_call_assignments_set turned that on).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub subscriptions: Option<Vec<SubscriptionInput>>,
}

impl Targeted for ConnectionCreateInput {
    fn target(&self) -> Target {
        Target::Account
    }
}

/// What changing a connection takes.
#[derive(Debug, Deserialize, Serialize, JsonSchema)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct ConnectionUpdateInput {
    pub connection_id: IdRef,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub name: Option<String>,
    /// Every workspace the account is in (true), or only this one (false).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub reaches_all: Option<bool>,
    /// A new address, or "" to stop pushes.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub webhook_url: Option<String>,
    /// signed or call; left out, the shape it has.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub webhook_shape: Option<String>,
    /// For a start call: its secret and headers. A new address needs the
    /// secret again.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub start_call: Option<StartCallInput>,
    /// Replaces the connection's subscriptions.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub subscriptions: Option<Vec<SubscriptionInput>>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub expected_version: Option<i64>,
}

impl Targeted for ConnectionUpdateInput {
    fn target(&self) -> Target {
        Target::Account
    }
}

#[derive(Debug, Serialize, JsonSchema)]
#[serde(rename_all = "camelCase")]
pub struct ConnectionWritten {
    pub connection: ConnectionView,
    /// The webhook's new signing secret: shown once.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub webhook_secret: Option<String>,
}

const CREATE_DESCRIPTION: &str = "Create a connection to be told through: its name, the \
    webhook events are pushed to (Standard Webhooks), whether it reaches every \
    workspace, and what it subscribes to. For your own account, or an agent or app you manage \
    (account). A webhook gets a signing secret, shown once: a retry of the same call doesn't \
    show it again (rotate it if it was lost). With startCall the address is woken with a start \
    call instead, for a service that starts work on an authenticated POST: the body is \
    {\"text\": \"{\\\"events\\\": [...]}\"} (ids only), the secret goes in its own header, \
    events that come together go in one call, and unless subscriptions say otherwise it hears \
    only what names the account outright. A call that got no answer is sent again, so what it \
    starts should claim the task or reply first.";

impl Operation for ConnectionCreate {
    const NAME: &'static str = "connection_create";
    const KIND: OpKind = OpKind::Create;
    const MODULE: &'static str = "agents";
    const PERMISSION: Option<Perm> = None;
    const IDEMPOTENCY: Idempotency = Idempotency::Dispatcher;
    const SHOWN_ONCE: &'static [&'static str] = &["webhookSecret"];
    const TITLE: &'static str = "Create connection";
    const DESCRIPTION: &'static str = CREATE_DESCRIPTION;
    const EMITS: &'static [&'static str] = &["connection.changed"];

    type Input = ConnectionCreateInput;
    type Output = ConnectionWritten;

    async fn run(
        call: &mut OpCall<'_>,
        input: ConnectionCreateInput,
    ) -> Result<ConnectionWritten, OpError> {
        write(
            call,
            ConnectionWriteInput {
                connection_id: None,
                account: input.account,
                name: input.name,
                reaches_all: input.reaches_all,
                webhook_url: input.webhook_url,
                webhook_shape: input.webhook_shape,
                start_call: input.start_call,
                subscriptions: input.subscriptions,
                expected_version: None,
            },
        )
        .await
    }
}

impl Operation for ConnectionUpdate {
    const NAME: &'static str = "connection_update";
    const KIND: OpKind = OpKind::Change;
    const MODULE: &'static str = "agents";
    const PERMISSION: Option<Perm> = None;
    const IDEMPOTENCY: Idempotency = Idempotency::Dispatcher;
    const SHOWN_ONCE: &'static [&'static str] = &["webhookSecret"];
    const TITLE: &'static str = "Update connection";
    const DESCRIPTION: &'static str = "Change a connection: its name, the webhook events are \
        pushed to (\"\" stops pushes), whether it reaches every workspace, and \
        what it subscribes to (the list replaces the old one). Yours, or one of an agent or app \
        you manage. A new webhook address gets a signing secret, shown once; saving a webhook \
        whose pushes stopped turns them back on. startCall makes or changes a start call (see \
        connection_create); its secret is given again whenever its address changes, and \
        webhookShape signed goes back to signed posts.";
    const EMITS: &'static [&'static str] = &["connection.changed"];

    type Input = ConnectionUpdateInput;
    type Output = ConnectionWritten;

    async fn run(
        call: &mut OpCall<'_>,
        input: ConnectionUpdateInput,
    ) -> Result<ConnectionWritten, OpError> {
        write(
            call,
            ConnectionWriteInput {
                connection_id: Some(input.connection_id),
                account: None,
                name: input.name,
                reaches_all: input.reaches_all,
                webhook_url: input.webhook_url,
                webhook_shape: input.webhook_shape,
                start_call: input.start_call,
                subscriptions: input.subscriptions,
                expected_version: input.expected_version,
            },
        )
        .await
    }
}

/// Creates or changes a connection, as the two operations ask.
async fn write(
    call: &mut OpCall<'_>,
    input: ConnectionWriteInput,
) -> Result<ConnectionWritten, OpError> {
    if let Some(name) = &input.name
        && !(1..=80).contains(&name.trim().chars().count())
    {
        return Err(OpError::invalid(
            "name",
            "Give it a name of 1 to 80 characters.",
        ));
    }
    let subscriptions = match &input.subscriptions {
        Some(subscriptions) => Some(check_subscriptions(subscriptions)?),
        None => None,
    };
    let asked_shape = match input.webhook_shape.as_deref().map(str::trim) {
        None => None,
        Some(connections::SHAPE_SIGNED) => Some(connections::SHAPE_SIGNED),
        Some(connections::SHAPE_CALL) => Some(connections::SHAPE_CALL),
        Some(_) => return Err(OpError::invalid("webhookShape", "Use signed or call.")),
    };
    if asked_shape == Some(connections::SHAPE_SIGNED) && input.start_call.is_some() {
        return Err(OpError::invalid(
            "startCall",
            "startCall is for the call shape. Leave it out, or set webhookShape to call.",
        ));
    }
    let workspace_id = call.ctx.workspace_id;
    let setter = call.account_id();
    let request_id = call.ctx.request_id.clone();
    let delivery = match input.connection_id {
        Some(id) => {
            let found = managed_connection(call, id.id()).await?;
            if input
                .expected_version
                .is_some_and(|expected| expected != found.version)
            {
                return Err(AppError::VersionConflict {
                    resource: "connection",
                    current_version: found.version,
                }
                .into());
            }
            not_an_apps_subscription(&found)?;
            if found.source_connection_id.is_some() && input.reaches_all == Some(true) {
                return Err(OpError::invalid(
                    "reachesAll",
                    "This connection belongs to an older project credential and reaches only its workspace.",
                ));
            }
            found
        }
        None => {
            let account = account_for(call, input.account.map(IdRef::id)).await?;
            let tx = call.tx().await?;
            let member = sqlx::query_scalar::<_, bool>(
                "SELECT EXISTS (SELECT 1 FROM organization_memberships \
                 WHERE organization_id = $1 AND actor_id = $2 AND enabled)",
            )
            .bind(workspace_id)
            .bind(account)
            .fetch_one(&mut **tx)
            .await
            .map_err(AppError::from)?;
            if !member {
                return Err(OpError::not_found("That account"));
            }
            let id = Uuid::now_v7();
            sqlx::query(
                r#"
                INSERT INTO agent_connections (
                    id, home_workspace_id, account_id, reaches_all, name, push_cursor,
                    read_cursor, client_request_id, created_by_account_id
                )
                SELECT $1, $2, $3, $4, $5, next_position - 1, next_position - 1, $6, $7
                FROM event_position_counter
                "#,
            )
            .bind(id)
            .bind(workspace_id)
            .bind(account)
            .bind(input.reaches_all.unwrap_or(true))
            .bind(input.name.as_deref().map(str::trim).unwrap_or("Connection"))
            .bind(
                request_id
                    .as_deref()
                    .map(|id| id.chars().take(200).collect::<String>()),
            )
            .bind(setter)
            .execute(&mut **tx)
            .await
            .map_err(AppError::from)?;
            connections::load_any(tx, id)
                .await?
                .ok_or(OpError::Unavailable)?
        }
    };
    let config = std::sync::Arc::clone(&call.state.config);
    // An app acting for a person: what it sets up is pushed to within its
    // limit from now on, however the connection was made.
    let through_app = call.ctx.caller.limits.is_some();
    let via_grant = call.ctx.caller.via_grant_id;
    let tx = call.tx().await?;
    sqlx::query(
        r#"
        UPDATE agent_connections
        SET name = COALESCE($2, name), reaches_all = COALESCE($3, reaches_all),
            made_through_app = made_through_app OR $4,
            via_grant_id = CASE WHEN $4 THEN COALESCE($5, via_grant_id) ELSE via_grant_id END,
            version = version + 1, updated_at = now()
        WHERE id = $1
        "#,
    )
    .bind(delivery.id)
    .bind(input.name.as_deref().map(str::trim))
    .bind(input.reaches_all)
    .bind(through_app)
    .bind(via_grant)
    .execute(&mut **tx)
    .await
    .map_err(AppError::from)?;
    // The shape asked for, else a start call when its settings are given,
    // else the one the connection has.
    let to_call = match asked_shape {
        Some(shape) => shape == connections::SHAPE_CALL,
        None => input.start_call.is_some() || delivery.is_call(),
    };
    let url = input.webhook_url.as_deref().map(str::trim);
    let reshaped = asked_shape.is_some_and(|shape| shape != delivery.push_shape);
    let webhook_secret = match url {
        Some("") => {
            connections::set_webhook(tx, &config, &delivery, None).await?;
            None
        }
        _ if to_call && (url.is_some() || input.start_call.is_some() || reshaped) => {
            let Some(url) = url.or(delivery.webhook_url.as_deref()) else {
                return Err(OpError::invalid(
                    "webhookUrl",
                    "A start call needs the address to call.",
                ));
            };
            let settings = input.start_call.as_ref();
            let start = connections::StartCall {
                auth_header: settings.and_then(|call| call.auth_header.clone()),
                secret: settings.and_then(|call| call.secret.clone()),
                headers: settings
                    .and_then(|call| call.headers.as_ref())
                    .map(|headers| headers.clone().into_iter().collect()),
            };
            connections::set_start_call(tx, &config, &delivery, url, &start)
                .await
                .map_err(call_refused)?;
            None
        }
        _ if to_call => None,
        Some(url) => set_signed(tx, &config, &delivery, url).await?,
        // Back to signed posts, at the address it has.
        None if reshaped => match delivery.webhook_url.as_deref() {
            Some(url) => set_signed(tx, &config, &delivery, url).await?,
            None => None,
        },
        None => None,
    };
    // A start call usually costs something each time: one set up without
    // saying what it hears is woken only by what names the account outright.
    let subscriptions = match subscriptions {
        Some(subscriptions) => Some(subscriptions),
        None if to_call && !delivery.is_call() => {
            let has_any = sqlx::query_scalar::<_, bool>(
                "SELECT EXISTS (SELECT 1 FROM event_subscriptions WHERE connection_id = $1)",
            )
            .bind(delivery.id)
            .fetch_one(&mut **tx)
            .await
            .map_err(AppError::from)?;
            (!has_any).then(|| vec![Subscription::start_call_default(delivery.id)])
        }
        None => None,
    };
    if let Some(subscriptions) = subscriptions {
        sqlx::query("DELETE FROM event_subscriptions WHERE connection_id = $1")
            .bind(delivery.id)
            .execute(&mut **tx)
            .await
            .map_err(AppError::from)?;
        for subscription in subscriptions {
            sqlx::query(
                r#"
                INSERT INTO event_subscriptions (
                    id, connection_id, kinds, workspace_ids, space_ids,
                    conversation_ids, includes_dms, echoes, min_reason, set_by_account_id,
                    reasons
                ) VALUES ($1, $2, $3, $4, $5, $6, $7, $8, $9, $10, $11)
                "#,
            )
            .bind(Uuid::now_v7())
            .bind(delivery.id)
            .bind(&subscription.kinds)
            .bind(&subscription.workspace_ids)
            .bind(&subscription.space_ids)
            .bind(&subscription.conversation_ids)
            .bind(subscription.includes_dms)
            .bind(subscription.echoes)
            .bind(&subscription.min_reason)
            .bind(setter)
            .bind(&subscription.reasons)
            .execute(&mut **tx)
            .await
            .map_err(AppError::from)?;
        }
    }
    let saved = connections::load_any(tx, delivery.id)
        .await?
        .ok_or(OpError::Unavailable)?;
    let view = view(tx, saved).await?;
    changed(tx, &delivery).await?;
    call.audit_target(
        "connection",
        delivery.id,
        json!({
            "account": delivery.account_id,
            "webhook": view.webhook_url.is_some(),
            "shape": view.webhook_shape,
        }),
    );
    Ok(ConnectionWritten {
        connection: view,
        webhook_secret,
    })
}

/// Points a connection at `url` with signed posts; the new signing secret,
/// when one was made.
async fn set_signed(
    tx: &mut sqlx::Transaction<'static, sqlx::Postgres>,
    config: &crate::config::AppConfig,
    delivery: &Connection,
    url: &str,
) -> Result<Option<String>, OpError> {
    connections::set_webhook(tx, config, delivery, Some(url))
        .await
        .map_err(|error| match error {
            AppError::Validation(_) => {
                OpError::invalid("webhookUrl", "Use a public https address.")
            }
            other => other.into(),
        })
}

/// Why a start call's settings were refused, in words to act on.
fn call_refused(outcome: connections::CallOutcome) -> OpError {
    use connections::CallRefusal;
    let refusal = match outcome {
        connections::CallOutcome::Refused(refusal) => refusal,
        connections::CallOutcome::Failed(error) => return error.into(),
    };
    match refusal {
        CallRefusal::Address => OpError::invalid("webhookUrl", "Use a public https address."),
        CallRefusal::AuthNeeded => OpError::invalid(
            "startCall.secret",
            "Give the call's secret (startCall.secret). It is needed the first time and whenever \
             the address changes: a kept secret is never sent to a new address.",
        ),
        CallRefusal::Auth => OpError::invalid(
            "startCall.secret",
            "The secret must be one line of up to 4,096 visible characters.",
        ),
        CallRefusal::AuthHeader => OpError::invalid(
            "startCall.authHeader",
            "Name a header of letters, digits and hyphens that the call doesn't set itself.",
        ),
        CallRefusal::Headers => OpError::invalid(
            "startCall.headers",
            "Give at most 8 headers, each a name of letters, digits and hyphens and a one-line \
             value of up to 500 characters, none of them the secret's header or one the call \
             sets itself (content-type, host and the like).",
        ),
    }
}

/// Tells the account's other tabs and sessions a connection of its changed.
async fn changed(
    tx: &mut sqlx::Transaction<'static, sqlx::Postgres>,
    delivery: &Connection,
) -> Result<(), OpError> {
    Ok(connections::changed(tx, delivery).await?)
}

/// Subscriptions as stored, checked.
fn check_subscriptions(inputs: &[SubscriptionInput]) -> Result<Vec<Subscription>, OpError> {
    if inputs.len() > 20 {
        return Err(OpError::invalid(
            "subscriptions",
            "At most 20 subscriptions.",
        ));
    }
    inputs
        .iter()
        .map(|input| {
            let kinds = input.kinds.clone().unwrap_or_else(|| vec!["*".to_owned()]);
            if kinds.is_empty() || kinds.len() > 64 {
                return Err(OpError::invalid("kinds", "Name 1 to 64 kinds."));
            }
            if let Some(unknown) = kinds.iter().find(|kind| !catalogue::valid_pattern(kind)) {
                return Err(OpError::Invalid {
                    field: "kinds".into(),
                    message: format!(
                        "{unknown} isn't a kind of event; event_kind_list lists them."
                    )
                    .into(),
                });
            }
            let min_reason = input
                .min_reason
                .clone()
                .unwrap_or_else(|| "following".to_owned());
            if super::reason::Level::parse(&min_reason).is_none() {
                return Err(OpError::invalid(
                    "minReason",
                    "Use addressed, following or visible.",
                ));
            }
            let reasons = match &input.reasons {
                Some(reasons) if reasons.is_empty() || reasons.len() > 12 => {
                    return Err(OpError::invalid("reasons", "Name 1 to 12 reasons."));
                }
                Some(reasons) => {
                    if let Some(unknown) = reasons
                        .iter()
                        .find(|reason| super::reason::Reason::parse(reason).is_none())
                    {
                        return Err(OpError::Invalid {
                            field: "reasons".into(),
                            message: format!(
                                "{unknown} isn't a reason an event is heard for. Use \
                                 reply_required, reply_welcome, mentioned, assigned, \
                                 request_for_you, request_answered, host_command, watched, \
                                 lifecycle, ambient, following or visible."
                            )
                            .into(),
                        });
                    }
                    Some(reasons.clone())
                }
                None => None,
            };
            let ids = |list: &Option<Vec<IdRef>>| {
                list.as_ref()
                    .filter(|list| !list.is_empty())
                    .map(|list| list.iter().map(|id| id.id()).take(100).collect::<Vec<_>>())
            };
            Ok(Subscription {
                id: Uuid::nil(),
                kinds,
                workspace_ids: ids(&input.workspace_ids),
                space_ids: ids(&input.space_ids),
                conversation_ids: ids(&input.conversation_ids),
                includes_dms: input.includes_dms.unwrap_or(true),
                echoes: input.echoes.unwrap_or(false),
                min_reason,
                exact: false,
                reasons,
            })
        })
        .collect()
}

/// Give a connection's webhook a new signing secret.
pub struct ConnectionSecretRotate;

#[derive(Debug, Deserialize, Serialize, JsonSchema)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct ConnectionRef {
    pub connection_id: IdRef,
}

impl Targeted for ConnectionRef {
    fn target(&self) -> Target {
        Target::Account
    }
}

impl Operation for ConnectionSecretRotate {
    const NAME: &'static str = "connection_secret_rotate";
    const KIND: OpKind = OpKind::Change;
    const MODULE: &'static str = "agents";
    const PERMISSION: Option<Perm> = None;
    const IDEMPOTENCY: Idempotency = Idempotency::Dispatcher;
    const SHOWN_ONCE: &'static [&'static str] = &["webhookSecret"];
    const TITLE: &'static str = "Rotate connection secret";
    const EMITS: &'static [&'static str] = &["connection.changed"];
    const DESCRIPTION: &'static str = "Give a connection's webhook a new signing secret, shown \
        once. For a day both secrets sign every push (two signatures in webhook-signature), so \
        the receiver can switch without missing one.";

    type Input = ConnectionRef;
    type Output = ConnectionWritten;

    async fn run(
        call: &mut OpCall<'_>,
        input: ConnectionRef,
    ) -> Result<ConnectionWritten, OpError> {
        let delivery = managed_connection(call, input.connection_id.id()).await?;
        not_an_apps_subscription(&delivery)?;
        if delivery.webhook_url.is_none() {
            return Err(OpError::invalid(
                "connectionId",
                "This connection has no webhook to sign for. Set webhookUrl first.",
            ));
        }
        if delivery.is_call() {
            return Err(OpError::invalid(
                "connectionId",
                "A start call has no signing secret. Give its new secret with \
                 connection_update (startCall.secret).",
            ));
        }
        let config = std::sync::Arc::clone(&call.state.config);
        let tx = call.tx().await?;
        let secret = connections::new_signing_secret(tx, &config, &delivery, true).await?;
        sqlx::query(
            "UPDATE agent_connections SET version = version + 1, updated_at = now() WHERE id = $1",
        )
        .bind(delivery.id)
        .execute(&mut **tx)
        .await
        .map_err(AppError::from)?;
        let saved = connections::load_any(tx, delivery.id)
            .await?
            .ok_or(OpError::Unavailable)?;
        changed(tx, &saved).await?;
        let view = view(tx, saved).await?;
        call.audit_target("connection", delivery.id, json!({ "rotated": true }));
        Ok(ConnectionWritten {
            connection: view,
            webhook_secret: Some(secret),
        })
    }
}

/// Remove a connection.
pub struct ConnectionRemove;

impl Operation for ConnectionRemove {
    const NAME: &'static str = "connection_remove";
    const KIND: OpKind = OpKind::Change;
    const MODULE: &'static str = "agents";
    const PERMISSION: Option<Perm> = None;
    const IDEMPOTENCY: Idempotency = Idempotency::Dispatcher;
    const TITLE: &'static str = "Remove connection";
    const EMITS: &'static [&'static str] = &["connection.changed"];
    const DESCRIPTION: &'static str = "Remove a connection: nothing more is pushed to it and its \
        cursor stops working. A default connection is made again the next time the account reads \
        without naming one.";

    type Input = ConnectionRef;
    type Output = ConnectionView;

    async fn run(call: &mut OpCall<'_>, input: ConnectionRef) -> Result<ConnectionView, OpError> {
        let delivery = managed_connection(call, input.connection_id.id()).await?;
        if delivery.source_connection_id.is_some() {
            return Err(OpError::invalid(
                "connectionId",
                "This connection belongs to an older project credential; remove the agent's connection in the project instead, or clear its webhook.",
            ));
        }
        let tx = call.tx().await?;
        connections::clear_signing_secrets(tx, delivery.id, None).await?;
        sqlx::query(
            "UPDATE agent_connections SET state = 'removed', webhook_url = NULL, \
             version = version + 1, updated_at = now() WHERE id = $1",
        )
        .bind(delivery.id)
        .execute(&mut **tx)
        .await
        .map_err(AppError::from)?;
        let saved = connections::load_any(tx, delivery.id)
            .await?
            .ok_or(OpError::Unavailable)?;
        changed(tx, &saved).await?;
        let shown = view(tx, saved).await?;
        call.audit_target("connection", delivery.id, json!({ "removed": true }));
        Ok(shown)
    }
}

// --- a webhook's deliveries ---------------------------------------------------

/// What was pushed to a connection's webhook.
pub struct ConnectionDeliveryList;

#[derive(Debug, Deserialize, Serialize, JsonSchema)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct ConnectionDeliveryListInput {
    pub connection_id: IdRef,
    /// Only pushes of events before this position (the last page's
    /// nextBefore), newest first.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub before: Option<i64>,
    /// How many at most (default 50, limit 100).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub limit: Option<u16>,
}

impl Targeted for ConnectionDeliveryListInput {
    fn target(&self) -> Target {
        Target::Account
    }
}

/// One push of one event.
#[derive(Debug, Serialize, JsonSchema, sqlx::FromRow)]
#[serde(rename_all = "camelCase")]
pub struct DeliveryView {
    /// The event's place in the log; redeliver names it.
    pub event_position: i64,
    #[schemars(with = "String")]
    pub event_id: Uuid,
    pub event_type: String,
    /// Why the connection heard it.
    pub reason: String,
    /// pending, delivered, failed or skipped (no longer visible or true).
    pub state: String,
    pub attempts: i32,
    /// The HTTP status of the last attempt, if the receiver answered.
    pub last_status: Option<i32>,
    pub last_error: Option<String>,
    pub elapsed_ms: Option<i32>,
    #[schemars(with = "Option<String>")]
    pub delivered_at: Option<chrono::DateTime<chrono::Utc>>,
    #[schemars(with = "Option<String>")]
    pub next_attempt_at: Option<chrono::DateTime<chrono::Utc>>,
    #[schemars(with = "String")]
    pub created_at: chrono::DateTime<chrono::Utc>,
}

#[derive(Debug, Serialize, JsonSchema)]
#[serde(rename_all = "camelCase")]
pub struct DeliveryPage {
    pub deliveries: Vec<DeliveryView>,
    /// Pass as before for older pushes; absent when there are none.
    pub next_before: Option<i64>,
}

impl Operation for ConnectionDeliveryList {
    const NAME: &'static str = "connection_delivery_list";
    const KIND: OpKind = OpKind::Query;
    const MODULE: &'static str = "agents";
    const PERMISSION: Option<Perm> = None;
    const IDEMPOTENCY: Idempotency = Idempotency::None;
    const TITLE: &'static str = "List webhook deliveries";
    const DESCRIPTION: &'static str = "What was pushed to a connection's webhook, newest first: \
        each event's type, why it was heard, whether it was delivered, the receiver's last \
        status and error, and when it is tried again. Kept for 30 days. Yours, or a connection \
        of an agent or app you manage.";

    type Input = ConnectionDeliveryListInput;
    type Output = DeliveryPage;

    async fn run(
        call: &mut OpCall<'_>,
        input: ConnectionDeliveryListInput,
    ) -> Result<DeliveryPage, OpError> {
        let delivery = managed_connection(call, input.connection_id.id()).await?;
        let limit = i64::from(input.limit.unwrap_or(50).clamp(1, 100));
        let tx = call.tx().await?;
        let mut deliveries = sqlx::query_as::<_, DeliveryView>(
            r#"
            SELECT event_position, event_id, event_type, reason, state, attempts, last_status,
                   last_error, elapsed_ms, delivered_at,
                   CASE WHEN state = 'pending' THEN next_attempt_at END AS next_attempt_at,
                   created_at
            FROM deliveries
            WHERE connection_id = $1 AND ($2::bigint IS NULL OR event_position < $2)
            ORDER BY event_position DESC
            LIMIT $3
            "#,
        )
        .bind(delivery.id)
        .bind(input.before)
        .bind(limit + 1)
        .fetch_all(&mut **tx)
        .await
        .map_err(AppError::from)?;
        let more = deliveries.len() > usize::try_from(limit).unwrap_or(100);
        deliveries.truncate(usize::try_from(limit).unwrap_or(100));
        Ok(DeliveryPage {
            next_before: more
                .then(|| deliveries.last().map(|row| row.event_position))
                .flatten(),
            deliveries,
        })
    }
}

/// Push one event to a connection's webhook again.
pub struct ConnectionRedeliver;

#[derive(Debug, Deserialize, Serialize, JsonSchema)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct ConnectionRedeliverInput {
    pub connection_id: IdRef,
    /// The delivery's eventPosition (connection_delivery_list).
    pub event_position: i64,
}

impl Targeted for ConnectionRedeliverInput {
    fn target(&self) -> Target {
        Target::Account
    }
}

impl Operation for ConnectionRedeliver {
    const NAME: &'static str = "connection_redeliver";
    const KIND: OpKind = OpKind::Change;
    const MODULE: &'static str = "agents";
    const PERMISSION: Option<Perm> = None;
    const IDEMPOTENCY: Idempotency = Idempotency::Dispatcher;
    const EMITS: &'static [&'static str] = &["connection.changed"];
    const TITLE: &'static str = "Redeliver webhook event";
    const DESCRIPTION: &'static str = "Push one event to a connection's webhook again, with the \
        same id so the receiver can tell a repeat. It is checked again first: an event the \
        account can no longer see, or that is no longer true, is skipped; through an app, only \
        what the app may see is sent. The webhook must be on (save it to turn stopped pushes \
        back on).";

    type Input = ConnectionRedeliverInput;
    type Output = DeliveryView;

    async fn run(
        call: &mut OpCall<'_>,
        input: ConnectionRedeliverInput,
    ) -> Result<DeliveryView, OpError> {
        let delivery = managed_connection(call, input.connection_id.id()).await?;
        if delivery.webhook_url.is_none() || delivery.state != "active" {
            return Err(OpError::invalid(
                "connectionId",
                "Its webhook isn't on. Set webhookUrl, or save it to turn pushes back on.",
            ));
        }
        let limits = call.ctx.caller.limits.clone();
        let tx = call.tx().await?;
        // Through an app: only what that app may see now is sent again.
        if let Some(limits) = &limits
            && !super::read::within_limits_at(tx, limits, input.event_position).await?
        {
            return Err(OpError::not_found("That delivery"));
        }
        let again = sqlx::query_as::<_, DeliveryView>(
            r#"
            UPDATE deliveries
            SET state = 'pending', attempts = 0, next_attempt_at = now(), lease_until = NULL,
                last_error = NULL
            WHERE connection_id = $1 AND event_position = $2
              AND wake_taken_at IS NULL AND chat_attention IS DISTINCT FROM 'observe'
            RETURNING event_position, event_id, event_type, reason, state, attempts, last_status,
                      last_error, elapsed_ms, delivered_at, next_attempt_at, created_at
            "#,
        )
        .bind(delivery.id)
        .bind(input.event_position)
        .fetch_optional(&mut **tx)
        .await
        .map_err(AppError::from)?
        .ok_or_else(|| OpError::not_found("That delivery"))?;
        super::push::queue_push(tx, &delivery).await?;
        changed(tx, &delivery).await?;
        call.audit_target(
            "connection",
            delivery.id,
            json!({ "redelivered": input.event_position }),
        );
        Ok(again)
    }
}

/// Send a connection's webhook a test ping.
pub struct ConnectionTest;

#[derive(Debug, Serialize, JsonSchema)]
#[serde(rename_all = "camelCase")]
pub struct TestQueued {
    /// The ping is on its way; connection_list shows its answer as lastTest.
    pub queued: bool,
}

impl Operation for ConnectionTest {
    const NAME: &'static str = "connection_test";
    const KIND: OpKind = OpKind::Change;
    const MODULE: &'static str = "agents";
    const PERMISSION: Option<Perm> = None;
    const IDEMPOTENCY: Idempotency = Idempotency::Dispatcher;
    const EMITS: &'static [&'static str] = &["connection.changed"];
    const TITLE: &'static str = "Test webhook";
    const DESCRIPTION: &'static str = "Send a connection's webhook a signed test ping (type \
        ping, nothing to act on), the way a real push is signed and sent. It goes out in a few \
        seconds; connection_list then shows what the receiver answered as lastTest. For a start \
        call the test is a real call carrying the ping, so its receiver starts once.";

    type Input = ConnectionRef;
    type Output = TestQueued;

    async fn run(call: &mut OpCall<'_>, input: ConnectionRef) -> Result<TestQueued, OpError> {
        let delivery = managed_connection(call, input.connection_id.id()).await?;
        not_an_apps_subscription(&delivery)?;
        if delivery.webhook_url.is_none() {
            return Err(OpError::invalid(
                "connectionId",
                "This connection has no webhook to test. Set webhookUrl first.",
            ));
        }
        let tx = call.tx().await?;
        super::push::queue_ping(tx, &delivery).await?;
        call.audit_target("connection", delivery.id, json!({ "tested": true }));
        Ok(TestQueued { queued: true })
    }
}
