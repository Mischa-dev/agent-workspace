use serde::Serialize;
use uuid::Uuid;

use super::{
    frame::EventFrame,
    subscriptions::{self, Hearing, Route, SubscriptionSet},
    wire,
};
use crate::{
    AppState,
    auth::AuthenticatedActor,
    error::AppError,
    policy::{Action, MembershipRole, RoleGrant},
};

pub const SERVER_DRAINING_CLOSE_REASON: &str = "server_draining";
const MAX_REALTIME_FRAME_BYTES: usize = 70_000;
const MAX_EPHEMERAL_PAYLOAD_BYTES: usize = 65_536;

/// A run's streamed words. Durable changes are logged events, framed by
/// [`EventFrame`]; only bounded `message.delta` events come this way
/// (`realtime::ephemeral::stream_delta`).
#[derive(Clone, Debug, Serialize)]
pub struct RealtimeEvent {
    pub event_id: Uuid,
    pub kind: &'static str,
    pub project_id: Uuid,
    pub conversation_id: Option<Uuid>,
    pub payload: serde_json::Value,
}

/// A logged event a browser hears: its frame, and who hears it, from the
/// log's audience (K5.8).
#[derive(Clone, Debug)]
pub(super) struct Durable {
    pub(super) frame: EventFrame,
    pub(super) route: Route,
}

impl Durable {
    /// The frame's JSON, within the bound a connection is sent.
    fn to_wire_json(&self) -> Result<String, RealtimePublishError> {
        let json =
            serde_json::to_string(&self.frame).map_err(|_| RealtimePublishError::Serialization)?;
        if json.len() > MAX_REALTIME_FRAME_BYTES {
            return Err(RealtimePublishError::FrameTooLarge);
        }
        Ok(json)
    }
}

#[derive(Clone, Copy, Debug, Eq, PartialEq, thiserror::Error)]
pub enum RealtimePublishError {
    #[error("realtime event payload exceeds its bound")]
    FrameTooLarge,
    #[error("realtime event serialization failed")]
    Serialization,
}

/// This instance's live side. Connections are the live contract's
/// (`realtime::contract`): durable events reach them from the instance's
/// tail (`deliver_logged`, K5.5), ephemeral ones from this instance or,
/// over the bus, from the others (`realtime::ephemeral`).
#[derive(Clone)]
pub struct RealtimeHub {
    /// Who this hub is on the ephemeral bus, so it skips its own frames.
    origin: Uuid,
    /// The live contract's connections here (K5.19).
    contract: super::contract::LiveRouter,
    /// Wakes this instance's waiting reads when the log moves.
    log_moved: super::log_moved::LogMoved,
}

impl RealtimeHub {
    pub fn new(capacity: usize) -> Self {
        Self::with_contract(capacity, false)
    }

    /// A hub whose connections hear an outside publisher
    /// (`AGENT_WORKSPACE_LIVE_URL`) rather than this instance's own feeds.
    pub fn with_contract(capacity: usize, external: bool) -> Self {
        Self {
            origin: Uuid::now_v7(),
            contract: super::contract::LiveRouter::new(capacity.max(1_024), external),
            log_moved: super::log_moved::LogMoved::default(),
        }
    }

    /// What tells this instance's waiting reads that the log moved.
    pub fn log_moved(&self) -> &super::log_moved::LogMoved {
        &self.log_moved
    }

    /// The live contract's connections on this instance.
    pub fn contract(&self) -> &super::contract::LiveRouter {
        &self.contract
    }

    pub fn origin(&self) -> Uuid {
        self.origin
    }

    /// A logged event, from this instance's tail, to its connections. An
    /// event that is no notice has no frame for a browser. `kept` is who
    /// its frame goes to when it names a restricted thing
    /// (`realtime::kept`).
    pub fn deliver_logged(&self, event: &crate::events::LoggedEvent, kept: Option<&[Uuid]>) {
        if !self.contract.external() {
            // After a skip of unknown length, the first event says where
            // the feed is again.
            self.contract.begin(event.position - 1);
        }
        self.contract
            .publish_local(super::contract::publish::of_logged(event, kept));
    }

    /// The tail skipped ahead (to `position`, when it says): every
    /// connection here resumes through `api`, which reads the log.
    pub fn resync(&self, position: Option<i64>) {
        self.contract.skipped(position);
    }

    /// This instance is stopping (K5.7): every connection here is told to
    /// reconnect to another instance, and no new one opens.
    pub fn drain(&self) {
        self.contract.drain();
    }
}

/// A logged event as what a browser hears: its frame, and its route from
/// the log's audience (K5.8). None for an event with no frame or an
/// incomplete audience, which no connection hears.
pub(super) fn durable(event: &crate::events::LoggedEvent) -> Option<Durable> {
    Some(Durable {
        frame: EventFrame::of(event)?,
        route: Route::of_logged(event)?,
    })
}

/// Whether a streamed delta is one a connection may be sent: a bounded
/// `message.delta` that names its space.
pub(super) fn ephemeral_event_is_valid(event: &RealtimeEvent) -> bool {
    if event.event_id.is_nil()
        || event.project_id.is_nil()
        || event.conversation_id.is_some_and(|id| id.is_nil())
        || event.kind != "message.delta"
    {
        return false;
    }
    let payload_is_bounded = serde_json::to_vec(&event.payload)
        .map(|payload| payload.len() <= MAX_EPHEMERAL_PAYLOAD_BYTES)
        .unwrap_or(false);
    payload_is_bounded
        && serde_json::to_vec(event)
            .map(|frame| frame.len() <= MAX_REALTIME_FRAME_BYTES)
            .unwrap_or(false)
}

/// What `account` may hear now, by the realtime policy.
pub(super) async fn subscription_for(
    state: &AppState,
    account: Uuid,
) -> Result<SubscriptionSet, AppError> {
    subscriptions::compute(&state.pool, account, |role, space| {
        hears_space(account, role, space)
    })
    .await
}

/// Whether an enabled membership with `role` lets `account` hear `space`:
/// the rule a ticket's spaces are worked out by, and the one a frame kept
/// to a few accounts is held to as well (`realtime::kept`).
pub(super) fn hears_space(account: Uuid, role: &str, space: Uuid) -> bool {
    realtime_policy_allows(account, role, true, space).unwrap_or(false)
}

/// Events one resume batch reads.
const REPLAY_BATCH: i64 = 500;

/// The account an `account.access_changed` signal is about.
pub(super) fn access_changed(event: &crate::events::LoggedEvent) -> Option<Uuid> {
    (event.event_type == crate::events::catalog::ACCOUNT_ACCESS_CHANGED.name)
        .then_some(event.audience_account_id)
        .flatten()
}

/// The frame a connection gets for a logged event: protocol 2's `event`
/// around the event's frame.
pub(super) fn contract_frame(event: &Durable) -> Result<String, RealtimePublishError> {
    Ok(wire::event(
        event.frame.event_cursor,
        &event.to_wire_json()?,
    ))
}

/// One step of a resume.
pub(super) enum Replay {
    /// Frames this account may hear, from the log, through `through`.
    Batch { frames: Vec<String>, through: i64 },
    /// Caught up to the head (or not resumable: `resumed` false).
    Done { head: i64, resumed: bool },
}

/// The next batch of what the account missed after `position`, routed by
/// its set (access changes in the batch recompute it, in order). Each
/// batch reads in a transaction of its own.
pub(super) async fn replay(
    state: &AppState,
    principal: &AuthenticatedActor,
    subscription: &mut SubscriptionSet,
    resume_from: Option<i64>,
    position: i64,
) -> Result<Replay, AppError> {
    let (head, batch, hidden) = {
        let mut connection = crate::db::scoped_tx(&state.pool).await?;
        let head = crate::events::head(&mut connection).await?;
        let Some(from) =
            resume_from.filter(|from| *from <= head && head - *from <= wire::RESUME_LIMIT)
        else {
            return Ok(Replay::Done {
                head,
                resumed: false,
            });
        };
        if position.max(from) >= head {
            return Ok(Replay::Done {
                head,
                resumed: true,
            });
        }
        let batch = crate::events::tail(&mut connection, position.max(from), REPLAY_BATCH).await?;
        // What names a restricted thing this account may not open is left
        // out, as the live side leaves it out (`realtime::kept`).
        let hidden = super::kept::hidden_from(&mut connection, &batch, principal.actor_id).await?;
        (head, batch, hidden)
    };
    let Some(through) = batch.last().map(|event| event.position) else {
        return Ok(Replay::Done {
            head,
            resumed: true,
        });
    };
    let mut frames = Vec::new();
    for logged in &batch {
        if let Some(account) = access_changed(logged) {
            if account == subscription.account {
                refresh(state, subscription).await?;
            }
            continue;
        }
        let Some(delivery) = durable(logged) else {
            continue;
        };
        if subscription.changed_by(&delivery.route) {
            refresh(state, subscription).await?;
        }
        if !hidden.contains(&logged.id)
            && hears(state, principal, subscription, &delivery).await?
            && let Ok(frame) = contract_frame(&delivery)
        {
            frames.push(frame);
        }
    }
    Ok(Replay::Batch { frames, through })
}

/// Works the account's set out again, so what follows in the batch is
/// routed by what it may see now.
async fn refresh(state: &AppState, subscription: &mut SubscriptionSet) -> Result<(), AppError> {
    *subscription = subscription_for(state, subscription.account).await?;
    Ok(())
}

async fn hears(
    state: &AppState,
    principal: &AuthenticatedActor,
    subscription: &SubscriptionSet,
    event: &Durable,
) -> Result<bool, AppError> {
    if event
        .frame
        .recipient
        .is_some_and(|recipient| recipient != principal.actor_id)
    {
        return Ok(false);
    }
    match subscription.hears(&event.route) {
        Hearing::Yes => Ok(true),
        Hearing::No => Ok(false),
        Hearing::IfBoardVisible(board) => {
            crate::whiteboards::visible_to(&state.pool, board, principal.actor_id).await
        }
    }
}

fn realtime_policy_allows(
    actor_id: Uuid,
    role: &str,
    membership_enabled: bool,
    project_id: Uuid,
) -> Result<bool, AppError> {
    // Subscribing needs only "Open projects", which every role holds,
    // custom ones included, so the built-in role decides it.
    Ok(crate::access::membership_allows(
        actor_id,
        project_id,
        RoleGrant::built_in(parse_membership_role(role)?),
        membership_enabled,
        Action::RealtimeSubscribe.permission(),
    ))
}

fn parse_membership_role(value: &str) -> Result<MembershipRole, AppError> {
    match value {
        "owner" => Ok(MembershipRole::Owner),
        "admin" => Ok(MembershipRole::Admin),
        "member" => Ok(MembershipRole::Member),
        "viewer" => Ok(MembershipRole::Viewer),
        "worker" => Ok(MembershipRole::Worker),
        _ => Err(AppError::Internal("unknown Project membership role")),
    }
}

#[cfg(test)]
mod tests {
    use uuid::Uuid;

    use super::{Durable, RealtimeEvent, ephemeral_event_is_valid, realtime_policy_allows};
    use crate::{events::LoggedEvent, realtime::subscriptions::RouteAudience};

    #[test]
    fn realtime_delivery_uses_subscription_policy_for_each_event() {
        let event = RealtimeEvent {
            event_id: Uuid::now_v7(),
            kind: "message.delta",
            project_id: Uuid::now_v7(),
            conversation_id: Some(Uuid::now_v7()),
            payload: serde_json::json!({"message_id": Uuid::now_v7(), "delta": "test"}),
        };
        let actor_id = Uuid::now_v7();

        assert!(
            realtime_policy_allows(actor_id, "viewer", true, event.project_id,)
                .expect("viewer policy")
        );
        assert!(
            realtime_policy_allows(actor_id, "member", true, event.project_id,)
                .expect("external member policy")
        );
        assert!(
            !realtime_policy_allows(actor_id, "owner", false, event.project_id,)
                .expect("disabled membership policy")
        );
        assert!(
            !realtime_policy_allows(actor_id, "worker", true, event.project_id,)
                .expect("undelegated Worker policy")
        );
    }

    /// A logged event as the tail reads it: in a space, filed for
    /// `audience`.
    fn logged(event_type: &str, audience: &str, payload: serde_json::Value) -> LoggedEvent {
        LoggedEvent {
            position: 41,
            id: Uuid::now_v7(),
            workspace_id: Uuid::now_v7(),
            space_id: Some(Uuid::now_v7()),
            thing_id: None,
            thing_kind: None,
            access_thing_id: None,
            thing_version: None,
            event_type: event_type.to_owned(),
            class: "fact".to_owned(),
            changes: Vec::new(),
            audience: audience.to_owned(),
            conversation_id: None,
            conversation_restricted: None,
            audience_account_id: None,
            actor_account_id: None,
            via_credential_id: None,
            requested_by_account_id: None,
            run_id: None,
            request_id: None,
            payload,
            created_at: chrono::Utc::now(),
        }
    }

    /// The event filed for a conversation's readers.
    fn in_conversation(mut event: LoggedEvent, root: Uuid, restricted: bool) -> LoggedEvent {
        event.conversation_id = Some(root);
        event.conversation_restricted = Some(restricted);
        event
    }

    /// The event filed for one account.
    fn for_account(mut event: LoggedEvent, account: Uuid) -> LoggedEvent {
        event.audience_account_id = Some(account);
        event
    }

    fn wire(delivery: &Durable) -> serde_json::Value {
        serde_json::from_str(&delivery.to_wire_json().expect("bounded wire JSON"))
            .expect("decode wire JSON")
    }

    /// What a connection is sent for the event, if anything.
    fn delivered(event: &LoggedEvent) -> Option<Durable> {
        super::durable(event).filter(|delivery| delivery.to_wire_json().is_ok())
    }

    /// Whether the frame is one `account` may be sent, by whom it names.
    fn names(delivery: &Durable, account: Uuid) -> bool {
        delivery
            .frame
            .recipient
            .is_none_or(|recipient| recipient == account)
    }

    #[test]
    fn a_signal_reaches_its_space_naming_no_more_than_a_notice_would() {
        // Every signal is a catalogue event, so a renamed one fails here.
        for (name, _) in crate::realtime::frame::SIGNALS {
            assert!(
                crate::events::catalog::get(name).is_some(),
                "{name} is not in the catalogue"
            );
        }
        let sheet = Uuid::now_v7();
        let event = logged(
            "sheet.ranges_changed",
            "space",
            serde_json::json!({ "sheetId": sheet }),
        );
        let delivery = delivered(&event).expect("a frame");
        let frame = wire(&delivery);
        assert_eq!(frame["type"], "sheet.ranges_changed", "{frame}");
        assert_eq!(frame["payload"], serde_json::json!({ "sheetId": sheet }));
        assert_eq!(delivery.frame.recipient, None);

        // The Docs tree's signal names nothing: what changed may be kept to
        // a few people, and the screen reads the tree again as itself.
        let mut tree = logged("doc.tree_changed", "space", serde_json::json!({}));
        tree.thing_id = Some(Uuid::now_v7());
        tree.thing_kind = Some("folder".to_owned());
        let frame = wire(&delivered(&tree).expect("a frame"));
        assert_eq!(frame["payload"], serde_json::json!({}), "{frame}");
        assert!(
            !frame
                .to_string()
                .contains(&tree.thing_id.expect("thing").to_string())
        );

        // Nor do outside data's: an unshared query or a connection is not
        // everyone's in the space to know of, and nothing else logged with
        // a signal rides along either.
        for (name, key) in [
            ("data_query.changed", "queryId"),
            ("data_connection.changed", "connectionId"),
        ] {
            let id = Uuid::now_v7();
            let frame = wire(
                &delivered(&logged(name, "space", serde_json::json!({ key: id })))
                    .expect("a frame"),
            );
            assert_eq!(frame["payload"], serde_json::json!({}), "{frame}");
            assert!(!frame.to_string().contains(&id.to_string()), "{frame}");
        }
        let extra = logged(
            "sheet.charts_changed",
            "space",
            serde_json::json!({ "sheetId": sheet, "chartId": Uuid::now_v7() }),
        );
        let frame = wire(&delivered(&extra).expect("a frame"));
        assert_eq!(frame["payload"], serde_json::json!({ "sheetId": sheet }));

        // Not one account's, and no other fact rides along.
        let alone = for_account(
            logged("doc.tree_changed", "account", serde_json::json!({})),
            Uuid::now_v7(),
        );
        assert!(delivered(&alone).is_none());
        let other = logged("whiteboard.purged", "space", serde_json::json!({}));
        assert!(delivered(&other).is_none());
    }

    /// A shared opportunity's change reaches its space; a private one's,
    /// filed for each person who may read it, reaches that person alone.
    /// Neither says which opportunity it was.
    #[test]
    fn a_private_opportunitys_signal_is_one_accounts() {
        let (mine, other, id) = (Uuid::now_v7(), Uuid::now_v7(), Uuid::now_v7());
        for name in crate::realtime::frame::PERSONAL_SIGNALS {
            let payload = serde_json::json!({ "opportunityId": id, "stage": "suggested" });
            let shared = delivered(&logged(name, "space", payload.clone())).expect("a frame");
            assert_eq!(shared.frame.recipient, None);
            assert_eq!(wire(&shared)["payload"], serde_json::json!({}));

            let event = for_account(logged(name, "account", payload.clone()), mine);
            let private = delivered(&event).expect("a frame");
            assert!(names(&private, mine) && !names(&private, other), "{name}");
            assert_eq!(private.route.audience, RouteAudience::Account(mine));
            assert!(!wire(&private).to_string().contains(&id.to_string()));

            // Filed for an account it doesn't name, it is sent to no one.
            assert!(delivered(&logged(name, "account", payload)).is_none());
        }
    }

    #[test]
    fn an_accounts_own_signal_reaches_it_alone_and_names_nothing() {
        let (owner, reader, note) = (Uuid::now_v7(), Uuid::now_v7(), Uuid::now_v7());
        for name in crate::realtime::frame::OWN_SIGNALS {
            assert!(crate::events::catalog::get(name).is_some(), "{name}");
            let payload = serde_json::json!({
                "aboutId": owner, "noteId": note, "change": "saved",
            });
            let mut event = for_account(logged(name, "account", payload.clone()), reader);
            event.space_id = None;
            let delivery = delivered(&event).expect("a frame");
            assert!(names(&delivery, reader));
            assert!(!names(&delivery, owner));
            let frame = wire(&delivery);
            assert_eq!(frame["type"], *name);
            assert_eq!(frame["payload"], serde_json::json!({}), "{frame}");
            for id in [owner, note] {
                assert!(!frame.to_string().contains(&id.to_string()), "{frame}");
            }
            // Filed for a space or a workspace, nobody is told.
            for audience in ["space", "workspace"] {
                assert!(delivered(&logged(name, audience, payload.clone())).is_none());
            }
        }
    }

    #[test]
    fn a_logged_notice_reaches_sockets_under_its_catalogue_name() {
        let conversation = Uuid::now_v7();
        let event = in_conversation(
            logged(
                "message.created",
                "conversation",
                serde_json::json!({
                    "conversationId": conversation,
                    "messageId": Uuid::now_v7(),
                    "sequence": 2,
                    "authorActorId": Uuid::now_v7(),
                }),
            ),
            conversation,
            false,
        );
        let delivery = delivered(&event).expect("a frame for the message");
        assert_eq!(delivery.frame.conversation_id, Some(conversation));
        assert_eq!(delivery.frame.event_id, event.id);
        assert_eq!(Some(delivery.frame.project_id), event.space_id);
        let wire = wire(&delivery);
        assert_eq!(wire["event_cursor"], 41);
        assert_eq!(wire["version"], crate::realtime::FRAME_VERSION);
        assert_eq!(wire["conversationId"], conversation.to_string());
        assert_eq!(wire["type"], "message.created");
        assert!(wire.get("kind").is_none());
        assert!(wire.get("recipient").is_none());
    }

    /// A message in a thread is filed under the thread's root, and its
    /// frame still names the thread: the route is the log's, the frame's
    /// conversation is the notice's.
    #[test]
    fn a_threads_event_is_routed_by_its_root_and_names_the_thread() {
        let (root, thread) = (Uuid::now_v7(), Uuid::now_v7());
        let event = in_conversation(
            logged(
                "message.reactions_changed",
                "conversation",
                serde_json::json!({ "conversationId": thread, "messageId": Uuid::now_v7() }),
            ),
            root,
            true,
        );
        let delivery = delivered(&event).expect("a frame for the reaction");
        assert_eq!(delivery.frame.conversation_id, Some(thread));
        let route = &delivery.route;
        assert_eq!(
            route.audience,
            RouteAudience::Conversation {
                root,
                restricted: true
            }
        );
    }

    /// A module change as the tail reads it from the log, for its space or
    /// (workspace-wide) the workspace: each reaches a socket.
    #[test]
    fn module_changes_reach_live_sockets() {
        let (workspace, space, module) = (Uuid::now_v7(), Uuid::now_v7(), Uuid::now_v7());
        for (change, event_type) in [
            ("created", "module.created"),
            ("updated", "module.updated"),
            ("switched", "module.switched"),
            ("removed", "module.removed"),
            ("connected", "module.connected"),
        ] {
            let whole_workspace = change == "connected";
            let event = logged(
                event_type,
                if whole_workspace {
                    "workspace"
                } else {
                    "space"
                },
                serde_json::json!({
                    "workspaceId": workspace,
                    "projectId": space,
                    "moduleId": module,
                    "change": change,
                    "wholeWorkspace": whole_workspace,
                }),
            );
            let wire = wire(&delivered(&event).expect("a live frame for the module change"));
            assert_eq!(wire["type"], event_type);
            assert_eq!(wire["payload"]["moduleId"], module.to_string());
            assert_eq!(wire["payload"]["workspaceId"], workspace.to_string());
            assert!(wire["conversationId"].is_null());
        }
    }

    /// A task's change is heard by its space, under each name the log
    /// files it by, with no conversation.
    #[test]
    fn a_tasks_change_is_space_wide_under_each_of_its_names() {
        for event_type in ["task.created", "task.updated", "task.placement_changed"] {
            let task = Uuid::now_v7();
            let event = logged(
                event_type,
                "space",
                serde_json::json!({ "workItemId": task, "version": 3 }),
            );
            let delivery = delivered(&event).expect("a frame for the task");
            assert_eq!(delivery.frame.conversation_id, None);
            let wire = wire(&delivery);
            assert_eq!(wire["type"], event_type);
            assert_eq!(wire["payload"]["workItemId"], task.to_string());
        }
    }

    /// A run record's change (any host's run) reaches browsers as the run
    /// event everyone else hears, in a conversation or outside one.
    #[test]
    fn a_run_records_change_reaches_sockets() {
        let run = Uuid::now_v7();
        let event = logged(
            "run.updated",
            "space",
            serde_json::json!({
                "runId": run, "change": "activity", "state": "working", "version": 2,
            }),
        );
        let wire_frame = wire(&delivered(&event).expect("a frame for the run"));
        assert_eq!(wire_frame["type"], "run.updated");
        assert_eq!(wire_frame["payload"]["runId"], run.to_string());

        let conversation = Uuid::now_v7();
        let finished = in_conversation(
            logged(
                "run.finished",
                "conversation",
                serde_json::json!({
                    "runId": run, "conversationId": conversation, "change": "finished",
                    "state": "done", "version": 3,
                }),
            ),
            conversation,
            false,
        );
        let delivery = delivered(&finished).expect("a frame for the finished run");
        assert_eq!(delivery.frame.conversation_id, Some(conversation));
        assert_eq!(wire(&delivery)["type"], "run.finished");
    }

    /// An event that is no notice has no frame: a type browsers aren't
    /// told about, another writer's payload under a notice's type, or
    /// anything beside the ids a notice names.
    #[test]
    fn an_event_that_is_no_notice_has_no_frame() {
        let page = serde_json::json!({ "pageId": Uuid::now_v7(), "version": 2 });
        assert!(delivered(&logged("page.content_saved", "space", page.clone())).is_some());
        assert!(delivered(&logged("page.updated", "space", page.clone())).is_none());
        assert!(
            delivered(&logged(
                "space.member.changed",
                "space",
                serde_json::json!({ "groupId": Uuid::now_v7() }),
            ))
            .is_none()
        );
        let mut with_text = page;
        with_text["title"] = serde_json::json!("must not pass through");
        assert!(delivered(&logged("page.content_saved", "space", with_text)).is_none());
    }

    /// A frame that names a restricted thing is published to the accounts
    /// who may open it, not to its space (AWD-259).
    #[test]
    fn a_frame_kept_to_a_few_goes_to_their_accounts_alone() {
        use crate::realtime::contract::{Audience, Publish, publish::of_logged};
        let sheet = Uuid::now_v7();
        let event = logged(
            "sheet.ranges_changed",
            "space",
            serde_json::json!({ "sheetId": sheet }),
        );
        let audiences = |items: &[Publish]| match items {
            [Publish::Frame { audiences, .. }] => audiences.clone(),
            other => panic!("one frame, not {other:?}"),
        };
        assert_eq!(
            audiences(&of_logged(&event, None)),
            vec![Audience::Space(event.space_id.expect("space"))]
        );
        let (lena, rook) = (Uuid::now_v7(), Uuid::now_v7());
        assert_eq!(
            audiences(&of_logged(&event, Some(&[lena, rook]))),
            vec![Audience::Account(lena), Audience::Account(rook)]
        );
        // Nobody may open it: nothing is published.
        assert!(of_logged(&event, Some(&[])).is_empty());
    }

    /// One account's notice reaches that account alone, and only when the
    /// log filed it for that account.
    #[test]
    fn one_accounts_notice_reaches_that_account_alone() {
        let (conversation, reader, other) = (Uuid::now_v7(), Uuid::now_v7(), Uuid::now_v7());
        let read = serde_json::json!({
            "conversationId": conversation,
            "actorId": reader,
            "highestSeenSequence": 3,
            "version": 1,
        });
        let delivery = delivered(&for_account(
            logged("conversation.read", "account", read.clone()),
            reader,
        ))
        .expect("the reader's own frame");
        assert!(names(&delivery, reader));
        assert!(!names(&delivery, other));
        let route = &delivery.route;
        assert_eq!(route.audience, RouteAudience::Account(reader));
        let wire_frame = wire(&delivery);
        assert_eq!(wire_frame["conversationId"], conversation.to_string());
        assert!(wire_frame.get("recipient").is_none());

        // Filed for the space, for another account, or for nobody: no frame.
        assert!(delivered(&logged("conversation.read", "space", read.clone())).is_none());
        assert!(
            delivered(&for_account(
                logged("conversation.read", "account", read.clone()),
                other
            ))
            .is_none()
        );
        assert!(delivered(&logged("conversation.read", "account", read)).is_none());
    }

    /// Someone removed from a group can no longer see it: they alone are
    /// told, outside the conversation's scope, and the payload still names
    /// the group so their screens can drop it.
    #[test]
    fn member_removed_reaches_only_the_removed_actor() {
        let (group, removed, other) = (Uuid::now_v7(), Uuid::now_v7(), Uuid::now_v7());
        let payload = serde_json::json!({
            "conversationId": group, "actorId": removed, "version": 3,
        });
        let delivery = delivered(&for_account(
            logged("conversation.member.removed", "account", payload.clone()),
            removed,
        ))
        .expect("the removed member's frame");
        assert_eq!(delivery.frame.conversation_id, None);
        assert!(names(&delivery, removed));
        assert!(!names(&delivery, other));
        let wire_frame = wire(&delivery);
        assert!(wire_frame["conversationId"].is_null());
        assert_eq!(wire_frame["payload"]["conversationId"], group.to_string());
        // Never to the group's readers.
        assert!(
            delivered(&in_conversation(
                logged("conversation.member.removed", "conversation", payload),
                group,
                true,
            ))
            .is_none()
        );
    }

    /// A notice for many is never one account's, and an audience the log
    /// left incomplete is heard by nobody.
    #[test]
    fn a_wrongly_filed_or_incomplete_audience_is_heard_by_nobody() {
        let conversation = Uuid::now_v7();
        let message = serde_json::json!({
            "conversationId": conversation,
            "messageId": Uuid::now_v7(),
            "sequence": 2,
            "authorActorId": Uuid::now_v7(),
        });
        assert!(
            delivered(&for_account(
                logged("message.created", "account", message.clone()),
                Uuid::now_v7(),
            ))
            .is_none()
        );
        // No root conversation beside a conversation audience.
        assert!(delivered(&logged("message.created", "conversation", message.clone())).is_none());
        // An audience this server doesn't know.
        assert!(delivered(&logged("message.created", "everyone", message)).is_none());
    }

    #[test]
    fn streamed_words_are_allowlisted_and_bounded() {
        let delta = |kind: &'static str, words: String| RealtimeEvent {
            event_id: Uuid::now_v7(),
            kind,
            project_id: Uuid::now_v7(),
            conversation_id: Some(Uuid::now_v7()),
            payload: serde_json::json!({"delta": words}),
        };
        assert!(ephemeral_event_is_valid(&delta(
            "message.delta",
            "hello".to_owned()
        )));
        assert!(!ephemeral_event_is_valid(&delta(
            "message.delta",
            "x".repeat(66_000)
        )));
        assert!(!ephemeral_event_is_valid(&delta(
            "message.created",
            "hello".to_owned()
        )));
    }
}
