//! Startup under a lease (H1.15): the work a server does once before it
//! listens (legacy preflights, migrations, role reconciliation, default
//! workflows) runs under the `server.startup` lease, so two processes
//! started at once against one database never run it side by side. The
//! one that takes the lease does it; the others wait, then find nothing
//! left to do. A process that waits longer than its limit exits non-zero,
//! so the orchestrator starts it again.
//!
//! The lease lives in the `leases` table (K5.2), and its holder counts on
//! it by the cluster leases' rule (`agent_workspace_kernel::cluster`): for
//! two thirds of its life from the moment it sent the take or renewal that
//! last set when it expires, never from when the answer came back. A
//! database without that
//! table yet (a first install, or one from before K5) has nothing to share
//! the work with but another first start; the migrator's own lock covers
//! that once, and the next start takes the lease.

use std::{future::Future, time::Duration};

use agent_workspace_kernel::cluster::{still_sure, sure_for};
use sqlx::PgPool;
use tokio::time::Instant;
use uuid::Uuid;

/// The lease's name; the same as `LeaseName::StartupMaintenance`.
pub const LEASE: &str = "server.startup";
/// How long the lease lives between renewals.
const TTL: Duration = Duration::from_secs(60);
/// How often a holder renews it, and a waiter looks again. Much more often
/// than the rule asks, so a few failed renewals cost nothing.
const RENEW: Duration = Duration::from_secs(5);

/// The lease as one statement left it: its token, and when the statement
/// was sent, which is what the holder counts on it from.
#[derive(Debug, PartialEq, Eq)]
struct Taken {
    token: i64,
    sent: Instant,
}

/// What a waiting process saw.
#[derive(Debug, PartialEq, Eq)]
enum Waited {
    /// It took the lease.
    Took(Taken),
    /// No `leases` table yet: nothing to take.
    NoTable,
}

async fn leases_exist(pool: &PgPool) -> Result<bool, sqlx::Error> {
    sqlx::query_scalar::<_, bool>("SELECT to_regclass('leases') IS NOT NULL")
        .fetch_one(crate::db::scoped(pool))
        .await
}

/// Takes the lease for `holder`, or renews it; the lease when held.
async fn take(pool: &PgPool, holder: Uuid) -> Result<Option<Taken>, sqlx::Error> {
    let sent = Instant::now();
    let token = sqlx::query_scalar::<_, i64>(
        r#"
        INSERT INTO leases AS l (name, holder_instance_id, token, acquired_at, expires_at)
        VALUES ($1, $2, 1, now(), now() + make_interval(secs => $3))
        ON CONFLICT (name) DO UPDATE SET
            token = CASE WHEN l.holder_instance_id = EXCLUDED.holder_instance_id
                              AND l.expires_at > now()
                         THEN l.token ELSE l.token + 1 END,
            acquired_at = CASE WHEN l.holder_instance_id = EXCLUDED.holder_instance_id
                                    AND l.expires_at > now()
                               THEN l.acquired_at ELSE now() END,
            holder_instance_id = EXCLUDED.holder_instance_id,
            expires_at = EXCLUDED.expires_at
        WHERE l.expires_at <= now() OR l.holder_instance_id = EXCLUDED.holder_instance_id
        RETURNING token
        "#,
    )
    .bind(LEASE)
    .bind(holder)
    .bind(TTL.as_secs_f64())
    .fetch_optional(crate::db::scoped(pool))
    .await?;
    Ok(token.map(|token| Taken { token, sent }))
}

async fn release(pool: &PgPool, holder: Uuid, token: i64) -> Result<(), sqlx::Error> {
    sqlx::query(
        "UPDATE leases SET expires_at = now() \
         WHERE name = $1 AND holder_instance_id = $2 AND token = $3 AND expires_at > now()",
    )
    .bind(LEASE)
    .bind(holder)
    .bind(token)
    .execute(crate::db::scoped(pool))
    .await?;
    Ok(())
}

/// Waits until `holder` takes the lease, for at most `limit`.
async fn wait_for(pool: &PgPool, holder: Uuid, limit: Duration) -> anyhow::Result<Waited> {
    let started = Instant::now();
    loop {
        if !leases_exist(pool).await? {
            return Ok(Waited::NoTable);
        }
        match take(pool, holder).await? {
            Some(taken) if still_sure(taken.sent.elapsed(), TTL) => {
                return Ok(Waited::Took(taken));
            }
            // Answered too late to count on: it may have run out on the
            // way, and be someone else's by now. Ask again.
            Some(_) => continue,
            None => {}
        }
        if started.elapsed() >= limit {
            anyhow::bail!(
                "another server held {LEASE} for longer than {}s; exiting so this one is \
                 started again",
                limit.as_secs()
            );
        }
        tokio::time::sleep(RENEW).await;
    }
}

/// Runs `work` under the lease: waits for it (reporting "waiting" through
/// `waiting`), keeps it while `work` runs, and lets it go after. `work`
/// runs on this task (rule 5): the renewals share it through `select!`.
pub async fn under_lease<T>(
    pool: &PgPool,
    limit: Duration,
    waiting: impl FnOnce(),
    work: impl Future<Output = anyhow::Result<T>>,
) -> anyhow::Result<T> {
    let holder = Uuid::now_v7();
    let token = match tokio::time::timeout(RENEW, wait_for(pool, holder, Duration::ZERO)).await {
        Ok(Ok(waited)) => waited,
        // Held elsewhere (or slow to answer): say so, then wait in earnest.
        Ok(Err(_)) | Err(_) => {
            waiting();
            wait_for(pool, holder, limit).await?
        }
    };
    let Waited::Took(taken) = token else {
        return work.await;
    };
    let token = taken.token;
    // The work lives in this block, so when the lease can't be kept it is
    // dropped (an open migration's transaction with it) before anything
    // below runs.
    let (result, finished) = {
        tokio::pin!(work);
        let mut renew = tokio::time::interval(RENEW);
        renew.tick().await;
        let mut sure_from = taken.sent;
        loop {
            // Fenced: the work stops while a third of the lease is left, so
            // it can't lapse and another process take it while this one
            // still writes.
            let give_up_at = sure_from + sure_for(TTL);
            tokio::select! {
                result = &mut work => break (result, true),
                () = tokio::time::sleep_until(give_up_at) => {
                    break (
                        Err(anyhow::anyhow!(
                            "{LEASE} not renewed for {}s; stopping before it can lapse",
                            sure_from.elapsed().as_secs()
                        )),
                        false,
                    );
                }
                _ = renew.tick() => {
                    // A renewal that hangs counts as failed, and never
                    // outlasts the moment to stop.
                    let patience = give_up_at.min(Instant::now() + RENEW);
                    match tokio::time::timeout_at(patience, take(pool, holder)).await {
                        Ok(Ok(Some(renewed))) if renewed.token == token => {
                            sure_from = sure_from.max(renewed.sent);
                        }
                        Ok(Ok(_)) => {
                            break (
                                Err(anyhow::anyhow!(
                                    "{LEASE} was taken over while starting; exiting"
                                )),
                                false,
                            );
                        }
                        Ok(Err(error)) => {
                            tracing::warn!(%error, "{LEASE} not renewed; trying again");
                        }
                        Err(_) => tracing::warn!("{LEASE} renewal timed out; trying again"),
                    }
                }
            }
        }
    };
    // Stopped by the fence or a takeover, the lease isn't let go: it runs
    // out on its own, so the database has a round or more to finish
    // cancelling what the dropped work had in flight before another
    // process can take it.
    if !finished {
        return result;
    }
    if let Err(error) = release(pool, holder, token).await {
        tracing::warn!(%error, "{LEASE} not released; it runs out instead");
    }
    result
}

#[cfg(test)]
mod tests {
    use std::time::Duration;

    #[test]
    fn a_holder_has_several_renewals_before_it_must_stop() {
        // The rule gives two thirds of the lease; a renewal and its wait
        // take two rounds at most.
        let sure_for = agent_workspace_kernel::cluster::sure_for(super::TTL);
        assert_eq!(sure_for, Duration::from_secs(40));
        assert!(super::RENEW * 2 * 4 <= sure_for);
    }

    #[test]
    fn the_lease_is_the_one_the_cluster_names() {
        assert_eq!(
            super::LEASE,
            crate::cluster::LeaseName::StartupMaintenance.to_string()
        );
    }
}
