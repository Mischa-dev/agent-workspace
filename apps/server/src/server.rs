//! The server's assembly (K5.1): the state, the work done once at startup,
//! the listeners and the loops. `main.rs` parses the command line and runs
//! one; the cluster tests run two or more against one database, each with
//! its own state, listener and loops, and stop one gracefully or abruptly.
//!
//! Roles (K5.7) say what an instance runs: `api` serves the app's routes
//! and GitHub's webhooks; `live` holds browsers' sockets and the tail that
//! feeds them; `work` runs the jobs, the log's sequencer and consumers, the
//! reply worker, GitHub's jobs, the one-off startup work and, unless the
//! built-in host is switched off, the host (runs, recovery, repositories).
//! An instance without `api` or `live` answers health checks only. Every
//! instance beats its heartbeat and listens for wakes.
//!
//! With `AGENT_WORKSPACE_WORK_LOOP=off` a `work` instance runs its queue
//! work only when ticked (K5.18, `tick.rs`); the log's sequencer then runs
//! on the `live` instances, so live updates never wait for a tick. Only
//! `work` instances migrate and do the startup work, so an `api` starts
//! cold, with nothing but its pool.

mod loops;
pub mod tick;

use std::{net::SocketAddr, sync::Arc, time::Duration};

use anyhow::Context;
use sqlx::PgPool;
use tokio::{net::TcpListener, sync::watch};

use crate::{
    AppState,
    cluster::Cluster,
    config::AppConfig,
    github,
    health::{self, HealthState, Process},
    hosts::builtin::SupervisorRegistry,
    jobs,
    rate_limit::RateLimiters,
    realtime::RealtimeHub,
    router,
};

/// A server, assembled and ready to listen.
pub struct Server {
    state: AppState,
    cluster: Cluster,
    /// The log's head when this instance started: its tail starts there.
    tail_start: i64,
    jobs: Arc<jobs::JobRegistry>,
}

impl Server {
    /// The state, and the one-time startup work: harnesses, secret
    /// migration (under `server.startup`) and the module registries.
    pub async fn build(config: Arc<AppConfig>, pool: PgPool) -> anyhow::Result<Self> {
        let supervisors =
            SupervisorRegistry::new(&config).context("configure provider supervisors")?;
        let state = AppState {
            config: Arc::clone(&config),
            pool: pool.clone(),
            rate_limits: RateLimiters::for_config(&config),
            realtime: RealtimeHub::with_contract(256, config.live_url.is_some()),
            supervisors,
        };
        state.supervisors.set_host(Arc::new(
            crate::hosts::builtin::harness_host::ServerHost::new(pool.clone(), Arc::clone(&config)),
        ));
        // Registered harnesses load before runs of their kinds are recovered.
        if let Err(error) = crate::hosts::builtin::custom::reload(&state).await {
            tracing::warn!(
                error_category = error.log_category(),
                "registered harnesses not loaded"
            );
        }
        // Run recovery belongs to the built-in host's lease holder (K5.3),
        // which recovers as it takes the lease, here or after taking over.

        // This process as an instance among any number (K5.2); its
        // heartbeat starts with the loops.
        let cluster = Cluster::register(
            pool.clone(),
            config.roles,
            config.instance_label.clone(),
            config.lease_ttl,
        )
        .await
        .context("register this server instance")?;

        // Modules (and their operations) that don't fit together stop the
        // server here, before it takes a request.
        let modules = crate::modules::registry::Registry::global();
        let operations = crate::ops::registry();
        tracing::info!(
            modules = modules.descriptions().len(),
            operations = operations.entries().count(),
            "modules registered"
        );
        // Where this instance's tail starts: the head of every workspace's log.
        let tail_start = crate::tenancy::system("events.log", async {
            let mut connection = crate::db::scoped_tx(&pool)
                .await
                .context("read the log's head")?;
            crate::events::head(&mut connection)
                .await
                .context("read the log's head")
        })
        .await?;
        Ok(Self {
            state,
            cluster,
            tail_start,
            jobs: Arc::new(jobs::default_registry()),
        })
    }

    pub fn state(&self) -> &AppState {
        &self.state
    }

    pub fn cluster(&self) -> &Cluster {
        &self.cluster
    }

    /// Serve on `listener` what this instance's roles serve (the app with
    /// `api`, sockets with `live`, otherwise health checks only), and
    /// GitHub webhooks on `webhooks` with `api`; and start the loops its
    /// roles run.
    pub fn spawn(self, listener: TcpListener, webhooks: Option<TcpListener>) -> RunningServer {
        let Self {
            state,
            cluster,
            tail_start,
            jobs,
        } = self;
        let roles = state.config.roles;
        let host = roles.work && state.config.builtin_host;
        // Queue work loops here, or waits for the tick.
        let looping = roles.work && state.config.work_loop;
        let sequencing = looping || roles.live;
        let ticks = roles
            .work
            .then(|| tick::router(state.clone(), Arc::clone(&jobs)));
        let address = listener.local_addr().ok();
        let (shutdown, receiver) = watch::channel(false);
        // The wake listener (K5.4) runs the sequencer, the tail and lease
        // standbys; each also polls, so it is only ever an optimisation.
        let wakes = crate::realtime::wake::Wakes {
            control: cluster.release_wake(),
            ephemeral: roles.live.then(|| state.realtime.clone()),
            moved: state.realtime.log_moved().clone(),
            ..crate::realtime::wake::Wakes::default()
        };
        let tail = crate::realtime::tail::channel();
        let progress = crate::realtime::tail::Progress::default();
        let process = Process::new(
            cluster.instance_id().0,
            roles,
            roles.live.then(|| progress.clone()),
        );
        if !roles.live {
            // No sockets here: the hub refuses them from the start.
            state.realtime.drain();
        }
        // Contract connections here hear this instance's tail from its start
        // (or, fed from outside, the publisher from its first frame).
        if !state.realtime.contract().external() {
            state.realtime.contract().begin(tail_start);
        }
        // With an outside live service, one `work` instance publishes the log
        // there (K5.19).
        let live_publisher = (roles.work && state.config.live_url.is_some()).then(|| {
            crate::realtime::contract::publish::run(
                state.clone(),
                cluster.clone(),
                Arc::clone(&wakes.events),
                receiver.clone(),
            )
        });
        // This instance's sockets hear the log through the tail (K5.5).
        let feed =
            crate::realtime::tail::feed(state.realtime.clone(), tail.subscribe(), receiver.clone());
        // Every instance serves harness manifests (launches, catalogues,
        // accounts), so each reloads them: one registered or switched off
        // through another instance shows here too.
        // The built-in host's clients share one way into this server's
        // router for as long as it runs, instead of building the router
        // again for each of them.
        let host_transport = state
            .config
            .builtin_host_remote
            .is_none()
            .then(|| crate::hosts::builtin::transport::shared(&state));
        let mut loops = loops::Loops::new();
        loops.watch_plain(
            "the harness reloader",
            crate::hosts::builtin::custom::run_reloader(state.clone(), receiver.clone()),
        );
        // Every instance knows its cluster, host or not, so a run started
        // through this one's API wakes the lease holder instead of being
        // admitted here without the lease.
        state.supervisors.set_cluster(cluster.clone());
        // The run scheduler, recovery and host jobs, on whichever instance
        // holds the built-in host's lease (K5.3).
        if host {
            // Claims runs of every workspace; each is then checked against
            // its run's space.
            loops.watch(
                "the run scheduler",
                crate::tenancy::system(
                    "runs.host",
                    crate::hosts::builtin::admission::run_host(
                        state.clone(),
                        cluster.clone(),
                        receiver.clone(),
                    ),
                ),
            );
        }
        if looping {
            loops.watch(
                "the GitHub job worker",
                crate::tenancy::system(
                    "github.jobs",
                    github::run_jobs(state.clone(), receiver.clone()),
                ),
            );
            // Expires reply leases and marks unresponsive agents.
            loops.watch_plain(
                "the reply worker",
                crate::tenancy::system(
                    "replies.sweep",
                    crate::replies::run(state.clone(), receiver.clone()),
                ),
            );
            // Webhooks and automations read the log (K3.4), on whichever
            // instance holds the router's lease.
            loops.watch_plain(
                "the webhook and automation consumer",
                crate::events::run_consumer(
                    cluster.clone(),
                    crate::events::Router,
                    receiver.clone(),
                ),
            );
            // Notifications read the log too (K3.9).
            loops.watch_plain(
                "the notification consumer",
                crate::events::run_consumer(
                    cluster.clone(),
                    crate::notifications::Notifier,
                    receiver.clone(),
                ),
            );
            // Agent deliveries read the log too (A2.3).
            loops.watch_plain(
                "the delivery consumer",
                crate::events::run_consumer(
                    cluster.clone(),
                    crate::delivery::push::Pusher,
                    receiver.clone(),
                ),
            );
            // Background jobs (F9). A job lost to a crash is retried once
            // its lease runs out.
            loops.watch("the job workers", {
                let options = jobs::WorkerOptions {
                    concurrency: state.config.job_concurrency,
                    ..jobs::WorkerOptions::default()
                };
                jobs::run_workers(state.clone(), jobs, options, receiver.clone())
            });
        }
        // Each of these retries a failed step on its next round (a heartbeat
        // that stays late fences this instance, it never stops it), so none
        // of them ends before shutdown unless something is badly wrong: a
        // loop that does, or panics, stops the server (`loops`).
        if sequencing {
            loops.watch_plain(
                "the event sequencer",
                crate::events::sequencer::run(
                    state.pool.clone(),
                    Arc::clone(&wakes.log),
                    receiver.clone(),
                ),
            );
        }
        if roles.live {
            loops.watch_plain(
                "the event tail",
                crate::realtime::tail::run(
                    state.pool.clone(),
                    tail_start,
                    Arc::clone(&wakes.events),
                    tail.clone(),
                    progress,
                    receiver.clone(),
                ),
            );
            loops.watch_plain("the socket feed", feed);
        }
        if let Some(publisher) = live_publisher {
            loops.watch_plain("the live publisher", publisher);
        }
        // Without a listen URL the instance runs on its polls alone.
        match state.config.database_listen_url.as_ref() {
            Some(url) => loops.watch_plain(
                "the wake listener",
                crate::realtime::wake::run(
                    Some(url.expose().to_owned()),
                    format!("aw-listen-{}", cluster.instance_id().0.simple()),
                    wakes,
                    receiver.clone(),
                ),
            ),
            None => {
                crate::metrics::listener_up(false);
                state.realtime.log_moved().listening(false);
            }
        }
        loops.watch_plain("the instance heartbeat", {
            let cluster = cluster.clone();
            let shutdown = receiver.clone();
            async move { cluster.run_heartbeat(shutdown).await }
        });
        let application_shutdown = receiver.clone();
        let webhook_shutdown = receiver;
        let http_state = state.clone();
        let http_process = process.clone();
        loops.watch("the HTTP server", async move {
            let application = if roles.api {
                router(http_state.clone())
            } else if roles.live {
                live_router(http_state.clone())
            } else {
                health_router(http_state.clone())
            };
            let application = match ticks {
                Some(ticks) => application.merge(ticks),
                None => application,
            }
            .layer(axum::Extension(http_process));
            let application = axum::serve(listener, application.into_make_service())
                .with_graceful_shutdown(wait_for_shutdown(application_shutdown));
            let webhooks = async move {
                match webhooks.filter(|_| roles.api) {
                    Some(webhooks) => {
                        axum::serve(
                            webhooks,
                            github::webhook_router(http_state).into_make_service(),
                        )
                        .with_graceful_shutdown(wait_for_shutdown(webhook_shutdown))
                        .await
                    }
                    None => Ok(()),
                }
            };
            tokio::try_join!(application, webhooks).map(|_| ())
        });
        RunningServer {
            drainer: Drainer {
                process,
                cluster: cluster.clone(),
                hub: state.realtime.clone(),
                drain: state.config.drain,
            },
            state,
            cluster,
            tail,
            address,
            shutdown,
            loops,
            host_transport,
        }
    }
}

/// An instance without `api`: browsers' sockets and health checks.
fn live_router(state: AppState) -> axum::Router {
    axum::Router::new()
        .merge(health::router(HealthState {
            pool: state.pool.clone(),
        }))
        .route(
            "/api/v1/realtime",
            axum::routing::get(crate::realtime::websocket),
        )
        .merge(crate::realtime::contract::live::router())
        .with_state(state)
        .layer(axum::middleware::from_fn(crate::tenancy::scope_requests))
}

/// An instance with neither `api` nor `live`: health checks only.
fn health_router(state: AppState) -> axum::Router {
    health::router(HealthState { pool: state.pool })
        .layer(axum::middleware::from_fn(crate::tenancy::scope_requests))
}

/// The first steps of a graceful stop (K5.7): say "not ready" at once, give
/// the balancer the drain time to move off, then close every socket with
/// 1012 so its browser reconnects to another instance. Stopping the
/// listeners and loops, and releasing the leases, follows.
#[derive(Clone)]
pub struct Drainer {
    process: Process,
    cluster: Cluster,
    hub: crate::realtime::RealtimeHub,
    drain: Duration,
}

impl Drainer {
    pub async fn drain(&self) {
        self.process.drain();
        if let Err(error) = self.cluster.mark_draining().await {
            tracing::warn!(
                error_category = error.log_category(),
                "instance not marked draining"
            );
        }
        tokio::time::sleep(self.drain).await;
        self.hub.drain();
    }
}

/// A server that is listening and running its loops.
pub struct RunningServer {
    drainer: Drainer,
    state: AppState,
    cluster: Cluster,
    tail: crate::realtime::tail::TailSender,
    address: Option<SocketAddr>,
    shutdown: watch::Sender<bool>,
    loops: loops::Loops,
    /// Held so every built-in host client here shares it.
    host_transport: Option<Arc<crate::hosts::builtin::transport::InProcess>>,
}

impl RunningServer {
    pub fn state(&self) -> &AppState {
        &self.state
    }

    /// This instance among the others.
    pub fn cluster(&self) -> &Cluster {
        &self.cluster
    }

    /// Every event this instance's tail hands on, from now.
    pub fn subscribe_tail(
        &self,
    ) -> tokio::sync::broadcast::Receiver<crate::realtime::tail::Tailed> {
        self.tail.subscribe()
    }

    /// Where the app listens.
    pub fn address(&self) -> Option<SocketAddr> {
        self.address
    }

    /// Ask for a graceful stop; `wait` then returns. Drain first.
    pub fn shutdown(&self) -> watch::Sender<bool> {
        self.shutdown.clone()
    }

    /// What drains this instance before it stops.
    pub fn drainer(&self) -> Drainer {
        self.drainer.clone()
    }

    /// Stop gracefully: drain, then listeners close and loops finish their
    /// step.
    pub async fn stop(self) -> anyhow::Result<()> {
        self.drainer.drain().await;
        let _ = self.shutdown.send(true);
        self.wait().await
    }

    /// Stop abruptly, as a crash would: every task is aborted and nothing
    /// is released or finished.
    pub fn abort(self) {
        self.loops.abort();
    }

    /// Run until a shutdown is asked for, then until every loop has
    /// finished its step. A loop that stops on its own, fails or panics is
    /// an error: this instance says "not ready", closes its sockets so
    /// their browsers move to another instance, and stops the rest.
    pub async fn wait(self) -> anyhow::Result<()> {
        let Self {
            drainer,
            state,
            shutdown,
            loops,
            host_transport: _host_transport,
            ..
        } = self;
        let result = loops
            .wait(&shutdown, || {
                drainer.process.drain();
                drainer.hub.drain();
                state.supervisors.request_shutdown();
            })
            .await;
        state.supervisors.shutdown_all().await;
        result
    }
}

async fn wait_for_shutdown(mut shutdown: watch::Receiver<bool>) {
    while !*shutdown.borrow() {
        if shutdown.changed().await.is_err() {
            return;
        }
    }
}
