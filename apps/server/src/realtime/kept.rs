//! Frames about a thing kept to a few people (AWD-259). A space's frame
//! reaches everyone who reads the space, routed on the log's columns with
//! no query. A page, sheet, board, collection, dashboard or folder can be
//! restricted in the Docs tree to the people it names, and its frames name
//! it: those go to the accounts who may open it and nobody else.
//!
//! Whether a thing is restricted is asked once for a batch the tail or the
//! publisher read, never per connection, and the batch's open things cost
//! that one question. The rule itself is the one agents and webhooks are
//! held to (`delivery_thing_visible`), asked as of now, like the rest of
//! what a connection may hear.

use std::{
    collections::{HashMap, HashSet},
    sync::Arc,
};

use sqlx::PgConnection;
use uuid::Uuid;

use super::frame::EventFrame;
use crate::{error::AppError, events::LoggedEvent};

/// The accounts each restricted event of a batch is kept to, by event id.
/// An event that is not here is heard by its whole audience.
pub(crate) type Kept = HashMap<Uuid, Arc<[Uuid]>>;

/// The thing a frame of this event names, when its audience is wider than
/// the thing may be: a space's or a thing's event (a conversation's and an
/// account's are already kept to who may read them). A frame that names
/// nothing (the Docs tree's signal) is kept from nobody: it is how the
/// others learn the tree changed.
fn named_thing(event: &LoggedEvent) -> Option<Uuid> {
    if !matches!(event.audience.as_str(), "space" | "thing") {
        return None;
    }
    let thing = event.access_thing_id.or(event.thing_id)?;
    let frame = EventFrame::of(event)?;
    let names_nothing = frame.conversation_id.is_none()
        && frame
            .payload
            .as_object()
            .is_some_and(serde_json::Map::is_empty);
    (!names_nothing).then_some(thing)
}

/// A thing under a restricted place of the Docs tree, or a record of a
/// collection under one. `doc_open_to` with no viewer is false exactly
/// when something on the way up is restricted.
const RESTRICTED: &str = "(NOT doc_open_to(ev.thing, NULL) \
     OR EXISTS (SELECT 1 FROM collection_records record \
                WHERE record.id = ev.thing AND NOT doc_open_to(record.collection_id, NULL)))";

fn named(batch: &[LoggedEvent]) -> Vec<(&LoggedEvent, Uuid)> {
    batch
        .iter()
        .filter_map(|event| Some((event, named_thing(event)?)))
        .collect()
}

/// Who each restricted event in `batch` is kept to: the members of its
/// space (of its workspace, for a thing in none) who may open its thing
/// now. One query for the batch, and none when no event names a thing.
/// Read as the system: it weighs every member's grants.
pub(crate) async fn of_batch(
    connection: &mut PgConnection,
    batch: &[LoggedEvent],
) -> Result<Kept, AppError> {
    let named = named(batch);
    if named.is_empty() {
        return Ok(Kept::new());
    }
    let ids = named.iter().map(|(event, _)| event.id).collect::<Vec<_>>();
    let workspaces = named
        .iter()
        .map(|(event, _)| event.workspace_id)
        .collect::<Vec<_>>();
    let spaces = named
        .iter()
        .map(|(event, _)| event.space_id)
        .collect::<Vec<_>>();
    let things = named.iter().map(|(_, thing)| *thing).collect::<Vec<_>>();
    let rows = sqlx::query_as::<_, (Uuid, Vec<Uuid>)>(&format!(
        r#"
        SELECT ev.id,
               ARRAY(
                   SELECT member.actor_id
                   FROM project_memberships member
                   JOIN projects space ON space.id = member.project_id
                   JOIN organization_memberships workspace_member
                     ON workspace_member.organization_id = space.organization_id
                    AND workspace_member.actor_id = member.actor_id
                    AND workspace_member.enabled
                   WHERE member.project_id = ev.space_id AND member.enabled
                     AND space.archived_at IS NULL
                     AND delivery_thing_visible(ev.thing, member.actor_id)
                   UNION
                   SELECT member.actor_id
                   FROM organization_memberships member
                   WHERE ev.space_id IS NULL
                     AND member.organization_id = ev.workspace_id AND member.enabled
                     AND delivery_thing_visible(ev.thing, member.actor_id)
               )
        FROM unnest($1::uuid[], $2::uuid[], $3::uuid[], $4::uuid[])
             AS ev(id, workspace_id, space_id, thing)
        WHERE {RESTRICTED}
        "#
    ))
    .bind(ids)
    .bind(workspaces)
    .bind(spaces)
    .bind(things)
    .fetch_all(&mut *connection)
    .await?;
    Ok(rows
        .into_iter()
        .map(|(event, accounts)| (event, Arc::from(accounts)))
        .collect())
}

/// The events of `batch` whose thing is restricted and kept from
/// `account`: what a resume leaves out for it. Asked for this one account,
/// so it reads no one else's grants.
pub(crate) async fn hidden_from(
    connection: &mut PgConnection,
    batch: &[LoggedEvent],
    account: Uuid,
) -> Result<HashSet<Uuid>, AppError> {
    let named = named(batch);
    if named.is_empty() {
        return Ok(HashSet::new());
    }
    let ids = named.iter().map(|(event, _)| event.id).collect::<Vec<_>>();
    let things = named.iter().map(|(_, thing)| *thing).collect::<Vec<_>>();
    let hidden = sqlx::query_scalar::<_, Uuid>(&format!(
        "SELECT ev.id FROM unnest($1::uuid[], $2::uuid[]) AS ev(id, thing) \
         WHERE {RESTRICTED} AND NOT COALESCE(delivery_thing_visible(ev.thing, $3), false)"
    ))
    .bind(ids)
    .bind(things)
    .bind(account)
    .fetch_all(&mut *connection)
    .await?;
    Ok(hidden.into_iter().collect())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn logged(event_type: &str, audience: &str, payload: serde_json::Value) -> LoggedEvent {
        LoggedEvent {
            position: 7,
            id: Uuid::now_v7(),
            workspace_id: Uuid::now_v7(),
            space_id: Some(Uuid::now_v7()),
            thing_id: Some(Uuid::now_v7()),
            thing_kind: Some("sheet".to_owned()),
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

    #[test]
    fn only_a_frame_that_names_a_thing_to_its_space_is_asked_about() {
        let sheet = Uuid::now_v7();
        let named = logged(
            "sheet.ranges_changed",
            "space",
            serde_json::json!({ "sheetId": sheet }),
        );
        assert_eq!(named_thing(&named), named.thing_id);

        // The thing its access is decided by, when the event says one.
        let mut by_access = named.clone();
        by_access.access_thing_id = Some(Uuid::now_v7());
        assert_eq!(named_thing(&by_access), by_access.access_thing_id);

        // The tree's signal names nothing: everyone's tree reads again.
        let tree = logged("doc.tree_changed", "space", serde_json::json!({}));
        assert_eq!(named_thing(&tree), None);

        // No frame, no question; nor for an audience that is already kept.
        let silent = logged("whiteboard.purged", "space", serde_json::json!({}));
        assert_eq!(named_thing(&silent), None);
        let mut account = named.clone();
        account.audience = "account".to_owned();
        account.audience_account_id = Some(Uuid::now_v7());
        assert_eq!(named_thing(&account), None);
        let mut nothing = named.clone();
        nothing.thing_id = None;
        assert_eq!(named_thing(&nothing), None);
    }
}
