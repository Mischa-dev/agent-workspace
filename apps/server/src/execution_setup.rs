//! What a project needs before an agent can run in it: a connection to each
//! harness its people use and the default `@agent` execution worker.
//!
//! The dev seed and the first person to connect a provider account in a
//! project both create them through here, so a fresh project becomes
//! execution-ready without seed data or database edits. Every step is an
//! upsert, and callers hold the project's setup lock, so repeating or racing
//! setup never creates duplicates.

use sqlx::{Postgres, Transaction};
use uuid::Uuid;

use crate::{error::AppError, harness::manifest::AdapterManifest};

/// Serialize execution setup for one project for the rest of the transaction.
pub async fn lock_project_setup(
    transaction: &mut Transaction<'_, Postgres>,
    project_id: Uuid,
) -> Result<(), AppError> {
    sqlx::query("SELECT pg_advisory_xact_lock(hashtextextended($1, 0))")
        .bind(format!("execution-setup:{project_id}"))
        .execute(&mut **transaction)
        .await?;
    Ok(())
}

/// The project's connection to one harness, created if missing. Its host and
/// capabilities come from the adapter's manifest.
pub async fn ensure_provider_connection(
    transaction: &mut Transaction<'_, Postgres>,
    project_id: Uuid,
    manifest: &AdapterManifest,
) -> Result<Uuid, AppError> {
    let features = manifest.features;
    Ok(sqlx::query_scalar::<_, Uuid>(
        r#"
        INSERT INTO provider_connections (
            id, project_id, kind, host, capabilities, binary_version
        )
        VALUES ($1, $2, $3, $4, $5, $6)
        ON CONFLICT (project_id, kind, host)
        DO UPDATE SET id = provider_connections.id
        RETURNING id
        "#,
    )
    .bind(Uuid::now_v7())
    .bind(project_id)
    .bind(&manifest.kind)
    .bind(manifest.runs_on.host())
    .bind(serde_json::json!({
        "supports_streaming": features.streaming,
        "supports_commands": features.commands,
        "supports_file_changes": features.file_changes,
        "supports_approvals": features.approvals,
        "supports_questions": features.questions,
        "supports_resume": features.resume,
        "supports_interrupt": features.interrupt,
        "supports_pull_request_creation": features.pull_request_creation,
        "supports_remote_execution": features.cloud
    }))
    .bind(&manifest.versions.minimum)
    .fetch_one(&mut **transaction)
    .await?)
}

/// The project's default `@agent` worker on `provider_connection_id`, created
/// with its worker actor and membership if missing. `execution_profile_id` is
/// its default profile; runs still use the profile of whoever starts them.
/// An existing worker keeps its state. A new one is enabled only when
/// `profile_available`; otherwise it waits in `pending_setup` until
/// `activate_pending_worker` turns it on.
pub async fn ensure_default_worker(
    transaction: &mut Transaction<'_, Postgres>,
    project_id: Uuid,
    provider_connection_id: Uuid,
    execution_profile_id: Uuid,
    profile_available: bool,
) -> Result<(Uuid, Uuid), AppError> {
    let existing_worker_actor = sqlx::query_scalar::<_, Uuid>(
        r#"
        SELECT pm.actor_id
          FROM project_memberships pm
         WHERE pm.project_id = $1
           AND lower(pm.handle) = 'agent'
         -- One turned off keeps its handle, which another agent may then take.
         ORDER BY pm.created_at, pm.id
         LIMIT 1
        "#,
    )
    .bind(project_id)
    .fetch_optional(&mut **transaction)
    .await?;
    let worker_actor_id = existing_worker_actor.unwrap_or_else(Uuid::now_v7);
    let workspace: Uuid = sqlx::query_scalar("SELECT organization_id FROM projects WHERE id = $1")
        .bind(project_id)
        .fetch_one(&mut **transaction)
        .await?;
    crate::accounts::ensure_worker(transaction, worker_actor_id, workspace).await?;
    sqlx::query(
        r#"
        INSERT INTO project_memberships (
            id, project_id, actor_id, role, display_name, handle
        )
        VALUES ($1, $2, $3, 'worker', 'Agent Workspace Worker', 'agent')
        ON CONFLICT (project_id, actor_id)
        DO UPDATE SET updated_at = now()
        "#,
    )
    .bind(Uuid::now_v7())
    .bind(project_id)
    .bind(worker_actor_id)
    .execute(&mut **transaction)
    .await?;
    // The dev seed (profile already available) also runs against schemas from
    // before migration 0054 in upgrade tests, so only the pending path names
    // the pending_setup column.
    let insert = if profile_available {
        r#"
        INSERT INTO execution_workers (
            id, project_id, actor_id, provider_connection_id,
            execution_profile_id, enabled
        )
        VALUES (
            $1, $2, $3, $4, $5,
            COALESCE(
                (
                    SELECT existing.enabled
                    FROM execution_workers existing
                    WHERE existing.project_id = $2 AND existing.actor_id = $3
                ),
                true
            )
        )
        ON CONFLICT (project_id, actor_id)
        DO UPDATE SET id = execution_workers.id
        RETURNING id
        "#
    } else {
        r#"
        INSERT INTO execution_workers (
            id, project_id, actor_id, provider_connection_id,
            execution_profile_id, enabled, pending_setup
        )
        VALUES ($1, $2, $3, $4, $5, false, true)
        ON CONFLICT (project_id, actor_id)
        DO UPDATE SET id = execution_workers.id
        RETURNING id
        "#
    };
    let execution_worker_id = sqlx::query_scalar::<_, Uuid>(insert)
        .bind(Uuid::now_v7())
        .bind(project_id)
        .bind(worker_actor_id)
        .bind(provider_connection_id)
        .bind(execution_profile_id)
        .fetch_one(&mut **transaction)
        .await?;
    Ok((worker_actor_id, execution_worker_id))
}

/// Moves workers still waiting for setup to a signed-in profile of their
/// project and turns them on. `$which` picks the profiles and workers. One
/// whose seat is off, or whose account is suspended, keeps waiting: the
/// database refuses to enable it, and that would undo everyone else's setup
/// in the same statement. The seat is locked so it can't be switched off
/// between the two.
macro_rules! turn_on_waiting_workers {
    ($which:literal) => {
        concat!(
            r#"
            WITH waiting AS (
                SELECT worker.id AS worker_id, profile.id AS profile_id,
                       profile.provider_connection_id
                FROM execution_workers worker
                JOIN execution_profiles profile
                  ON profile.project_id = worker.project_id AND profile.status = 'available'
                JOIN project_memberships seat
                  ON seat.project_id = worker.project_id AND seat.actor_id = worker.actor_id
                JOIN actors account ON account.id = worker.actor_id
                WHERE worker.pending_setup AND seat.enabled AND account.status = 'active'
                  AND "#,
            $which,
            r#"
                FOR SHARE OF seat
            )
            UPDATE execution_workers worker
            SET execution_profile_id = waiting.profile_id,
                provider_connection_id = waiting.provider_connection_id,
                enabled = true, pending_setup = false,
                updated_at = now()
            FROM waiting
            WHERE worker.id = waiting.worker_id AND worker.pending_setup
            "#
        )
    };
}

/// Once a profile is signed in and available, a worker in the same project
/// still waiting for setup switches to it and turns on.
pub async fn activate_pending_worker(
    pool: &sqlx::PgPool,
    execution_profile_id: Uuid,
) -> Result<(), AppError> {
    sqlx::query(turn_on_waiting_workers!("profile.id = $1"))
        .bind(execution_profile_id)
        .execute(crate::db::scoped(pool))
        .await?;
    Ok(())
}

/// `activate_pending_worker` for every profile that uses an account, so
/// signing in once turns on waiting workers in each of its projects.
pub async fn activate_pending_worker_for_account(
    pool: &sqlx::PgPool,
    provider_account_id: Uuid,
) -> Result<(), AppError> {
    sqlx::query(turn_on_waiting_workers!("profile.provider_account_id = $1"))
        .bind(provider_account_id)
        .execute(crate::db::scoped(pool))
        .await?;
    Ok(())
}

/// The setup an agent missed while it was switched off: once its seat is on
/// again, it takes the first signed-in profile of its project, if there is
/// one.
pub async fn finish_missed_setup(
    transaction: &mut Transaction<'_, Postgres>,
    project_id: Uuid,
    worker_actor_id: Uuid,
) -> Result<(), AppError> {
    sqlx::query(turn_on_waiting_workers!(
        "worker.project_id = $1 AND worker.actor_id = $2 \
         ORDER BY profile.created_at, profile.id LIMIT 1"
    ))
    .bind(project_id)
    .bind(worker_actor_id)
    .execute(&mut **transaction)
    .await?;
    Ok(())
}
