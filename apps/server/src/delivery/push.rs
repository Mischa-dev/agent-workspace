//! Webhook pushes (A2 3.5), on the job queue so no transaction is held
//! across a post.
//!
//! The `delivery.push` consumer reads the log after the sequencer and, for
//! each batch, queues one `delivery.push` job per webhook connection that
//! could hear any of its events. The job reads the connection's events with
//! the one read path from its `push_cursor`, records a `deliveries` row for
//! each, moves the cursor and commits; then claims what is due, posts (at
//! most four at once, nothing open in the database), and records each
//! result in a short transaction of its own. Failures are retried over
//! about a day (0 s, 5 s, 5 min, 30 min, 2 h, 5 h, 10 h, 10 h), then marked
//! failed; a failed push is still in the log for the next poll or stream.
//! After 48 hours and 20 failures in a row, pushes stop and the account
//! hears `connection.push_disabled` on its other transports.
//!
//! A sweep every 30 seconds queues what a running job may have missed and
//! the retries that came due, and retires signing secrets a rotation left.
//!
//! Every push posts the envelope with Standard Webhooks headers
//! (`webhook-id`, `webhook-timestamp`, `webhook-signature`).
//!
//! A connection whose shape is a start call (AWD-273) is pushed to the same
//! way, with three differences: what it posts is `{"text": "<JSON>"}`, the
//! JSON being `{"events": [envelope, ...]}`, with the connection's secret in
//! its own header and no signature; the events claimed together go in one
//! call, because each call usually starts something that costs; and its
//! receiver gets longer to answer, because a call that times out after the
//! receiver started is a second start when it is sent again.
//!
//! A subscription an app set up through the events protocol
//! (`mcp_events`) is pushed the same way, with three differences: its body
//! is the protocol's (`envelope::occurrence`) and names the subscription in
//! `X-MCP-Subscription-Id`; it is pushed only while its time has not run
//! out and what it was set up through still stands; and a receiver that
//! answers 410 or 413 is not sent that event again.

use std::time::Duration;

use async_trait::async_trait;
use serde::{Deserialize, Serialize};
use serde_json::json;
use sqlx::{FromRow, PgConnection, Postgres, Transaction};
use uuid::Uuid;

use super::{
    connections::{self, Connection},
    envelope::{self, Lookups},
    read::{self, Delivered, Scope},
    reason::Reason,
    sign,
};
use crate::{
    AppState,
    error::AppError,
    events::{ConsumerError, LoggedEvent},
    jobs::{JobContext, JobError, JobRegistry, NewJob},
    tenancy::{self, Tenancy},
};

pub const PUSH_KIND: &str = "delivery.push";
pub const SWEEP_KIND: &str = "delivery.sweep";
pub const PING_KIND: &str = "delivery.ping";
/// Attempts before a delivery is marked failed.
pub const MAX_ATTEMPTS: i32 = 8;
/// Seconds to wait after each failed attempt, by attempts made so far.
const RETRY_AFTER: [i64; 7] = [5, 300, 1_800, 7_200, 18_000, 36_000, 36_000];
/// The longest a receiver's `Retry-After` is honoured for, in seconds.
const MAX_RETRY_AFTER: i64 = 3_600;
/// Posts in flight for one connection.
const IN_FLIGHT: i64 = 4;
/// Events queued per read.
const QUEUE_BATCH: i64 = 100;
/// How long a claimed delivery is left to its poster.
const CLAIM_SECONDS: f64 = 60.0;
const DISABLE_AFTER_FAILURES: i32 = 20;
const DISABLE_AFTER_SECONDS: f64 = 48.0 * 3600.0;
/// Rounds one job does before leaving the rest to the next.
const ROUNDS: usize = 20;

#[derive(Debug, Deserialize, Serialize)]
#[serde(rename_all = "camelCase")]
struct PushJob {
    connection_id: Uuid,
    account_id: Uuid,
}

fn push_job(connection_id: Uuid, account_id: Uuid, workspace_id: Uuid) -> NewJob {
    NewJob::new(PUSH_KIND)
        .payload(PushJob {
            connection_id,
            account_id,
        })
        .workspace(workspace_id)
        .unique(format!("{PUSH_KIND}:{connection_id}"))
        .max_attempts(3)
}

pub fn register_jobs(registry: &mut JobRegistry) {
    registry.register(PUSH_KIND, |context: JobContext| async move {
        let job: PushJob = context.job.payload_as()?;
        let state = context.state.clone();
        tenancy::scoped(
            Tenancy::Member {
                account: job.account_id,
                workspaces: None,
            },
            async move { push(&state, job.connection_id).await },
        )
        .await
        .map_err(|error| JobError::retry(error.log_category()))
    });
    registry.register(PING_KIND, |context: JobContext| async move {
        let job: PushJob = context.job.payload_as()?;
        let state = context.state.clone();
        tenancy::scoped(
            Tenancy::Member {
                account: job.account_id,
                workspaces: None,
            },
            async move { ping(&state, job.connection_id).await },
        )
        .await
        .map_err(|error| JobError::retry(error.log_category()))
    });
    registry.register(SWEEP_KIND, |context: JobContext| async move {
        sweep(&context.state.pool)
            .await
            .map_err(|error| JobError::retry(error.log_category()))
    });
    registry.every(SWEEP_KIND, Duration::from_secs(30));
}

/// The log consumer that wakes the pusher.
pub struct Pusher;

#[async_trait]
impl crate::events::Consumer for Pusher {
    fn name(&self) -> &'static str {
        PUSH_KIND
    }

    async fn handle(
        &self,
        transaction: &mut Transaction<'_, Postgres>,
        batch: &[LoggedEvent],
    ) -> Result<(), ConsumerError> {
        let (workspaces, audiences): (Vec<Uuid>, Vec<Option<Uuid>>) = batch
            .iter()
            .filter(|event| {
                event.class == "fact" && super::catalogue::get(&event.event_type).is_some()
            })
            .map(|event| (event.workspace_id, event.audience_account_id))
            .unzip();
        if workspaces.is_empty() {
            return Ok(());
        }
        let woken = sqlx::query_as::<_, (Uuid, Uuid, Uuid)>(
            r#"
            SELECT DISTINCT c.id, c.account_id, c.home_workspace_id
            FROM agent_connections c
            JOIN unnest($1::uuid[], $2::uuid[]) AS e (workspace_id, audience) ON true
            WHERE c.state = 'active' AND c.webhook_url IS NOT NULL
              AND (c.expires_at IS NULL OR c.expires_at > now())
              AND (c.push_shape <> 'call' OR c.push_wait_until IS NULL
                   OR c.push_wait_until <= now())
              AND (e.audience = c.account_id
                   OR (e.audience IS NULL
                       AND (c.reaches_all OR c.home_workspace_id = e.workspace_id)
                       AND EXISTS (
                           SELECT 1 FROM organization_memberships m
                           WHERE m.organization_id = e.workspace_id
                             AND m.actor_id = c.account_id AND m.enabled)))
            "#,
        )
        .bind(&workspaces)
        .bind(&audiences)
        .fetch_all(&mut **transaction)
        .await?;
        for (connection_id, account_id, workspace_id) in woken {
            crate::jobs::enqueue(
                &mut **transaction,
                push_job(connection_id, account_id, workspace_id),
            )
            .await?;
        }
        Ok(())
    }
}

/// Queue what a running job may have missed and the retries now due,
/// retire signing secrets whose overlap is over, and end the subscriptions
/// apps set up and did not renew in time.
pub async fn sweep(pool: &sqlx::PgPool) -> Result<(), AppError> {
    let mut transaction = crate::db::scoped_tx(pool).await?;
    let lapsed = sqlx::query_as::<_, Connection>(&format!(
        "SELECT {} FROM agent_connections \
         WHERE subscription_key IS NOT NULL AND state <> 'removed' AND expires_at <= now() \
         ORDER BY expires_at, id LIMIT 500 FOR UPDATE SKIP LOCKED",
        connections::COLUMNS
    ))
    .fetch_all(&mut *transaction)
    .await?;
    for delivery in &lapsed {
        connections::end_subscription(&mut transaction, delivery).await?;
    }
    let due = sqlx::query_as::<_, (Uuid, Uuid, Uuid)>(
        r#"
        SELECT c.id, c.account_id, c.home_workspace_id
        FROM agent_connections c
        CROSS JOIN LATERAL (
            SELECT EXISTS (
                SELECT 1 FROM deliveries d
                WHERE d.connection_id = c.id AND d.state = 'pending'
                  AND d.next_attempt_at <= now()) AS retry_due
        ) due
        WHERE c.state = 'active' AND c.webhook_url IS NOT NULL
          AND (c.expires_at IS NULL OR c.expires_at > now())
          -- A receiver that asked for calls to wait is come back to after.
          AND (c.push_shape <> 'call' OR c.push_wait_until IS NULL
               OR c.push_wait_until <= now())
          AND (due.retry_due
               OR c.push_cursor < (SELECT next_position - 1 FROM event_position_counter))
        -- Retries first, then the connections furthest behind.
        ORDER BY due.retry_due DESC, c.push_cursor, c.id
        LIMIT 1000
        "#,
    )
    .fetch_all(&mut *transaction)
    .await?;
    for (connection_id, account_id, workspace_id) in due {
        crate::jobs::enqueue(
            &mut *transaction,
            push_job(connection_id, account_id, workspace_id),
        )
        .await?;
    }
    let retired = sqlx::query_scalar::<_, Uuid>(
        "DELETE FROM connection_signing_secrets \
         WHERE state = 'retiring' AND retire_at <= now() RETURNING secret_id",
    )
    .fetch_all(&mut *transaction)
    .await?;
    for secret_id in retired {
        crate::secrets::delete(&mut *transaction, secret_id).await?;
    }
    transaction.commit().await?;
    Ok(())
}

/// Push to a connection now: after a redelivery is asked for.
pub(crate) async fn queue_push(
    connection: &mut PgConnection,
    delivery: &Connection,
) -> Result<(), AppError> {
    crate::jobs::enqueue(
        &mut *connection,
        push_job(delivery.id, delivery.account_id, delivery.home_workspace_id),
    )
    .await?;
    Ok(())
}

/// Send a connection's webhook a test ping, on the job queue; the answer is
/// kept on the connection (`last_test_*`).
pub(crate) async fn queue_ping(
    connection: &mut PgConnection,
    delivery: &Connection,
) -> Result<(), AppError> {
    crate::jobs::enqueue(
        &mut *connection,
        NewJob::new(PING_KIND)
            .payload(PushJob {
                connection_id: delivery.id,
                account_id: delivery.account_id,
            })
            .workspace(delivery.home_workspace_id)
            .unique(format!("{PING_KIND}:{}", delivery.id))
            .max_attempts(1),
    )
    .await?;
    Ok(())
}

/// Pings a connection's webhook, holding nothing open while it waits, and
/// keeps what it answered.
async fn ping(state: &AppState, connection_id: Uuid) -> Result<(), AppError> {
    let (delivery, secrets) = {
        let mut transaction = crate::db::scoped_tx(&state.pool).await?;
        // Held while its secrets are read, so the address and the secret
        // sent to it belong together.
        let Some(delivery) = connections::load_shared(&mut transaction, connection_id).await?
        else {
            return Ok(());
        };
        if delivery.state == "removed" || delivery.webhook_url.is_none() {
            return Ok(());
        }
        let secrets = signing_secrets(&mut transaction, state, delivery.id).await?;
        transaction.commit().await?;
        (delivery, secrets)
    };
    let url = delivery.webhook_url.clone().unwrap_or_default();
    let answered = send_test(
        &delivery,
        &url,
        &secrets,
        &state.config.webhook_trusted_origins,
    )
    .await;
    let mut transaction = crate::db::scoped_tx(&state.pool).await?;
    sqlx::query(
        "UPDATE agent_connections SET last_test_at = now(), last_test_status = $2, \
         last_test_error = $3 WHERE id = $1",
    )
    .bind(delivery.id)
    .bind(answered.status.map(i32::from))
    .bind(
        answered
            .error
            .map(|error| error.chars().take(200).collect::<String>()),
    )
    .execute(&mut *transaction)
    .await?;
    // The account's open pages show the answer.
    tell_account(
        &mut transaction,
        &delivery,
        &crate::events::catalog::CONNECTION_CHANGED,
        Some((delivery.id, "connection")),
    )
    .await?;
    transaction.commit().await?;
    Ok(())
}

/// One connection's pushes until nothing is left to queue or due.
pub async fn push(state: &AppState, connection_id: Uuid) -> Result<(), AppError> {
    for _ in 0..ROUNDS {
        let Some(queued) = queue(state, connection_id).await? else {
            return Ok(());
        };
        let claimed = claim(state, connection_id).await?;
        if claimed.posts.is_empty() && !queued.has_more {
            return Ok(());
        }
        if claimed.posts.is_empty() {
            // Nothing to send this round (all skipped, or held by a
            // budget): there is more of the log to scan, and a start call
            // with no events would still start its receiver.
            continue;
        }
        let trusted = &state.config.webhook_trusted_origins;
        let results = if claimed.connection.is_call() {
            // One call carries what was claimed together, and its answer is
            // each event's.
            let bodies = claimed
                .posts
                .iter()
                .map(|post| post.body.as_str())
                .collect::<Vec<_>>();
            let sent = send_call(&bodies, claimed.target(), trusted).await;
            vec![sent; claimed.posts.len()]
        } else {
            futures_util::future::join_all(
                claimed
                    .posts
                    .iter()
                    .map(|post| send(post, claimed.target(), trusted)),
            )
            .await
        };
        record(state, &claimed, results).await?;
    }
    Ok(())
}

/// Seconds before a failed delivery is tried again after `attempts`: the
/// schedule's wait, or longer when the receiver asked for longer (a rate
/// limit that says when its window ends), up to an hour.
fn wait_before_retry(attempts: i32, asked: Option<i64>) -> i64 {
    let scheduled = usize::try_from(attempts - 1)
        .ok()
        .and_then(|index| RETRY_AFTER.get(index))
        .copied()
        .unwrap_or(36_000);
    scheduled.max(asked.unwrap_or(0).min(MAX_RETRY_AFTER))
}

/// What queueing found.
struct Queued {
    has_more: bool,
}

/// Records a delivery for each event the connection hears after its push
/// cursor and moves the cursor. `None` when another job holds the
/// connection, or it no longer pushes.
async fn queue(state: &AppState, connection_id: Uuid) -> Result<Option<Queued>, AppError> {
    let mut transaction = crate::db::scoped_tx(&state.pool).await?;
    let Some(delivery) = sqlx::query_as::<_, Connection>(&format!(
        "SELECT {} FROM agent_connections WHERE id = $1 FOR UPDATE SKIP LOCKED",
        connections::COLUMNS
    ))
    .bind(connection_id)
    .fetch_optional(&mut *transaction)
    .await?
    else {
        return Ok(None);
    };
    if delivery.state != "active" || delivery.webhook_url.is_none() || delivery.lapsed() {
        // Let go of the row now: a transaction that is only dropped keeps
        // its lock until the pool rolls it back, and the sweep that ends a
        // lapsed subscription passes over a row someone holds.
        transaction.commit().await?;
        return Ok(None);
    }
    if !still_stands(&mut transaction, &delivery).await? {
        transaction.commit().await?;
        return Ok(None);
    }
    // Pushed for the account itself, unless a person's app set it up.
    let limits = if delivery.made_through_app {
        match app_limit(&mut transaction, &delivery).await? {
            Some(limits) => Some(limits),
            None => {
                transaction.commit().await?;
                return Ok(None);
            }
        }
    } else {
        None
    };
    let scope = Scope {
        recipient: delivery.account_id,
        workspaces: connections::reach(&mut transaction, &delivery).await?,
        space: None,
        limits,
        start_call: delivery.is_call().then_some(delivery.id),
    };
    let subscriptions = connections::subscriptions(&mut transaction, &delivery).await?;
    let batch = read::read_batch(
        &mut transaction,
        &subscriptions,
        &scope,
        delivery.push_cursor,
        QUEUE_BATCH,
    )
    .await?;
    for item in batch.delivered.iter().chain(&batch.observations) {
        sqlx::query(
            r#"
            INSERT INTO deliveries (
                connection_id, event_position, event_id, workspace_id, event_type, reason,
                chat_attention,state,next_attempt_at
            ) VALUES ($1, $2, $3, $4, $5, $6, $7,
                CASE WHEN $7='observe' THEN 'skipped' ELSE 'pending' END,
                CASE WHEN $7='followup' THEN now()+interval '8 seconds' ELSE now() END)
            ON CONFLICT (connection_id, event_position) DO NOTHING
            "#,
        )
        .bind(delivery.id)
        .bind(item.event.position)
        .bind(item.event.id)
        .bind(item.event.workspace_id)
        .bind(&item.event.event_type)
        .bind(item.reason.key())
        .bind(&item.attention)
        .execute(&mut *transaction)
        .await?;
    }
    sqlx::query(
        "UPDATE agent_connections SET push_cursor = GREATEST(push_cursor, $2) WHERE id = $1",
    )
    .bind(delivery.id)
    // A2.10: while the account is paused, the cursor waits before what is
    // held; what passed is queued again on the next sweep only once (a
    // delivery is kept once per position).
    .bind(batch.held.unwrap_or(batch.next))
    .execute(&mut *transaction)
    .await?;
    transaction.commit().await?;
    Ok(Some(Queued {
        has_more: batch.has_more && batch.held.is_none(),
    }))
}

/// One post to make.
struct Post {
    position: i64,
    attempts: i32,
    message_id: String,
    body: String,
}

struct Claimed {
    connection: Connection,
    url: String,
    /// Active first, then any retiring one.
    secrets: Vec<String>,
    /// A start call's plain headers.
    headers: Vec<(String, String)>,
    posts: Vec<Post>,
}

impl Claimed {
    fn target(&self) -> Target<'_> {
        Target::of(&self.connection, &self.url, &self.secrets, &self.headers)
    }
}

/// Where a post goes and how it is signed.
#[derive(Clone, Copy)]
struct Target<'a> {
    url: &'a str,
    /// Active first, then any retiring one. A start call has one: the value
    /// of its secret header.
    secrets: &'a [String],
    /// The id of the subscription an app set up, named on every post to it.
    subscription: Option<&'a str>,
    /// Set when the address is woken with a start call.
    call: Option<Call<'a>>,
}

/// What a start call sends beside its body.
#[derive(Clone, Copy)]
struct Call<'a> {
    /// The header the secret goes in.
    auth_header: &'a str,
    headers: &'a [(String, String)],
}

impl<'a> Target<'a> {
    fn of(
        connection: &'a Connection,
        url: &'a str,
        secrets: &'a [String],
        headers: &'a [(String, String)],
    ) -> Self {
        Self {
            url,
            secrets,
            subscription: connection.subscription_key.as_deref(),
            call: connection.is_call().then(|| Call {
                auth_header: connection
                    .call_auth_header
                    .as_deref()
                    .unwrap_or(connections::DEFAULT_AUTH_HEADER),
                headers,
            }),
        }
    }
}

#[derive(FromRow)]
struct DueRow {
    #[sqlx(flatten)]
    event: LoggedEvent,
    attempts: i32,
    reason: String,
    deliverable: bool,
    chat_attention: Option<String>,
}

/// Claims up to four due deliveries: what is no longer visible or true is
/// skipped, the rest are pushed a minute ahead so no other job posts them.
async fn claim(state: &AppState, connection_id: Uuid) -> Result<Claimed, AppError> {
    let mut transaction = crate::db::scoped_tx(&state.pool).await?;
    // Held until the claim commits, so the address and the secrets read
    // below belong together (`connections::load_shared`).
    let delivery = connections::load_shared(&mut transaction, connection_id)
        .await?
        .ok_or(AppError::NotFound("connection"))?;
    if delivery.is_call() && delivery.cooling() {
        // Its receiver said when to call again: nothing is claimed, so no
        // attempt is spent, until then. The sweep comes back for it.
        transaction.commit().await?;
        return Ok(Claimed {
            url: String::new(),
            headers: Vec::new(),
            connection: delivery,
            secrets: Vec::new(),
            posts: Vec::new(),
        });
    }
    let columns = crate::events::LOGGED_EVENT_COLUMNS
        .split(", ")
        .map(|column| format!("e.{}", column.trim()))
        .collect::<Vec<_>>()
        .join(", ");
    let due = sqlx::query_as::<_, DueRow>(&format!(
        r#"
        SELECT {columns}, d.attempts, d.reason,d.chat_attention,
               (delivery_visible($2, e) AND delivery_still_relevant($2, e)) AS deliverable
        FROM deliveries d
        JOIN events e ON e.position = d.event_position
        WHERE d.connection_id = $1 AND d.state = 'pending' AND d.next_attempt_at <= now()
        ORDER BY d.event_position
        LIMIT $3
        FOR UPDATE OF d SKIP LOCKED
        "#
    ))
    .bind(delivery.id)
    .bind(delivery.account_id)
    .bind(IN_FLIGHT)
    .fetch_all(&mut *transaction)
    .await?;
    // A person's app set it up: what is sent again (a retry, a redelivery)
    // keeps to that app's limit as it is now.
    let limits = if delivery.made_through_app && !due.is_empty() {
        Some(app_limit(&mut transaction, &delivery).await?)
    } else {
        None
    };
    // A subscription that ended, ran out or lost what it was set up through
    // since these were queued is sent nothing more.
    let ended = !due.is_empty()
        && (delivery.state == "removed"
            || delivery.lapsed()
            || !still_stands(&mut transaction, &delivery).await?);
    // A start call already in the queue may have been selected before its
    // scope was narrowed. Read the current filters under the connection lock.
    let call_scope = if delivery.is_call() && !due.is_empty() && !ended {
        Some((
            connections::reach(&mut transaction, &delivery).await?,
            connections::subscriptions(&mut transaction, &delivery).await?,
        ))
    } else {
        None
    };
    let chat = if call_scope.is_some() {
        super::chat::decisions(
            &mut transaction,
            delivery.id,
            due.iter()
                .filter(|row| super::chat::chat_event(&row.event))
                .map(|row| row.event.position)
                .collect(),
        )
        .await?
    } else {
        Default::default()
    };
    let mut posts = Vec::new();
    let mut items = Vec::new();
    for mut row in due {
        let reason = Reason::parse(&row.reason).unwrap_or(Reason::Visible);
        if let Some(limits) = &limits {
            row.deliverable = row.deliverable
                && limits
                    .as_ref()
                    .is_some_and(|limits| read::within_limits(limits, &row.event));
        }
        // Do not convert an observation to a call, or a formerly managed
        // delivery to a broader subscription, on retry.
        let current = chat
            .get(&row.event.position)
            .filter(|s| s.as_str() != "manual");
        let skip = ended
            || row.chat_attention.as_ref() != current
            || !row.deliverable
            || call_scope
                .as_ref()
                .is_some_and(|(workspaces, subscriptions)| {
                    !workspaces.contains(&row.event.workspace_id)
                        || !super::chat::wants(
                            &chat,
                            &row.event,
                            read::start_call_wants(subscriptions, &row.event, reason),
                        )
                });
        let next = if skip { None } else { Some(CLAIM_SECONDS) };
        sqlx::query(
            r#"
            UPDATE deliveries
            SET state = CASE WHEN $3::float8 IS NULL THEN 'skipped' ELSE state END,
                next_attempt_at = now() + make_interval(secs => COALESCE($3, 0))
            WHERE connection_id = $1 AND event_position = $2
            "#,
        )
        .bind(delivery.id)
        .bind(row.event.position)
        .bind(next)
        .execute(&mut *transaction)
        .await?;
        if skip {
            continue;
        }
        items.push((
            row.attempts,
            Delivered {
                event: row.event,
                attention: row.chat_attention,
                reason,
            },
        ));
    }
    if !items.is_empty() {
        let delivered = items
            .iter()
            .map(|(_, item)| item.clone())
            .collect::<Vec<_>>();
        let lookups = Lookups::for_batch(&mut transaction, &delivered).await?;
        for (attempts, item) in items {
            posts.push((
                item.event.clone(),
                Post {
                    position: item.event.position,
                    attempts,
                    message_id: envelope::event_id(item.event.id),
                    body: match &delivery.subscription_key {
                        Some(_) => envelope::occurrence(&item, &delivery, &lookups),
                        None => envelope::envelope(&item, &delivery, &lookups, None),
                    }
                    .to_string(),
                },
            ));
        }
        posts.sort_by_key(|(_, post)| post.position);
    }
    let secrets = if posts.is_empty() {
        Vec::new()
    } else {
        signing_secrets(&mut transaction, state, delivery.id).await?
    };
    transaction.commit().await?;
    // A2.14: over a hard budget on deliveries, a push waits for the next
    // period instead of failing. Asked once the claim is in (the rows are
    // ours for a minute), each in its own short transaction: holding one's
    // counters while asking for the next would wait in a circle with another
    // claim, and the claim's connection is free again. Counted once by key,
    // so a retry after a failed post doesn't count again.
    let mut admitted = Vec::with_capacity(posts.len());
    for (event, post) in posts {
        let held = Box::pin(crate::budgets::admit_delivery(
            &state.pool,
            &event,
            delivery.account_id,
            &format!("delivery:{}:{}", delivery.id, post.position),
        ))
        .await?;
        match held {
            None => admitted.push(post),
            Some(until) => {
                // In a scoped transaction like every tenant write, so the
                // row rules let it see the delivery.
                let mut deferral = crate::db::scoped_tx(&state.pool).await?;
                sqlx::query(
                    "UPDATE deliveries SET next_attempt_at = $3 \
                     WHERE connection_id = $1 AND event_position = $2 AND state = 'pending'",
                )
                .bind(delivery.id)
                .bind(post.position)
                .bind(until)
                .execute(&mut *deferral)
                .await?;
                deferral.commit().await?;
            }
        }
    }
    let posts = admitted;
    Ok(Claimed {
        url: delivery.webhook_url.clone().unwrap_or_default(),
        headers: delivery.plain_headers(),
        connection: delivery,
        secrets,
        posts,
    })
}

/// The connection's live signing secrets, the active one first.
pub async fn signing_secrets(
    connection: &mut PgConnection,
    state: &AppState,
    connection_id: Uuid,
) -> Result<Vec<String>, AppError> {
    let ids = sqlx::query_scalar::<_, Uuid>(
        "SELECT secret_id FROM connection_signing_secrets WHERE connection_id = $1 \
         ORDER BY state = 'active' DESC, created_at DESC",
    )
    .bind(connection_id)
    .fetch_all(&mut *connection)
    .await?;
    if ids.is_empty() {
        return Ok(Vec::new());
    }
    let Ok(keys) = crate::secrets::keyring(&state.config) else {
        return Ok(Vec::new());
    };
    let mut secrets = Vec::new();
    for id in ids {
        if let Ok(value) =
            crate::secrets::reveal(&mut *connection, keys.as_ref(), id, "agent_webhook.sign").await
        {
            secrets.push(value.expose().to_owned());
        }
    }
    Ok(secrets)
}

/// What one post came to.
#[derive(Clone, Copy)]
struct Sent {
    status: Option<u16>,
    error: Option<&'static str>,
    elapsed_ms: i32,
    /// How long the receiver asked to be left alone (`Retry-After`), in
    /// seconds.
    retry_after: Option<i64>,
}

async fn send(post: &Post, target: Target<'_>, trusted: &[String]) -> Sent {
    if target.call.is_some() {
        return send_call(&[post.body.as_str()], target, trusted).await;
    }
    let started = std::time::Instant::now();
    let outcome = post_signed(
        target,
        &post.message_id,
        &post.body,
        trusted,
        // The receiver's answer to an event is its status alone.
        0,
    )
    .await;
    sent(
        outcome,
        started,
        "the webhook returned an error status",
        "the webhook returned an error status",
    )
}

/// One start call carrying `bodies` (each an envelope, as JSON).
async fn send_call(bodies: &[&str], target: Target<'_>, trusted: &[String]) -> Sent {
    let started = std::time::Instant::now();
    let outcome = if bodies.is_empty() {
        // A call starts its receiver whatever it carries, so none is made
        // for nothing.
        Err("there was nothing to call for")
    } else {
        post_call(target, bodies, trusted).await
    };
    sent(
        outcome,
        started,
        "the receiver refused the call: check its secret header",
        "the receiver answered the call with an error status",
    )
}

/// What an answer, or the lack of one, comes to. `refused` is said of a 401
/// or 403, `failed` of any other status that isn't a success.
fn sent(
    outcome: Result<Answer, &'static str>,
    started: std::time::Instant,
    refused: &'static str,
    failed: &'static str,
) -> Sent {
    let elapsed_ms = i32::try_from(started.elapsed().as_millis()).unwrap_or(i32::MAX);
    match outcome {
        Ok(answer) if (200..300).contains(&answer.status) => Sent {
            status: Some(answer.status),
            error: None,
            elapsed_ms,
            retry_after: None,
        },
        Ok(answer) => Sent {
            status: Some(answer.status),
            error: Some(if matches!(answer.status, 401 | 403) {
                refused
            } else {
                failed
            }),
            elapsed_ms,
            retry_after: answer.retry_after,
        },
        Err(error) => Sent {
            status: None,
            error: Some(error),
            elapsed_ms,
            retry_after: None,
        },
    }
}

/// What a receiver answered to one post.
pub(crate) struct Answer {
    pub status: u16,
    /// The start of its body, when the caller asked to read it.
    pub body: Vec<u8>,
    /// Its `Retry-After`, when it gave one in seconds.
    pub retry_after: Option<i64>,
}

/// The text a start call carries: the envelopes, in one JSON document.
fn call_text(bodies: &[&str]) -> String {
    format!("{{\"events\":[{}]}}", bodies.join(","))
}

/// One start call, following no redirect, to an address resolved, checked
/// and pinned by `outbound`: a POST of `{"text": "<the events>"}` with the
/// connection's secret in its header and the plain headers it names. It is
/// not signed: the receiver knows the caller by the secret. An error is why
/// nothing answered.
async fn post_call(
    target: Target<'_>,
    bodies: &[&str],
    trusted: &[String],
) -> Result<Answer, &'static str> {
    let Some(call) = target.call else {
        return Err("the connection is not set up for a start call");
    };
    let Some(secret) = target.secrets.first() else {
        return Err("the call's secret couldn't be read: save it again");
    };
    // Shaped for the header it goes in now, whichever it was saved under.
    let auth = connections::auth_value(call.auth_header, secret)
        .ok_or("the call's secret can't be sent in a header: save it again")?;
    let mut auth = reqwest::header::HeaderValue::from_str(&auth)
        .map_err(|_| "the call's secret can't be sent in a header: save it again")?;
    auth.set_sensitive(true);
    let (url, client) = crate::outbound::call_client(target.url, trusted).await?;
    let mut request = client.post(url).header("content-type", "application/json");
    for (name, value) in call.headers {
        request = request.header(name.as_str(), value.as_str());
    }
    let response = request
        .header(call.auth_header, auth)
        .body(json!({ "text": call_text(bodies) }).to_string())
        .send()
        .await
        .map_err(|error| why_unanswered(&error))?;
    Ok(Answer {
        status: response.status().as_u16(),
        body: Vec::new(),
        retry_after: retry_after(&response),
    })
}

/// A response's `Retry-After`, when it is a number of seconds.
fn retry_after(response: &reqwest::Response) -> Option<i64> {
    response
        .headers()
        .get(reqwest::header::RETRY_AFTER)?
        .to_str()
        .ok()?
        .trim()
        .parse::<i64>()
        .ok()
        .filter(|seconds| *seconds >= 0)
}

/// One signed post (Standard Webhooks headers), following no redirect, to
/// an address resolved, checked and pinned by `outbound`. `keep` is how
/// much of the answer's body to read. An error is why nothing answered.
async fn post_signed(
    target: Target<'_>,
    message_id: &str,
    body: &str,
    trusted: &[String],
    keep: usize,
) -> Result<Answer, &'static str> {
    let Some(active) = target.secrets.first() else {
        return Err("the webhook's signing secret couldn't be read");
    };
    let (url, client) = crate::outbound::webhook_client(target.url, trusted).await?;
    let timestamp = sign::unix_timestamp();
    sign::standard(active, message_id, &timestamp, body).ok_or("could not sign the webhook")?;
    let signatures = target
        .secrets
        .iter()
        .filter_map(|secret| sign::standard(secret, message_id, &timestamp, body))
        .collect::<Vec<_>>()
        .join(" ");
    let mut request = client
        .post(url)
        .header("content-type", "application/json")
        .header("webhook-id", message_id)
        .header("webhook-timestamp", &timestamp)
        .header("webhook-signature", signatures);
    if let Some(subscription) = target.subscription {
        request = request.header(SUBSCRIPTION_HEADER, subscription);
    }
    let mut response = request
        .body(body.to_owned())
        .send()
        .await
        .map_err(|error| why_unanswered(&error))?;
    let status = response.status().as_u16();
    let retry_after = retry_after(&response);
    let mut kept = Vec::new();
    while kept.len() < keep {
        match response.chunk().await {
            Ok(Some(chunk)) => {
                let room = keep - kept.len();
                kept.extend_from_slice(&chunk[..chunk.len().min(room)]);
            }
            Ok(None) | Err(_) => break,
        }
    }
    Ok(Answer {
        status,
        body: kept,
        retry_after,
    })
}

/// The header that names an app's subscription on every post to it.
pub const SUBSCRIPTION_HEADER: &str = "X-MCP-Subscription-Id";
pub(crate) const NO_ANSWER: &str = "the webhook did not respond";
pub(crate) const TIMED_OUT: &str = "the webhook took too long to answer";
pub(crate) const REFUSED: &str = "the webhook refused the connection";

/// Why a post got no answer, as far as the client can tell.
fn why_unanswered(error: &reqwest::Error) -> &'static str {
    if error.is_timeout() {
        TIMED_OUT
    } else if error.is_connect() {
        REFUSED
    } else {
        NO_ANSWER
    }
}

/// Posts a signed body to a callback an app named, before any subscription
/// to it exists, and returns what it answered (the first `keep` bytes).
pub(crate) async fn post_to_callback(
    url: &str,
    secret: &str,
    subscription: &str,
    message_id: &str,
    body: &str,
    trusted: &[String],
    keep: usize,
) -> Result<Answer, &'static str> {
    let secrets = [secret.to_owned()];
    post_signed(
        Target {
            url,
            secrets: &secrets,
            subscription: Some(subscription),
            call: None,
        },
        message_id,
        body,
        trusted,
        keep,
    )
    .await
}

/// What a receiver answered to a test ping.
#[derive(Debug, serde::Serialize)]
#[serde(rename_all = "camelCase")]
pub struct TestPing {
    pub ok: bool,
    /// The HTTP status the receiver answered with, if it answered.
    pub status: Option<u16>,
    /// Why it didn't work, in words a person can act on.
    pub error: Option<String>,
    pub elapsed_ms: u64,
    pub delivery_id: Uuid,
}

/// Sends a signed `ping` to a connection's webhook now, signed and sent
/// exactly like a real delivery, and reports what it answered. It names
/// nothing to act on; nothing is queued or retried.
pub async fn send_test(
    connection: &Connection,
    url: &str,
    secrets: &[String],
    trusted: &[String],
) -> TestPing {
    let delivery_id = Uuid::now_v7();
    let message_id = super::envelope::event_id(delivery_id);
    let body = json!({
        "type": "ping",
        "id": message_id,
        "deliveryId": delivery_id,
        "connectionId": connection.id,
        "agentId": connection.account_id,
        "timestamp": chrono::Utc::now().to_rfc3339(),
        "message": "A test from the workspace. Verify the signature and answer 2xx; there is nothing to do.",
    })
    .to_string();
    let post = Post {
        position: 0,
        attempts: 0,
        // The same id as the body's, as for every push.
        message_id,
        body,
    };
    let headers = connection.plain_headers();
    let sent = send(
        &post,
        Target::of(connection, url, secrets, &headers),
        trusted,
    )
    .await;
    let elapsed_ms = u64::try_from(sent.elapsed_ms).unwrap_or_default();
    let error = sent.error.map(|error| match sent.status {
        Some(401 | 403) if connection.is_call() => error.to_owned(),
        Some(401 | 403) => {
            "the receiver refused the signature: check it uses this connection's current secret"
                .to_owned()
        }
        Some(status) => format!("the receiver answered {status}"),
        None => error.to_owned(),
    });
    TestPing {
        ok: error.is_none(),
        status: sent.status,
        error,
        elapsed_ms,
        delivery_id,
    }
}

/// Records each post's result, the connection's health, and turns pushes
/// off when a receiver has failed for long enough.
async fn record(state: &AppState, claimed: &Claimed, results: Vec<Sent>) -> Result<(), AppError> {
    if claimed.posts.is_empty() {
        return Ok(());
    }
    let mut transaction = crate::db::scoped_tx(&state.pool).await?;
    // One start call carries every post, so its answer counts once for the
    // receiver's health, and a wait it asked for holds the whole connection.
    let one_call = claimed.connection.is_call();
    if one_call && let Some(sent) = results.first() {
        let wait = sent
            .error
            .and(sent.retry_after)
            .map(|asked| asked.min(MAX_RETRY_AFTER) as f64);
        // Only while the call is still the one that was made: a wait asked
        // of settings saved since belongs to the receiver they replaced.
        sqlx::query(
            "UPDATE agent_connections \
             SET push_wait_until = now() + make_interval(secs => $2::float8) \
             WHERE id = $1 AND version = $3 AND push_shape = 'call'",
        )
        .bind(claimed.connection.id)
        .bind(wait)
        .bind(claimed.connection.version)
        .execute(&mut *transaction)
        .await?;
    }
    for (index, (post, sent)) in claimed.posts.iter().zip(results).enumerate() {
        let attempts = post.attempts + 1;
        let retry_after = wait_before_retry(attempts, sent.retry_after);
        // An app's receiver that answers 410 or 413 has taken the post and
        // refused this one event: it is not sent again, and the answer says
        // nothing against the receiver's health.
        let declined =
            claimed.connection.subscription_key.is_some() && matches!(sent.status, Some(410 | 413));
        sqlx::query(
            r#"
            UPDATE deliveries
            SET attempts = $3,
                state = CASE WHEN $5::text IS NULL THEN 'delivered'
                             WHEN $3 >= $7 OR $9 THEN 'failed' ELSE 'pending' END,
                delivered_at = CASE WHEN $5::text IS NULL THEN now() END,
                next_attempt_at = now() + make_interval(secs => $6),
                last_status = $4, last_error = $5, elapsed_ms = $8
            WHERE connection_id = $1 AND event_position = $2
            "#,
        )
        .bind(claimed.connection.id)
        .bind(post.position)
        .bind(attempts)
        .bind(sent.status.map(i32::from))
        .bind(if declined {
            Some("the receiver declined this event")
        } else {
            sent.error
        })
        .bind(retry_after as f64)
        .bind(MAX_ATTEMPTS)
        .bind(sent.elapsed_ms)
        .bind(declined)
        .execute(&mut *transaction)
        .await?;
        if declined || (one_call && index > 0) {
            continue;
        }
        sqlx::query(
            r#"
            UPDATE agent_connections
            SET consecutive_failures = CASE WHEN $2::text IS NULL THEN 0
                                            ELSE consecutive_failures + 1 END,
                first_failure_at = CASE WHEN $2::text IS NULL THEN NULL
                                        ELSE COALESCE(first_failure_at, now()) END,
                last_delivered_at = CASE WHEN $2::text IS NULL THEN now()
                                         ELSE last_delivered_at END,
                last_error = $2
            WHERE id = $1
            "#,
        )
        .bind(claimed.connection.id)
        .bind(sent.error)
        .execute(&mut *transaction)
        .await?;
    }
    let disabled = sqlx::query_scalar::<_, Uuid>(
        r#"
        UPDATE agent_connections
        SET state = 'push_disabled', version = version + 1, updated_at = now(),
            disabled_reason = 'No webhook post succeeded for 48 hours. Fix the receiver, then turn pushes back on.'
        WHERE id = $1 AND state = 'active'
          AND consecutive_failures >= $2
          AND first_failure_at <= now() - make_interval(secs => $3)
        RETURNING id
        "#,
    )
    .bind(claimed.connection.id)
    .bind(DISABLE_AFTER_FAILURES)
    .bind(DISABLE_AFTER_SECONDS)
    .fetch_optional(&mut *transaction)
    .await?;
    if disabled.is_some() {
        pushes_stopped(&mut transaction, &claimed.connection).await?;
    }
    transaction.commit().await?;
    Ok(())
}

/// Tells the account, on its other transports, that a connection's pushes
/// stopped.
async fn pushes_stopped(
    transaction: &mut sqlx::Transaction<'_, sqlx::Postgres>,
    connection: &Connection,
) -> Result<(), AppError> {
    tell_account(
        transaction,
        connection,
        &crate::events::catalog::CONNECTION_PUSH_DISABLED,
        None,
    )
    .await
}

/// An event about the connection, addressed to its account.
async fn tell_account(
    transaction: &mut sqlx::Transaction<'_, sqlx::Postgres>,
    connection: &Connection,
    ty: &'static crate::events::catalog::EventType,
    thing: Option<(Uuid, &'static str)>,
) -> Result<(), AppError> {
    crate::events::emit(
        transaction,
        crate::events::NewEvent {
            id: Uuid::now_v7(),
            ty,
            workspace_id: Some(connection.home_workspace_id),
            space_id: None,
            thing,
            access_thing: None,
            version: None,
            changes: &[],
            audience: crate::events::Audience::Account(connection.account_id),
            payload: json!({ "connectionId": connection.id }),
            actor: None,
        },
    )
    .await?;
    Ok(())
}

/// For a subscription an app set up through the events protocol: whether
/// what it was set up through still stands (the app's grant is not revoked,
/// the secret it used is still good). Once it doesn't, pushes stop, as they
/// do for any connection a disconnected app set up. One whose grant is gone
/// altogether (its row removed with a workspace, which leaves the
/// subscription naming nothing) stands on nothing, and one an app set up
/// for an agent it may also act as stands only while that agent is bound
/// to it. Any other connection stands.
async fn still_stands(
    transaction: &mut sqlx::Transaction<'_, sqlx::Postgres>,
    connection: &Connection,
) -> Result<bool, AppError> {
    if connection.subscription_key.is_none() {
        return Ok(true);
    }
    // Read as a credential is, server-wide: an app's grant is kept in its
    // person's workspace, which an agent it acts as (R59) need not belong
    // to, so this job's own scope (the subscriber's) may not see it.
    let stands = crate::mcp::sign_in_stands(
        transaction,
        connection.via_grant_id,
        connection.via_credential_id,
        connection.account_id,
    )
    .await?;
    if !stands {
        stop_for_disconnected_app(transaction, connection).await?;
    }
    Ok(stands)
}

/// Turns a connection's pushes off because the app that set it up was
/// disconnected, and tells its account once.
async fn stop_for_disconnected_app(
    transaction: &mut sqlx::Transaction<'_, sqlx::Postgres>,
    connection: &Connection,
) -> Result<(), AppError> {
    let stopped = sqlx::query_scalar::<_, Uuid>(
        "UPDATE agent_connections SET state = 'push_disabled', version = version + 1, \
         updated_at = now(), disabled_reason = 'The app that set it up was disconnected.' \
         WHERE id = $1 AND state = 'active' RETURNING id",
    )
    .bind(connection.id)
    .fetch_optional(&mut **transaction)
    .await?;
    if stopped.is_some() {
        pushes_stopped(transaction, connection).await?;
    }
    Ok(())
}

/// For a connection a person's app set up: the app's delegation limit as it
/// is now, or `None` when the app was disconnected (its pushes stop then).
pub(super) async fn app_limit(
    transaction: &mut sqlx::Transaction<'_, sqlx::Postgres>,
    connection: &Connection,
) -> Result<Option<crate::policy::AgentLimits>, AppError> {
    let connected = match connection.via_grant_id {
        Some(grant) => sqlx::query_scalar::<_, bool>(
            "SELECT EXISTS (SELECT 1 FROM mcp_oauth_grants WHERE id = $1 AND revoked_at IS NULL)",
        )
        .bind(grant)
        .fetch_one(&mut **transaction)
        .await?,
        None => true,
    };
    if !connected {
        stop_for_disconnected_app(transaction, connection).await?;
        return Ok(None);
    }
    Ok(Some(
        crate::roles::app_access(transaction, connection.account_id)
            .await?
            .limits,
    ))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_start_call_carries_its_events_as_one_document() {
        let one = call_text(&[r#"{"type":"task.assigned","id":"evt_1"}"#]);
        let parsed: serde_json::Value = serde_json::from_str(&one).expect("JSON");
        assert_eq!(parsed["events"][0]["id"], "evt_1");
        let two = call_text(&[r#"{"id":"evt_1"}"#, r#"{"id":"evt_2"}"#]);
        let parsed: serde_json::Value = serde_json::from_str(&two).expect("JSON");
        assert_eq!(parsed["events"].as_array().map(Vec::len), Some(2));
    }

    #[tokio::test]
    async fn no_start_call_is_made_with_nothing_to_carry() {
        let secrets = ["tok".to_owned()];
        let target = Target {
            // Nothing listens here; an attempt would say so, not this.
            url: "https://start.example.test/run",
            secrets: &secrets,
            subscription: None,
            call: Some(Call {
                auth_header: "authorization",
                headers: &[],
            }),
        };
        let sent = send_call(&[], target, &[]).await;
        assert_eq!(sent.status, None);
        assert_eq!(sent.error, Some("there was nothing to call for"));
    }

    #[test]
    fn a_retry_waits_as_long_as_the_receiver_asked_up_to_an_hour() {
        // The schedule alone.
        assert_eq!(wait_before_retry(1, None), 5);
        assert_eq!(wait_before_retry(2, None), 300);
        // A rate limit that says when its window ends is believed.
        assert_eq!(wait_before_retry(1, Some(1_200)), 1_200);
        // Never sooner than the schedule, never held for more than an hour.
        assert_eq!(wait_before_retry(3, Some(10)), 1_800);
        assert_eq!(wait_before_retry(1, Some(86_400)), 3_600);
    }
}
