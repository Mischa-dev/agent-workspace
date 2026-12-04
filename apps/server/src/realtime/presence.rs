//! Presence (K5.10): who has a live connection, on any instance or on an
//! outside live service. The live side keeps no database, so a connection
//! counts for as long as it holds a ticket that works: its row in
//! `realtime_connections` is written when `api` cuts its first ticket and
//! renewed with each one after (a client fetches the next before the last
//! runs out). A page that closes says so (`leave`); one that vanishes stops
//! counting when its last ticket has run out, and a sweep says it went
//! offline. Whether someone is online is read from these rows, never from
//! one instance's memory.

use sqlx::PgPool;
use uuid::Uuid;

use super::contract::ticket::TICKET_LIFETIME_SECONDS;
use crate::{AppState, error::AppError};

/// How long a connection counts after its last ticket was cut: the
/// ticket's life, and a little for the clocks.
pub const FRESH_SECONDS: i64 = TICKET_LIFETIME_SECONDS + 30;

/// The sweep's job kind.
pub const SWEEP_KIND: &str = "realtime.presence_sweep";
const SWEEP_EVERY: std::time::Duration = std::time::Duration::from_secs(120);

/// Records that `connection` was just cut a ticket; true when the account
/// had no connection that counted, so it has just come online. A row of
/// another account's is left alone and counts for nothing here.
pub(crate) async fn seen(
    pool: &PgPool,
    connection: Uuid,
    account: Uuid,
    instance: Uuid,
) -> Result<bool, AppError> {
    let mut transaction = crate::db::scoped_tx(pool).await?;
    let online = fresh(&mut transaction, account).await?;
    sqlx::query(
        "INSERT INTO realtime_connections (id, account_id, instance_id) VALUES ($1, $2, $3) \
         ON CONFLICT (id) DO UPDATE SET seen_at = now() \
         WHERE realtime_connections.account_id = EXCLUDED.account_id",
    )
    .bind(connection)
    .bind(account)
    .bind(instance)
    .execute(&mut *transaction)
    .await?;
    transaction.commit().await?;
    Ok(online == 0)
}

/// Forgets a connection whose page closed; true when the account has no
/// other that counts, so it has just gone offline.
pub(crate) async fn leave(
    pool: &PgPool,
    connection: Uuid,
    account: Uuid,
) -> Result<bool, AppError> {
    let mut transaction = crate::db::scoped_tx(pool).await?;
    let gone = sqlx::query("DELETE FROM realtime_connections WHERE id = $1 AND account_id = $2")
        .bind(connection)
        .bind(account)
        .execute(&mut *transaction)
        .await?
        .rows_affected();
    let online = fresh(&mut transaction, account).await?;
    transaction.commit().await?;
    Ok(gone > 0 && online == 0)
}

async fn fresh(connection: &mut sqlx::PgConnection, account: Uuid) -> Result<i64, AppError> {
    Ok(sqlx::query_scalar::<_, i64>(
        "SELECT count(*) FROM realtime_connections \
         WHERE account_id = $1 AND seen_at > now() - make_interval(secs => $2)",
    )
    .bind(account)
    .bind(FRESH_SECONDS as f64)
    .fetch_one(&mut *connection)
    .await?)
}

/// Deletes the connections whose last ticket ran out, and answers the
/// accounts that have none left: they went offline without saying so.
async fn lapsed(pool: &PgPool) -> Result<Vec<Uuid>, AppError> {
    Ok(sqlx::query_scalar::<_, Uuid>(
        r#"
        WITH gone AS (
            DELETE FROM realtime_connections
            WHERE seen_at <= now() - make_interval(secs => $1)
            RETURNING account_id
        )
        SELECT DISTINCT gone.account_id
        FROM gone
        WHERE NOT EXISTS (
            SELECT 1 FROM realtime_connections live
            WHERE live.account_id = gone.account_id
              AND live.seen_at > now() - make_interval(secs => $1)
        )
        "#,
    )
    .bind(FRESH_SECONDS as f64)
    .fetch_all(crate::db::scoped(pool))
    .await?)
}

/// Tells the account's workspaces it came online or went offline.
pub(crate) async fn announce(
    state: &AppState,
    account: Uuid,
    mut workspaces: Vec<Uuid>,
    online: bool,
) {
    workspaces.sort();
    super::ephemeral::publish(
        state,
        super::ephemeral::EphemeralFrame::Presence {
            account,
            workspaces,
            online,
        },
    )
    .await;
}

/// Forgets the connections whose last ticket ran out and tells the
/// workspaces of each account that has none left that it went offline.
/// Answers how many accounts that was.
pub async fn sweep(state: &AppState) -> Result<usize, AppError> {
    let gone = lapsed(&state.pool).await?;
    for account in &gone {
        let set = super::hub::subscription_for(state, *account).await?;
        announce(
            state,
            *account,
            set.workspaces.iter().copied().collect(),
            false,
        )
        .await;
    }
    Ok(gone.len())
}

/// The sweep, as a recurring job: any `work` instance may run it.
pub fn register_jobs(registry: &mut crate::jobs::JobRegistry) {
    registry.register(SWEEP_KIND, |context| async move {
        sweep(&context.state).await?;
        Ok(())
    });
    registry.every(SWEEP_KIND, SWEEP_EVERY);
}

/// The accounts online in a workspace now: an enabled member with a
/// connection that counts.
pub async fn online_in(pool: &PgPool, workspace: Uuid) -> Result<Vec<Uuid>, AppError> {
    Ok(sqlx::query_scalar::<_, Uuid>(
        r#"
        SELECT DISTINCT member.actor_id
        FROM organization_memberships member
        JOIN realtime_connections live ON live.account_id = member.actor_id
        WHERE member.organization_id = $1 AND member.enabled
          AND live.seen_at > now() - make_interval(secs => $2)
        ORDER BY member.actor_id
        "#,
    )
    .bind(workspace)
    .bind(FRESH_SECONDS as f64)
    .fetch_all(crate::db::scoped(pool))
    .await?)
}
