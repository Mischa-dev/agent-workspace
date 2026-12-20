//! The artifacts sweep: one job for every workspace, which asks the
//! database what is due and does nothing because an artifact exists.
//!
//! - A scratch artifact whose time passed is archived (`expired`). It can
//!   be restored until its recovery window ends.
//! - An archived artifact past its recovery window is deleted, with its
//!   designs, files, viewers' state and tickets, unless something still
//!   needs it ([`super::still_needed`]): a page that embeds it, a task it
//!   is attached to, or responses and votes it collected. Such a one is
//!   left archived and looked at again a day later, so what it collected
//!   and what points at it are never lost to a timer.
//! - View tickets past their time are deleted.
//!
//! Each artifact is locked and looked at again inside its own transaction,
//! so a restore, a keep or a move that got there first wins.

use std::time::Duration;

use sqlx::PgPool;
use uuid::Uuid;

use crate::{
    error::AppError,
    events::{Audience, NewEvent, catalog},
    jobs::JobRegistry,
};

const SWEEP_KIND: &str = "artifacts.sweep";
const BATCH: i64 = 100;

pub fn register_jobs(registry: &mut JobRegistry) {
    registry.register(SWEEP_KIND, |context| async move {
        sweep(&context.state.pool).await?;
        Ok(())
    });
    registry.every(SWEEP_KIND, Duration::from_secs(300));
}

/// What one pass did.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Swept {
    pub expired: u64,
    pub purged: u64,
    pub held: u64,
    pub tickets: u64,
}

/// One pass over everything due, in every workspace.
pub async fn sweep(pool: &PgPool) -> Result<Swept, AppError> {
    crate::tenancy::system(SWEEP_KIND, Box::pin(sweep_here(pool))).await
}

async fn sweep_here(pool: &PgPool) -> Result<Swept, AppError> {
    let mut swept = Swept::default();
    for _ in 0..BATCH {
        if !expire_one(pool).await? {
            break;
        }
        swept.expired += 1;
    }
    for _ in 0..BATCH {
        match purge_one(pool).await? {
            Some(true) => swept.purged += 1,
            Some(false) => swept.held += 1,
            None => break,
        }
    }
    let mut tx = crate::db::scoped_tx(pool).await?;
    swept.tickets = sqlx::query("DELETE FROM artifact_view_tickets WHERE expires_at <= now()")
        .execute(&mut *tx)
        .await?
        .rows_affected();
    tx.commit().await?;
    Ok(swept)
}

/// Archives one scratch artifact whose time has come. False when none is
/// due.
async fn expire_one(pool: &PgPool) -> Result<bool, AppError> {
    let mut tx = crate::db::scoped_tx(pool).await?;
    let due = sqlx::query_scalar::<_, Uuid>(
        "SELECT id FROM artifacts \
         WHERE retention = 'scratch' AND archived_at IS NULL AND expires_at <= now() \
         ORDER BY expires_at LIMIT 1 FOR UPDATE SKIP LOCKED",
    )
    .fetch_optional(&mut *tx)
    .await?;
    let Some(id) = due else {
        return Ok(false);
    };
    let locked = super::lock(&mut tx, id)
        .await?
        .ok_or(AppError::NotFound("artifact"))?;
    super::archive(&mut tx, id, &locked, None, "expired").await?;
    crate::events::emit(
        &mut tx,
        NewEvent::thing(&catalog::ARTIFACT_UPDATED, locked.space_id, "artifact", id)
            .audience(Audience::Space)
            .payload(serde_json::json!({ "artifactId": id, "change": "expired" })),
    )
    .await?;
    tx.commit().await?;
    Ok(true)
}

/// Looks at one archived artifact past its recovery window: deletes it
/// (`Some(true)`), or leaves it for another day because something still
/// needs it (`Some(false)`). `None` when none is due.
async fn purge_one(pool: &PgPool) -> Result<Option<bool>, AppError> {
    let mut tx = crate::db::scoped_tx(pool).await?;
    let due = sqlx::query_as::<_, (Uuid, Uuid)>(
        "SELECT id, space_id FROM artifacts \
         WHERE archived_at IS NOT NULL AND purge_after <= now() \
         ORDER BY purge_after LIMIT 1 FOR UPDATE SKIP LOCKED",
    )
    .fetch_optional(&mut *tx)
    .await?;
    let Some((id, space_id)) = due else {
        return Ok(None);
    };
    if super::still_needed(&mut tx, id).await? {
        sqlx::query("UPDATE artifacts SET purge_after = now() + interval '1 day' WHERE id = $1")
            .bind(id)
            .execute(&mut *tx)
            .await?;
        tx.commit().await?;
        return Ok(Some(false));
    }
    crate::events::emit(
        &mut tx,
        NewEvent::thing(&catalog::ARTIFACT_UPDATED, space_id, "artifact", id)
            .audience(Audience::Space)
            .payload(serde_json::json!({ "artifactId": id, "change": "purged" })),
    )
    .await?;
    super::purge(&mut tx, id).await?;
    tx.commit().await?;
    Ok(Some(true))
}
