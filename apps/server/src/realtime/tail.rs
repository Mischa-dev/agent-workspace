//! The tail (K5 3.4): each instance follows the log from the head it saw
//! at start (there's nobody to replay to) and hands every event, once, to
//! whoever listens here. It reads on a wake and on a poll, at most one read
//! at a time and 20 a second, 500 events a read; if it falls more than
//! 10,000 positions behind it jumps to the head and says `Resync`.
//!
//! It counts what it sees (position, lag, gaps), and since K5.5 it feeds
//! this instance's sockets (`feed`), which hear of an event from nowhere
//! else. A gap in positions is a bug (the sequencer makes them dense), so it
//! is counted and logged, never skipped silently.

use std::{
    sync::{
        Arc,
        atomic::{AtomicU64, Ordering},
    },
    time::Duration,
};

use sqlx::PgPool;
use tokio::{
    sync::{Notify, broadcast, watch},
    time::Instant,
};

use crate::{
    error::AppError,
    events::{self, LoggedEvent},
};

/// Events per read.
pub const READ: i64 = 500;
/// The fastest the tail reads (20 a second).
const MIN_GAP: Duration = Duration::from_millis(50);
/// The safety poll when no wake comes.
pub const POLL: Duration = Duration::from_millis(250);
/// How far behind before the tail jumps to the head.
pub const JUMP_AFTER: i64 = 10_000;

/// What the tail hands on.
#[derive(Clone, Debug)]
pub enum Tailed {
    /// An event, and the accounts its frame is kept to when it names a
    /// thing restricted to a few people (`realtime::kept`); None when its
    /// whole audience hears it.
    Event(Arc<LoggedEvent>, Option<Arc<[uuid::Uuid]>>),
    /// The tail skipped ahead to this position: what lies between is read
    /// from the log, never from here.
    Resync(i64),
}

/// When the tail last reached the head, for readiness (K5.7). It starts at
/// the head, so it counts as caught up when it starts.
#[derive(Clone)]
pub struct Progress {
    inner: Arc<ProgressInner>,
}

struct ProgressInner {
    started: Instant,
    /// Milliseconds from `started` to the last read that reached the head.
    caught_up: AtomicU64,
}

impl Default for Progress {
    fn default() -> Self {
        Self {
            inner: Arc::new(ProgressInner {
                started: Instant::now(),
                caught_up: AtomicU64::new(0),
            }),
        }
    }
}

impl Progress {
    fn caught_up(&self) {
        let now = u64::try_from(self.inner.started.elapsed().as_millis()).unwrap_or(u64::MAX);
        self.inner.caught_up.fetch_max(now, Ordering::Relaxed);
    }

    /// How long since the tail was last at the head.
    pub fn behind(&self) -> Duration {
        let caught_up = Duration::from_millis(self.inner.caught_up.load(Ordering::Relaxed));
        self.inner.started.elapsed().saturating_sub(caught_up)
    }
}

/// Where the tail's events go; subscribe for a receiver.
pub type TailSender = broadcast::Sender<Tailed>;

pub fn channel() -> TailSender {
    broadcast::channel(4096).0
}

/// Follow the log after `start` (the head when the instance started)
/// until shutdown. Errors are logged and retried.
pub async fn run(
    pool: PgPool,
    start: i64,
    wake: Arc<Notify>,
    sender: TailSender,
    progress: Progress,
    mut shutdown: watch::Receiver<bool>,
) {
    let mut after = start;
    let mut last_read = Instant::now() - MIN_GAP;
    loop {
        if *shutdown.borrow() {
            return;
        }
        let pause =
            match crate::tenancy::system("events.log", step(&pool, &mut after, &sender, &progress))
                .await
            {
                Ok(read) if read >= READ as usize => Duration::ZERO,
                Ok(_) => POLL,
                Err(error) => {
                    tracing::warn!(
                        error_category = error.log_category(),
                        "event tail read failed"
                    );
                    Duration::from_secs(1)
                }
            };
        // At most one read per MIN_GAP, however often it is woken.
        let wait_until = last_read + MIN_GAP;
        last_read = Instant::now();
        if !pause.is_zero() {
            tokio::select! {
                () = wake.notified() => {}
                () = tokio::time::sleep(pause) => {}
                _ = shutdown.changed() => {}
            }
        }
        tokio::time::sleep_until(wait_until).await;
    }
}

/// Hands what the tail reads to this instance's connections until
/// shutdown. After a skip ahead, or falling behind the tail's own channel,
/// every connection here resumes through `api`, as a lagging one does.
pub async fn feed(
    hub: super::RealtimeHub,
    mut events: broadcast::Receiver<Tailed>,
    mut shutdown: watch::Receiver<bool>,
) {
    loop {
        tokio::select! {
            received = events.recv() => match received {
                Ok(Tailed::Event(event, kept)) => hub.deliver_logged(&event, kept.as_deref()),
                Ok(Tailed::Resync(position)) => hub.resync(Some(position)),
                Err(broadcast::error::RecvError::Lagged(skipped)) => {
                    tracing::warn!(skipped, "socket feed fell behind the tail; resync");
                    hub.resync(None);
                }
                Err(broadcast::error::RecvError::Closed) => return,
            },
            changed = shutdown.changed() => {
                if changed.is_err() || *shutdown.borrow() {
                    return;
                }
            }
        }
    }
}

/// One read: returns how many events it handed on.
async fn step(
    pool: &PgPool,
    after: &mut i64,
    sender: &TailSender,
    progress: &Progress,
) -> Result<usize, AppError> {
    let mut connection = crate::db::scoped_tx(pool).await?;
    let head = events::head(&mut connection).await?;
    let position = *after;
    if head - position > JUMP_AFTER {
        tracing::warn!(
            behind = head - position,
            "event tail fell behind; jumping to the head"
        );
        let _ = sender.send(Tailed::Resync(head));
        *after = head;
        progress.caught_up();
        crate::metrics::tail_moved(head, 0, 0);
        return Ok(0);
    }
    let batch = events::tail(&mut connection, position, READ).await?;
    // Asked with the batch, before any of it is handed on: a read that
    // fails here is read again, and nothing restricted went out unkept.
    let kept = super::kept::of_batch(&mut connection, &batch).await?;
    drop(connection);
    let mut expected = position + 1;
    let mut gaps = 0;
    for event in &batch {
        if event.position != expected {
            gaps += 1;
            tracing::error!(
                expected,
                found = event.position,
                "the event log has a gap in positions"
            );
        }
        expected = event.position + 1;
        let _ = sender.send(Tailed::Event(
            Arc::new(event.clone()),
            kept.get(&event.id).cloned(),
        ));
    }
    let reached = batch.last().map_or(position, |event| event.position);
    *after = reached;
    if reached >= head {
        progress.caught_up();
    }
    crate::metrics::tail_moved(reached, (head - reached).max(0), gaps);
    Ok(batch.len())
}
