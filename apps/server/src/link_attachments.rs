//! Links as attachments (AWD-339): an external address kept on a message, a
//! task or a page, beside its files, with an optional title.
//!
//! A link attachment is not a link preview. Nothing here ever fetches the
//! address: a card shows the title someone gave and the host the address
//! names, so it works for a page behind a sign-in, an address on a private
//! network, or a workspace with previews off, and attaching a link changes
//! nothing at its destination. Only `http` and `https` addresses are kept,
//! with their query and fragment as given, and never with a user name or
//! password in them.
//!
//! Who reads a link is who reads what it is on: a message's links go with
//! the message (`conversation_visible_to`, and gone once it is removed), a
//! task's with seeing tasks in its space, a page's with `page_visible_to`.
//! The operations in [`ops`] check that before they read or write.

pub mod ops;

use std::collections::HashMap;

use rmcp::schemars::{self, JsonSchema};
use serde::{Deserialize, Serialize};
use sqlx::{FromRow, PgConnection};
use uuid::Uuid;

use crate::error::AppError;

/// The most links one message carries, as for files.
pub const MAX_MESSAGE_LINKS: usize = 10;
/// The most links a task or page keeps at once.
pub const MAX_THING_LINKS: i64 = 100;
/// The longest address kept, in bytes as it is written out.
pub const MAX_URL_LENGTH: usize = 2048;
/// The longest title, in characters.
pub const MAX_TITLE_CHARACTERS: usize = 300;

/// A link to attach, as a caller gives it.
#[derive(Clone, Debug, Deserialize, Serialize, JsonSchema, PartialEq, Eq)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct LinkAttachmentInput {
    /// The address: an http or https URL, kept with its query and fragment.
    /// Without a scheme, https is assumed. It is never opened or fetched.
    pub url: String,
    /// A title to show instead of the address (up to 300 characters). Left
    /// out, the card shows the address.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub title: Option<String>,
}

/// A link that passed [`clean`], ready to keep.
#[derive(Clone, Debug, Serialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub(crate) struct CleanLink {
    pub(crate) url: String,
    pub(crate) host: String,
    pub(crate) title: Option<String>,
}

/// A link on a message, task or page, as readers see it.
#[derive(Clone, Debug, Deserialize, Serialize, JsonSchema, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct LinkAttachment {
    #[schemars(with = "String")]
    pub id: Uuid,
    /// The address, as kept. Open it in a browser; the server never does.
    pub url: String,
    /// Where it really goes: the host the address names (and its port, if
    /// it names one), whatever the title says.
    pub host: String,
    /// The title it was given, if any.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub title: Option<String>,
    #[schemars(with = "String")]
    pub added_by: Uuid,
    pub created_at: String,
    /// The message it was sent with (a task comment's too).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[schemars(with = "Option<String>")]
    pub message_id: Option<Uuid>,
    /// The task it is on.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[schemars(with = "Option<String>")]
    pub task_id: Option<Uuid>,
    /// The page it is on.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[schemars(with = "Option<String>")]
    pub page_id: Option<Uuid>,
}

#[derive(Debug, FromRow)]
pub(crate) struct LinkRow {
    pub(crate) id: Uuid,
    pub(crate) url: String,
    pub(crate) host: String,
    pub(crate) title: Option<String>,
    pub(crate) added_by_actor_id: Uuid,
    pub(crate) created_at: String,
    pub(crate) message_id: Option<Uuid>,
    pub(crate) work_item_id: Option<Uuid>,
    pub(crate) page_id: Option<Uuid>,
}

impl LinkRow {
    pub(crate) fn view(self) -> LinkAttachment {
        LinkAttachment {
            id: self.id,
            url: self.url,
            host: self.host,
            title: self.title,
            added_by: self.added_by_actor_id,
            created_at: self.created_at,
            message_id: self.message_id,
            task_id: self.work_item_id,
            page_id: self.page_id,
        }
    }
}

/// The columns a [`LinkRow`] reads, from `link`.
pub(crate) const LINK_COLUMNS: &str = "link.id, link.url, link.host, link.title, \
    link.added_by_actor_id, link.created_at::text AS created_at, link.message_id, \
    link.work_item_id, link.page_id";

// ---------------------------------------------------------------------------
// Checking an address

/// Checks one link: an http or https address with a host and no user name
/// or password, kept as the parser writes it out (its query and fragment
/// included), and a one-line title. The error is a sentence for the caller.
pub(crate) fn clean(input: &LinkAttachmentInput) -> Result<CleanLink, &'static str> {
    let raw = input.url.trim();
    if raw.is_empty() {
        return Err("Pass the link's address, such as https://example.com/page.");
    }
    if raw.len() > MAX_URL_LENGTH {
        return Err("Use an address of up to 2,048 characters.");
    }
    if raw.chars().any(char::is_control) {
        return Err("The address has a line break or another control character in it.");
    }
    // An address typed without its scheme, such as example.com/page, is
    // taken as https; anything with another scheme is refused below.
    let written = if has_scheme(raw) {
        raw.to_owned()
    } else {
        format!("https://{raw}")
    };
    let url = url::Url::parse(&written)
        .map_err(|_| "That isn't a web address. Use one such as https://example.com/page.")?;
    if !matches!(url.scheme(), "http" | "https") {
        return Err("Only http and https links can be attached.");
    }
    let Some(host) = url.host_str().filter(|host| !host.is_empty()) else {
        return Err("The address needs a host, such as example.com.");
    };
    if !url.username().is_empty() || url.password().is_some() {
        return Err("Take the user name or password out of the address before attaching it.");
    }
    let host = match url.port() {
        Some(port) => format!("{host}:{port}"),
        None => host.to_owned(),
    };
    let url = String::from(url);
    if url.len() > MAX_URL_LENGTH {
        return Err("Use an address of up to 2,048 characters.");
    }
    Ok(CleanLink {
        url,
        host,
        title: clean_title(input.title.as_deref())?,
    })
}

/// Checks the links a message or comment is sent with: up to ten, none the
/// same address twice.
pub(crate) fn clean_all(inputs: &[LinkAttachmentInput]) -> Result<Vec<CleanLink>, &'static str> {
    if inputs.len() > MAX_MESSAGE_LINKS {
        return Err("Attach up to 10 links to one message.");
    }
    let mut links: Vec<CleanLink> = Vec::with_capacity(inputs.len());
    for input in inputs {
        let link = clean(input)?;
        if links.iter().any(|kept| kept.url == link.url) {
            return Err("The same link is in the list twice.");
        }
        links.push(link);
    }
    Ok(links)
}

fn has_scheme(raw: &str) -> bool {
    let Some((scheme, rest)) = raw.split_once(':') else {
        return false;
    };
    // `example.com:8080/path` has a port, not a scheme.
    let mut chars = scheme.chars();
    chars
        .next()
        .is_some_and(|first| first.is_ascii_alphabetic())
        && chars.all(|c| c.is_ascii_alphanumeric() || matches!(c, '+' | '-' | '.'))
        && !rest.starts_with(|c: char| c.is_ascii_digit())
}

fn clean_title(title: Option<&str>) -> Result<Option<String>, &'static str> {
    let Some(title) = title else {
        return Ok(None);
    };
    // One line: breaks and other control characters become spaces.
    let title = title
        .chars()
        .map(|c| if c.is_control() { ' ' } else { c })
        .collect::<String>()
        .split_whitespace()
        .collect::<Vec<_>>()
        .join(" ");
    if title.is_empty() {
        return Ok(None);
    }
    if title.chars().count() > MAX_TITLE_CHARACTERS {
        return Err("Keep the link's title to 300 characters.");
    }
    Ok(Some(title))
}

// ---------------------------------------------------------------------------
// Keeping links

/// Keeps a new message's links, in the order given. The send pipeline calls
/// it in the message's own transaction, after checking the sender may post.
pub(crate) async fn attach_to_message(
    connection: &mut PgConnection,
    message_id: Uuid,
    sender: Uuid,
    links: &[CleanLink],
) -> Result<Vec<LinkAttachment>, AppError> {
    let mut views = Vec::with_capacity(links.len());
    for (position, link) in links.iter().enumerate() {
        let row = sqlx::query_as::<_, LinkRow>(&format!(
            r#"
            INSERT INTO link_attachments AS link (
                id, workspace_id, space_id, conversation_id, message_id,
                url, host, title, position, added_by_actor_id
            )
            -- visibility: the message the sender has just written
            SELECT $1, message.workspace_id, message.project_id, message.conversation_id,
                   message.id, $3, $4, $5, $6, $7
            FROM messages message WHERE message.id = $2
            RETURNING {LINK_COLUMNS}
            "#
        ))
        .bind(Uuid::now_v7())
        .bind(message_id)
        .bind(&link.url)
        .bind(&link.host)
        .bind(&link.title)
        .bind(i16::try_from(position).unwrap_or(99))
        .bind(sender)
        .fetch_one(&mut *connection)
        .await?;
        views.push(row.view());
    }
    Ok(views)
}

/// What a link is kept on, besides a message.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Holder {
    Task(Uuid),
    Page(Uuid),
}

impl Holder {
    pub(crate) fn thing_kind(self) -> &'static str {
        match self {
            Self::Task(_) => "task",
            Self::Page(_) => "page",
        }
    }

    pub(crate) fn id(self) -> Uuid {
        match self {
            Self::Task(id) | Self::Page(id) => id,
        }
    }
}

/// What [`add`] did: the link kept, and whether it was there already.
pub(crate) struct Added {
    pub(crate) link: LinkAttachment,
    pub(crate) existed: bool,
}

/// Keeps a link on a task or page, which the caller checked they may edit.
/// The same address already there answers with the link that has it.
pub(crate) async fn add(
    connection: &mut PgConnection,
    holder: Holder,
    actor: Uuid,
    link: &CleanLink,
) -> Result<Added, AppError> {
    let column = holder_column(holder);
    let place = match holder {
        Holder::Task(id) => sqlx::query_as::<_, (Uuid, Uuid)>(
            "SELECT project.organization_id, item.project_id FROM task_rows item \
             JOIN projects project ON project.id = item.project_id WHERE item.id = $1",
        )
        .bind(id)
        .fetch_optional(&mut *connection)
        .await?
        .ok_or(AppError::NotFound("task"))?,
        Holder::Page(id) => sqlx::query_as::<_, (Uuid, Uuid)>(
            "SELECT workspace_id, project_id FROM project_pages WHERE id = $1",
        )
        .bind(id)
        .fetch_optional(&mut *connection)
        .await?
        .ok_or(AppError::NotFound("page"))?,
    };
    if let Some(link) = existing(connection, holder, &link.url).await? {
        return Ok(Added {
            link,
            existed: true,
        });
    }
    let kept = sqlx::query_scalar::<_, i64>(&format!(
        "SELECT count(*) FROM link_attachments WHERE {column} = $1 AND removed_at IS NULL"
    ))
    .bind(holder.id())
    .fetch_one(&mut *connection)
    .await?;
    if kept >= MAX_THING_LINKS {
        return Err(AppError::Refused {
            field: "url",
            message: "This already has 100 links. Remove one before adding another.",
        });
    }
    // The same address added twice at once is kept once: the second finds
    // the first (a unique index per thing).
    let inserted = sqlx::query_as::<_, LinkRow>(&format!(
        r#"
        INSERT INTO link_attachments AS link (
            id, workspace_id, space_id, {column}, url, host, title, added_by_actor_id
        )
        VALUES ($1, $2, $3, $4, $5, $6, $7, $8)
        ON CONFLICT ({column}, md5(url)) WHERE {column} IS NOT NULL AND removed_at IS NULL
        DO NOTHING
        RETURNING {LINK_COLUMNS}
        "#
    ))
    .bind(Uuid::now_v7())
    .bind(place.0)
    .bind(place.1)
    .bind(holder.id())
    .bind(&link.url)
    .bind(&link.host)
    .bind(&link.title)
    .bind(actor)
    .fetch_optional(&mut *connection)
    .await?;
    match inserted {
        Some(row) => Ok(Added {
            link: row.view(),
            existed: false,
        }),
        None => existing(connection, holder, &link.url)
            .await?
            .map(|link| Added {
                link,
                existed: true,
            })
            .ok_or(AppError::Conflict("link", "removed")),
    }
}

async fn existing(
    connection: &mut PgConnection,
    holder: Holder,
    url: &str,
) -> Result<Option<LinkAttachment>, AppError> {
    let column = holder_column(holder);
    Ok(sqlx::query_as::<_, LinkRow>(&format!(
        "SELECT {LINK_COLUMNS} FROM link_attachments link \
         WHERE link.{column} = $1 AND md5(link.url) = md5($2) AND link.url = $2 \
           AND link.removed_at IS NULL"
    ))
    .bind(holder.id())
    .bind(url)
    .fetch_optional(&mut *connection)
    .await?
    .map(LinkRow::view))
}

fn holder_column(holder: Holder) -> &'static str {
    match holder {
        Holder::Task(_) => "work_item_id",
        Holder::Page(_) => "page_id",
    }
}

/// Where a kept link is, read for removing it or reading it by id.
#[derive(Clone, Copy, Debug)]
pub(crate) struct Placed {
    pub(crate) id: Uuid,
    pub(crate) space_id: Option<Uuid>,
    pub(crate) conversation_id: Option<Uuid>,
    pub(crate) message_id: Option<Uuid>,
    pub(crate) work_item_id: Option<Uuid>,
    pub(crate) page_id: Option<Uuid>,
    pub(crate) added_by: Uuid,
}

/// A link that hasn't been removed, by id. The caller found it through the
/// operation target, which checked the reader may see what it is on.
pub(crate) async fn placed(
    connection: &mut PgConnection,
    id: Uuid,
) -> Result<Option<(Placed, LinkAttachment)>, AppError> {
    #[derive(FromRow)]
    struct Found {
        space_id: Option<Uuid>,
        conversation_id: Option<Uuid>,
        #[sqlx(flatten)]
        row: LinkRow,
    }
    let found = sqlx::query_as::<_, Found>(&format!(
        "-- visibility: the operation's target checked what the link is on\n\
         SELECT link.space_id, link.conversation_id, {LINK_COLUMNS} FROM link_attachments link \
         WHERE link.id = $1 AND link.removed_at IS NULL"
    ))
    .bind(id)
    .fetch_optional(&mut *connection)
    .await?;
    Ok(found.map(|found| {
        let placed = Placed {
            id: found.row.id,
            space_id: found.space_id,
            conversation_id: found.conversation_id,
            message_id: found.row.message_id,
            work_item_id: found.row.work_item_id,
            page_id: found.row.page_id,
            added_by: found.row.added_by_actor_id,
        };
        (placed, found.row.view())
    }))
}

/// Removes one link for everyone. The caller decided the actor may.
pub(crate) async fn remove(
    connection: &mut PgConnection,
    id: Uuid,
    actor: Uuid,
) -> Result<bool, AppError> {
    let removed = sqlx::query(
        "UPDATE link_attachments SET removed_at = now(), removed_by_actor_id = $2 \
         WHERE id = $1 AND removed_at IS NULL",
    )
    .bind(id)
    .bind(actor)
    .execute(&mut *connection)
    .await?;
    Ok(removed.rows_affected() > 0)
}

/// A removed message's links stop showing at once, with its files.
pub(crate) async fn forget_message_links(
    connection: &mut PgConnection,
    message_id: Uuid,
    removed_by: Uuid,
) -> Result<(), AppError> {
    sqlx::query(
        "UPDATE link_attachments SET removed_at = now(), removed_by_actor_id = $2 \
         WHERE message_id = $1 AND removed_at IS NULL",
    )
    .bind(message_id)
    .bind(removed_by)
    .execute(&mut *connection)
    .await?;
    Ok(())
}

// ---------------------------------------------------------------------------
// Reading links

/// The links on these messages, in their order, for a reader who can see
/// the messages already. A removed message has none.
pub(crate) async fn for_messages(
    connection: &mut PgConnection,
    message_ids: &[Uuid],
) -> Result<HashMap<Uuid, Vec<LinkAttachment>>, AppError> {
    let mut found: HashMap<Uuid, Vec<LinkAttachment>> = HashMap::new();
    if message_ids.is_empty() {
        return Ok(found);
    }
    let rows = sqlx::query_as::<_, LinkRow>(&format!(
        "-- visibility: the caller read these messages through conversation_visible_to\n\
         SELECT {LINK_COLUMNS} FROM link_attachments link \
         JOIN messages message ON message.id = link.message_id \
         WHERE link.message_id = ANY($1) AND link.removed_at IS NULL \
           AND message.removed_at IS NULL \
         ORDER BY link.message_id, link.position, link.id"
    ))
    .bind(message_ids)
    .fetch_all(&mut *connection)
    .await?;
    for row in rows {
        if let Some(message) = row.message_id {
            found.entry(message).or_default().push(row.view());
        }
    }
    Ok(found)
}

/// A moved task's links go to the task made in its new space, as its
/// discussion does. Removed ones stay on the original.
pub(crate) async fn hand_over_task(
    connection: &mut PgConnection,
    from: Uuid,
    to: Uuid,
    space_id: Uuid,
) -> Result<(), AppError> {
    sqlx::query(
        "-- visibility: the moved task's own links, moved by its mover\n\
         UPDATE link_attachments SET work_item_id = $2, space_id = $3 \
         WHERE work_item_id = $1 AND removed_at IS NULL",
    )
    .bind(from)
    .bind(to)
    .bind(space_id)
    .execute(&mut *connection)
    .await?;
    Ok(())
}

/// [`for_messages`] in a read of its own.
pub(crate) async fn for_messages_in(
    pool: &sqlx::PgPool,
    message_ids: &[Uuid],
) -> Result<HashMap<Uuid, Vec<LinkAttachment>>, AppError> {
    if message_ids.is_empty() {
        return Ok(HashMap::new());
    }
    let mut transaction = crate::db::scoped_tx(pool).await?;
    let found = for_messages(&mut transaction, message_ids).await?;
    transaction.commit().await?;
    Ok(found)
}

/// A task's links, its own and its comments', oldest first. The caller
/// checked the reader sees tasks there; a comment's links follow its
/// message (not removed) and conversation.
pub(crate) async fn for_task(
    connection: &mut PgConnection,
    task_id: Uuid,
    reader: Uuid,
) -> Result<Vec<LinkAttachment>, AppError> {
    let rows = sqlx::query_as::<_, LinkRow>(&format!(
        r#"
        SELECT {LINK_COLUMNS} FROM link_attachments link
        LEFT JOIN messages message ON message.id = link.message_id
        WHERE link.removed_at IS NULL
          AND (link.work_item_id = $1 OR (
              link.conversation_id = (
                  -- visibility: each comment link's conversation is checked below
                  SELECT place.id FROM conversations place
                  WHERE place.kind = 'comments' AND place.subject_kind = 'task'
                    AND place.subject_id = $1)
              AND message.removed_at IS NULL
              AND conversation_visible_to(link.conversation_id, $2)))
        ORDER BY link.created_at, link.position, link.id
        "#
    ))
    .bind(task_id)
    .bind(reader)
    .fetch_all(&mut *connection)
    .await?;
    Ok(rows.into_iter().map(LinkRow::view).collect())
}

/// A page's links, oldest first. The caller checked the reader sees it.
pub(crate) async fn for_page(
    connection: &mut PgConnection,
    page_id: Uuid,
) -> Result<Vec<LinkAttachment>, AppError> {
    let rows = sqlx::query_as::<_, LinkRow>(&format!(
        "SELECT {LINK_COLUMNS} FROM link_attachments link \
         WHERE link.page_id = $1 AND link.removed_at IS NULL \
         ORDER BY link.created_at, link.id"
    ))
    .bind(page_id)
    .fetch_all(&mut *connection)
    .await?;
    Ok(rows.into_iter().map(LinkRow::view).collect())
}

/// The links sent in a conversation, newest first, as its Files tab lists
/// them beside its files.
pub(crate) async fn for_conversation(
    connection: &mut PgConnection,
    conversation_id: Uuid,
    reader: Uuid,
    limit: i64,
) -> Result<Vec<LinkAttachment>, AppError> {
    let rows = sqlx::query_as::<_, LinkRow>(&format!(
        r#"
        SELECT {LINK_COLUMNS} FROM link_attachments link
        JOIN messages message ON message.id = link.message_id
        WHERE link.conversation_id = $1
          AND link.removed_at IS NULL AND message.removed_at IS NULL
          AND conversation_visible_to($1, $2)
        ORDER BY link.created_at DESC, link.id DESC
        LIMIT $3
        "#
    ))
    .bind(conversation_id)
    .bind(reader)
    .bind(limit)
    .fetch_all(&mut *connection)
    .await?;
    Ok(rows.into_iter().map(LinkRow::view).collect())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn link(url: &str) -> LinkAttachmentInput {
        LinkAttachmentInput {
            url: url.to_owned(),
            title: None,
        }
    }

    #[test]
    fn keeps_query_and_fragment() {
        let kept = clean(&link("https://example.com/a/b?x=1&y=two#part-3")).expect("kept");
        assert_eq!(kept.url, "https://example.com/a/b?x=1&y=two#part-3");
        assert_eq!(kept.host, "example.com");
        assert_eq!(kept.title, None);
    }

    #[test]
    fn takes_http_and_https_only() {
        assert!(clean(&link("http://intranet.local/wiki")).is_ok());
        for refused in [
            "javascript:alert(1)",
            "data:text/html,hi",
            "ftp://example.com/file",
            "file:///etc/passwd",
            "mailto:someone@example.com",
            "vbscript:msgbox",
        ] {
            assert!(clean(&link(refused)).is_err(), "{refused} was kept");
        }
    }

    #[test]
    fn adds_https_to_a_bare_address() {
        let kept = clean(&link("example.com/docs?page=2")).expect("kept");
        assert_eq!(kept.url, "https://example.com/docs?page=2");
        let kept = clean(&link("example.com:8443/x")).expect("kept");
        assert_eq!(kept.url, "https://example.com:8443/x");
        assert_eq!(kept.host, "example.com:8443");
    }

    #[test]
    fn refuses_credentials_and_odd_addresses() {
        assert!(clean(&link("https://user:secret@example.com/")).is_err());
        assert!(clean(&link("https://user@example.com/")).is_err());
        assert!(clean(&link("   ")).is_err());
        assert!(clean(&link("https://exa\nmple.com/")).is_err());
        assert!(clean(&link("https://")).is_err());
        let long = format!("https://example.com/{}", "a".repeat(2100));
        assert!(clean(&link(&long)).is_err());
    }

    #[test]
    fn shows_the_real_host() {
        // An internationalized name shows as the address really says it, so
        // a look-alike can't pass for another site.
        let kept = clean(&link("https://exämple.com/")).expect("kept");
        assert_eq!(kept.host, "xn--exmple-cua.com");
        let kept = clean(&LinkAttachmentInput {
            url: "https://evil.example/login".to_owned(),
            title: Some("Your bank".to_owned()),
        })
        .expect("kept");
        assert_eq!(kept.host, "evil.example");
        assert_eq!(
            clean(&link("http://[::1]:3000/")).expect("kept").host,
            "[::1]:3000"
        );
    }

    #[test]
    fn titles_are_one_trimmed_line() {
        let kept = clean(&LinkAttachmentInput {
            url: "https://example.com".to_owned(),
            title: Some("  Design\n review \t notes ".to_owned()),
        })
        .expect("kept");
        assert_eq!(kept.title.as_deref(), Some("Design review notes"));
        let blank = clean(&LinkAttachmentInput {
            url: "https://example.com".to_owned(),
            title: Some("   ".to_owned()),
        })
        .expect("kept");
        assert_eq!(blank.title, None);
        assert!(
            clean(&LinkAttachmentInput {
                url: "https://example.com".to_owned(),
                title: Some("x".repeat(301)),
            })
            .is_err()
        );
    }

    #[test]
    fn a_message_takes_ten_different_links() {
        let ten = (0..10)
            .map(|n| link(&format!("https://example.com/{n}")))
            .collect::<Vec<_>>();
        assert_eq!(clean_all(&ten).expect("kept").len(), 10);
        let eleven = (0..11)
            .map(|n| link(&format!("https://example.com/{n}")))
            .collect::<Vec<_>>();
        assert!(clean_all(&eleven).is_err());
        assert!(clean_all(&[link("https://example.com/"), link("example.com")]).is_err());
    }
}
