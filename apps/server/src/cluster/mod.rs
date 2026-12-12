//! Any number of servers (K5 3.2): each process registers as an instance in
//! `server_instances`, beats every third of the lease time to live, and
//! holds leases for the work that must run in only one place at a time.
//!
//! Rules: every time is the database's clock; a lease is renewed with the
//! heartbeat in one statement; another instance takes it only after it
//! expires. An instance counts on a lease for two thirds of the time to
//! live, on its own monotonic clock, from the moment it sent the statement
//! that last set when that lease expires (the take, or a renewal that
//! renewed it); then it treats the lease as lost and stops the work under
//! it, a third of the time to live before anyone else may take over. A take
//! answered too late to count on is let go, and every take gets a token
//! nobody has held, so nothing still on its way for an earlier holding can
//! touch a later one. A write that must happen only under a lease calls
//! `fence` in its own transaction.
//!
//! The timings are the kernel crate's (`agent_workspace_kernel::cluster`),
//! and its model checks these rules in every order of steps for one lease
//! and two instances; `.claude/skills/cluster-leases/SKILL.md` says what it
//! covers. Read it before changing this file.

pub mod instance;
pub mod leases;

use std::{
    sync::{Arc, Mutex},
    time::Duration,
};

use agent_workspace_kernel::cluster::{renew_every, still_sure, sure_for};
use sqlx::PgPool;
use tokio::{sync::Notify, sync::watch, time::Instant};
use tokio_util::sync::CancellationToken;

pub use instance::{InstanceId, Roles};
pub use leases::{Lease, LeaseName, while_held};

use crate::error::AppError;

/// Runs a statement of the server's own bookkeeping: its instances and its
/// leases, which belong to no workspace. It runs in the scope that sees
/// global tables only, whatever scope the caller has. Begun with no scope
/// at all, each of these logged, on every start, the warning that is there
/// to catch work that forgot its scope.
pub(crate) fn bookkeeping<F: std::future::Future>(
    future: F,
) -> impl std::future::Future<Output = F::Output> {
    crate::tenancy::scoped(crate::tenancy::Tenancy::Anonymous, future)
}

/// The default time to live of a lease.
pub const LEASE_TTL: Duration = Duration::from_secs(15);

/// This instance, its leases and the heartbeat's state. Clones share them.
#[derive(Clone)]
pub struct Cluster {
    inner: Arc<Inner>,
}

struct Inner {
    pool: PgPool,
    id: InstanceId,
    roles: Roles,
    ttl: Duration,
    /// The leases this process holds and the ones it is asking for. They
    /// are this process's own by definition (the database has the shared
    /// truth); two short lists.
    leases: Mutex<Leases>,
    /// Wakes `while_held` loops here when a lease is released, here or (by
    /// the wake listener) on another instance.
    released: Arc<Notify>,
    /// Wakes the heartbeat when a lease is taken, so it knows when to give
    /// the new one up.
    taken: Notify,
}

#[derive(Default)]
struct Leases {
    held: Vec<Holding>,
    /// Names with a take under way: one at a time each, so every answer is
    /// about a token no other call here has seen.
    taking: Vec<LeaseName>,
}

/// A lease this instance holds, and the moment it sent the statement that
/// last set when the lease expires: what it counts on the lease from.
struct Holding {
    lease: Lease,
    sure_from: Instant,
}

impl Holding {
    fn key(&self) -> (String, i64) {
        (self.lease.name.to_string(), self.lease.token)
    }

    fn live(&self, name: &LeaseName) -> bool {
        &self.lease.name == name && !self.lease.lost.is_cancelled()
    }
}

/// A take of `name` under way; dropping it lets the next one start.
struct Taking<'a> {
    cluster: &'a Cluster,
    name: LeaseName,
}

impl Drop for Taking<'_> {
    fn drop(&mut self) {
        let mut leases = self.cluster.leases();
        if let Some(index) = leases.taking.iter().position(|name| name == &self.name) {
            leases.taking.swap_remove(index);
        }
    }
}

impl Cluster {
    /// Register this process as a new instance.
    pub async fn register(
        pool: PgPool,
        roles: Roles,
        label: Option<String>,
        ttl: Duration,
    ) -> Result<Self, AppError> {
        let id = InstanceId::new();
        bookkeeping(crate::db::scoped_one(&pool, async |connection| {
            sqlx::query(
                "INSERT INTO server_instances (id, roles, label, release) VALUES ($1, $2, $3, $4)",
            )
            .bind(id.0)
            .bind(roles.names())
            .bind(label)
            .bind(env!("CARGO_PKG_VERSION"))
            .execute(&mut *connection)
            .await
        }))
        .await?;
        Ok(Self {
            inner: Arc::new(Inner {
                pool,
                id,
                roles,
                ttl,
                leases: Mutex::new(Leases::default()),
                released: Arc::new(Notify::new()),
                taken: Notify::new(),
            }),
        })
    }

    pub fn instance_id(&self) -> InstanceId {
        self.inner.id
    }

    pub fn roles(&self) -> Roles {
        self.inner.roles
    }

    pub fn ttl(&self) -> Duration {
        self.inner.ttl
    }

    pub(crate) fn pool(&self) -> &PgPool {
        &self.inner.pool
    }

    /// How often the heartbeat renews, and how often a standby tries.
    pub fn renew_every(&self) -> Duration {
        renew_every(self.inner.ttl)
    }

    /// Take `name`, or None while another instance holds it (or another
    /// call here is already taking it). Taking a lease this instance
    /// already holds returns the one it holds.
    pub async fn try_acquire(&self, name: LeaseName) -> Result<Option<Lease>, AppError> {
        let _taking = {
            let mut leases = self.leases();
            if let Some(holding) = leases.held.iter().find(|holding| holding.live(&name)) {
                return Ok(Some(holding.lease.clone()));
            }
            if leases.taking.contains(&name) {
                return Ok(None);
            }
            leases.taking.push(name.clone());
            Taking {
                cluster: self,
                name: name.clone(),
            }
        };
        let key = name.to_string();
        let sent = Instant::now();
        let Some(token) = leases::try_acquire(self, &key, self.inner.ttl).await? else {
            return Ok(None);
        };
        // The lease expires a time to live after the statement began, which
        // was after `sent`. An answer this late leaves too little of it to
        // count on: another instance may be about to take it, or has.
        if !still_sure(sent.elapsed(), self.inner.ttl) {
            tracing::warn!(lease = %name, "a lease was taken too slowly to count on; letting it go");
            if let Err(error) = leases::release(self, &key, token).await {
                tracing::warn!(
                    lease = %name,
                    error_category = error.log_category(),
                    "lease not released; it runs out instead"
                );
            }
            return Ok(None);
        }
        let lease = Lease {
            name,
            token,
            lost: CancellationToken::new(),
        };
        {
            let mut leases = self.leases();
            // A lease of the same name held under an older token is gone.
            leases.held.retain(|holding| {
                let stale = holding.lease.name == lease.name;
                if stale {
                    holding.lease.lost.cancel();
                }
                !stale
            });
            leases.held.push(Holding {
                lease: lease.clone(),
                sure_from: sent,
            });
        }
        self.inner.taken.notify_one();
        Ok(Some(lease))
    }

    /// Let `lease` go at once: its work is cancelled and a standby may take
    /// it without waiting for it to run out.
    pub async fn release(&self, lease: &Lease) -> Result<(), AppError> {
        lease.lost.cancel();
        self.leases().held.retain(|holding| {
            !(holding.lease.name == lease.name && holding.lease.token == lease.token)
        });
        let result = leases::release(self, &lease.name.to_string(), lease.token).await;
        self.inner.released.notify_waiters();
        result
    }

    /// Inside a transaction: fails with `AppError::LeaseLost` unless `lease`
    /// is still held, and keeps it from being taken until the transaction
    /// ends.
    pub async fn fence(
        &self,
        transaction: &mut sqlx::PgConnection,
        lease: &Lease,
    ) -> Result<(), AppError> {
        if lease.lost.is_cancelled() {
            return Err(AppError::LeaseLost);
        }
        leases::fence(transaction, self, lease).await
    }

    /// The lease of that name this instance holds now, if any.
    pub fn held_lease(&self, name: &LeaseName) -> Option<Lease> {
        self.leases()
            .held
            .iter()
            .find(|holding| holding.live(name))
            .map(|holding| holding.lease.clone())
    }

    pub fn holds(&self, name: &LeaseName) -> bool {
        self.held_lease(name).is_some()
    }

    /// Resolves when a lease is next released.
    pub(crate) async fn released(&self) {
        self.inner.released.notified().await;
    }

    /// What the wake listener notifies when any instance releases a lease.
    pub fn release_wake(&self) -> Arc<Notify> {
        Arc::clone(&self.inner.released)
    }

    /// One heartbeat: renew what this instance holds. A lease it renewed is
    /// sure again from when this was sent; one it asked about that wasn't
    /// renewed is lost and its work cancelled.
    pub async fn beat(&self) -> Result<(), AppError> {
        let sent = Instant::now();
        let asked = self
            .leases()
            .held
            .iter()
            .map(Holding::key)
            .collect::<Vec<_>>();
        let renewed = leases::renew(self, &asked, self.inner.ttl).await?;
        let mut orphans = Vec::new();
        {
            let mut leases = self.leases();
            leases.held.retain_mut(|holding| {
                let key = holding.key();
                // A lease taken while the renewal ran wasn't asked about.
                if !asked.contains(&key) {
                    return true;
                }
                let kept = renewed.contains(&key);
                if kept {
                    holding.sure_from = holding.sure_from.max(sent);
                } else {
                    holding.lease.lost.cancel();
                }
                kept
            });
            // Renewed but given up meanwhile: let them go. A token is never
            // held twice, so this can't reach a lease taken since.
            for key in &renewed {
                if !leases.held.iter().any(|holding| &holding.key() == key) {
                    orphans.push(key.clone());
                }
            }
        }
        for (name, token) in orphans {
            leases::release(self, &name, token).await?;
        }
        Ok(())
    }

    /// Give up every lease this instance can no longer count on: its work
    /// stops and it isn't renewed, so it runs out.
    fn give_up_unsure(&self) {
        let ttl = self.inner.ttl;
        let mut lost = 0_usize;
        self.leases().held.retain(|holding| {
            let sure = still_sure(holding.sure_from.elapsed(), ttl);
            if !sure {
                holding.lease.lost.cancel();
                lost += 1;
            }
            sure
        });
        if lost > 0 {
            tracing::warn!(
                leases = lost,
                "lease renewal is late; this instance gave up leases it can't count on"
            );
        }
    }

    /// When the next lease has to be given up, unless it is renewed first.
    fn next_give_up(&self) -> Option<Instant> {
        let sure_for = sure_for(self.inner.ttl);
        self.leases()
            .held
            .iter()
            .map(|holding| holding.sure_from + sure_for)
            .min()
    }

    /// Waits until a lease has to be given up, or one is taken (which may
    /// bring that moment forward); gives up what is due.
    async fn watch_deadlines(&self) {
        let due = self.next_give_up();
        tokio::select! {
            () = async {
                match due {
                    Some(due) => tokio::time::sleep_until(due).await,
                    None => std::future::pending().await,
                }
            } => self.give_up_unsure(),
            () = self.inner.taken.notified() => {}
        }
    }

    /// The heartbeat loop: renews every third of the time to live, gives up
    /// each lease the moment it can no longer be counted on (during a slow
    /// renewal too), and at shutdown releases what it holds and marks the
    /// instance stopped. A database error is logged and retried; it never
    /// stops the server.
    pub async fn run_heartbeat(&self, mut shutdown: watch::Receiver<bool>) {
        'beats: loop {
            if *shutdown.borrow() {
                break;
            }
            let started = Instant::now();
            let renewal = self.beat();
            tokio::pin!(renewal);
            let result = loop {
                tokio::select! {
                    result = &mut renewal => break result,
                    () = self.watch_deadlines() => {}
                }
            };
            if let Err(error) = result {
                tracing::warn!(
                    error_category = error.log_category(),
                    "instance heartbeat failed"
                );
            }
            let next = started + self.renew_every();
            loop {
                tokio::select! {
                    () = tokio::time::sleep_until(next) => break,
                    () = self.watch_deadlines() => {}
                    changed = shutdown.changed() => {
                        if changed.is_err() {
                            break 'beats;
                        }
                        break;
                    }
                }
            }
        }
        let held = std::mem::take(&mut self.leases().held);
        for holding in held {
            if let Err(error) = self.release(&holding.lease).await {
                tracing::warn!(
                    error_category = error.log_category(),
                    "lease not released at shutdown; it runs out instead"
                );
            }
        }
        if let Err(error) = self.mark_stopped().await {
            tracing::warn!(
                error_category = error.log_category(),
                "instance not marked stopped"
            );
        }
    }

    pub async fn mark_draining(&self) -> Result<(), AppError> {
        bookkeeping(crate::db::scoped_one(
            &self.inner.pool,
            async |connection| {
                sqlx::query(
            "UPDATE server_instances SET draining_at = coalesce(draining_at, now()) WHERE id = $1",
        )
        .bind(self.inner.id.0)
        .execute(&mut *connection).await
            },
        ))
        .await?;
        Ok(())
    }

    pub async fn mark_stopped(&self) -> Result<(), AppError> {
        bookkeeping(crate::db::scoped_one(&self.inner.pool, async |connection| sqlx::query(
            "UPDATE server_instances \
             SET draining_at = coalesce(draining_at, now()), stopped_at = coalesce(stopped_at, now()) \
             WHERE id = $1",
        )
        .bind(self.inner.id.0)
        .execute(&mut *connection).await)).await?;
        Ok(())
    }

    fn leases(&self) -> std::sync::MutexGuard<'_, Leases> {
        self.inner
            .leases
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
    }
}
