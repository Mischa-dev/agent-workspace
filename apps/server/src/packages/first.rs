//! The shape a workspace starts in when it is made (AWD-382): first run in
//! the browser, `bootstrap-admin` and a sign-up that makes its own
//! workspace all install a shape here, so a new workspace starts the same
//! simple way whichever of them made it.
//!
//! `workspace_shape_set` changes the shape of a workspace that exists; this
//! is only for one made in the same transaction.

use sqlx::{Postgres, Transaction};
use uuid::Uuid;

use super::{
    apply::{self, Installer},
    builtin::{self, Builtin},
    install::{self, Place},
};
use crate::{error::AppError, policy::ActorKind, roles::Auditor};

/// What a workspace is for when nobody said: the first shape first run
/// offers.
pub fn default_shape() -> Result<&'static Builtin, AppError> {
    builtin::shapes()
        .next()
        .ok_or(AppError::Internal("no built-in shape"))
}

/// Starts `workspace`, just made with `owner` as its owner, in `shape`.
pub(crate) async fn start_in(
    tx: &mut Transaction<'static, Postgres>,
    auditor: &Auditor<'_>,
    workspace: Uuid,
    owner: Uuid,
    shape: &'static Builtin,
) -> Result<(), AppError> {
    let failed = |error: &dyn std::fmt::Debug| {
        tracing::error!(shape = %shape.package.id, ?error, "a new workspace's shape wasn't installed");
        AppError::Internal("a new workspace's shape")
    };
    let place = Place::of(&shape.package, None, None).map_err(|error| failed(&error))?;
    let reader = crate::modules::built::Reader {
        account: owner,
        connection: None,
        held: None,
    };
    let plan = install::plan(tx, workspace, reader, &shape.package, &place).await?;
    let who = Installer {
        workspace,
        actor: owner,
        standing: crate::roles::standing(tx, workspace, owner).await?,
        auditor,
        maker: crate::events::Caller::first_run(owner),
        writer: crate::memory::Writer {
            actor_id: owner,
            actor_kind: ActorKind::Human,
            via_grant_id: None,
            confined_project: None,
        },
        template: None,
        source: "builtin",
        source_ref: Some(format!("builtin:{}", shape.folder)),
        confined: None,
    };
    apply::install(tx, &who, &shape.package, &shape.document, &place, &plan)
        .await
        .map_err(|error| failed(&error))?;
    Ok(())
}
