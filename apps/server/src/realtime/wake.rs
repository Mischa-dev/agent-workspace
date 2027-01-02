//! The wake (K5 3.4): one listening connection per instance, outside the
//! pool, on this schema's `log`, `events`, `control` and `ephemeral`
//! channels (the last carries frames, `realtime::ephemeral`, K5.5). A
//! notification only says "look now": the sequencer and the tail also poll,
//! so a lost wake costs a poll's delay and never an event (ruling R24 rule
//! 3). This is the only place that runs `LISTEN`.
//!
//! The listener reconnects with back-off from 100 ms to 5 s and wakes
//! everyone after each reconnect, since notifications sent while it was
//! away are gone. With `AGENT_WORKSPACE_DATABASE_LISTEN_URL=off` it never
//! connects and the instance runs on the polls alone, as behind a
//! transaction pooler.

use std::{str::FromStr, sync::Arc, time::Duration};

use sqlx::postgres::{PgConnectOptions, PgListener, PgPoolOptions};
use tokio::sync::{Notify, watch};
use uuid::Uuid;

/// The channels the listener hears, by suffix (`realtime_channel`).
pub const CHANNELS: [&str; 4] = ["log", "events", "control", "ephemeral"];

const FIRST_RETRY: Duration = Duration::from_millis(100);
const LAST_RETRY: Duration = Duration::from_secs(5);

/// The most workspaces an announcement of new positions names: a
/// notification holds 8,000 bytes.
const NAMED: usize = 128;

/// What the sequencer sends on `events`: the workspaces the new positions
/// are in, or nothing when they are too many to name.
pub fn announcement(workspaces: &[Uuid]) -> String {
    if workspaces.len() > NAMED {
        return String::new();
    }
    workspaces
        .iter()
        .map(|workspace| workspace.simple().to_string())
        .collect::<Vec<_>>()
        .join(",")
}

/// The workspaces an announcement names; none when it doesn't say, which
/// may be any of them.
fn announced(payload: &str) -> Option<Vec<Uuid>> {
    payload
        .split(',')
        .map(|named| Uuid::parse_str(named).ok())
        .collect()
}

/// Who to wake for each channel.
#[derive(Clone, Default)]
pub struct Wakes {
    /// New staged events: run the sequencer.
    pub log: Arc<Notify>,
    /// New positions: run the tail.
    pub events: Arc<Notify>,
    /// A lease released, a host kick: every loop waiting on it looks.
    pub control: Arc<Notify>,
    /// Where frames from other instances go (none: they are ignored).
    pub ephemeral: Option<super::RealtimeHub>,
    /// This instance's waiting reads (long-polls, streams): they look when
    /// positions are announced, and poll less while the listener is up.
    pub moved: super::log_moved::LogMoved,
}

impl Wakes {
    /// Wake everyone, as after a reconnect.
    pub fn all(&self) {
        for suffix in CHANNELS {
            self.wake(suffix);
        }
    }

    /// A notification on `suffix` with its payload.
    fn heard(&self, suffix: &str, payload: &str) {
        if suffix == "ephemeral" {
            if let Some(hub) = &self.ephemeral {
                super::ephemeral::receive(hub, payload);
            }
        } else if suffix == "events"
            && let Some(workspaces) = announced(payload)
        {
            self.events.notify_one();
            self.moved.wake(&workspaces);
        } else {
            self.wake(suffix);
        }
    }

    /// The listener connected or dropped.
    fn listening(&self, up: bool) {
        crate::metrics::listener_up(up);
        self.moved.listening(up);
    }

    /// Wake whoever follows `suffix`; false for a channel nobody follows.
    fn wake(&self, suffix: &str) -> bool {
        match suffix {
            // One loop each: a stored permit means a wake is never lost.
            "log" => self.log.notify_one(),
            "events" => {
                self.events.notify_one();
                self.moved.wake_all();
            }
            // Any number of lease loops.
            "control" => self.control.notify_waiters(),
            // Frames, not wakes: nothing to look at after a reconnect.
            "ephemeral" => {}
            _ => return false,
        }
        true
    }
}

/// Listen until shutdown, reconnecting as needed. `url` None: polls only.
/// `name` becomes the connection's `application_name`, so an operator can
/// tell the listeners apart.
pub async fn run(
    url: Option<String>,
    name: String,
    wakes: Wakes,
    mut shutdown: watch::Receiver<bool>,
) {
    let Some(url) = url else {
        wakes.listening(false);
        return;
    };
    let mut retry = FIRST_RETRY;
    loop {
        if *shutdown.borrow() {
            break;
        }
        match listen(&url, &name, &wakes, &mut shutdown, &mut retry).await {
            Ok(()) => break,
            Err(error) => {
                wakes.listening(false);
                tracing::warn!(
                    error_category = crate::error::AppError::from(error).log_category(),
                    "event listener lost; the polls carry on"
                );
            }
        }
        // Anything sent while the listener was away is gone.
        wakes.all();
        tokio::select! {
            () = tokio::time::sleep(retry) => {}
            _ = shutdown.changed() => {}
        }
        retry = (retry * 2).min(LAST_RETRY);
    }
    wakes.listening(false);
}

async fn listen(
    url: &str,
    name: &str,
    wakes: &Wakes,
    shutdown: &mut watch::Receiver<bool>,
    retry: &mut Duration,
) -> Result<(), sqlx::Error> {
    let options = PgConnectOptions::from_str(url)?
        .application_name(name)
        .statement_cache_capacity(0);
    // A pool of one, used only to reconnect.
    let pool = PgPoolOptions::new()
        .max_connections(1)
        .min_connections(0)
        .max_lifetime(None)
        .idle_timeout(None)
        .connect_with(options)
        .await?;
    let mut listener = PgListener::connect_with(&pool).await?;
    listener.ignore_pool_close_event(true);
    let channels = sqlx::query_scalar::<_, String>(
        "SELECT realtime_channel(suffix) FROM unnest($1::text[]) suffix",
    )
    .bind(CHANNELS.map(str::to_owned).to_vec())
    .fetch_all(&mut listener)
    .await?;
    let prefix = channels
        .first()
        .and_then(|channel| channel.strip_suffix(CHANNELS[0]))
        .unwrap_or_default()
        .to_owned();
    listener
        .listen_all(channels.iter().map(String::as_str))
        .await?;
    wakes.listening(true);
    *retry = FIRST_RETRY;
    // Whatever happened before we listened.
    wakes.all();
    loop {
        tokio::select! {
            notification = listener.try_recv() => match notification? {
                Some(notification) => {
                    let suffix = notification.channel().strip_prefix(prefix.as_str()).unwrap_or("");
                    wakes.heard(suffix, notification.payload());
                }
                // The connection dropped; the next receive reconnects.
                None => {
                    wakes.listening(false);
                    wakes.all();
                }
            },
            _ = shutdown.changed() => {
                if *shutdown.borrow() {
                    return Ok(());
                }
            }
        }
    }
}

/// The listen URL from configuration: the main URL unless set, None when
/// set to `off`.
pub fn listen_url(configured: Option<&str>, main: &str) -> Option<String> {
    match configured.map(str::trim) {
        Some("off") => None,
        Some(url) if !url.is_empty() => Some(url.to_owned()),
        _ => Some(main.to_owned()),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_listen_url_defaults_to_the_main_one_and_can_be_off() {
        assert_eq!(listen_url(None, "main").as_deref(), Some("main"));
        assert_eq!(listen_url(Some(""), "main").as_deref(), Some("main"));
        assert_eq!(
            listen_url(Some("direct"), "main").as_deref(),
            Some("direct")
        );
        assert_eq!(listen_url(Some("off"), "main"), None);
    }

    #[test]
    fn every_channel_wakes_someone() {
        let wakes = Wakes::default();
        assert!(CHANNELS.iter().all(|channel| wakes.wake(channel)));
        assert!(!wakes.wake("elsewhere"));
    }

    #[test]
    fn an_announcement_names_its_workspaces_or_stands_for_all() {
        let some = [Uuid::from_u128(1), Uuid::from_u128(2)];
        assert_eq!(announced(&announcement(&some)), Some(some.to_vec()));
        // Too many to name, and what an older server sends (a position).
        let many = vec![Uuid::max(); NAMED + 1];
        assert_eq!(announced(&announcement(&many)), None);
        assert_eq!(announced("18351"), None);
        assert!(announcement(&many[..NAMED]).len() < 8000);
    }

    #[test]
    fn channel_names_fit_postgres_identifiers_for_any_schema() {
        // `realtime_channel`: 'aw_' || left(md5(schema), 12) || '_' || suffix,
        // so the schema's length never matters; PostgreSQL keeps 63 bytes.
        let longest = CHANNELS
            .iter()
            .map(|suffix| suffix.len())
            .max()
            .unwrap_or(0);
        assert!("aw_".len() + 12 + 1 + longest < 63);
    }
}
