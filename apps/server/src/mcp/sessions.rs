//! The live MCP sessions of this server, with a ceiling on how many.
//!
//! A session is kept in memory (its task, its channels and the cached
//! handshake answer, about 69 kB) until five minutes pass without a call.
//! Nothing bounded how many: a workspace with many credentials could open
//! thousands a minute and take the server's memory with them. Past
//! [`MOST`], the session idle the longest is let go to make room.
//!
//! That costs its client nothing. A session holds nothing a tool needs, and
//! a call naming one that isn't here resumes it (`ResumeAnySession`), on
//! this server or another, as after a restart. It is let go, not ended:
//! only a client ends its session, and only that is written down.
//!
//! A session with a call being answered, or with a stream its client holds
//! open, is never let go: those are bounded by the server's connections.

use std::{
    collections::HashMap,
    pin::Pin,
    sync::{Arc, Mutex, PoisonError},
    task::{Context, Poll},
};

use futures_util::Stream;
use rmcp::{
    model::{ClientJsonRpcMessage, ServerJsonRpcMessage},
    transport::{
        WorkerTransport,
        streamable_http_server::session::{
            EventStore, RestoreOutcome, ServerSseMessage, SessionId, SessionManager,
            local::{LocalSessionManager, LocalSessionManagerError, LocalSessionWorker},
        },
    },
};
use tokio::time::Instant;

/// The most sessions a server keeps: about 140 MB of them.
const MOST: usize = 2048;

/// A session as it stands for deciding who goes.
struct Live {
    used: Instant,
    /// Answers and streams going out to its client now.
    open: usize,
}

type Sessions = Arc<Mutex<HashMap<SessionId, Live>>>;

/// rmcp's own sessions, kept to a number.
pub(super) struct BoundedSessions {
    inner: LocalSessionManager,
    live: Sessions,
    most: usize,
}

impl Default for BoundedSessions {
    fn default() -> Self {
        Self::keeping(MOST)
    }
}

fn locked(sessions: &Sessions) -> std::sync::MutexGuard<'_, HashMap<SessionId, Live>> {
    // Nothing panics while holding it, and a count is no reason to stop.
    sessions.lock().unwrap_or_else(PoisonError::into_inner)
}

impl BoundedSessions {
    fn keeping(most: usize) -> Self {
        Self {
            inner: LocalSessionManager::default(),
            live: Sessions::default(),
            most,
        }
    }

    /// Counts a new session, and lets go of the one idle the longest when
    /// that is one too many.
    async fn admit(&self, id: &SessionId) {
        let let_go = {
            let mut live = locked(&self.live);
            live.insert(
                id.clone(),
                Live {
                    used: Instant::now(),
                    open: 0,
                },
            );
            let idle = (live.len() > self.most)
                .then(|| {
                    live.iter()
                        .filter(|(known, session)| session.open == 0 && *known != id)
                        .min_by_key(|(_, session)| session.used)
                        .map(|(known, _)| known.clone())
                })
                .flatten();
            if let Some(idle) = &idle {
                live.remove(idle);
            }
            idle
        };
        if let Some(idle) = let_go
            && let Err(error) = self.inner.close_session(&idle).await
        {
            tracing::debug!(%error, "an idle MCP session was already closing");
        }
    }

    fn used(&self, id: &SessionId) {
        if let Some(session) = locked(&self.live).get_mut(id) {
            session.used = Instant::now();
        }
    }

    /// Holds the session here until what is returned is dropped.
    fn hold(&self, id: &SessionId) -> Held {
        if let Some(session) = locked(&self.live).get_mut(id) {
            session.used = Instant::now();
            session.open += 1;
        }
        Held {
            live: Arc::clone(&self.live),
            id: id.clone(),
        }
    }
}

/// A session kept from being let go.
struct Held {
    live: Sessions,
    id: SessionId,
}

impl Drop for Held {
    fn drop(&mut self) {
        if let Some(session) = locked(&self.live).get_mut(&self.id) {
            session.used = Instant::now();
            session.open = session.open.saturating_sub(1);
        }
    }
}

/// A session's stream to its client, which holds the session while it is
/// open.
struct HeldStream<S> {
    stream: Pin<Box<S>>,
    _held: Held,
}

impl<S: Stream> Stream for HeldStream<S> {
    type Item = S::Item;

    fn poll_next(mut self: Pin<&mut Self>, context: &mut Context<'_>) -> Poll<Option<S::Item>> {
        self.stream.as_mut().poll_next(context)
    }
}

impl SessionManager for BoundedSessions {
    type Error = LocalSessionManagerError;
    type Transport = WorkerTransport<LocalSessionWorker>;

    async fn create_session(&self) -> Result<(SessionId, Self::Transport), Self::Error> {
        let (id, transport) = self.inner.create_session().await?;
        self.admit(&id).await;
        Ok((id, transport))
    }

    async fn initialize_session(
        &self,
        id: &SessionId,
        message: ClientJsonRpcMessage,
    ) -> Result<ServerJsonRpcMessage, Self::Error> {
        let _held = self.hold(id);
        self.inner.initialize_session(id, message).await
    }

    async fn has_session(&self, id: &SessionId) -> Result<bool, Self::Error> {
        // The call this is asked for comes next: it is the newest now.
        self.used(id);
        self.inner.has_session(id).await
    }

    async fn close_session(&self, id: &SessionId) -> Result<(), Self::Error> {
        locked(&self.live).remove(id);
        self.inner.close_session(id).await
    }

    async fn create_stream(
        &self,
        id: &SessionId,
        message: ClientJsonRpcMessage,
    ) -> Result<impl Stream<Item = ServerSseMessage> + Send + Sync + 'static, Self::Error> {
        let held = self.hold(id);
        Ok(HeldStream {
            stream: Box::pin(self.inner.create_stream(id, message).await?),
            _held: held,
        })
    }

    async fn accept_message(
        &self,
        id: &SessionId,
        message: ClientJsonRpcMessage,
    ) -> Result<(), Self::Error> {
        self.used(id);
        self.inner.accept_message(id, message).await
    }

    async fn create_standalone_stream(
        &self,
        id: &SessionId,
    ) -> Result<impl Stream<Item = ServerSseMessage> + Send + Sync + 'static, Self::Error> {
        let held = self.hold(id);
        Ok(HeldStream {
            stream: Box::pin(self.inner.create_standalone_stream(id).await?),
            _held: held,
        })
    }

    async fn resume(
        &self,
        id: &SessionId,
        last_event_id: String,
    ) -> Result<impl Stream<Item = ServerSseMessage> + Send + Sync + 'static, Self::Error> {
        let held = self.hold(id);
        Ok(HeldStream {
            stream: Box::pin(self.inner.resume(id, last_event_id).await?),
            _held: held,
        })
    }

    async fn restore_session(
        &self,
        id: SessionId,
    ) -> Result<RestoreOutcome<Self::Transport>, Self::Error> {
        let outcome = self.inner.restore_session(id.clone()).await?;
        if matches!(outcome, RestoreOutcome::Restored(_)) {
            self.admit(&id).await;
        }
        Ok(outcome)
    }

    fn event_store(&self) -> Option<Arc<dyn EventStore>> {
        self.inner.event_store()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    async fn opened(sessions: &BoundedSessions) -> SessionId {
        // The transport is the handler's end; a session is live without it
        // being served.
        let (id, transport) = sessions.create_session().await.expect("a session");
        drop(transport);
        tokio::time::advance(std::time::Duration::from_millis(1)).await;
        id
    }

    async fn here(sessions: &BoundedSessions, id: &SessionId) -> bool {
        sessions.inner.has_session(id).await.expect("asked")
    }

    #[tokio::test(start_paused = true)]
    async fn past_the_ceiling_the_longest_idle_session_goes() {
        let sessions = BoundedSessions::keeping(3);
        let first = opened(&sessions).await;
        let second = opened(&sessions).await;
        let third = opened(&sessions).await;
        assert!(here(&sessions, &first).await, "at the ceiling all stay");
        // The first is used again, so the second is the idlest.
        assert!(sessions.has_session(&first).await.expect("asked"));
        tokio::time::advance(std::time::Duration::from_millis(1)).await;
        let fourth = opened(&sessions).await;
        assert!(!here(&sessions, &second).await);
        for kept in [&first, &third, &fourth] {
            assert!(here(&sessions, kept).await);
        }
        assert_eq!(locked(&sessions.live).len(), 3);
        // Back again by its id, as a later call brings it.
        assert!(matches!(
            sessions.restore_session(second.clone()).await,
            Ok(RestoreOutcome::Restored(_))
        ));
        assert!(here(&sessions, &second).await);
        assert_eq!(locked(&sessions.live).len(), 3);
    }

    #[tokio::test(start_paused = true)]
    async fn a_session_answering_or_listening_stays() {
        let sessions = BoundedSessions::keeping(2);
        let busy = opened(&sessions).await;
        let held = sessions.hold(&busy);
        let idle = opened(&sessions).await;
        let next = opened(&sessions).await;
        assert!(here(&sessions, &busy).await, "held, though the oldest");
        assert!(!here(&sessions, &idle).await);
        // Nothing idle but the newcomer: everyone stays.
        let also = sessions.hold(&next);
        let over = opened(&sessions).await;
        for kept in [&busy, &next, &over] {
            assert!(here(&sessions, kept).await);
        }
        // Once answered it can go like any other.
        drop((held, also));
        tokio::time::advance(std::time::Duration::from_millis(1)).await;
        sessions.used(&next);
        sessions.used(&over);
        opened(&sessions).await;
        assert!(!here(&sessions, &busy).await);
    }

    #[tokio::test(start_paused = true)]
    async fn a_closed_session_is_forgotten() {
        let sessions = BoundedSessions::keeping(2);
        let id = opened(&sessions).await;
        sessions.close_session(&id).await.expect("closed");
        assert!(locked(&sessions.live).is_empty());
    }
}
