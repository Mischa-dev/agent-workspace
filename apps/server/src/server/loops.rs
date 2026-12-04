//! The server's background loops, each watched by name.
//!
//! Every loop is meant to run until shutdown. One that returns early, fails
//! or panics would otherwise leave a server that looks healthy and quietly
//! does less (no sequencer, no heartbeat, no wake-ups), so the first loop to
//! end before a shutdown was asked for stops the whole server with an error
//! that names it: the service manager restarts it, and the log says why.
//!
//! Each loop is its own task, so a panic in one never takes the others'
//! state with it, and a loop that won't stop after a failure is abandoned
//! once the grace runs out.

use std::{any::Any, future::Future, panic::AssertUnwindSafe, time::Duration};

use anyhow::bail;
use futures_util::FutureExt;
use tokio::{sync::watch, task::JoinSet, time::Instant};

/// How long the other loops get to stop after one has failed.
const GRACE: Duration = Duration::from_secs(30);

/// How one loop ended.
struct Ended {
    name: &'static str,
    outcome: Result<(), String>,
}

pub(crate) struct Loops {
    tasks: JoinSet<Ended>,
    grace: Duration,
}

impl Loops {
    pub(crate) fn new() -> Self {
        Self {
            tasks: JoinSet::new(),
            grace: GRACE,
        }
    }

    /// Runs `work` as the loop called `name`. An error it returns counts as
    /// a failure whenever it ends; returning at all before shutdown does too.
    pub(crate) fn watch<F, E>(&mut self, name: &'static str, work: F)
    where
        F: Future<Output = Result<(), E>> + Send + 'static,
        E: Into<anyhow::Error>,
    {
        self.tasks.spawn(async move {
            let outcome = match AssertUnwindSafe(work).catch_unwind().await {
                Ok(Ok(())) => Ok(()),
                Ok(Err(error)) => Err(format!("failed: {:#}", error.into())),
                Err(panic) => Err(format!("panicked: {}", panic_text(panic.as_ref()))),
            };
            Ended { name, outcome }
        });
    }

    /// A loop that has no error of its own to return.
    pub(crate) fn watch_plain<F>(&mut self, name: &'static str, work: F)
    where
        F: Future<Output = ()> + Send + 'static,
    {
        self.watch(name, async move {
            work.await;
            Ok::<(), std::convert::Infallible>(())
        });
    }

    /// Stops every loop where it stands, as a crash would.
    pub(crate) fn abort(mut self) {
        self.tasks.abort_all();
    }

    /// Waits for every loop to end. Until `shutdown` is true none should:
    /// the first that does is an error, `failing` runs once, `shutdown` is
    /// sent for the rest, and whatever is still running when the grace ends
    /// is aborted. After an asked-for shutdown the loops take the time they
    /// need, and only one that returns an error or panics is a failure.
    pub(crate) async fn wait(
        mut self,
        shutdown: &watch::Sender<bool>,
        failing: impl FnOnce(),
    ) -> anyhow::Result<()> {
        let mut failing = Some(failing);
        let mut failures: Vec<String> = Vec::new();
        let mut deadline: Option<Instant> = None;
        loop {
            let joined = match deadline {
                None => self.tasks.join_next().await,
                Some(deadline) => {
                    match tokio::time::timeout_at(deadline, self.tasks.join_next()).await {
                        Ok(joined) => joined,
                        Err(_) => {
                            let left = self.tasks.len();
                            tracing::error!(left, "background loops did not stop; aborting them");
                            failures.push(format!(
                                "{left} background loop(s) did not stop within {} s and were aborted",
                                self.grace.as_secs()
                            ));
                            self.tasks.abort_all();
                            break;
                        }
                    }
                }
            };
            let Some(joined) = joined else {
                break;
            };
            let asked = *shutdown.borrow();
            let failure = match joined {
                Ok(Ended {
                    name,
                    outcome: Err(why),
                }) => Some(format!("{name} {why}")),
                Ok(Ended {
                    name,
                    outcome: Ok(()),
                }) if !asked => Some(format!("{name} stopped unexpectedly")),
                Ok(_) => None,
                Err(error) => Some(format!("a background loop was cancelled: {error}")),
            };
            let Some(failure) = failure else {
                continue;
            };
            tracing::error!(failure, "a background loop ended; the server is stopping");
            failures.push(failure);
            if !asked {
                if let Some(failing) = failing.take() {
                    failing();
                }
                let _ = shutdown.send(true);
                deadline = Some(Instant::now() + self.grace);
            }
        }
        if failures.is_empty() {
            Ok(())
        } else {
            bail!("{}", failures.join("; "))
        }
    }
}

fn panic_text(panic: &(dyn Any + Send)) -> &str {
    panic
        .downcast_ref::<&'static str>()
        .copied()
        .or_else(|| panic.downcast_ref::<String>().map(String::as_str))
        .unwrap_or("(no message)")
}

#[cfg(test)]
mod tests {
    use std::sync::{
        Arc,
        atomic::{AtomicBool, Ordering},
    };

    use super::*;

    async fn until_shutdown(mut shutdown: watch::Receiver<bool>) {
        while !*shutdown.borrow() {
            if shutdown.changed().await.is_err() {
                return;
            }
        }
    }

    fn quick() -> Loops {
        Loops {
            grace: Duration::from_millis(100),
            ..Loops::new()
        }
    }

    #[tokio::test]
    async fn loops_that_end_after_a_shutdown_are_fine() {
        let (shutdown, receiver) = watch::channel(false);
        let mut loops = quick();
        loops.watch_plain("first", until_shutdown(receiver.clone()));
        loops.watch("second", async move {
            until_shutdown(receiver).await;
            Ok::<(), std::io::Error>(())
        });
        let _ = shutdown.send(true);
        let failed = AtomicBool::new(false);
        loops
            .wait(&shutdown, || failed.store(true, Ordering::Relaxed))
            .await
            .expect("a clean stop");
        assert!(!failed.load(Ordering::Relaxed));
    }

    #[tokio::test]
    async fn a_loop_that_returns_early_stops_the_server_and_is_named() {
        let (shutdown, receiver) = watch::channel(false);
        let stopped = Arc::new(AtomicBool::new(false));
        let mut loops = quick();
        loops.watch_plain("the sequencer", async {});
        loops.watch_plain("the heartbeat", {
            let stopped = Arc::clone(&stopped);
            async move {
                until_shutdown(receiver).await;
                stopped.store(true, Ordering::Relaxed);
            }
        });
        let failed = AtomicBool::new(false);
        let error = loops
            .wait(&shutdown, || failed.store(true, Ordering::Relaxed))
            .await
            .expect_err("a loop ended early");
        assert_eq!(error.to_string(), "the sequencer stopped unexpectedly");
        assert!(failed.load(Ordering::Relaxed), "the failure step ran");
        assert!(*shutdown.borrow(), "the other loops were told to stop");
        assert!(stopped.load(Ordering::Relaxed), "and were waited for");
    }

    #[tokio::test]
    async fn a_panic_or_an_error_stops_the_server_and_is_named() {
        let (shutdown, receiver) = watch::channel(false);
        let mut loops = quick();
        loops.watch_plain("the tail", async { panic!("position went backwards") });
        loops.watch_plain("the heartbeat", until_shutdown(receiver));
        let error = loops.wait(&shutdown, || {}).await.expect_err("a panic");
        assert_eq!(
            error.to_string(),
            "the tail panicked: position went backwards"
        );

        let (shutdown, _receiver) = watch::channel(false);
        let mut loops = quick();
        loops.watch("the job workers", async {
            Err::<(), _>(std::io::Error::other("no database"))
        });
        let error = loops.wait(&shutdown, || {}).await.expect_err("an error");
        assert_eq!(error.to_string(), "the job workers failed: no database");
    }

    #[tokio::test]
    async fn an_error_during_an_asked_for_shutdown_is_still_reported() {
        let (shutdown, receiver) = watch::channel(false);
        let mut loops = quick();
        loops.watch("the scheduler", async move {
            until_shutdown(receiver).await;
            Err::<(), _>(std::io::Error::other("a run was left behind"))
        });
        let _ = shutdown.send(true);
        let failed = AtomicBool::new(false);
        let error = loops
            .wait(&shutdown, || failed.store(true, Ordering::Relaxed))
            .await
            .expect_err("the scheduler's error");
        assert_eq!(
            error.to_string(),
            "the scheduler failed: a run was left behind"
        );
        assert!(
            !failed.load(Ordering::Relaxed),
            "nothing new to stop: the shutdown was already asked for"
        );
    }

    #[tokio::test]
    async fn a_loop_that_ignores_the_shutdown_is_abandoned_after_the_grace() {
        let (shutdown, _receiver) = watch::channel(false);
        let mut loops = quick();
        loops.watch_plain("the listener", async {});
        loops.watch_plain("stuck", std::future::pending());
        let error = loops.wait(&shutdown, || {}).await.expect_err("a failure");
        let text = error.to_string();
        assert!(
            text.starts_with(
                "the listener stopped unexpectedly; 1 background loop(s) did not stop"
            ),
            "{text}"
        );
    }
}
