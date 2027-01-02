//! The envelope (A2 3.4), the same in every transport: for a webhook it is
//! the Standard Webhooks body. It carries ids, kinds and the names needed to
//! route, never message text, page bodies or file contents: the agent reads
//! those with its own access.

use std::collections::HashMap;

use serde_json::{Map, Value, json};
use sqlx::PgConnection;
use uuid::Uuid;

use super::{connections::Connection, cursor, read::Delivered, reason::Reason};
use crate::error::AppError;

/// The id an event goes by outside: `evt_<uuid>`.
pub fn event_id(id: Uuid) -> String {
    format!("evt_{id}")
}

/// Names the envelopes of one batch need, read once for the batch.
#[derive(Debug, Default)]
pub struct Lookups {
    workspaces: HashMap<Uuid, String>,
    accounts: HashMap<Uuid, String>,
    /// What each `message.reacted` event's account has on its message now.
    reactions: HashMap<(Uuid, Uuid), Vec<Value>>,
}

/// The message a `message.reacted` event is about, and who reacted.
fn reacted(event: &crate::events::LoggedEvent) -> Option<(Uuid, Uuid)> {
    (event.event_type == crate::events::catalog::MESSAGE_REACTED.name)
        .then_some(event.thing_id.zip(event.actor_account_id))
        .flatten()
}

impl Lookups {
    pub async fn for_batch(
        connection: &mut PgConnection,
        delivered: &[Delivered],
    ) -> Result<Self, AppError> {
        // A read that found nothing (every wake-up of a connection the new
        // events aren't for) asks the database nothing here.
        if delivered.is_empty() {
            return Ok(Self::default());
        }
        let mut workspaces = delivered
            .iter()
            .map(|item| item.event.workspace_id)
            .collect::<Vec<_>>();
        workspaces.sort_unstable();
        workspaces.dedup();
        let mut accounts = delivered
            .iter()
            .flat_map(|item| {
                [
                    item.event.actor_account_id,
                    item.event.requested_by_account_id,
                ]
            })
            .flatten()
            .collect::<Vec<_>>();
        accounts.sort_unstable();
        accounts.dedup();
        let workspaces = sqlx::query_as::<_, (Uuid, String)>(
            "SELECT id, slug FROM organizations WHERE id = ANY($1)",
        )
        .bind(&workspaces)
        .fetch_all(&mut *connection)
        .await?
        .into_iter()
        .collect();
        let accounts = sqlx::query_as::<_, (Uuid, String)>(
            "SELECT id, account_kind FROM actors WHERE id = ANY($1)",
        )
        .bind(&accounts)
        .fetch_all(&mut *connection)
        .await?
        .into_iter()
        .collect();
        let reacted = delivered
            .iter()
            .filter_map(|item| reacted(&item.event))
            .collect::<Vec<_>>();
        Ok(Self {
            workspaces,
            accounts,
            reactions: crate::reactions::given(connection, &reacted).await?,
        })
    }
}

/// The envelope of one delivered event. `held` is where events held for a
/// paused recipient start, if any were held before this one: the event's
/// own cursor keeps it, so a reader that goes on from any event still gets
/// them once it is resumed.
pub fn envelope(
    item: &Delivered,
    delivery: &Connection,
    lookups: &Lookups,
    held: Option<cursor::Held>,
) -> Value {
    let event = &item.event;
    let account = |id: Uuid| {
        json!({
            "accountId": id,
            // For display and routing only, never a permission.
            "kind": lookups.accounts.get(&id).map_or("person", String::as_str),
        })
    };
    let mut body = json!({
        "type": event.event_type,
        "timestamp": event.created_at.to_rfc3339_opts(chrono::SecondsFormat::Millis, true),
        "id": event_id(event.id),
        "cursor": cursor::encode_place(
            &delivery.cursor_key,
            delivery.id,
            cursor::Place {
                after: event.position,
                held,
            },
        ),
        "workspace": {
            "id": event.workspace_id,
            "slug": lookups.workspaces.get(&event.workspace_id),
        },
        "recipient": { "accountId": delivery.account_id },
        "reason": item.reason.key(),
        "actor": event.actor_account_id.map(account),
        "requestedBy": event.requested_by_account_id.map(account),
        "data": data(item, lookups),
    });
    if item.reason == Reason::Own {
        body["self"] = Value::Bool(true);
    }
    if let Some(chain) = chain(event) {
        body["chain"] = chain;
    }
    body
}

/// What led to the event (AWD-394): the chain it is part of, as
/// wake_chain_get reads it, and how many accounts were woken on the way,
/// 0 for what a person set going. Nothing for an event from before it was
/// kept.
fn chain(event: &crate::events::LoggedEvent) -> Option<Value> {
    event
        .chain_id
        .map(|id| json!({ "id": id, "depth": event.chain_depth.unwrap_or(0) }))
}

/// What the event is about: its payload (ids and small values only, by the
/// log's rule) with where it happened.
fn data(item: &Delivered, lookups: &Lookups) -> Value {
    let event = &item.event;
    let mut data = match &event.payload {
        Value::Object(map) => map.clone(),
        _ => Map::new(),
    };
    if let (Some(id), Some(kind)) = (event.thing_id, event.thing_kind.as_deref()) {
        data.entry("thing")
            .or_insert_with(|| json!({ "kind": kind, "id": id }));
    }
    if let Some(space) = event.space_id {
        data.entry("spaceId").or_insert(json!(space));
    }
    if let Some(conversation) = event.conversation_id {
        data.entry("conversationId").or_insert(json!(conversation));
    }
    if !event.changes.is_empty() {
        data.entry("changes").or_insert(json!(event.changes));
    }
    if let Some(version) = event.thing_version {
        data.entry("version").or_insert(json!(version));
    }
    if let Some(reactions) = reacted(event).and_then(|by| lookups.reactions.get(&by)) {
        data.insert("reactions".to_owned(), json!(reactions));
    }
    Value::Object(data)
}

/// What an app's event subscription is posted for one event: the events
/// protocol's body (`mcp_events`), whose `data` holds everything the
/// workspace says. It is the envelope's `data` with what the envelope
/// carries beside it (which workspace, who it is for and why, who acted),
/// so both bodies say the same thing; like the envelope it carries ids,
/// never text. `cursor` is null: these events are not replayed, and what
/// was missed is read with the account's own access.
pub fn occurrence(item: &Delivered, delivery: &Connection, lookups: &Lookups) -> Value {
    let event = &item.event;
    let account = |id: Uuid| {
        json!({
            "accountId": id,
            // For display and routing only, never a permission.
            "kind": lookups.accounts.get(&id).map_or("person", String::as_str),
        })
    };
    let mut about = match data(item, lookups) {
        Value::Object(map) => map,
        _ => Map::new(),
    };
    // A field the event leaves empty is left out, so every field present
    // has the type the event's schema names.
    about.retain(|_, value| !value.is_null());
    about.insert(
        "workspace".to_owned(),
        json!({
            "id": event.workspace_id,
            "slug": lookups.workspaces.get(&event.workspace_id),
        }),
    );
    about.insert(
        "recipient".to_owned(),
        json!({ "accountId": delivery.account_id }),
    );
    about.insert("reason".to_owned(), json!(item.reason.key()));
    if let Some(actor) = event.actor_account_id {
        about.insert("actor".to_owned(), account(actor));
    }
    if let Some(requester) = event.requested_by_account_id {
        about.insert("requestedBy".to_owned(), account(requester));
    }
    if let Some(chain) = chain(event) {
        about.insert("chain".to_owned(), chain);
    }
    json!({
        "eventId": event_id(event.id),
        "name": event.event_type,
        "timestamp": event.created_at.to_rfc3339_opts(chrono::SecondsFormat::Millis, true),
        "data": about,
        "cursor": null,
    })
}
