//! An update someone offers for a person to post (AWD-353): usually an
//! agent that read what moved, asked or on a schedule. It is shown to
//! whoever may post updates, beside the status it would replace, and it is
//! never posted by itself.

use chrono::{DateTime, Utc};
use rmcp::schemars::{self, JsonSchema};
use serde::{Deserialize, Serialize};
use serde_json::json;
use sqlx::{PgConnection, Postgres, Transaction};
use uuid::Uuid;

use super::{HEALTH_MESSAGE, Person, health_label, parse_health};
use crate::{
    error::AppError,
    ops::{Idempotency, OpCall, OpError, OpKind, Operation, Perm, Target, Targeted, refs::IdRef},
    work_items::ops::{SpaceRefInput, emit_status_changed},
};

const MAX_TEXT_CHARACTERS: usize = 20_000;

/// An update waiting for someone to post it or turn it down.
#[derive(Clone, Debug, Serialize, JsonSchema)]
#[serde(rename_all = "camelCase")]
pub struct UpdateOffer {
    pub id: String,
    /// The health it would set: on_track, at_risk or off_track.
    pub health: String,
    /// How that reads ("At risk").
    pub health_label: String,
    pub text: String,
    pub offered_at: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub offered_by: Option<Person>,
}

/// The space's open offer. Its text is for whoever may post updates there;
/// the caller checks that.
pub async fn open(
    connection: &mut PgConnection,
    space: Uuid,
) -> Result<Option<UpdateOffer>, AppError> {
    Ok(
        sqlx::query_as::<_, (Uuid, String, String, DateTime<Utc>, Uuid, Option<String>)>(
            "SELECT offer.id, offer.health, offer.body, offer.offered_at, \
                    offer.offered_by_account_id, author.display_name \
             FROM space_update_offers offer \
             LEFT JOIN project_memberships author \
               ON author.project_id = offer.space_id \
              AND author.actor_id = offer.offered_by_account_id \
             WHERE offer.space_id = $1 AND offer.outcome IS NULL",
        )
        .bind(space)
        .fetch_optional(connection)
        .await?
        .map(|(id, health, text, offered_at, by, name)| UpdateOffer {
            id: id.to_string(),
            health_label: health_label(&health).to_owned(),
            health,
            text,
            offered_at: offered_at.to_rfc3339(),
            offered_by: name.map(|name| Person {
                id: by.to_string(),
                name,
            }),
        }),
    )
}

/// Settles the space's open offer. Returns whether there was one.
pub async fn settle(
    transaction: &mut Transaction<'_, Postgres>,
    space: Uuid,
    by: Uuid,
    outcome: &'static str,
) -> Result<bool, AppError> {
    Ok(sqlx::query(
        "UPDATE space_update_offers SET outcome = $3, settled_at = now(), \
             settled_by_account_id = $2 WHERE space_id = $1 AND outcome IS NULL",
    )
    .bind(space)
    .bind(by)
    .bind(outcome)
    .execute(&mut **transaction)
    .await?
    .rows_affected()
        > 0)
}

// ---------------------------------------------------------------------------
// space_status_update_propose

pub struct StatusUpdatePropose;

#[derive(Debug, Deserialize, Serialize, JsonSchema)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct StatusUpdateProposeInput {
    /// The space (a project): its ID, link or key (such as "AWD").
    #[serde(alias = "projectId")]
    pub space_id: IdRef,
    /// How you find it's going: on_track, at_risk or off_track.
    pub health: String,
    /// The update as it would be posted: what moved, what's next, what's in
    /// the way.
    pub text: String,
}

impl Targeted for StatusUpdateProposeInput {
    fn target(&self) -> Target {
        Target::Space(self.space_id.id())
    }
}

impl Operation for StatusUpdatePropose {
    const NAME: &'static str = "space_status_update_propose";
    const KIND: OpKind = OpKind::Create;
    const MODULE: &'static str = "tasks";
    const PERMISSION: Option<Perm> = Some(Perm::TasksEdit);
    const IDEMPOTENCY: Idempotency = Idempotency::Dispatcher;
    const EMITS: &'static [&'static str] = &["space.status_changed"];
    const TITLE: &'static str = "Offer a project update";
    const DESCRIPTION: &'static str = "Write a space's next update for someone else to post: it \
        waits beside the space's status, where a person posts it, changes it first or turns it \
        down. Do this when space_status_get says the status is old, after reading what moved \
        (task_list, recent threads). A newer offer replaces an open one. To post it yourself, \
        when that is your job, use space_status_update_create.";

    type Input = StatusUpdateProposeInput;
    type Output = UpdateOffer;

    async fn run(
        call: &mut OpCall<'_>,
        input: StatusUpdateProposeInput,
    ) -> Result<UpdateOffer, OpError> {
        let health =
            parse_health(&input.health).ok_or(OpError::invalid("health", HEALTH_MESSAGE))?;
        let text = input.text.trim();
        if text.is_empty() || text.chars().count() > MAX_TEXT_CHARACTERS {
            return Err(OpError::invalid(
                "text",
                "Say how it's going, in up to 20,000 characters.",
            ));
        }
        let space = call.ctx.space_id.ok_or(OpError::Unavailable)?;
        let workspace = call.ctx.workspace_id;
        let by = call.account_id();
        let tx = call.tx().await?;
        // Two offers at once take turns, so the last one is the open one.
        sqlx::query("SELECT 1 FROM projects WHERE id = $1 FOR NO KEY UPDATE")
            .bind(space)
            .execute(&mut **tx)
            .await
            .map_err(AppError::from)?;
        settle(tx, space, by, "replaced").await?;
        let id = Uuid::now_v7();
        sqlx::query(
            "INSERT INTO space_update_offers (id, space_id, workspace_id, health, body, \
                 offered_by_account_id) VALUES ($1, $2, $3, $4, $5, $6)",
        )
        .bind(id)
        .bind(space)
        .bind(workspace)
        .bind(health)
        .bind(text)
        .bind(by)
        .execute(&mut **tx)
        .await
        .map_err(AppError::from)?;
        emit_status_changed(tx, space, by).await?;
        let offer = open(tx, space).await?.ok_or(OpError::Unavailable)?;
        call.audit_target("space", space, json!({ "offer": id, "health": health }));
        Ok(offer)
    }
}

// ---------------------------------------------------------------------------
// space_status_update_cancel

pub struct StatusUpdateDecline;

#[derive(Debug, Serialize, JsonSchema)]
#[serde(rename_all = "camelCase")]
pub struct Declined {
    /// False when there was nothing left to turn down.
    pub declined: bool,
}

impl Operation for StatusUpdateDecline {
    const NAME: &'static str = "space_status_update_cancel";
    const KIND: OpKind = OpKind::Change;
    const MODULE: &'static str = "tasks";
    const PERMISSION: Option<Perm> = Some(Perm::TasksEdit);
    const IDEMPOTENCY: Idempotency = Idempotency::Dispatcher;
    const EMITS: &'static [&'static str] = &["space.status_changed"];
    const TITLE: &'static str = "Turn down an offered update";
    const DESCRIPTION: &'static str = "Take away the update someone offered for a space without \
        posting it. The space's status stays as it was.";

    type Input = SpaceRefInput;
    type Output = Declined;

    async fn run(call: &mut OpCall<'_>, _input: SpaceRefInput) -> Result<Declined, OpError> {
        let space = call.ctx.space_id.ok_or(OpError::Unavailable)?;
        let by = call.account_id();
        let tx = call.tx().await?;
        let declined = settle(tx, space, by, "declined").await?;
        if declined {
            emit_status_changed(tx, space, by).await?;
        }
        call.audit_target("space", space, json!({ "offer": "declined" }));
        Ok(Declined { declined })
    }
}
