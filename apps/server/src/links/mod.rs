//! The link store's reader (K3.14): one query over `links` and the thing
//! registry gives every link of a thing, both ways, whatever made it.
//!
//! What the reader says, by what is stored:
//! - containment (`things.parent_id`): a subtask is part of its task;
//! - `blocks`, `relates_to`, `duplicates` and `made_from` as stored;
//! - an explicit or derived `about` as stored;
//! - a link found in text (`mentions`) or held in a link field reads as
//!   `about`, the words "Referenced in" use; an `embeds` stays an embed;
//! - a link from a message reads as one from its conversation, which is
//!   what a reader can open.
//!
//! Explicit links (someone linked two things: a dependency, a relation, a
//! task's page or thread, a board's task) are written here too, with
//! `put_explicit` and `drop_explicit`, which emit `link.created` and
//! `link.deleted` on the `from` thing (K3.15). Since K3.23 there is no
//! other store for them; `task_links` and `board_links` are views over
//! this one in the shape their readers had.
//!
//! Ends that are deleted (a removed message, a deleted task) don't count,
//! nor do archived subtasks or archived records' field values. Nothing
//! here checks the reader's access: the caller resolves each other end
//! with the reader's access and drops what they can't see.

pub mod ops;
pub mod parts;

use sqlx::{FromRow, PgConnection};
use uuid::Uuid;

use crate::error::AppError;

/// SQL: whether the page `page` (an alias in the query around it) links to
/// a task that is still open.
pub const PAGE_ABOUT_OPEN_WORK: &str = "EXISTS ( \
    SELECT 1 FROM links link \
    JOIN task_rows task ON task.id = link.to_thing_id \
    JOIN work_item_statuses status \
      ON status.project_id = task.project_id AND status.id = task.status_id \
    WHERE link.from_thing_id = page.id AND task.archived_at IS NULL \
      AND status.semantic_category NOT IN ('completed', 'canceled'))";

/// One link of a thing, before the other end is checked for the reader.
#[derive(Clone, Debug, FromRow, PartialEq, Eq)]
pub struct StoredLink {
    /// `part_of`, `blocks`, `about`, `made_from`, `relates_to`,
    /// `duplicates` or `embeds`.
    pub link: String,
    /// `outgoing` (this thing links to the other) or `incoming`.
    pub direction: String,
    /// The other end's kind in the registry.
    pub other_kind: String,
    pub other_id: Uuid,
    /// The parts of the link's target the source names, as stored
    /// (`chart:<id>`, `name:<range>`, …); see [`parts`]. The target is the
    /// other end of an outgoing link and this thing of an incoming one.
    pub parts: Vec<String>,
}

const FOR_THING: &str = r#"
    WITH me AS (SELECT id, kind::text AS kind, parent_id FROM things WHERE id = $1)
    SELECT 'part_of' AS link, 'outgoing' AS direction, parent.kind::text AS other_kind,
           parent.id AS other_id, '{}'::text[] AS parts
    FROM me JOIN things parent ON parent.id = me.parent_id
    WHERE me.kind = 'task' AND parent.kind = 'task' AND parent.deleted_at IS NULL
    UNION ALL
    SELECT 'part_of', 'incoming', child.kind::text, child.id, '{}'::text[]
    FROM me JOIN things child ON child.parent_id = me.id
    WHERE me.kind = 'task' AND child.kind = 'task'
      AND child.archived_at IS NULL AND child.deleted_at IS NULL
    UNION ALL
    SELECT CASE WHEN link.kind = 'mentions' OR link.origin = 'field' THEN 'about'
                ELSE link.kind END,
           'outgoing', other.kind::text, other.id, link.parts
    FROM links link
    JOIN things other ON other.id = link.to_thing_id
    WHERE link.from_thing_id = $1 AND other.deleted_at IS NULL
    UNION ALL
    SELECT CASE WHEN link.kind = 'mentions' OR link.origin = 'field' THEN 'about'
                ELSE link.kind END,
           'incoming', holder.kind::text, holder.id, link.parts
    FROM links link
    JOIN things source ON source.id = link.from_thing_id
    JOIN things holder
      ON holder.id = CASE WHEN source.kind = 'message' THEN source.parent_id ELSE source.id END
    WHERE link.to_thing_id = $1
      AND source.deleted_at IS NULL AND holder.deleted_at IS NULL
      AND NOT (link.origin = 'field' AND source.archived_at IS NOT NULL)
      AND holder.id <> $1
"#;

/// Every link of one thing, both ways, deduplicated (the same kind,
/// direction and other end once), at most `limit`.
pub async fn for_thing(
    connection: &mut PgConnection,
    thing: Uuid,
    limit: usize,
) -> Result<Vec<StoredLink>, AppError> {
    let rows = sqlx::query_as::<_, StoredLink>(FOR_THING)
        .bind(thing)
        .fetch_all(&mut *connection)
        .await?;
    // The same kind, direction and other end is one link, whatever made it
    // (a mention and a link field, two messages of one conversation); it
    // names every part any of them names.
    let mut merged: Vec<StoredLink> = Vec::new();
    for row in rows {
        let same = merged.iter().position(|kept| {
            kept.link == row.link
                && kept.direction == row.direction
                && kept.other_id == row.other_id
        });
        match same {
            Some(at) => {
                for part in row.parts {
                    if !merged[at].parts.contains(&part) {
                        merged[at].parts.push(part);
                    }
                }
            }
            None if merged.len() < limit => merged.push(row),
            None => {}
        }
    }
    Ok(merged)
}

/// Why an explicit link can't be made.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Refused {
    /// One end isn't a thing (yet, or any more).
    NotThings,
    /// The ends are in different workspaces.
    OtherWorkspace,
}

#[derive(FromRow)]
struct Ends {
    workspace_id: Uuid,
    other_workspace_id: Uuid,
    space_id: Option<Uuid>,
    kind: String,
}

async fn ends(
    connection: &mut PgConnection,
    from: Uuid,
    to: Uuid,
) -> Result<Option<Ends>, AppError> {
    Ok(sqlx::query_as::<_, Ends>(
        "SELECT source.workspace_id, target.workspace_id AS other_workspace_id, \
                source.space_id, source.kind::text AS kind \
         FROM things source, things target WHERE source.id = $1 AND target.id = $2",
    )
    .bind(from)
    .bind(to)
    .fetch_optional(&mut *connection)
    .await?)
}

async fn emit(
    connection: &mut PgConnection,
    ty: &'static crate::events::EventType,
    ends: &Ends,
    from: Uuid,
    payload: serde_json::Value,
) -> Result<(), AppError> {
    use crate::events::NewEvent;
    let event = match ends.space_id {
        Some(space) => NewEvent::thing(ty, space, &ends.kind, from),
        None => NewEvent {
            space_id: None,
            ..NewEvent::thing(ty, Uuid::nil(), &ends.kind, from)
        },
    }
    .workspace(ends.workspace_id)
    .payload(payload);
    crate::events::emit(connection, event).await?;
    Ok(())
}

/// Link `from` to `to` with `kind`, as someone's own act. `Ok(Ok(true))`
/// when the link is new, `Ok(Ok(false))` when it was there already.
pub async fn put_explicit(
    connection: &mut PgConnection,
    from: Uuid,
    to: Uuid,
    kind: &str,
    by: Option<Uuid>,
) -> Result<Result<bool, Refused>, AppError> {
    let Some(ends) = ends(connection, from, to).await? else {
        return Ok(Err(Refused::NotThings));
    };
    // A DM or group lives in the direct scope: a link between it and a
    // workspace's thing belongs to that workspace.
    let direct = crate::spaces::DIRECT;
    if ends.workspace_id != ends.other_workspace_id
        && ends.workspace_id != direct
        && ends.other_workspace_id != direct
    {
        return Ok(Err(Refused::OtherWorkspace));
    }
    let ends = if ends.workspace_id == direct {
        Ends {
            workspace_id: ends.other_workspace_id,
            ..ends
        }
    } else {
        ends
    };
    let made = sqlx::query_scalar::<_, Uuid>(
        "INSERT INTO links (workspace_id, from_thing_id, to_thing_id, kind, origin, \
                            created_by_account_id) \
         VALUES ($1, $2, $3, $4, 'explicit', (SELECT id FROM actors WHERE id = $5)) \
         ON CONFLICT DO NOTHING RETURNING id",
    )
    .bind(ends.workspace_id)
    .bind(from)
    .bind(to)
    .bind(kind)
    .bind(by)
    .fetch_optional(&mut *connection)
    .await?;
    let Some(link) = made else {
        return Ok(Ok(false));
    };
    emit(
        connection,
        &crate::events::catalog::LINK_CREATED,
        &ends,
        from,
        serde_json::json!({ "linkId": link, "kind": kind, "toThingId": to }),
    )
    .await?;
    Ok(Ok(true))
}

/// [`put_explicit`] for a caller that has already found both ends with
/// the actor's access: a refusal means an end went (or was never in the
/// registry) meanwhile, which reads as not found.
pub async fn put_checked(
    connection: &mut PgConnection,
    from: Uuid,
    to: Uuid,
    kind: &str,
    by: Option<Uuid>,
) -> Result<bool, AppError> {
    match put_explicit(connection, from, to, kind, by).await? {
        Ok(made) => Ok(made),
        Err(Refused::NotThings | Refused::OtherWorkspace) => Err(AppError::NotFound("link")),
    }
}

/// Makes `from`'s derived links of `kind` exactly `to`: the things its own
/// content says it draws on (an artifact's bound sheets), each with the
/// parts of it that are read (see [`parts`]). Ends that aren't things in
/// `from`'s workspace are left out.
pub async fn set_derived(
    connection: &mut PgConnection,
    from: Uuid,
    kind: &str,
    to: &[(Uuid, Vec<String>)],
    by: Option<Uuid>,
) -> Result<(), AppError> {
    let ids = to.iter().map(|(id, _)| *id).collect::<Vec<_>>();
    sqlx::query(
        "DELETE FROM links WHERE from_thing_id = $1 AND kind = $2 AND origin = 'derived' \
           AND NOT (to_thing_id = ANY($3))",
    )
    .bind(from)
    .bind(kind)
    .bind(&ids)
    .execute(&mut *connection)
    .await?;
    for (target, parts) in to {
        sqlx::query("SELECT links_put($1, $2, $3, 'derived', NULL, NULL, NULL, $4)")
            .bind(from)
            .bind(target)
            .bind(kind)
            .bind(by)
            .execute(&mut *connection)
            .await?;
        let parts = parts.iter().take(parts::MAX_PARTS).collect::<Vec<_>>();
        sqlx::query(
            "UPDATE links SET parts = $4 \
             WHERE from_thing_id = $1 AND kind = $2 AND to_thing_id = $3 \
               AND origin = 'derived' AND parts IS DISTINCT FROM $4",
        )
        .bind(from)
        .bind(kind)
        .bind(target)
        .bind(&parts)
        .execute(&mut *connection)
        .await?;
    }
    Ok(())
}

/// Whether anything that still exists (not deleted, not archived) links
/// to `to`, whatever the kind: what a cleanup asks before it removes `to`
/// for good. No viewer is asked about, so only a system job reads this.
pub async fn held_by_something(connection: &mut PgConnection, to: Uuid) -> Result<bool, AppError> {
    Ok(sqlx::query_scalar::<_, bool>(
        "SELECT EXISTS ( \
             SELECT 1 FROM links link \
             JOIN things holder ON holder.id = link.from_thing_id \
             WHERE link.to_thing_id = $1 AND holder.deleted_at IS NULL \
               AND holder.archived_at IS NULL)",
    )
    .bind(to)
    .fetch_one(&mut *connection)
    .await?)
}

/// Whether `from` links to `to` with an explicit link of `kind`.
pub async fn has_explicit(
    connection: &mut PgConnection,
    from: Uuid,
    to: Uuid,
    kind: &str,
) -> Result<bool, AppError> {
    Ok(sqlx::query_scalar::<_, bool>(
        "SELECT EXISTS (SELECT 1 FROM links WHERE from_thing_id = $1 AND to_thing_id = $2                         AND kind = $3 AND origin = 'explicit')",
    )
    .bind(from)
    .bind(to)
    .bind(kind)
    .fetch_one(&mut *connection)
    .await?)
}

/// Take away an explicit link of `kind` from `from` to `to` (either way
/// when `either_way`, for symmetric kinds). Whether one went.
pub async fn drop_explicit(
    connection: &mut PgConnection,
    from: Uuid,
    to: Uuid,
    kind: &str,
    either_way: bool,
) -> Result<bool, AppError> {
    let gone = sqlx::query_as::<_, (Uuid, Uuid, Uuid)>(
        "DELETE FROM links \
         WHERE origin = 'explicit' AND kind = $3 \
           AND ((from_thing_id = $1 AND to_thing_id = $2) \
                OR ($4 AND from_thing_id = $2 AND to_thing_id = $1)) \
         RETURNING id, from_thing_id, to_thing_id",
    )
    .bind(from)
    .bind(to)
    .bind(kind)
    .bind(either_way)
    .fetch_all(&mut *connection)
    .await?;
    for (link, source, target) in &gone {
        if let Some(ends) = ends(connection, *source, *target).await? {
            emit(
                connection,
                &crate::events::catalog::LINK_DELETED,
                &ends,
                *source,
                serde_json::json!({ "linkId": link, "kind": kind, "toThingId": target }),
            )
            .await?;
        }
    }
    Ok(!gone.is_empty())
}

#[cfg(test)]
mod tests {
    use crate::test_support::source::{rust_files, server_src};

    /// The link stores K3.15 and K3.23 dropped (K3.23's acceptance).
    const DROPPED: &[&str] = &[
        "work_item_dependencies",
        "work_item_relations",
        "thing_references",
        "work_item_comment_references",
        "work_item_links",
        "work_item_conversation_links",
        "whiteboard_links",
    ];

    /// `word` on its own, not inside a longer name
    /// (`github_pull_request_work_item_links` keeps its table).
    fn names(source: &str, word: &str) -> bool {
        let ident = |byte: u8| byte.is_ascii_alphanumeric() || byte == b'_';
        source.match_indices(word).any(|(index, _)| {
            !source[..index].bytes().next_back().is_some_and(ident)
                && !source[index + word.len()..]
                    .bytes()
                    .next()
                    .is_some_and(ident)
        })
    }

    #[test]
    fn no_rust_file_names_a_dropped_link_store() {
        let named = rust_files(&server_src())
            .into_iter()
            .filter(|(path, _)| path != "links/mod.rs")
            .flat_map(|(path, source)| {
                DROPPED
                    .iter()
                    .filter(move |table| names(&source, table))
                    .map(move |table| format!("{path} names {table}"))
            })
            .collect::<Vec<_>>();
        assert!(named.is_empty(), "{named:#?}");
        assert!(names("FROM work_item_links link", "work_item_links"));
        assert!(!names(
            "FROM github_pull_request_work_item_links",
            "work_item_links"
        ));
    }
}
