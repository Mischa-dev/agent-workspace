//! Event subscriptions an app sets up over the MCP endpoint: the MCP
//! events extension, webhook delivery.
//!
//! An app that speaks the extension asks what it can be told
//! (`events/list`), subscribes with an address and a signing secret of its
//! own (`events/subscribe`), calls subscribe again before the subscription
//! lapses, and unsubscribes when it is done (`events/unsubscribe`). The
//! edge that reads the JSON-RPC is `mcp::events`; this is what the calls do.
//!
//! A subscription is a connection (`connections`) with one exact event
//! subscription, so it is read, checked and pushed like any webhook: the
//! one read path decides per event whether the account may see it, the
//! pusher signs and retries, and its deliveries are listed with the
//! account's other webhooks. What differs is who holds the keys: the app
//! names the address and brings the secret, the subscription lapses unless
//! the app renews it, and it ends when the app is disconnected.
//!
//! Three things are kept apart (AWD-251):
//! - what signed in: the app's grant, or the secret an agent holds. The
//!   subscription is keyed by it and stops when it is revoked;
//! - who it acts as: one account, the one that credential names. Only what
//!   that account is addressed and may see is posted, within the app's
//!   limit when it acts for a person;
//! - who did what: the event names its actor. Nothing the subscriber sends
//!   says who it is.
//!
//! A credential shared by several outside agents is one account here, so
//! they share its subscriptions: the server can't tell them apart (ruling
//! R59).
//!
//! Only kinds addressed to one account are offered: they are the wake-ups
//! (a reply asked for, a mention, a task handed over). Events are not
//! replayed (`cursor` is always null); what an app missed it reads with the
//! account's own access.

use chrono::{DateTime, Utc};
use serde_json::{Value, json};
use sha2::{Digest, Sha256};
use subtle::ConstantTimeEq;
use uuid::Uuid;

use super::{
    connections::{self, Connection},
    push, sign,
};
use crate::{
    AppState,
    access::{self, Caller},
    error::AppError,
};

/// How long a subscription lasts when the app names no time.
const DEFAULT_LIFETIME_SECONDS: f64 = 24.0 * 3600.0;
/// The least it is given, so an app can't be made to renew all the time.
const MIN_LIFETIME_SECONDS: f64 = 15.0 * 60.0;
/// The most, also for an app that asks for no end: one that went away
/// without unsubscribing is forgotten within the week.
const MAX_LIFETIME_SECONDS: f64 = 7.0 * 24.0 * 3600.0;
/// How long a callback that echoed a challenge is trusted for the same
/// subscriber, so renewing doesn't challenge it each time.
const VERIFIED_FOR_SECONDS: f64 = 24.0 * 3600.0;
/// How long the secret a renewal replaces keeps signing beside the new one.
const SECRET_OVERLAP_SECONDS: f64 = 600.0;
/// Live subscriptions one credential may hold for its account.
pub const MAX_SUBSCRIPTIONS: i64 = 100;
/// The most of a callback's answer to a challenge that is read.
const CHALLENGE_ANSWER_BYTES: usize = 4096;

/// JSON-RPC error codes. `INVALID_PARAMS` and `INTERNAL` are JSON-RPC's own.
/// The extension's five are numbered as the clients that speak it today
/// expect: the published client guide names `-32015` for a callback that
/// failed, which is the last of the block `-32011` to `-32015` its draft
/// used at the time, and the other four are that draft's, in its order. A
/// later draft renumbers them (`-32023` to `-32027`); this is the one place
/// to change when clients follow.
pub mod code {
    pub const INVALID_PARAMS: i32 = -32602;
    pub const INTERNAL: i32 = -32603;
    pub const NOT_FOUND: i32 = -32011;
    pub const FORBIDDEN: i32 = -32012;
    pub const RESOURCE_EXHAUSTED: i32 = -32013;
    pub const UNSUPPORTED: i32 = -32014;
    pub const CALLBACK_ENDPOINT_ERROR: i32 = -32015;
}

/// Why a call was refused, as the JSON-RPC error it becomes.
#[derive(Debug)]
pub struct Refusal {
    pub code: i32,
    pub message: String,
    pub data: Option<Value>,
}

impl Refusal {
    fn invalid(message: impl Into<String>) -> Self {
        Self {
            code: code::INVALID_PARAMS,
            message: message.into(),
            data: None,
        }
    }

    fn forbidden(message: impl Into<String>) -> Self {
        Self {
            code: code::FORBIDDEN,
            message: message.into(),
            data: None,
        }
    }

    fn unknown_event(name: &str) -> Self {
        Self {
            code: code::NOT_FOUND,
            message: format!(
                "There is no event named \"{}\". events/list names them.",
                name.chars().take(80).collect::<String>()
            ),
            data: Some(json!({ "kind": "event" })),
        }
    }

    /// The callback didn't prove it wants these posts. `reason` is one of
    /// the extension's categories; nothing the callback answered is passed
    /// on, so the call can't be used to read what an address answers.
    fn callback(reason: &'static str, message: &str) -> Self {
        Self {
            code: code::CALLBACK_ENDPOINT_ERROR,
            message: message.to_owned(),
            data: Some(json!({ "reason": reason })),
        }
    }
}

impl From<AppError> for Refusal {
    fn from(error: AppError) -> Self {
        tracing::error!(
            category = error.log_category(),
            "an event subscription call failed"
        );
        Self {
            code: code::INTERNAL,
            message: "That didn't work just now. Try again.".to_owned(),
            data: None,
        }
    }
}

impl From<sqlx::Error> for Refusal {
    fn from(error: sqlx::Error) -> Self {
        AppError::from(error).into()
    }
}

/// Who is subscribing: the account a credential acts as, and the
/// credential itself. They are different things: the account decides what
/// is seen, the credential decides how long the subscription stands.
#[derive(Clone, Debug)]
pub struct Subscriber {
    /// The account, with the limit of the app it acts through.
    pub caller: Caller,
    /// The app's grant, when it signed in through one.
    pub grant_id: Option<Uuid>,
    /// The long-lived secret it signed in with: an agent's own, or the one
    /// behind an agent's grant.
    pub credential_id: Option<Uuid>,
    /// What the app calls itself, for the subscription's name in settings.
    pub client_name: String,
}

impl Subscriber {
    /// What the subscription is keyed by beside the account: the grant an
    /// app signed in through, else the secret. A token that lasts minutes
    /// (a run's, an exchanged one) has neither and can't hold a
    /// subscription that outlives it.
    fn through(&self) -> Result<Uuid, Refusal> {
        self.grant_id.or(self.credential_id).ok_or_else(|| {
            Refusal::forbidden(
                "A short-lived token can't hold an event subscription. Subscribe with the \
                 app's own sign-in or the agent's own secret.",
            )
        })
    }
}

// --- what is offered -----------------------------------------------------------

/// One field of an event's `data`.
struct Field {
    name: &'static str,
    kind: &'static str,
    required: bool,
    about: &'static str,
}

const fn field(
    name: &'static str,
    kind: &'static str,
    required: bool,
    about: &'static str,
) -> Field {
    Field {
        name,
        kind,
        required,
        about,
    }
}

/// An event kind an app can subscribe to.
struct Offered {
    name: &'static str,
    description: &'static str,
    fields: &'static [Field],
}

const REPLY_FIELDS: &[Field] = &[
    field("replyRequestId", "string", true, "The reply request."),
    field("conversationId", "string", true, "Where it was asked."),
    field("messageId", "string", true, "The message that asks."),
    field(
        "threadId",
        "string",
        false,
        "The thread, when it was asked in one.",
    ),
    field(
        "generation",
        "integer",
        false,
        "Which asking of this request it is.",
    ),
    field(
        "followsRequestId",
        "string",
        false,
        "The request this one follows up.",
    ),
    field(
        "required",
        "boolean",
        false,
        "Whether an answer is expected.",
    ),
];

const MESSAGE_FIELDS: &[Field] = &[
    field("conversationId", "string", true, "Where the message is."),
    field("messageId", "string", true, "The message."),
];

/// The kinds offered, each addressed to one account (the catalogue's
/// `addressed`): the ones that wake it. Descriptions are read by the app's
/// model and by the person choosing what to watch.
const OFFERED: &[Offered] = &[
    Offered {
        name: "reply.requested",
        description: "The connected account was asked to reply in a conversation. The event \
            carries ids only: take the request with reply_claim, which returns what was asked, \
            and answer with reply_send.",
        fields: REPLY_FIELDS,
    },
    Offered {
        name: "reply.followup",
        description: "Someone followed up in a conversation where the connected account was \
            already asked to reply. Ids only: read the conversation with message_list.",
        fields: REPLY_FIELDS,
    },
    Offered {
        name: "reply.cancelled",
        description: "Someone stopped a reply the connected account was asked for: stop \
            working on it.",
        fields: REPLY_FIELDS,
    },
    Offered {
        name: "message.mentioned",
        description: "The connected account was mentioned in a message. Ids only: read the \
            conversation with message_list.",
        fields: MESSAGE_FIELDS,
    },
    Offered {
        name: "task.assigned",
        description: "A task was assigned to the connected account. Ids only: read it with \
            task_get.",
        fields: &[
            field("taskId", "string", true, "The task."),
            field(
                "assigneeId",
                "string",
                true,
                "The account it was assigned to.",
            ),
        ],
    },
    Offered {
        name: "task.delegated",
        description: "A task was handed to the connected account to work on. Ids only: read \
            it with task_get.",
        fields: &[
            field("taskId", "string", true, "The task."),
            field(
                "delegateId",
                "string",
                true,
                "The account it was handed to.",
            ),
        ],
    },
    Offered {
        name: "pull_request.checks_changed",
        description: "The checks of an open pull request linked to a task or run failed or \
            passed on its head, in a repository the connected account watches \
            (code_watch_set, kind pull_request_checks). A change of checks, not a finished \
            build: pending true means other checks were still running. It says what \
            happened and gives no right to merge, deploy or run anything again. Ids only: \
            read the pull request with pull_request_get.",
        fields: &[
            field("watchId", "string", true, "The watch this is for."),
            field("pullRequestId", "string", true, "The pull request."),
            field("repositoryId", "string", true, "Its repository."),
            field(
                "repository",
                "string",
                true,
                "The repository as its code host names it: owner/name.",
            ),
            field(
                "number",
                "integer",
                true,
                "The pull request's number there.",
            ),
            field(
                "headSha",
                "string",
                true,
                "The commit the checks ran on: the pull request's head when this was read.",
            ),
            field(
                "checks",
                "string",
                true,
                "failure or success: what the checks say together.",
            ),
            field(
                "pending",
                "boolean",
                true,
                "Some check on that head had not finished.",
            ),
            field(
                "taskId",
                "string",
                false,
                "The task the pull request is linked to, if any.",
            ),
            field(
                "agentRunId",
                "string",
                false,
                "The run the pull request came from, if any.",
            ),
        ],
    },
    Offered {
        name: "workflow_run.completed",
        description: "One run of a workflow the connected account watches ended \
            (code_watch_set, kind workflow_run). Sent once per attempt, after the server \
            read that attempt from the code host again; a re-run of the same commit is \
            another attempt and another event. It says what happened and gives no right to \
            merge, deploy or run anything again.",
        fields: &[
            field("watchId", "string", true, "The watch this is for."),
            field(
                "workflowRunId",
                "string",
                true,
                "This finished attempt, as the workspace keeps it.",
            ),
            field("repositoryId", "string", true, "Its repository."),
            field(
                "repository",
                "string",
                true,
                "The repository as its code host names it: owner/name.",
            ),
            field(
                "workflow",
                "string",
                true,
                "The workflow's file in the repository.",
            ),
            field(
                "hostRunId",
                "integer",
                true,
                "The code host's own number for the run.",
            ),
            field(
                "runAttempt",
                "integer",
                true,
                "Which try of that run this is, from 1.",
            ),
            field("headSha", "string", true, "The commit the run was for."),
            field(
                "conclusion",
                "string",
                true,
                "How it ended, in the code host's word: success, failure, cancelled, \
                 timed_out, action_required, neutral, skipped, stale or startup_failure.",
            ),
            field("url", "string", true, "The run's page on the code host."),
            field(
                "taskId",
                "string",
                false,
                "The task the watch names, if any.",
            ),
        ],
    },
];

fn offered(name: &str) -> Option<&'static Offered> {
    OFFERED.iter().find(|event| event.name == name)
}

/// The one filter every offered event takes.
/// `accounts` is the schema of `actAs`, where the subscriber's sign-in can
/// act as more than one account: the subscription is then for the one it
/// names, and must name one.
fn input_schema(accounts: Option<&Value>) -> Value {
    let mut schema = json!({
        "type": "object",
        "properties": {
            "spaceId": {
                "type": "string",
                "format": "uuid",
                "description": "Only events in this space (a project's id, as space_list \
                    gives it). Left out: everywhere the connected account can see.",
            },
        },
        "additionalProperties": false,
    });
    if let Some(accounts) = accounts {
        schema["properties"]["actAs"] = accounts.clone();
        schema["required"] = json!(["actAs"]);
    }
    schema
}

/// What the `data` of one event holds (`envelope::occurrence`): its own
/// ids, then where it happened, who it is for and why, and who acted.
/// Fields may be added, so the schema allows others.
fn payload_schema(event: &Offered) -> Value {
    let account = json!({
        "type": "object",
        "properties": {
            "accountId": { "type": "string" },
            "kind": {
                "type": "string",
                "description": "What kind of account it is. For display, never a permission.",
            },
        },
        "required": ["accountId"],
    });
    let mut properties = serde_json::Map::new();
    let mut required = Vec::new();
    for field in event.fields {
        properties.insert(
            field.name.to_owned(),
            json!({ "type": field.kind, "description": field.about }),
        );
        if field.required {
            required.push(field.name);
        }
    }
    properties.insert(
        "thing".to_owned(),
        json!({
            "type": "object",
            "description": "What the event is about.",
            "properties": { "kind": { "type": "string" }, "id": { "type": "string" } },
            "required": ["kind", "id"],
        }),
    );
    properties.insert(
        "spaceId".to_owned(),
        json!({ "type": "string", "description": "The space it happened in, if it has one." }),
    );
    properties.insert(
        "workspace".to_owned(),
        json!({
            "type": "object",
            "properties": {
                "id": { "type": "string" },
                "slug": { "type": ["string", "null"] },
            },
            "required": ["id"],
        }),
    );
    properties.insert(
        "recipient".to_owned(),
        json!({
            "type": "object",
            "description": "The account the event is for: the connected account.",
            "properties": { "accountId": { "type": "string" } },
            "required": ["accountId"],
        }),
    );
    properties.insert(
        "reason".to_owned(),
        json!({ "type": "string", "description": "Why the account is told." }),
    );
    let mut acted = account.clone();
    acted["description"] = json!("Who did it, when someone did.");
    properties.insert("actor".to_owned(), acted);
    let mut asked = account;
    asked["description"] = json!("Who it was done for, when not the actor.");
    properties.insert("requestedBy".to_owned(), asked);
    properties.insert(
        "chain".to_owned(),
        json!({
            "type": "object",
            "description": "What led to it: the chain it is part of, for wake_chain_get, and how \
                many accounts were woken on the way. 0 is what a person set going.",
            "properties": {
                "id": { "type": "string" },
                "depth": { "type": "integer" },
            },
            "required": ["id", "depth"],
        }),
    );
    required.extend(["workspace", "recipient", "reason"]);
    json!({
        "type": "object",
        "properties": properties,
        "required": required,
        "additionalProperties": true,
    })
}

/// `events/list`: what an app can subscribe to. The same for every caller:
/// each kind is addressed to the caller's own account, and what is posted
/// is decided per event.
pub fn list(params: Option<&Value>, accounts: Option<Value>) -> Result<Value, Refusal> {
    // One page, so no cursor is ever given out.
    if params
        .and_then(|params| params.get("cursor"))
        .is_some_and(|cursor| !cursor.is_null())
    {
        return Err(Refusal::invalid("That cursor is not one this server gave."));
    }
    let events = OFFERED
        .iter()
        .map(|event| {
            json!({
                "name": event.name,
                "description": event.description,
                "delivery": ["webhook"],
                "inputSchema": input_schema(accounts.as_ref()),
                "payloadSchema": payload_schema(event),
            })
        })
        .collect::<Vec<_>>();
    Ok(json!({ "events": events }))
}

// --- what a call asks ------------------------------------------------------------

/// What a subscribe or unsubscribe names, checked.
struct Asked {
    event: &'static Offered,
    space: Option<Uuid>,
    /// The callback, as parsed (so two spellings of one address are one).
    url: String,
}

impl Asked {
    fn parse(state: &AppState, params: Option<&Value>) -> Result<Self, Refusal> {
        let params = params
            .and_then(Value::as_object)
            .ok_or_else(|| Refusal::invalid("Send name, arguments and delivery."))?;
        let name = params
            .get("name")
            .and_then(Value::as_str)
            .ok_or_else(|| Refusal::invalid("name: the event to subscribe to."))?;
        let event = offered(name).ok_or_else(|| Refusal::unknown_event(name))?;
        let space = match params.get("arguments") {
            None | Some(Value::Null) => None,
            Some(Value::Object(arguments)) => {
                if let Some(other) = arguments.keys().find(|key| key.as_str() != "spaceId") {
                    return Err(Refusal::invalid(format!(
                        "arguments: \"{}\" is not a filter. The only one is spaceId.",
                        other.chars().take(40).collect::<String>()
                    )));
                }
                match arguments.get("spaceId") {
                    None => None,
                    Some(value) => Some(
                        value
                            .as_str()
                            .and_then(|text| Uuid::parse_str(text).ok())
                            .ok_or_else(|| {
                                Refusal::invalid("arguments.spaceId: a space's id (a UUID).")
                            })?,
                    ),
                }
            }
            Some(_) => return Err(Refusal::invalid("arguments: an object.")),
        };
        let delivery = params
            .get("delivery")
            .and_then(Value::as_object)
            .ok_or_else(|| Refusal::invalid("delivery: where to post events (mode, url)."))?;
        match delivery.get("mode") {
            None => {}
            Some(Value::String(mode)) if mode == "webhook" => {}
            Some(other) => {
                return Err(Refusal {
                    code: code::UNSUPPORTED,
                    message: "Events are delivered by webhook only.".to_owned(),
                    data: Some(json!({ "feature": "deliveryMode", "value": other })),
                });
            }
        }
        let url = delivery
            .get("url")
            .and_then(Value::as_str)
            .filter(|url| url.len() <= 500)
            .and_then(|url| {
                crate::outbound::validate_webhook_url(url, &state.config.webhook_trusted_origins)
                    .ok()
            })
            .ok_or_else(|| {
                Refusal::invalid(
                    "delivery.url: a public https address of at most 500 characters, with no \
                     sign-in in it and no fragment.",
                )
            })?;
        Ok(Self {
            event,
            space,
            url: url.to_string(),
        })
    }

    /// The arguments in canonical JSON: keys in order, the id in its one
    /// spelling, so the same filter is the same subscription however the
    /// app wrote it.
    fn canonical_arguments(&self) -> String {
        match self.space {
            Some(space) => format!("{{\"spaceId\":\"{space}\"}}"),
            None => "{}".to_owned(),
        }
    }
}

/// The secret a subscribe brings: `whsec_` and the base64 of 24 to 64
/// bytes, as Standard Webhooks has it.
fn secret_of(params: Option<&Value>) -> Result<&str, Refusal> {
    params
        .and_then(|params| params.get("delivery"))
        .and_then(|delivery| delivery.get("secret"))
        .and_then(Value::as_str)
        .filter(|secret| {
            sign::standard_key_length(secret).is_some_and(|length| (24..=64).contains(&length))
        })
        .ok_or_else(|| {
            Refusal::invalid(
                "delivery.secret: whsec_ followed by the base64 of 24 to 64 random bytes.",
            )
        })
}

/// How long the subscription is given, in seconds: the server's default
/// when the app names no time, what it asks for within the least and the
/// most, and the most when it asks for no end (none is given without one).
fn lifetime_of(params: Option<&Value>) -> Result<f64, Refusal> {
    match params.and_then(|params| params.get("ttlMs")) {
        None => Ok(DEFAULT_LIFETIME_SECONDS),
        Some(Value::Null) => Ok(MAX_LIFETIME_SECONDS),
        Some(asked) => asked
            .as_f64()
            .filter(|milliseconds| milliseconds.is_finite() && *milliseconds > 0.0)
            .map(|milliseconds| {
                (milliseconds / 1000.0).clamp(MIN_LIFETIME_SECONDS, MAX_LIFETIME_SECONDS)
            })
            .ok_or_else(|| Refusal::invalid("ttlMs: a number of milliseconds above 0, or null.")),
    }
}

/// The id the app knows the subscription by: derived from who subscribes
/// (the account and what it signed in through), where to, which event and
/// its filter. The same call always names the same subscription, and no
/// one else's call can name it. It routes posts and opens nothing: no
/// method takes it.
fn key_of(who: &Subscriber, asked: &Asked) -> Result<String, Refusal> {
    let through = who.through()?;
    let mut digest = Sha256::new();
    for part in [
        who.caller.account_id.to_string().as_str(),
        through.to_string().as_str(),
        asked.url.as_str(),
        asked.event.name,
        asked.canonical_arguments().as_str(),
    ] {
        // Length first, so no two lists of parts run together the same.
        digest.update((part.len() as u64).to_be_bytes());
        digest.update(part.as_bytes());
    }
    let digest = hex::encode(digest.finalize());
    Ok(format!("sub_{}", &digest[..32]))
}

// --- subscribe ---------------------------------------------------------------------

/// `events/subscribe`: make the subscription, or renew the one the same
/// call made before (a new end, the secret replaced if it changed, pushes
/// turned back on). A callback is posted a challenge first unless it
/// echoed one for this subscriber within the day; nothing is open in the
/// database while it answers.
pub async fn subscribe(
    state: &AppState,
    who: &Subscriber,
    params: Option<&Value>,
) -> Result<Value, Refusal> {
    let asked = Asked::parse(state, params)?;
    let secret = secret_of(params)?;
    let lifetime = lifetime_of(params)?;
    let key = key_of(who, &asked)?;
    // A cursor is never given out, so one that is presented can't be
    // resumed from: the subscription starts now, and says so.
    let truncated = params
        .and_then(|params| params.get("cursor"))
        .is_some_and(|cursor| !cursor.is_null());

    let mut transaction = crate::db::scoped_tx(&state.pool).await?;
    let space = allowed_space(&mut transaction, &who.caller, asked.space).await?;
    let home = home_workspace(&mut transaction, who.caller.account_id)
        .await?
        .ok_or_else(|| Refusal::forbidden("This account is in no workspace."))?;
    // Refused here before the callback is troubled; held to again, under
    // the subscriber's lock, where the subscription is written.
    if find(&mut transaction, &key, false).await?.is_none() {
        room_for_one_more(&mut transaction, who).await?;
    }
    let verified_at = sqlx::query_scalar::<_, Option<DateTime<Utc>>>(
        "SELECT max(callback_verified_at) FROM agent_connections \
         WHERE account_id = $1 AND webhook_url = $2 \
           AND via_grant_id IS NOT DISTINCT FROM $3 \
           AND via_credential_id IS NOT DISTINCT FROM $4 \
           AND callback_verified_at > now() - make_interval(secs => $5)",
    )
    .bind(who.caller.account_id)
    .bind(&asked.url)
    .bind(who.grant_id)
    .bind(who.credential_id)
    .bind(VERIFIED_FOR_SECONDS)
    .fetch_one(&mut *transaction)
    .await?;
    transaction.commit().await?;

    // `None` once it has just echoed a challenge: the write stamps it now.
    let verified_at = match verified_at {
        Some(at) => Some(at),
        None => {
            challenge(state, &asked.url, secret, &key).await?;
            None
        }
    };

    let mut transaction = crate::db::scoped_tx(&state.pool).await?;
    // One subscriber's new subscriptions are written one at a time, so two
    // calls that both saw room can't both take the last place.
    sqlx::query("SELECT pg_advisory_xact_lock(hashtextextended($1, 0))")
        .bind(format!(
            "mcp-events.subscriber:{}:{}",
            who.caller.account_id,
            who.through()?
        ))
        .execute(&mut *transaction)
        .await?;
    if find(&mut transaction, &key, false).await?.is_none() {
        room_for_one_more(&mut transaction, who).await?;
    }
    let name = format!("{}: {}", who.client_name.trim(), asked.event.name)
        .trim_start_matches(": ")
        .chars()
        .take(80)
        .collect::<String>();
    let made = sqlx::query_scalar::<_, Uuid>(
        r#"
        INSERT INTO agent_connections (
            id, home_workspace_id, account_id, reaches_all, name, webhook_url,
            push_cursor, read_cursor, created_by_account_id, made_through_app,
            via_grant_id, via_credential_id, subscription_key, expires_at,
            callback_verified_at
        )
        SELECT $1, $2, $3, true, $4, $5, next_position - 1, next_position - 1, $3, $6,
               $7, $8, $9, now() + make_interval(secs => $10), COALESCE($11, now())
        FROM event_position_counter
        ON CONFLICT (subscription_key) WHERE subscription_key IS NOT NULL AND state <> 'removed'
        DO NOTHING
        RETURNING id
        "#,
    )
    .bind(Uuid::now_v7())
    .bind(home)
    .bind(who.caller.account_id)
    .bind(&name)
    .bind(&asked.url)
    .bind(who.caller.limits.is_some())
    .bind(who.grant_id)
    .bind(who.credential_id)
    .bind(&key)
    .bind(lifetime)
    .bind(verified_at)
    .fetch_optional(&mut *transaction)
    .await?;
    let mut subscription = find(&mut transaction, &key, true)
        .await?
        .ok_or(AppError::Internal("the subscription just written"))?;
    if made.is_none() {
        // A renewal: a new end, and pushes that had stopped start again
        // (the callback has just been heard from, or was within the day).
        // It stands on the sign-in that renews it. R59: an app that acts
        // as an agent again after the agent's token was rotated comes with
        // another credential for it; the subscription then starts again
        // from here instead of catching up: what was queued for the old
        // credential is given up, and the cursor moves to now. (A tidy
        // restart, not a boundary: the app can read the agent's inbox for
        // that time once it acts as it again.)
        if subscription.via_credential_id != who.credential_id {
            connections::skip_pending(&mut transaction, subscription.id).await?;
        }
        subscription = sqlx::query_as::<_, Connection>(&format!(
            r#"
            UPDATE agent_connections connection
            SET expires_at = now() + make_interval(secs => $2), name = $3,
                made_through_app = made_through_app OR $4,
                callback_verified_at = GREATEST(callback_verified_at, COALESCE($5, now())),
                state = 'active', disabled_reason = NULL, consecutive_failures = 0,
                first_failure_at = NULL, last_error = NULL,
                via_grant_id = $6, via_credential_id = $7,
                push_cursor = CASE WHEN connection.via_credential_id IS DISTINCT FROM $7
                                   THEN counter.next_position - 1 ELSE push_cursor END,
                read_cursor = CASE WHEN connection.via_credential_id IS DISTINCT FROM $7
                                   THEN counter.next_position - 1 ELSE read_cursor END,
                version = version + 1, updated_at = now()
            FROM event_position_counter counter
            WHERE connection.id = $1
            RETURNING {}
            "#,
            connections::COLUMNS
        ))
        .bind(subscription.id)
        .bind(lifetime)
        .bind(&name)
        .bind(who.caller.limits.is_some())
        .bind(verified_at)
        .bind(who.grant_id)
        .bind(who.credential_id)
        .fetch_one(&mut *transaction)
        .await?;
    }
    // The secret is the app's: kept as given, and replaced when a renewal
    // brings another, the old one signing beside it for a few minutes.
    let kept = push::signing_secrets(&mut transaction, state, subscription.id).await?;
    match kept.first() {
        Some(active) if bool::from(active.as_bytes().ct_eq(secret.as_bytes())) => {}
        Some(_) => {
            connections::keep_signing_secret(
                &mut transaction,
                &state.config,
                &subscription,
                secret,
                Some(SECRET_OVERLAP_SECONDS),
            )
            .await?;
        }
        None => {
            connections::keep_signing_secret(
                &mut transaction,
                &state.config,
                &subscription,
                secret,
                None,
            )
            .await?;
        }
    }
    // It hears the one kind it names, where it names it, and nothing else.
    sqlx::query("DELETE FROM event_subscriptions WHERE connection_id = $1")
        .bind(subscription.id)
        .execute(&mut *transaction)
        .await?;
    sqlx::query(
        r#"
        INSERT INTO event_subscriptions (
            id, connection_id, kinds, space_ids, includes_dms, echoes, min_reason, exact,
            set_by_account_id
        ) VALUES ($1, $2, $3, $4, true, false, 'addressed', true, $5)
        "#,
    )
    .bind(Uuid::now_v7())
    .bind(subscription.id)
    .bind(vec![asked.event.name.to_owned()])
    .bind(space.map(|space| vec![space]))
    .bind(who.caller.account_id)
    .execute(&mut *transaction)
    .await?;
    connections::changed(&mut transaction, &subscription).await?;
    transaction.commit().await?;

    Ok(json!({
        "id": key,
        "refreshBefore": subscription
            .expires_at
            .map(|at| at.to_rfc3339_opts(chrono::SecondsFormat::Secs, true)),
        "cursor": null,
        "truncated": truncated,
    }))
}

/// `events/unsubscribe`: end the subscription the same call made. One that
/// isn't there (never made, lapsed, already ended) is ended all the same.
pub async fn unsubscribe(
    state: &AppState,
    who: &Subscriber,
    params: Option<&Value>,
) -> Result<Value, Refusal> {
    let asked = Asked::parse(state, params)?;
    let key = key_of(who, &asked)?;
    let mut transaction = crate::db::scoped_tx(&state.pool).await?;
    if let Some(subscription) = find(&mut transaction, &key, true).await? {
        connections::end_subscription(&mut transaction, &subscription).await?;
    }
    transaction.commit().await?;
    Ok(json!({}))
}

/// Refuses when this subscriber already holds as many live subscriptions
/// as one may. Counted as a subscription is keyed (`key_of`): by the app
/// it came through when there is one, whichever credential that app
/// carried for the account at the time, so one renewed onto a newer
/// credential was already counted.
async fn room_for_one_more(
    connection: &mut sqlx::PgConnection,
    who: &Subscriber,
) -> Result<(), Refusal> {
    let held = sqlx::query_scalar::<_, i64>(
        "SELECT count(*) FROM agent_connections \
         WHERE account_id = $1 AND subscription_key IS NOT NULL AND state <> 'removed' \
           AND via_grant_id IS NOT DISTINCT FROM $2 \
           AND ($2::uuid IS NOT NULL OR via_credential_id IS NOT DISTINCT FROM $3)",
    )
    .bind(who.caller.account_id)
    .bind(who.grant_id)
    .bind(who.credential_id)
    .fetch_one(&mut *connection)
    .await?;
    if held >= MAX_SUBSCRIPTIONS {
        return Err(Refusal {
            code: code::RESOURCE_EXHAUSTED,
            message: format!(
                "This app already holds {MAX_SUBSCRIPTIONS} event subscriptions. \
                 Unsubscribe from one first."
            ),
            data: Some(json!({ "limit": "subscriptions", "max": MAX_SUBSCRIPTIONS })),
        });
    }
    Ok(())
}

/// The live subscription with this id, if there is one.
async fn find(
    connection: &mut sqlx::PgConnection,
    key: &str,
    lock: bool,
) -> Result<Option<Connection>, AppError> {
    Ok(sqlx::query_as::<_, Connection>(&format!(
        "SELECT {} FROM agent_connections \
         WHERE subscription_key = $1 AND state <> 'removed'{}",
        connections::COLUMNS,
        if lock { " FOR UPDATE" } else { "" }
    ))
    .bind(key)
    .fetch_optional(&mut *connection)
    .await?)
}

/// The workspace the account joined first, where the subscription's secret
/// is kept (as for the account's default connection).
async fn home_workspace(
    connection: &mut sqlx::PgConnection,
    account: Uuid,
) -> Result<Option<Uuid>, AppError> {
    Ok(sqlx::query_scalar::<_, Uuid>(
        "SELECT organization_id FROM organization_memberships \
         WHERE actor_id = $1 AND enabled ORDER BY created_at, organization_id LIMIT 1",
    )
    .bind(account)
    .fetch_optional(&mut *connection)
    .await?)
}

/// The space the subscription is kept to: the one asked for, which the
/// caller must be able to see (through this credential, within its app's
/// limit), or the one space an older credential stays in. A space that
/// isn't there and one the caller can't see are refused alike.
async fn allowed_space(
    connection: &mut sqlx::PgConnection,
    caller: &Caller,
    asked: Option<Uuid>,
) -> Result<Option<Uuid>, Refusal> {
    let space = match (caller.confined_space, asked) {
        (Some(confined), Some(asked)) if asked != confined => {
            return Err(Refusal::forbidden(
                "This credential works in one space, and that is not it.",
            ));
        }
        (Some(confined), _) => Some(confined),
        (None, asked) => asked,
    };
    let target = match space {
        Some(space) => access::Target::Space(space),
        None => access::Target::Account,
    };
    if access::check(connection, caller, access::Need::SEE, target)
        .await?
        .is_err()
    {
        return Err(Refusal::forbidden(match space {
            Some(_) => "There is no such space, or this account can't see it.",
            None => "This credential can't read.",
        }));
    }
    Ok(space)
}

/// Posts the callback a signed, single-use challenge and requires it back:
/// only an address that echoes it is ever posted events, so nobody can
/// point a subscription at an address that didn't ask for it.
async fn challenge(state: &AppState, url: &str, secret: &str, key: &str) -> Result<(), Refusal> {
    let nonce = sign::new_secret().trim_start_matches("whsec_").to_owned();
    let body = json!({ "type": "verification", "challenge": nonce }).to_string();
    let answer = push::post_to_callback(
        url,
        secret,
        key,
        &format!("msg_verification_{}", Uuid::now_v7().simple()),
        &body,
        &state.config.webhook_trusted_origins,
        CHALLENGE_ANSWER_BYTES,
    )
    .await
    .map_err(|why| match why {
        push::TIMED_OUT => Refusal::callback("timeout", "The callback took too long to answer."),
        _ => Refusal::callback("connection_refused", "The callback could not be reached."),
    })?;
    match answer.status {
        200..=299 => {}
        400..=499 => {
            return Err(Refusal::callback(
                "http_4xx",
                "The callback refused the verification request.",
            ));
        }
        500..=599 => {
            return Err(Refusal::callback(
                "http_5xx",
                "The callback failed on the verification request.",
            ));
        }
        // A redirect is not followed, and is no answer.
        _ => {
            return Err(Refusal::callback(
                "challenge_failed",
                "The callback did not answer the verification request itself.",
            ));
        }
    }
    let echoed = serde_json::from_slice::<Value>(&answer.body)
        .ok()
        .and_then(|answer| {
            answer
                .get("challenge")
                .and_then(Value::as_str)
                .map(str::to_owned)
        })
        .is_some_and(|echoed| bool::from(echoed.as_bytes().ct_eq(nonce.as_bytes())));
    if !echoed {
        return Err(Refusal::callback(
            "challenge_failed",
            "The callback did not echo the challenge.",
        ));
    }
    Ok(())
}

/// The kinds offered, for the catalogue's own checks.
pub fn offered_kinds() -> Vec<&'static str> {
    OFFERED.iter().map(|event| event.name).collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Only wake-ups are offered: every kind is in the catalogue and is
    /// addressed to one account, so a subscription never widens what an
    /// account hears.
    #[test]
    fn every_offered_kind_is_addressed_to_one_account() {
        for name in offered_kinds() {
            let entry = crate::delivery::catalogue::get(name)
                .unwrap_or_else(|| panic!("{name} is not a deliverable kind"));
            assert!(entry.addressed, "{name} is not addressed to one account");
        }
    }

    #[test]
    fn a_lifetime_is_kept_within_the_least_and_the_most() {
        let of = |params: Value| lifetime_of(Some(&params)).ok();
        assert_eq!(of(json!({})), Some(DEFAULT_LIFETIME_SECONDS));
        // No end is never given: the most instead.
        assert_eq!(of(json!({ "ttlMs": null })), Some(MAX_LIFETIME_SECONDS));
        assert_eq!(of(json!({ "ttlMs": 3_600_000 })), Some(3600.0));
        assert_eq!(of(json!({ "ttlMs": 1 })), Some(MIN_LIFETIME_SECONDS));
        assert_eq!(of(json!({ "ttlMs": 1e18 })), Some(MAX_LIFETIME_SECONDS));
        for bad in [json!(0), json!(-5), json!("1h"), json!(true)] {
            assert_eq!(of(json!({ "ttlMs": bad })), None);
        }
    }

    #[test]
    fn a_secret_must_be_whsec_and_24_to_64_bytes() {
        use base64::{Engine as _, engine::general_purpose::STANDARD};
        let with = |bytes: usize| json!({ "delivery": { "secret": format!("whsec_{}", STANDARD.encode(vec![7_u8; bytes])) } });
        assert!(secret_of(Some(&with(24))).is_ok());
        assert!(secret_of(Some(&with(32))).is_ok());
        assert!(secret_of(Some(&with(64))).is_ok());
        assert!(secret_of(Some(&with(23))).is_err());
        assert!(secret_of(Some(&with(65))).is_err());
        for bad in [
            "",
            "whsec_",
            "whsec_not base64!",
            "c2VjcmV0c2VjcmV0c2VjcmV0c2VjcmV0",
        ] {
            assert!(
                secret_of(Some(&json!({ "delivery": { "secret": bad } }))).is_err(),
                "accepted {bad:?}"
            );
        }
        assert!(secret_of(Some(&json!({ "delivery": {} }))).is_err());
    }

    /// The schema each event publishes names its own required ids, and the
    /// three facts every event carries.
    #[test]
    fn every_event_publishes_its_schemas() {
        let listed = list(None, None).expect("list");
        let events = listed["events"].as_array().expect("events");
        assert_eq!(events.len(), OFFERED.len());
        for event in events {
            assert_eq!(event["delivery"], json!(["webhook"]));
            assert_eq!(event["inputSchema"]["additionalProperties"], json!(false));
            let required = event["payloadSchema"]["required"]
                .as_array()
                .expect("required");
            for fact in ["workspace", "recipient", "reason"] {
                assert!(required.contains(&json!(fact)), "{fact} in {event}");
            }
            for name in required {
                assert!(
                    event["payloadSchema"]["properties"]
                        .get(name.as_str().expect("name"))
                        .is_some(),
                    "{name} is required and not described"
                );
            }
        }
        assert!(list(Some(&json!({ "cursor": "x" })), None).is_err());
    }
}
