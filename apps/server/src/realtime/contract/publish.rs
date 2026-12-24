//! The database side of the contract (K5.19): what is published, to which
//! audiences. Every live instance of this server feeds its own router from
//! its tail and the ephemeral bus; with `AGENT_WORKSPACE_LIVE_URL` one
//! `work` instance (holding `live.publisher`) sends the log there instead,
//! and the instance that makes an ephemeral frame sends it too.

use std::time::Duration;

use tokio::sync::watch;
use uuid::Uuid;

use super::{
    live::{MAX_PUBLISH_BODY_BYTES, Publish, PublishBody, SIGNATURE_HEADER},
    ticket::{Audience, Signer},
};
use crate::{
    AppState,
    cluster::{Cluster, Lease, LeaseName, while_held},
    error::AppError,
    events::LoggedEvent,
    realtime::{
        ephemeral::EphemeralFrame,
        hub::{access_changed, contract_frame, durable},
        subscriptions::{Route, RouteAudience},
        wire,
    },
};

/// How often the publisher reads the log without a wake.
const POLL: Duration = Duration::from_millis(250);
const BATCH: i64 = 500;
/// The most encoded bytes of items one publish carries when it can be
/// cut smaller. A frame kept to a few people lists each account, so a
/// read of the log can come to more than one body.
pub(crate) const PUBLISH_BYTES: usize = 128 * 1024;
/// The most one item may come to: what the live side takes in a body,
/// less room for the envelope. A larger one (a frame kept to tens of
/// thousands of accounts) is not sent, so that it can't hold up
/// everything behind it; its readers see the change when they next load.
const ITEM_BYTES: usize = MAX_PUBLISH_BODY_BYTES - 64 * 1024;

/// Who hears an event routed by `route`: the audience a ticket names for
/// the same readers. A board's events (`thing`) go to its space, or to its
/// workspace when it has none: who may see a board, unless it is
/// restricted in the Docs tree, which `of_logged` is told (`kept`).
pub(crate) fn audiences_of(route: &Route) -> Vec<Audience> {
    let space = || route.space.map(Audience::Space).into_iter().collect();
    match route.audience {
        RouteAudience::Workspace => vec![Audience::Workspace(route.workspace)],
        RouteAudience::Space => space(),
        RouteAudience::Conversation {
            root,
            restricted: true,
        } => vec![Audience::Conversation(root)],
        RouteAudience::Conversation {
            restricted: false, ..
        } => space(),
        RouteAudience::Account(account) => vec![Audience::Account(account)],
        RouteAudience::Thing(_) => route.space.map_or_else(
            || vec![Audience::Workspace(route.workspace)],
            |space| vec![Audience::Space(space)],
        ),
    }
}

/// Whose tickets an event makes stale: the connections whose set it may
/// change (what `SubscriptionSet::changed_by` asks of each).
fn stale_audiences(route: &Route) -> Vec<Audience> {
    if !route.changes_access() {
        return Vec::new();
    }
    let mut audiences = route
        .about_account
        .map(Audience::Account)
        .into_iter()
        .collect::<Vec<_>>();
    match route.audience {
        RouteAudience::Conversation {
            root,
            restricted: true,
        } => {
            audiences.push(Audience::Workspace(route.workspace));
            audiences.push(Audience::Conversation(root));
        }
        RouteAudience::Space | RouteAudience::Workspace
            if route.event_type != "space.member.changed" =>
        {
            audiences.push(Audience::Workspace(route.workspace));
            audiences.extend(route.space.map(Audience::Space));
        }
        _ => {}
    }
    audiences
}

/// The session a `session.revoked` signal says was signed out.
fn session_revoked(event: &LoggedEvent) -> Option<Uuid> {
    (event.event_type == crate::events::catalog::SESSION_REVOKED.name)
        .then(|| event.payload.get("sessionId")?.as_str()?.parse().ok())
        .flatten()
}

/// What a logged event publishes: its frame for its audiences, then, when
/// it changes who may hear what, `ticket.stale` for those it may change.
/// `kept` is given for a frame that names a thing restricted to a few
/// people (`realtime::kept`): it goes to those accounts, each of whom
/// reads the event's space, and to nobody when there are none.
pub(crate) fn of_logged(event: &LoggedEvent, kept: Option<&[Uuid]>) -> Vec<Publish> {
    if let Some(session) = session_revoked(event) {
        return vec![Publish::Revoke {
            session,
            position: Some(event.position),
        }];
    }
    if let Some(account) = access_changed(event) {
        return vec![Publish::Stale {
            audiences: vec![Audience::Account(account)],
            position: Some(event.position),
        }];
    }
    let Some(route) = Route::of_logged(event) else {
        return Vec::new();
    };
    let mut items = Vec::new();
    // A frame for one account is filed for that account in the log, so the
    // route's audience is already that account alone.
    if let Some(delivery) = durable(event)
        && let Ok(frame) = contract_frame(&delivery)
    {
        let audiences = kept.map_or_else(
            || audiences_of(&route),
            |accounts| accounts.iter().copied().map(Audience::Account).collect(),
        );
        if !audiences.is_empty() {
            items.push(Publish::Frame {
                audiences,
                position: Some(event.position),
                except_account: None,
                kept: kept.is_some(),
                frame,
            });
        }
    }
    let stale = stale_audiences(&route);
    if !stale.is_empty() {
        items.push(Publish::Stale {
            audiences: stale,
            position: Some(event.position),
        });
    }
    items
}

/// What an ephemeral frame publishes. Awareness and document changes go to
/// the document's room (K5.21); a cache invalidation stays on the bus.
pub(crate) fn of_ephemeral(frame: &EphemeralFrame) -> Vec<Publish> {
    match frame {
        EphemeralFrame::Presence {
            account,
            workspaces,
            online,
        } => workspaces
            .iter()
            .map(|workspace| Publish::Frame {
                audiences: vec![Audience::Workspace(*workspace)],
                position: None,
                except_account: Some(*account),
                kept: false,
                frame: wire::presence(*workspace, *account, *online),
            })
            .collect(),
        EphemeralFrame::Typing {
            space,
            root,
            restricted,
            conversation,
            account,
            until,
        } => vec![Publish::Frame {
            audiences: vec![if *restricted {
                Audience::Conversation(*root)
            } else {
                Audience::Space(*space)
            }],
            position: None,
            except_account: Some(*account),
            kept: false,
            frame: wire::typing(*conversation, *account, until),
        }],
        EphemeralFrame::StreamDelta {
            space,
            conversation,
            payload,
            route: Some((root, restricted)),
        } => vec![Publish::Frame {
            audiences: vec![if *restricted {
                Audience::Conversation(*root)
            } else {
                Audience::Space(*space)
            }],
            position: None,
            except_account: None,
            kept: false,
            frame: wire::stream_delta(*conversation, payload),
        }],
        EphemeralFrame::ReplyLive {
            space,
            root,
            restricted,
            payload,
        } => vec![Publish::Frame {
            audiences: vec![if *restricted {
                Audience::Conversation(*root)
            } else {
                Audience::Space(*space)
            }],
            position: None,
            except_account: None,
            kept: false,
            frame: wire::reply_live(payload),
        }],
        EphemeralFrame::SessionRevoked { session } => {
            vec![Publish::Revoke {
                session: *session,
                position: None,
            }]
        }
        // Each watcher drops its own connection's cursor by `connection`.
        EphemeralFrame::Awareness {
            document,
            connection,
            account,
            state,
        } => vec![Publish::Frame {
            audiences: vec![Audience::Document(*document)],
            position: None,
            except_account: None,
            kept: false,
            frame: wire::awareness(*document, *connection, *account, state),
        }],
        EphemeralFrame::DocumentUpdate {
            document,
            generation,
            version,
            update,
        } => vec![Publish::Frame {
            audiences: vec![Audience::Document(*document)],
            position: None,
            except_account: None,
            kept: false,
            frame: wire::document_update(*document, *generation, *version, update),
        }],
        EphemeralFrame::StreamDelta { route: None, .. } | EphemeralFrame::Invalidate { .. } => {
            Vec::new()
        }
    }
}

/// Sends items to the outside live service, signed.
pub(crate) struct Remote {
    endpoint: url::Url,
    client: reqwest::Client,
    signer: Signer,
}

impl Remote {
    pub(crate) async fn connect(state: &AppState) -> Result<Option<Self>, AppError> {
        let Some(base) = state.config.live_url.as_ref() else {
            return Ok(None);
        };
        let endpoint = base
            .join("live/v1/publish")
            .map_err(|_| AppError::Internal("the live service's address"))?;
        // The operator's own service: a private address is expected.
        let client = crate::outbound::client_for(
            &endpoint,
            true,
            crate::outbound::Timeouts {
                connect: Duration::from_secs(2),
                total: Some(Duration::from_secs(5)),
            },
            None,
        )
        .await
        .map_err(|_| AppError::Internal("reach the live service"))?;
        Ok(Some(Self {
            endpoint,
            client,
            signer: Signer::from_config(&state.config)?,
        }))
    }

    pub(crate) async fn send(&self, items: Vec<Publish>) -> Result<(), AppError> {
        if items.is_empty() {
            return Ok(());
        }
        let body = serde_json::to_vec(&PublishBody {
            sent_at: chrono::Utc::now().timestamp(),
            items,
        })
        .map_err(|_| AppError::Internal("encode a publish"))?;
        let response = self
            .client
            .post(self.endpoint.clone())
            .header(SIGNATURE_HEADER, self.signer.sign_body(&body))
            .header(reqwest::header::CONTENT_TYPE, "application/json")
            .body(body)
            .send()
            .await
            .map_err(|_| AppError::Internal("reach the live service"))?;
        if !response.status().is_success() {
            return Err(AppError::Internal("the live service refused a publish"));
        }
        Ok(())
    }
}

/// An ephemeral frame to the outside live service, when there is one. A
/// failure is logged: the frame is only a shortcut.
pub(crate) async fn send_ephemeral(state: &AppState, frame: &EphemeralFrame) {
    if state.config.live_url.is_none() {
        return;
    }
    let items = of_ephemeral(frame);
    if items.is_empty() {
        return;
    }
    let sent = match Remote::connect(state).await {
        Ok(Some(remote)) => remote.send(items).await,
        Ok(None) => Ok(()),
        Err(error) => Err(error),
    };
    if let Err(error) = sent {
        tracing::warn!(
            error_category = error.log_category(),
            "ephemeral frame not sent to the live service"
        );
    }
}

/// A read of the log cut into publishes of at most `budget` encoded bytes,
/// in log order, each with the position it reaches. An event's items share
/// its position and stay in one publish, so one that is over the budget by
/// itself goes alone (a frame kept to thousands of accounts). An item over
/// `most` is left out, since no body can carry it. The last publish
/// reaches the read's last position even when it carries nothing.
fn publishes(
    events: impl IntoIterator<Item = (i64, Vec<Publish>)>,
    budget: usize,
    most: usize,
) -> Vec<(i64, Vec<Publish>)> {
    // The list's own brackets, then each item and its comma.
    const LIST: usize = 2;
    let mut cut: Vec<(i64, Vec<Publish>)> = Vec::new();
    let mut bytes = LIST;
    for (position, items) in events {
        let mut size = 0;
        let items = items
            .into_iter()
            .filter(|item| {
                let encoded = serde_json::to_vec(item).map_or(usize::MAX, |encoded| encoded.len());
                if encoded > most {
                    tracing::warn!(
                        position,
                        "an item too large for the live service was not published"
                    );
                    return false;
                }
                size += encoded + 1;
                true
            })
            .collect::<Vec<_>>();
        match cut.last_mut() {
            Some((reached, publish)) if publish.is_empty() || bytes + size <= budget => {
                *reached = position;
                publish.extend(items);
                bytes += size;
            }
            _ => {
                cut.push((position, items));
                bytes = LIST + size;
            }
        }
    }
    cut
}

/// The publisher's cursor, a row among the log's consumers: a new holder
/// carries on where the last one stopped, so the live service never misses
/// a position.
const CURSOR: &str = "live.publisher";

/// On a `work` instance with an outside live service: whoever holds
/// `live.publisher` sends the log there in position order, carrying on
/// from the cursor (the first holder starts at the head; connections
/// further back resume through `api`).
pub async fn run(
    state: AppState,
    cluster: Cluster,
    wake: std::sync::Arc<tokio::sync::Notify>,
    shutdown: watch::Receiver<bool>,
) {
    let holder = cluster.clone();
    while_held(cluster, LeaseName::LivePublisher, shutdown, move |lease| {
        let state = state.clone();
        let cluster = holder.clone();
        let wake = std::sync::Arc::clone(&wake);
        async move {
            crate::tenancy::system(
                "events.log",
                publish_while_held(&state, &cluster, &wake, &lease),
            )
            .await
        }
    })
    .await;
}

async fn publish_while_held(
    state: &AppState,
    cluster: &Cluster,
    wake: &tokio::sync::Notify,
    lease: &Lease,
) -> Result<(), AppError> {
    let Some(remote) = Remote::connect(state).await? else {
        lease.lost.cancelled().await;
        return Ok(());
    };
    let mut cursor = {
        let mut transaction = crate::db::scoped_tx(&state.pool).await?;
        sqlx::query(
            "INSERT INTO event_consumers (name, position) \
             SELECT $1, next_position - 1 FROM event_position_counter \
             ON CONFLICT (name) DO NOTHING",
        )
        .bind(CURSOR)
        .execute(&mut *transaction)
        .await?;
        let position =
            sqlx::query_scalar::<_, i64>("SELECT position FROM event_consumers WHERE name = $1")
                .bind(CURSOR)
                .fetch_one(&mut *transaction)
                .await?;
        transaction.commit().await?;
        position
    };
    loop {
        if lease.lost.is_cancelled() {
            return Ok(());
        }
        let (events, kept) = {
            let mut connection = crate::db::scoped_tx(&state.pool).await?;
            let events = crate::events::tail(&mut connection, cursor, BATCH).await?;
            let kept = crate::realtime::kept::of_batch(&mut connection, &events).await?;
            (events, kept)
        };
        if !events.is_empty() {
            let publishes = publishes(
                events.iter().map(|event| {
                    let kept = kept.get(&event.id).map(|accounts| &**accounts);
                    (event.position, of_logged(event, kept))
                }),
                PUBLISH_BYTES,
                ITEM_BYTES,
            );
            // One body at a time, the cursor moved after each: a failure
            // sends again from the last one the live service took.
            for (reached, items) in publishes {
                if let Err(error) = remote.send(items).await {
                    tracing::warn!(
                        error_category = error.log_category(),
                        "live service publish failed; retrying"
                    );
                    tokio::select! {
                        () = tokio::time::sleep(Duration::from_secs(1)) => {}
                        () = lease.lost.cancelled() => {}
                    }
                    break;
                }
                let mut transaction = crate::db::scoped_tx(&state.pool).await?;
                cluster.fence(&mut transaction, lease).await?;
                sqlx::query(
                    "UPDATE event_consumers SET position = $2, updated_at = now() WHERE name = $1",
                )
                .bind(CURSOR)
                .bind(reached)
                .execute(&mut *transaction)
                .await?;
                transaction.commit().await?;
                cursor = reached;
            }
            continue;
        }
        tokio::select! {
            () = wake.notified() => {}
            () = tokio::time::sleep(POLL) => {}
            () = lease.lost.cancelled() => {}
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn frame(position: i64, accounts: usize) -> (i64, Vec<Publish>) {
        let items = vec![Publish::Frame {
            audiences: (0..accounts)
                .map(|_| Audience::Account(Uuid::now_v7()))
                .collect(),
            position: Some(position),
            except_account: None,
            kept: false,
            frame: format!(r#"{{"type":"event","position":"{position}"}}"#),
        }];
        (position, items)
    }

    fn encoded(items: &[Publish]) -> usize {
        serde_json::to_vec(items).expect("encode").len()
    }

    /// A read whose frames name many accounts goes out as several bodies,
    /// each within the budget, in order, with nothing lost (AWD-259: a
    /// kept frame lists every account it goes to).
    #[test]
    fn a_read_too_big_for_one_body_is_cut_in_order() {
        let budget = 16 * 1024;
        let events = (1..=200)
            .map(|position| frame(position, 20))
            .collect::<Vec<_>>();
        let cut = publishes(events.clone(), budget, usize::MAX);
        assert!(cut.len() > 1, "{} publishes", cut.len());
        for (_, items) in &cut {
            assert!(encoded(items) <= budget, "{} bytes", encoded(items));
        }
        // Each reaches the position of its last frame, and together they
        // are the read.
        let positions = |items: &[Publish]| {
            items
                .iter()
                .map(|item| match item {
                    Publish::Frame { position, .. } => position.expect("position"),
                    other => panic!("a frame, not {other:?}"),
                })
                .collect::<Vec<_>>()
        };
        for (reached, items) in &cut {
            assert_eq!(positions(items).last(), Some(reached));
        }
        let all = cut
            .iter()
            .flat_map(|(_, items)| positions(items))
            .collect::<Vec<_>>();
        assert_eq!(all, (1..=200).collect::<Vec<_>>());
    }

    /// An event that is over the budget by itself goes alone; one that
    /// publishes nothing still moves the cursor.
    #[test]
    fn an_oversized_event_goes_alone_and_a_silent_one_is_reached() {
        let budget = 4 * 1024;
        let read = || vec![frame(1, 2), frame(2, 500), frame(3, 2), (4, Vec::new())];
        let cut = publishes(read(), budget, usize::MAX);
        let reached = cut.iter().map(|(reached, _)| *reached).collect::<Vec<_>>();
        assert_eq!(reached, vec![1, 2, 4]);
        assert_eq!(cut[1].1.len(), 1);
        assert!(encoded(&cut[1].1) > budget);

        // A read that publishes nothing is one empty publish to its end.
        let silent = publishes(vec![(7, Vec::new()), (8, Vec::new())], budget, usize::MAX);
        assert_eq!(silent.len(), 1);
        assert_eq!(silent[0].0, 8);
        assert!(silent[0].1.is_empty());
        assert!(publishes(Vec::new(), budget, usize::MAX).is_empty());

        // An item no body can carry is left out, and the rest goes on
        // past it.
        let cut = publishes(read(), budget, 2 * budget);
        let reached = cut.iter().map(|(reached, _)| *reached).collect::<Vec<_>>();
        assert_eq!(reached, vec![4]);
        assert_eq!(cut[0].1.len(), 2);
    }
}
