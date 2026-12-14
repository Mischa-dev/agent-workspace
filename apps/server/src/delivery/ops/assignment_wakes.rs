//! Assignment wakes for a start call, one space at a time (AWD-283).
//!
//! A start call starts outside work, so what starts it is opt-in. One set
//! up without saying what it hears is started by a reply it must give and
//! by a mention. Being given a task starts it only in the spaces where
//! this switch was turned on, and turning it off again leaves replies and
//! mentions as they were.

use rmcp::schemars::{self, JsonSchema};
use serde::{Deserialize, Serialize};
use serde_json::json;
use sqlx::PgConnection;
use uuid::Uuid;

use super::{ConnectionView, changed, managed_connection, not_an_apps_subscription, view};
use crate::{
    delivery::{
        catalogue,
        connections::{self, Connection, Subscription},
    },
    error::AppError,
    ops::{Idempotency, OpCall, OpError, OpKind, Operation, Perm, Target, Targeted, refs::IdRef},
};

/// The events that give an account a task.
pub const ASSIGNMENT_KINDS: [&str; 2] = ["task.assigned", "task.delegated"];
const ASSIGNED: &str = "assigned";

/// Whether being given a task in a space starts a start call.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Assignments {
    Off,
    /// In this space, by a subscription that names it.
    On,
    /// In every space the start call reaches: a subscription hears
    /// assignments without naming spaces.
    Everywhere,
}

/// Whether `subscription` hears `kind` (one of the assignment kinds) as an
/// assignment. One kept to some conversations hears no task by its space.
fn hears_kind(subscription: &Subscription, kind: &str) -> bool {
    subscription.conversation_ids.is_none()
        && subscription
            .kinds
            .iter()
            .any(|pattern| catalogue::matches(pattern, kind))
        && subscription
            .reasons
            .as_ref()
            .is_none_or(|reasons| reasons.iter().any(|reason| reason == ASSIGNED))
}

/// Whether `subscription` hears either way of being given a task.
fn hears_assignments(subscription: &Subscription) -> bool {
    ASSIGNMENT_KINDS
        .iter()
        .any(|kind| hears_kind(subscription, kind))
}

/// The switch's own kind of row: both ways of being given a task, by
/// space, for the assignment reason alone.
fn the_switchs(subscription: &Subscription) -> bool {
    let mut kinds = subscription
        .kinds
        .iter()
        .map(String::as_str)
        .collect::<Vec<_>>();
    kinds.sort_unstable();
    kinds == ASSIGNMENT_KINDS
        && subscription.space_ids.is_some()
        && subscription.workspace_ids.is_none()
        && subscription.conversation_ids.is_none()
        && subscription.reasons.as_deref() == Some(&[ASSIGNED.to_owned()][..])
}

fn in_space(subscription: &Subscription, workspace_id: Uuid, space_id: Uuid) -> Option<bool> {
    if subscription
        .workspace_ids
        .as_ref()
        .is_some_and(|ids| !ids.contains(&workspace_id))
    {
        return None;
    }
    match &subscription.space_ids {
        None => Some(true),
        Some(spaces) if spaces.contains(&space_id) => Some(false),
        Some(_) => None,
    }
}

/// How assignment wakes stand for `delivery` in a space.
pub async fn state(
    connection: &mut PgConnection,
    delivery: &Connection,
    workspace_id: Uuid,
    space_id: Uuid,
) -> Result<Assignments, AppError> {
    let subscriptions = connections::subscriptions(connection, delivery).await?;
    // On only when both ways of being given a task are heard here: a task
    // handed to the account counts as much as one assigned to it.
    let mut overall = Assignments::Everywhere;
    for kind in ASSIGNMENT_KINDS {
        let mut found = Assignments::Off;
        for subscription in subscriptions.iter().filter(|row| hears_kind(row, kind)) {
            match in_space(subscription, workspace_id, space_id) {
                Some(true) => found = Assignments::Everywhere,
                Some(false) if found == Assignments::Off => found = Assignments::On,
                _ => {}
            }
        }
        overall = match (overall, found) {
            (_, Assignments::Off) | (Assignments::Off, _) => Assignments::Off,
            (Assignments::Everywhere, Assignments::Everywhere) => Assignments::Everywhere,
            _ => Assignments::On,
        };
    }
    Ok(overall)
}

/// Whether turning the switch off in this space would take assignments
/// out of a subscription that names no space, and so turn them off in
/// every space: true when either way of being given a task is heard here
/// that way, even if the other is heard space by space.
pub async fn off_reaches_everywhere(
    connection: &mut PgConnection,
    delivery: &Connection,
    workspace_id: Uuid,
    space_id: Uuid,
) -> Result<bool, AppError> {
    Ok(connections::subscriptions(connection, delivery)
        .await?
        .iter()
        .any(|row| hears_assignments(row) && in_space(row, workspace_id, space_id) == Some(true)))
}

/// Whether a mention in a space starts `delivery`.
pub async fn hears_mentions(
    connection: &mut PgConnection,
    delivery: &Connection,
    workspace_id: Uuid,
    space_id: Uuid,
) -> Result<bool, AppError> {
    if let Some(enabled) = sqlx::query_scalar::<_, bool>(
        "SELECT future_mentions OR cardinality(mentions)>0 OR cardinality(all_messages)>0
         FROM agent_chat_wakes WHERE connection_id=$1 AND workspace_id=$2 AND space_id=$3",
    )
    .bind(delivery.id)
    .bind(workspace_id)
    .bind(space_id)
    .fetch_optional(&mut *connection)
    .await?
    {
        return Ok(enabled);
    }
    Ok(connections::subscriptions(connection, delivery)
        .await?
        .iter()
        .any(|subscription| {
            (subscription
                .kinds
                .iter()
                .any(|pattern| catalogue::matches(pattern, "message.mentioned"))
                && subscription
                    .reasons
                    .as_ref()
                    .is_none_or(|reasons| reasons.iter().any(|reason| reason == "mentioned"))
                || subscription
                    .kinds
                    .iter()
                    .any(|pattern| catalogue::matches(pattern, "reply.requested"))
                    && subscription
                        .reasons
                        .as_ref()
                        .is_none_or(|reasons| reasons.iter().any(|r| r == "reply_required")))
                && in_space(subscription, workspace_id, space_id).is_some()
        }))
}

/// A subscription that hears assignments and nothing else, by space.
fn only_assignments(subscription: &Subscription) -> bool {
    !subscription.kinds.is_empty()
        && subscription
            .kinds
            .iter()
            .all(|kind| ASSIGNMENT_KINDS.contains(&kind.as_str()))
        && subscription.space_ids.is_some()
}

async fn stored(
    connection: &mut PgConnection,
    delivery: &Connection,
) -> Result<Vec<Subscription>, AppError> {
    Ok(sqlx::query_as::<_, Subscription>(
        "SELECT id, kinds, workspace_ids, space_ids, conversation_ids, includes_dms, echoes, \
                min_reason, exact, reasons \
         FROM event_subscriptions WHERE connection_id = $1 ORDER BY created_at, id FOR UPDATE",
    )
    .bind(delivery.id)
    .fetch_all(&mut *connection)
    .await?)
}

async fn insert(
    connection: &mut PgConnection,
    delivery: &Connection,
    subscription: &Subscription,
    setter: Uuid,
) -> Result<(), AppError> {
    sqlx::query(
        "INSERT INTO event_subscriptions (id, connection_id, kinds, workspace_ids, space_ids, \
             conversation_ids, includes_dms, echoes, min_reason, set_by_account_id, reasons) \
         VALUES ($1, $2, $3, $4, $5, $6, $7, $8, $9, $10, $11)",
    )
    .bind(Uuid::now_v7())
    .bind(delivery.id)
    .bind(&subscription.kinds)
    .bind(&subscription.workspace_ids)
    .bind(&subscription.space_ids)
    .bind(&subscription.conversation_ids)
    .bind(subscription.includes_dms)
    .bind(subscription.echoes)
    .bind(&subscription.min_reason)
    .bind(setter)
    .bind(&subscription.reasons)
    .execute(&mut *connection)
    .await?;
    Ok(())
}

/// Why the switch can't be set as asked.
#[derive(Debug)]
pub enum Refused {
    /// A subscription of the start call's own hears every reason, so the
    /// switch can't take assignments out of it.
    OwnSubscriptions,
    /// A hundred spaces already.
    Full,
    /// Turning it off would leave the start call no subscription of its
    /// own, and so its default, which hears more.
    LastSubscription,
}

/// What setting the switch did.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct Switched {
    pub changed: bool,
    /// Turning it off took assignments out of a subscription that heard
    /// them in every space, so they are off in every space now.
    pub was_everywhere: bool,
}

/// Turns assignment wakes on or off for `delivery` in one space. The
/// caller holds the connection's row.
pub async fn set(
    connection: &mut PgConnection,
    delivery: &Connection,
    workspace_id: Uuid,
    space_id: Uuid,
    enabled: bool,
    setter: Uuid,
) -> Result<Result<Switched, Refused>, AppError> {
    let now = state(connection, delivery, workspace_id, space_id).await?;
    let unchanged = Switched {
        changed: false,
        was_everywhere: false,
    };
    if enabled && now != Assignments::Off {
        return Ok(Ok(unchanged));
    }
    if !enabled {
        // Off while anything still hears either way of being given a task
        // here, even one of the two alone.
        let heard = connections::subscriptions(connection, delivery)
            .await?
            .iter()
            .any(|row| hears_assignments(row) && in_space(row, workspace_id, space_id).is_some());
        if !heard {
            return Ok(Ok(unchanged));
        }
    }
    let mut rows = stored(connection, delivery).await?;
    if enabled {
        // With nothing stored the start call hears its default. Keep that
        // as a row, so the one added below is not all it hears.
        if rows.is_empty() {
            insert(
                connection,
                delivery,
                &Subscription::start_call_default(delivery.id),
                setter,
            )
            .await?;
        }
        if let Some(row) = rows.iter_mut().find(|row| the_switchs(row)) {
            let spaces = row.space_ids.get_or_insert_default();
            if spaces.len() >= 100 {
                return Ok(Err(Refused::Full));
            }
            spaces.push(space_id);
            sqlx::query(
                "UPDATE event_subscriptions SET space_ids = $2, updated_at = now() WHERE id = $1",
            )
            .bind(row.id)
            .bind(&*spaces)
            .execute(&mut *connection)
            .await?;
        } else {
            insert(
                connection,
                delivery,
                &Subscription {
                    kinds: ASSIGNMENT_KINDS.map(str::to_owned).to_vec(),
                    space_ids: Some(vec![space_id]),
                    includes_dms: false,
                    min_reason: "addressed".to_owned(),
                    exact: true,
                    reasons: Some(vec![ASSIGNED.to_owned()]),
                    ..Subscription::default_for(delivery.id)
                },
                setter,
            )
            .await?;
        }
        return Ok(Ok(Switched {
            changed: true,
            was_everywhere: false,
        }));
    }
    // Off: out of every stored subscription that hears assignments here.
    let hearing = rows
        .iter()
        .filter(|row| hears_assignments(row) && in_space(row, workspace_id, space_id).is_some())
        .collect::<Vec<_>>();
    if hearing
        .iter()
        .any(|row| row.reasons.is_none() && !only_assignments(row))
    {
        return Ok(Err(Refused::OwnSubscriptions));
    }
    let mut was_everywhere = false;
    for row in hearing {
        if only_assignments(row) {
            let left = row
                .space_ids
                .iter()
                .flatten()
                .copied()
                .filter(|space| *space != space_id)
                .collect::<Vec<_>>();
            if left.is_empty() {
                sqlx::query("DELETE FROM event_subscriptions WHERE id = $1")
                    .bind(row.id)
                    .execute(&mut *connection)
                    .await?;
            } else {
                sqlx::query(
                    "UPDATE event_subscriptions SET space_ids = $2, updated_at = now() \
                     WHERE id = $1",
                )
                .bind(row.id)
                .bind(&left)
                .execute(&mut *connection)
                .await?;
            }
            continue;
        }
        // A wider subscription (such as the default a start call was first
        // saved with) keeps everything else it hears. One that names other
        // spaces too keeps hearing assignments there: this space is split
        // off into a copy of it without them.
        if let Some(spaces) = row.space_ids.as_ref().filter(|spaces| spaces.len() > 1) {
            let others = spaces
                .iter()
                .copied()
                .filter(|space| *space != space_id)
                .collect::<Vec<_>>();
            sqlx::query(
                "UPDATE event_subscriptions SET space_ids = $2, updated_at = now() WHERE id = $1",
            )
            .bind(row.id)
            .bind(&others)
            .execute(&mut *connection)
            .await?;
            let reasons = row
                .reasons
                .iter()
                .flatten()
                .filter(|reason| reason.as_str() != ASSIGNED)
                .cloned()
                .collect::<Vec<_>>();
            if !reasons.is_empty() {
                insert(
                    connection,
                    delivery,
                    &Subscription {
                        space_ids: Some(vec![space_id]),
                        reasons: Some(reasons),
                        ..row.clone()
                    },
                    setter,
                )
                .await?;
            }
            continue;
        }
        was_everywhere |= row.space_ids.is_none();
        let left = row
            .reasons
            .iter()
            .flatten()
            .filter(|reason| reason.as_str() != ASSIGNED)
            .cloned()
            .collect::<Vec<_>>();
        if left.is_empty() {
            sqlx::query("DELETE FROM event_subscriptions WHERE id = $1")
                .bind(row.id)
                .execute(&mut *connection)
                .await?;
        } else {
            sqlx::query(
                "UPDATE event_subscriptions SET reasons = $2, updated_at = now() WHERE id = $1",
            )
            .bind(row.id)
            .bind(&left)
            .execute(&mut *connection)
            .await?;
        }
    }
    // A start call with no subscription of its own hears its default,
    // replies and mentions in every space it reaches: more than it heard
    // before, and more than an app that narrowed it may reach. The caller
    // rolls back what was changed above.
    let left = sqlx::query_scalar::<_, bool>(
        "SELECT EXISTS (SELECT 1 FROM event_subscriptions WHERE connection_id = $1)",
    )
    .bind(delivery.id)
    .fetch_one(&mut *connection)
    .await?;
    if !left {
        return Ok(Err(Refused::LastSubscription));
    }
    Ok(Ok(Switched {
        changed: true,
        was_everywhere,
    }))
}

// --- the operation ---------------------------------------------------------------

pub struct StartCallAssignmentsSet;

#[derive(Debug, Deserialize, Serialize, JsonSchema)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct StartCallAssignmentsSetInput {
    /// The start call: a connection of yours, or of an agent or app you
    /// manage (connection_list).
    pub connection_id: IdRef,
    /// The space whose tasks start it.
    pub space: IdRef,
    /// true: a task given or handed to the account in this space starts
    /// the call. false: it no longer does; replies and mentions stay.
    pub enabled: bool,
}

impl Targeted for StartCallAssignmentsSetInput {
    fn target(&self) -> Target {
        Target::Space(self.space.id())
    }
}

#[derive(Debug, Serialize, JsonSchema)]
#[serde(rename_all = "camelCase")]
pub struct StartCallAssignmentsSetOutput {
    pub connection: ConnectionView,
    #[schemars(with = "String")]
    pub space_id: Uuid,
    /// Whether a task given to the account in this space starts the call
    /// now.
    pub enabled: bool,
    /// It is on in every space the start call reaches, by a subscription
    /// of its own that names no space.
    pub everywhere: bool,
    /// Turning it off here turned it off in every space: it had been on
    /// everywhere, not space by space.
    pub was_everywhere: bool,
}

impl Operation for StartCallAssignmentsSet {
    const NAME: &'static str = "start_call_assignments_set";
    const KIND: OpKind = OpKind::Change;
    const MODULE: &'static str = "agents";
    const PERMISSION: Option<Perm> = None;
    const IDEMPOTENCY: Idempotency = Idempotency::Dispatcher;
    const TITLE: &'static str = "Start a call when a task is assigned";
    const EMITS: &'static [&'static str] = &["connection.changed"];
    const DESCRIPTION: &'static str = "Choose, one space at a time, whether a task assigned or \
        handed to an account starts its start call. Off unless turned on: a start call set up \
        without subscriptions is started by replies and mentions only. Turning it off leaves \
        replies and mentions as they are. Yours, or an agent's or app's you manage; the \
        account must be a member of the space. The claim that follows a wake names it \
        (task_claim with wake), so one wake starts the work once.";

    type Input = StartCallAssignmentsSetInput;
    type Output = StartCallAssignmentsSetOutput;

    async fn run(
        call: &mut OpCall<'_>,
        input: StartCallAssignmentsSetInput,
    ) -> Result<StartCallAssignmentsSetOutput, OpError> {
        let space_id = input.space.id();
        let workspace_id = call.ctx.workspace_id;
        let setter = call.account_id();
        let through_app = call.ctx.caller.limits.is_some();
        let via_grant = call.ctx.caller.via_grant_id;
        let delivery = managed_connection(call, input.connection_id.id()).await?;
        not_an_apps_subscription(&delivery)?;
        if !delivery.is_call() || delivery.webhook_url.is_none() {
            return Err(OpError::invalid(
                "connectionId",
                "Only a start call has this switch. A signed webhook hears what its \
                 subscriptions say (connection_update).",
            ));
        }
        let tx = call.tx().await?;
        // The connection's own reach, as the setup lists start calls. Not
        // connections::reach: it also checks a credential the call comes
        // from, which row security hides here when it was issued in
        // another workspace; the push worker checks that when it sends.
        if input.enabled && !delivery.reaches_all && delivery.home_workspace_id != workspace_id {
            return Err(OpError::invalid(
                "connectionId",
                "This start call doesn't reach this workspace, so no task here can start it. \
                 Use a start call that reaches every workspace the account is in, or one made \
                 here.",
            ));
        }
        let member = sqlx::query_scalar::<_, bool>(
            "SELECT EXISTS (SELECT 1 FROM project_memberships membership \
                            JOIN projects space ON space.id = membership.project_id \
                            WHERE membership.project_id = $1 AND membership.actor_id = $2 \
                              AND membership.enabled AND space.organization_id = $3 \
                              AND space.archived_at IS NULL)",
        )
        .bind(space_id)
        .bind(delivery.account_id)
        .bind(workspace_id)
        .fetch_one(&mut **tx)
        .await
        .map_err(AppError::from)?;
        if !member && input.enabled {
            return Err(OpError::invalid(
                "space",
                "That account isn't a member of this space, so no task here can be given to \
                 it. Add it to the space first.",
            ));
        }
        let switched =
            match set(tx, &delivery, workspace_id, space_id, input.enabled, setter).await? {
                Ok(switched) => switched,
                Err(Refused::OwnSubscriptions) => {
                    return Err(OpError::invalid(
                        "connectionId",
                        "This start call's own subscriptions hear every reason, assignments \
                     included. Change them with connection_update (reasons).",
                    ));
                }
                Err(Refused::LastSubscription) => {
                    return Err(OpError::invalid(
                        "connectionId",
                        "Assigned tasks here are all this start call's subscriptions hear, and \
                         with none left it would hear its default: replies and mentions in \
                         every space. Set what it hears with connection_update instead.",
                    ));
                }
                Err(Refused::Full) => {
                    return Err(OpError::invalid(
                        "space",
                        "Assignment wakes are on in 100 spaces for this start call already.",
                    ));
                }
            };
        if switched.changed {
            // An app acting for a person: what it turned on is pushed to
            // within its limit from now on, as connection_update does.
            sqlx::query(
                "UPDATE agent_connections SET version = version + 1, updated_at = now(), \
                     made_through_app = made_through_app OR $2, \
                     via_grant_id = CASE WHEN $2 THEN COALESCE($3, via_grant_id) \
                                         ELSE via_grant_id END \
                 WHERE id = $1",
            )
            .bind(delivery.id)
            // Turning it off only narrows what the call hears: that binds
            // nothing to the app, which may be disconnected later.
            .bind(through_app && input.enabled)
            .bind(via_grant)
            .execute(&mut **tx)
            .await
            .map_err(AppError::from)?;
        }
        let saved = connections::load_any(tx, delivery.id)
            .await?
            .ok_or(OpError::Unavailable)?;
        let now = state(tx, &saved, workspace_id, space_id).await?;
        if switched.changed {
            changed(tx, &saved).await?;
        }
        let view = view(tx, saved).await?;
        call.audit_target(
            "connection",
            delivery.id,
            json!({ "assignmentWakes": input.enabled, "space": space_id }),
        );
        Ok(StartCallAssignmentsSetOutput {
            connection: view,
            space_id,
            enabled: now != Assignments::Off,
            everywhere: now == Assignments::Everywhere,
            was_everywhere: switched.was_everywhere,
        })
    }
}
