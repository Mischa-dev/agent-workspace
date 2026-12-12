//! "The log moved", for reads that are waiting on it.
//!
//! A long-poll or stream with nothing to deliver waits for the log to gain
//! a position. Each waiter used to ask the database for the log's head
//! twice a second on its own, so a hundred idle agent connections were two
//! hundred queries a second for nothing. Now the waiters on an instance
//! share one signal: the wake listener (`wake`) says so when the sequencer
//! announces new positions, and every waiter hears it at once.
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
        atomic::{AtomicBool, Ordering},
    },
    time::Duration,
};

use sqlx::PgPool;
use tokio::{
    sync::{Mutex, watch},
    time::Instant,
};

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

#[derive(Clone)]
pub struct LogMoved {
    inner: Arc<Inner>,
}

struct Inner {
    /// Counts wakes; its value means nothing, a change means "look".
    moved: watch::Sender<u64>,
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
                listening: AtomicBool::new(false),
                looked: Mutex::new(None),
            }),
        }
    }
}

impl LogMoved {
    /// New positions were announced, or may have been missed (the listener
    /// just connected): every waiter looks now.
    pub fn wake(&self) {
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
    log: LogMoved,
    last_woke: Option<Instant>,
}

impl Waiter {
    /// Returns when the log may have moved past `seen` (the head as the
    /// last read saw it), or at `deadline`. `seen` is brought up to date
    /// when a look finds it moved.
    pub async fn wait(
        &mut self,
        pool: &PgPool,
        seen: &mut i64,
        deadline: Instant,
    ) -> Result<(), AppError> {
        // A wake that came since the last read counts at once.
        loop {
            let now = Instant::now();
            if now >= deadline {
                return Ok(());
            }
            let next_look = now + self.log.look_every();
            tokio::select! {
                // The sender lives as long as `log`, which this holds.
                _ = self.moved.changed() => break,
                () = tokio::time::sleep_until(deadline.min(next_look)) => {
                    if Instant::now() >= deadline {
                        return Ok(());
                    }
                    let head = self.log.head(pool).await?;
                    if head != *seen {
                        *seen = head;
                        break;
                    }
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
                    .wait(&pool, &mut seen, started + Duration::from_secs(4))
                    .await
                    .expect("woken, not looked");
                (started.elapsed(), seen)
            }
        });
        let (waited, ()) = tokio::join!(futures_util::future::join_all(waits), async {
            tokio::time::sleep(Duration::from_millis(50)).await;
            log.wake();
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
        log.wake();
        let mut seen = 0;
        let started = Instant::now();
        waiter
            .wait(&no_database(), &mut seen, started + Duration::from_secs(4))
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
                    log.wake();
                    tokio::time::sleep(Duration::from_millis(2)).await;
                }
            }
        };
        let counting = async {
            let mut wake_ups = 0;
            let until = Instant::now() + Duration::from_millis(400);
            let mut seen = 0;
            while Instant::now() < until {
                waiter.wait(&pool, &mut seen, until).await.expect("woken");
                wake_ups += 1;
            }
            wake_ups
        };
        let ((), wake_ups) = tokio::join!(noisy, counting);
        assert!(wake_ups <= 3, "{wake_ups} wake-ups for 200 wakes in 0.4 s");
    }
}
