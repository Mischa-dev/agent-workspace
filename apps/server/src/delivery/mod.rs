//! Delivery (A2): telling accounts what happened, from the event log.
//!
//! An account is told through its connections (`connections`). What a
//! connection hears is read from the log with one function (`read`), which
//! re-checks access per event, so every transport agrees: a poll or
//! long-poll (`GET /api/v1/events`, or the `event_list` operation), a
//! stream (the same address with `Accept: text/event-stream`), or a webhook
//! push (`push`). One cursor (`cursor`) works for all of them and for every
//! workspace the connection reaches. What can be heard is the catalogue
//! (`catalogue`), and every event says why the account hears it
//! (`reason`). Envelopes carry ids, never content (`envelope`). An app
//! that speaks the MCP events extension sets up its own webhook
//! subscriptions over the MCP endpoint (`mcp_events`).

pub mod catalogue;
pub mod connections;
pub mod consent;
pub mod cursor;
pub mod envelope;
pub mod http;
pub mod mcp_events;
pub mod ops;
pub mod push;
pub mod read;
pub mod reason;
pub mod sign;

use rmcp::schemars::{self, JsonSchema};
use std::time::Duration;

use serde::Serialize;
use serde_json::Value;
use uuid::Uuid;

use crate::{AppState, access::Caller, error::AppError};

/// How long a long-poll may wait.
pub const MAX_WAIT: Duration = Duration::from_secs(30);

/// How long one read goes on through a stretch of the log that holds
/// nothing for the connection before it answers with an empty page and a
/// cursor. A connection that comes back after a busy week would otherwise
/// be handed an empty page for every 500 events (`read::SCAN`) it missed.
const READ_ON: Duration = Duration::from_secs(2);

/// One read for a caller.
#[derive(Clone, Debug, Serialize, JsonSchema)]
#[serde(rename_all = "camelCase")]
pub struct Page {
    /// The events, oldest first, each in the envelope every transport uses.
    #[schemars(with = "Vec<serde_json::Map<String, Value>>")]
    pub events: Vec<Value>,
    /// Pass it back as `cursor` to read on from here.
    pub next_cursor: String,
    /// More are waiting: read again now.
    pub has_more: bool,
    /// The connection read through.
    #[schemars(with = "String")]
    pub connection_id: Uuid,
}

/// A read of a caller's connection: after `cursor` (else where it last
/// read), up to `limit` events, waiting up to `wait` for the first. No
/// transaction is held while it waits.
pub async fn poll(
    state: &AppState,
    caller: &Caller,
    named: Option<Uuid>,
    cursor: Option<&str>,
    limit: i64,
    wait: Duration,
) -> Result<Page, AppError> {
    let wait = wait.min(MAX_WAIT);
    let started = tokio::time::Instant::now();
    let (delivery, mut place) = crate::db::scoped_one(&state.pool, async |connection| {
        let delivery = connections::for_caller(connection, caller, named).await?;
        let kept_from = oldest(connection).await? - 1;
        let place = match cursor.map(str::trim).filter(|cursor| !cursor.is_empty()) {
            Some(cursor) => {
                let mut place = cursor::decode_place(&delivery.cursor_key, delivery.id, cursor)
                    .ok_or(AppError::Validation("cursor"))?;
                // A2.10: once the pauses that held events change (one is
                // resumed, even while another stays), the read goes back to
                // where they start: what is no longer held comes now, what
                // still is is held again, and what passed meanwhile comes
                // again once.
                if let Some(held) = place.held
                    && cursor::paused_fingerprint(
                        &crate::statuses::paused_in(connection, delivery.account_id).await?,
                    ) != held.paused
                {
                    place = cursor::Place {
                        after: held.at,
                        held: None,
                    };
                }
                let after = place.after;
                if after < kept_from {
                    return Err(AppError::Conflict(
                        "cursor_expired",
                        "This cursor is older than the events kept. Call briefing_get to catch up, then read without a cursor.",
                    ));
                }
                connections::mark_read(
                    connection,
                    delivery.id,
                    place.held.map_or(after, |held| held.at),
                )
                    .await?;
                place
            }
            // Where it last read, unless those events are gone: then from
            // the oldest kept, which is where a read without a cursor
            // recovers after `cursor_expired`.
            None if delivery.read_cursor < kept_from => {
                connections::mark_read(connection, delivery.id, kept_from).await?;
                cursor::Place {
                    after: kept_from,
                    held: None,
                }
            }
            None => cursor::Place {
                after: delivery.read_cursor,
                held: None,
            },
        };
        Ok::<_, AppError>((delivery, place))
    })
    .await?;
    let deadline = tokio::time::Instant::now() + wait;
    // Subscribed before the first read, so a position given out after a
    // read found nothing still wakes this one.
    let mut moved = state.realtime.log_moved().subscribe();
    loop {
        // One snapshot for a look. The cursor moves past every event the
        // scan judged, so each must be judged by the reach and the
        // subscriptions of the moment the scan saw it in: statement by
        // statement, a subscription saved just after this look read them,
        // and an event for it sequenced just before the scan, would be
        // passed under the old subscription and never heard.
        let mut snapshot = crate::db::scoped_snapshot(&state.pool).await?;
        let connection = &mut *snapshot;
        let scope = read::Scope {
            recipient: delivery.account_id,
            workspaces: connections::reach(connection, &delivery).await?,
            space: caller.confined_space,
            limits: caller.limits.clone(),
            start_call: delivery.is_call().then_some(delivery.id),
        };
        let subscriptions = connections::subscriptions(connection, &delivery).await?;
        let batch =
            read::read_batch(connection, &subscriptions, &scope, place.after, limit).await?;
        let lookups = envelope::Lookups::for_batch(connection, &batch.delivered).await?;
        snapshot.commit().await?;
        let now = tokio::time::Instant::now();
        let found = batch.held.map(|at| cursor::Held {
            at,
            paused: batch.paused,
        });
        // Nothing for this connection in what was scanned, and more log
        // behind it: read on from there, as the caller would with the
        // cursor of an empty page.
        if batch.delivered.is_empty() && batch.has_more && now - started < READ_ON {
            place = cursor::Place {
                after: batch.next,
                held: place.held.or(found),
            };
            continue;
        }
        if !batch.delivered.is_empty() || batch.has_more || now >= deadline {
            // Each event's own cursor keeps what was held before it.
            let held_before =
                |position: i64| place.held.or(found.filter(|held| held.at < position));
            return Ok(Page {
                events: batch
                    .delivered
                    .iter()
                    .map(|item| {
                        envelope::envelope(
                            item,
                            &delivery,
                            &lookups,
                            held_before(item.event.position),
                        )
                    })
                    .collect(),
                next_cursor: cursor::encode_place(
                    &delivery.cursor_key,
                    delivery.id,
                    cursor::Place {
                        after: batch.next,
                        held: place.held.or(found),
                    },
                ),
                has_more: batch.has_more,
                connection_id: delivery.id,
            });
        }
        // Nothing yet: wait for the log to move, holding no transaction.
        // The wake listener says when; without one (or if a wake is lost)
        // the waiters on this instance share a look at the head.
        //
        // What was scanned had nothing for this connection, so the next
        // look starts after it, as the caller's next read would with this
        // read's cursor. Starting where the wait began, every wake-up read
        // again all that had happened since, facts and all: the longer the
        // wait and the busier the workspace, the dearer each look. While
        // something is held for a paused recipient the look starts where
        // it did, so a resume during the wait is seen.
        if found.is_none() && place.held.is_none() {
            place.after = batch.next;
        }
        let mut seen_head = batch.head;
        moved
            .wait(&state.pool, &scope.workspaces, &mut seen_head, deadline)
            .await?;
    }
}

/// The oldest position the log still keeps (1 when nothing was dropped).
async fn oldest(connection: &mut sqlx::PgConnection) -> Result<i64, AppError> {
    crate::events::oldest_position(connection).await
}
