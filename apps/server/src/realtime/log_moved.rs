//! "The log moved", for reads that are waiting on it.
//!
//! A long-poll or stream with nothing to deliver waits for the log to gain
//! a position. Each waiter used to ask the database for the log's head
//! twice a second on its own, so a hundred idle agent connections were two
//! hundred queries a second for nothing. Now the waiters on an instance
//! share one signal: the wake listener (`wake`) says so when the sequencer
//! announces new positions, and every waiter hears it at once.
//!
//! The announcement names the workspaces the new positions are in, and a
//! waiter reads on only when one of its own is among them: a busy workspace
//! costs the connections waiting in another nothing. What is kept for that
//! is a fixed number of counters, not one per workspace: a workspace counts
//! on the one its id falls on, and two sharing one only wake each other's
//! waiters once in a while.
//!
//! A notification is never the only way to learn of an event (ruling R24
//! rule 3): a waiter also looks at the head itself, every [`LOOK_LISTENING`]
//! while the listener is connected and every [`LOOK_POLLING`] while it
//! isn't (it is off behind a transaction pooler, or reconnecting). Those
//! looks are shared too: one answer serves every waiter that asks within
//! [`SHARE`], so an instance on its polls alone makes about two head
//! queries a second however many connections wait.
//!
//! This is a wake-up for this instance's own waiters, not shared state:
//! what a read returns still comes from the log, on any instance.

use std::{
    sync::{
        Arc,
        atomic::{AtomicBool, AtomicU64, Ordering},
    },
    time::Duration,
};

use sqlx::PgPool;
use tokio::{
    sync::{Mutex, watch},
    time::Instant,
};
use uuid::Uuid;

use crate::error::AppError;

/// How often a waiter looks for itself while the listener is connected: a
/// lost wake costs this much at most.
pub const LOOK_LISTENING: Duration = Duration::from_secs(5);
/// How often a waiter looks while there is no listener.
pub const LOOK_POLLING: Duration = Duration::from_millis(500);
/// How long one look at the head answers for everyone on the instance.
const SHARE: Duration = Duration::from_millis(400);
/// The least time between a waiter's wake-ups, so a burst of events that
/// aren't for it costs it a few reads a second, not one per event. Each
/// read is a transaction of its own (about 2 ms of a pooled connection),
/// and every waiter on the instance makes one: at ten a second, a hundred
/// waiting agents in a busy workspace held a fifth of the pool for nothing.
/// The first wake after a quiet spell isn't delayed; in a busy one an event
/// reaches a waiting connection this much later at most.
const MIN_GAP: Duration = Duration::from_millis(250);

/// How many counters the workspaces share.
const COUNTERS: usize = 64;

/// The counter `workspace` counts on. Ids are random in their last bytes.
fn counter_of(workspace: Uuid) -> usize {
    usize::from(workspace.as_bytes()[15]) % COUNTERS
}

#[derive(Clone)]
pub struct LogMoved {
    inner: Arc<Inner>,
}

struct Inner {
    /// Counts wakes; its value means nothing, a change means "look".
    moved: watch::Sender<u64>,
    /// How often each counter's workspaces were announced; a change in one
    /// of a waiter's own means the wake is for it.
    announced: [AtomicU64; COUNTERS],
    /// Whether the wake listener is connected.
    listening: AtomicBool,
    /// The last shared look at the head, and when.
    looked: Mutex<Option<(Instant, i64)>>,
}

impl Default for LogMoved {
    fn default() -> Self {
        Self {
            inner: Arc::new(Inner {
                moved: watch::channel(0).0,
                announced: std::array::from_fn(|_| AtomicU64::new(0)),
                listening: AtomicBool::new(false),
                looked: Mutex::new(None),
            }),
        }
    }
}

impl LogMoved {
    /// New positions may be anywhere (the listener just connected, or an
    /// announcement named no workspaces): every waiter looks now.
    pub fn wake_all(&self) {
        for counter in &self.inner.announced {
            counter.fetch_add(1, Ordering::Relaxed);
        }
        self.signal();
    }

    /// New positions were announced in `workspaces`: whoever waits on one
    /// of them looks now.
    pub fn wake(&self, workspaces: &[Uuid]) {
        for workspace in workspaces {
            self.inner.announced[counter_of(*workspace)].fetch_add(1, Ordering::Relaxed);
        }
        self.signal();
    }

    /// The counters as they are.
    fn announced(&self) -> [u64; COUNTERS] {
        std::array::from_fn(|at| self.inner.announced[at].load(Ordering::Relaxed))
    }

    /// After the counters: the channel's lock orders them, so a waiter that
    /// sees this change sees theirs.
    fn signal(&self) {
        self.inner
            .moved
            .send_modify(|count| *count = count.wrapping_add(1));
    }

    /// The listener connected or dropped.
    pub fn listening(&self, up: bool) {
        self.inner.listening.store(up, Ordering::Relaxed);
    }

    /// Start waiting. Subscribe before the read whose emptiness you will
    /// wait on, so a position given out in between still wakes you.
    pub fn subscribe(&self) -> Waiter {
        Waiter {
            moved: self.inner.moved.subscribe(),
            heard: self.announced(),
            log: self.clone(),
            last_woke: None,
        }
    }

    fn look_every(&self) -> Duration {
        if self.inner.listening.load(Ordering::Relaxed) {
            LOOK_LISTENING
        } else {
            LOOK_POLLING
        }
    }

    /// The log's head, from a look no older than [`SHARE`]: one query for
    /// everyone who asks while it runs or just after.
    async fn head(&self, pool: &PgPool) -> Result<i64, AppError> {
        let mut looked = self.inner.looked.lock().await;
        if let Some((at, head)) = *looked
            && at.elapsed() < SHARE
        {
            return Ok(head);
        }
        let head = crate::db::scoped_one(pool, async |connection| {
            crate::events::head(connection).await
        })
        .await?;
        *looked = Some((Instant::now(), head));
        Ok(head)
    }
}

/// One read's place in the queue of those waiting for the log to move.
pub struct Waiter {
    moved: watch::Receiver<u64>,
    /// The counters when it last read on.
    heard: [u64; COUNTERS],
    log: LogMoved,
    last_woke: Option<Instant>,
}

impl Waiter {
    /// Returns when the log may have moved past `seen` (the head as the
    /// last read saw it) in one of `workspaces`, or at `deadline`. `seen` is
    /// brought up to date when a look finds it moved.
    pub async fn wait(
        &mut self,
        pool: &PgPool,
        workspaces: &[Uuid],
        seen: &mut i64,
        deadline: Instant,
    ) -> Result<(), AppError> {
        // Not moved by the wakes that are for others: they never put this
        // waiter's own look off.
        let mut next_look = Instant::now() + self.log.look_every();
        // A wake that came since the last read counts at once.
        loop {
            if Instant::now() >= deadline {
                return Ok(());
            }
            tokio::select! {
                // The sender lives as long as `log`, which this holds.
                _ = self.moved.changed() => {
                    let announced = self.log.announced();
                    if workspaces.iter().any(|workspace| {
                        let at = counter_of(*workspace);
                        announced[at] != self.heard[at]
                    }) {
                        self.heard = announced;
                        break;
                    }
                }
                () = tokio::time::sleep_until(deadline.min(next_look)) => {
                    if Instant::now() >= deadline {
                        return Ok(());
                    }
                    let head = self.log.head(pool).await?;
                    if head != *seen {
                        *seen = head;
                        break;
                    }
                    next_look = Instant::now() + self.log.look_every();
                }
            }
        }
        if let Some(last) = self.last_woke {
            tokio::time::sleep_until((last + MIN_GAP).min(deadline)).await;
        }
        self.last_woke = Some(Instant::now());
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const HERE: Uuid = Uuid::from_u128(1);
    const ELSEWHERE: Uuid = Uuid::from_u128(2);

    /// A pool that never connects: these waits must end without a query.
    fn no_database() -> PgPool {
        sqlx::postgres::PgPoolOptions::new()
            .connect_lazy("postgres://nobody@127.0.0.1:1/none")
            .expect("a lazy pool")
    }

    #[tokio::test]
    async fn a_wake_ends_every_wait_without_a_query() {
        let log = LogMoved::default();
        log.listening(true);
        let pool = no_database();
        let waits = (0..50).map(|_| {
            let mut waiter = log.subscribe();
            let pool = pool.clone();
            async move {
                let mut seen = 7;
                let started = Instant::now();
                waiter
                    .wait(&pool, &[HERE], &mut seen, started + Duration::from_secs(4))
                    .await
                    .expect("woken, not looked");
                (started.elapsed(), seen)
            }
        });
        let (waited, ()) = tokio::join!(futures_util::future::join_all(waits), async {
            tokio::time::sleep(Duration::from_millis(50)).await;
            log.wake(&[HERE]);
        });
        for (took, seen) in waited {
            assert!(took < Duration::from_secs(2), "woken after {took:?}");
            assert_eq!(seen, 7, "a wake reads nothing itself");
        }
    }

    #[tokio::test]
    async fn a_wake_between_subscribing_and_waiting_is_not_lost() {
        let log = LogMoved::default();
        log.listening(true);
        let mut waiter = log.subscribe();
        log.wake(&[HERE]);
        let mut seen = 0;
        let started = Instant::now();
        waiter
            .wait(
                &no_database(),
                &[HERE],
                &mut seen,
                started + Duration::from_secs(4),
            )
            .await
            .expect("woken");
        assert!(started.elapsed() < Duration::from_secs(1));
    }

    #[tokio::test]
    async fn the_deadline_ends_a_wait_nothing_woke() {
        let log = LogMoved::default();
        log.listening(true);
        let mut waiter = log.subscribe();
        let mut seen = 0;
        let started = Instant::now();
        waiter
            .wait(
                &no_database(),
                &[HERE],
                &mut seen,
                started + Duration::from_millis(80),
            )
            .await
            .expect("the deadline, before any look");
        assert!(started.elapsed() >= Duration::from_millis(80));
    }

    #[tokio::test]
    async fn a_burst_of_wakes_is_a_few_wake_ups() {
        let log = LogMoved::default();
        log.listening(true);
        let mut waiter = log.subscribe();
        let pool = no_database();
        let noisy = {
            let log = log.clone();
            async move {
                for _ in 0..200 {
                    log.wake(&[HERE]);
                    tokio::time::sleep(Duration::from_millis(2)).await;
                }
            }
        };
        let counting = async {
            let mut wake_ups = 0;
            let until = Instant::now() + Duration::from_millis(400);
            let mut seen = 0;
            while Instant::now() < until {
                waiter
                    .wait(&pool, &[HERE], &mut seen, until)
                    .await
                    .expect("woken");
                wake_ups += 1;
            }
            wake_ups
        };
        let ((), wake_ups) = tokio::join!(noisy, counting);
        assert!(wake_ups <= 3, "{wake_ups} wake-ups for 200 wakes in 0.4 s");
    }

    /// Events elsewhere never end a wait here, however many there are, and
    /// one here still does.
    #[tokio::test]
    async fn another_workspaces_events_wake_nobody_here() {
        let log = LogMoved::default();
        log.listening(true);
        let mut waiter = log.subscribe();
        let pool = no_database();
        let mut seen = 0;
        let noisy = async {
            for _ in 0..50 {
                log.wake(&[ELSEWHERE]);
                tokio::time::sleep(Duration::from_millis(4)).await;
            }
            log.wake(&[ELSEWHERE, HERE]);
        };
        let started = Instant::now();
        let (woken, ()) = tokio::join!(
            waiter.wait(&pool, &[HERE], &mut seen, started + Duration::from_secs(4)),
            noisy
        );
        woken.expect("woken");
        let took = started.elapsed();
        assert!(
            took >= Duration::from_millis(200) && took < Duration::from_secs(2),
            "woken after {took:?}"
        );
    }

    /// While others are busy a waiter still looks for itself on time: the
    /// look is what finds a wake that was lost. (Here it asks a database
    /// that isn't there, which is how the test knows it asked.)
    #[tokio::test(start_paused = true)]
    async fn a_waiters_own_look_is_not_put_off_by_others() {
        let log = LogMoved::default();
        log.listening(true);
        let mut waiter = log.subscribe();
        let pool = sqlx::postgres::PgPoolOptions::new()
            .acquire_timeout(Duration::from_millis(100))
            .connect_lazy("postgres://nobody@127.0.0.1:1/none")
            .expect("a lazy pool");
        let started = Instant::now();
        let mut seen = 0;
        let looked = tokio::select! {
            looked = waiter.wait(&pool, &[HERE], &mut seen, started + Duration::from_secs(60)) => looked,
            () = async {
                loop {
                    log.wake(&[ELSEWHERE]);
                    tokio::time::sleep(Duration::from_secs(1)).await;
                }
            } => unreachable!("the noise never ends"),
        };
        assert!(looked.is_err(), "it looked");
        assert!(started.elapsed() < LOOK_LISTENING * 2);
    }

    #[tokio::test]
    async fn waking_everyone_wakes_every_workspaces_waiters() {
        let log = LogMoved::default();
        log.listening(true);
        let pool = no_database();
        for workspace in [HERE, ELSEWHERE] {
            let mut waiter = log.subscribe();
            log.wake_all();
            let started = Instant::now();
            waiter
                .wait(
                    &pool,
                    &[workspace],
                    &mut 0,
                    started + Duration::from_secs(4),
                )
                .await
                .expect("woken");
            assert!(started.elapsed() < Duration::from_secs(1));
        }
    }
}
