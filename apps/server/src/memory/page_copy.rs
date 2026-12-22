//! Copying a page (AWD-340, `doc_duplicate`): a new page with the
//! original's text and files as they are now, in the same space or another.
//! Comments, suggestions, history, attached links and the pages inside it
//! stay with the original; the copy is an ordinary page, never the guide, a
//! skill or a template.

use uuid::Uuid;

use super::{PageInput, Writer};
use crate::error::AppError;

/// What a copy takes from the original.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Take {
    /// The text and the files the page keeps: the copier can open the page.
    Whole,
    /// What a link opens: the text and the pictures the text shows
    /// ([`shown_pictures`]). The page's attachments, its cover and any
    /// picture the text no longer shows stay with it: a link serves none of
    /// them, so a copy made from one holds none.
    Shown,
}

/// The pictures a link shows of a page: the page's own pictures that its
/// text embeds on a line of their own (`[name](/files/<id> "embed")`).
/// This is the one reading of them: the shared view lists these, the link's
/// picture route serves these and a copy saved from a link takes these.
pub(crate) async fn shown_pictures(
    connection: &mut sqlx::PgConnection,
    page_id: Uuid,
    body: &str,
) -> Result<Vec<Uuid>, AppError> {
    let mut named: Vec<Uuid> = Vec::new();
    for line in body.lines() {
        let Some((href, _)) = crate::page_blocks::embed_of(line) else {
            continue;
        };
        let Some(id) = href
            .strip_prefix("/files/")
            .and_then(|id| Uuid::parse_str(id).ok())
        else {
            continue;
        };
        if !named.contains(&id) {
            named.push(id);
        }
        if named.len() == MOST_PICTURES {
            break;
        }
    }
    if named.is_empty() {
        return Ok(named);
    }
    let kept = sqlx::query_scalar::<_, Uuid>(
        "SELECT id FROM files \
         WHERE id = ANY($1) AND thing_kind = 'page' AND thing_id = $2 \
           AND purpose IN ('attachment', 'inline') AND image_width IS NOT NULL \
           AND removed_at IS NULL AND blob_deleted_at IS NULL",
    )
    .bind(&named)
    .bind(page_id)
    .fetch_all(&mut *connection)
    .await?;
    named.retain(|id| kept.contains(id));
    Ok(named)
}

/// The most pictures a link shows of one page.
const MOST_PICTURES: usize = 200;

/// Makes the copy in `to` and answers its id and title. The caller has
/// checked the reader may open `page_id` (`Take::Whole`) or holds a link
/// that opens it (`Take::Shown`), and may edit pages in `to`. `title` is the
/// copy's; where another page there has it, it is numbered.
pub(crate) async fn copy_page(
    tx: &mut sqlx::Transaction<'_, sqlx::Postgres>,
    writer: Writer,
    page_id: Uuid,
    to: Uuid,
    title: &str,
    take: Take,
) -> Result<(Uuid, String), AppError> {
    let body = body_of(tx, page_id).await?;
    place(tx, writer, page_id, to, title, take, body, false).await
}

/// What a template copy of a page left with the original.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(crate) struct LeftOut {
    /// Embeds of things that aren't in the space the copy went to.
    pub(crate) embeds: usize,
    /// Files of the page the text doesn't show as a picture.
    pub(crate) files: i64,
}

/// Copies a page as a template takes it (`crate::template_library`): to
/// save a page as a template (`as_template`), or to start a page from one.
/// The copy holds the text and the pictures the text shows. A line that
/// embeds something from outside the space the copy goes to is left out:
/// the copy's readers may not be the original's, and a template names
/// nothing private. The page's other files, comments, suggestions, history
/// and links stay with the original, as with any copy. The caller has
/// checked the reader may open `page_id` and may edit pages in `to`.
pub(crate) async fn copy_structure(
    tx: &mut sqlx::Transaction<'_, sqlx::Postgres>,
    writer: Writer,
    page_id: Uuid,
    to: Uuid,
    title: &str,
    as_template: bool,
) -> Result<(Uuid, String, LeftOut), AppError> {
    let body = body_of(tx, page_id).await?;
    let (body, embeds) = without_foreign_embeds(tx, &body, to).await?;
    // A page started from a template has the template's blanks filled in.
    let body = if as_template {
        body
    } else {
        super::templates::filled_in(tx, writer.actor_id, to, "", &body)
            .await?
            .body
    };
    let files = sqlx::query_scalar::<_, i64>(
        "SELECT count(*) FROM files \
         WHERE thing_kind = 'page' AND thing_id = $1 AND removed_at IS NULL \
           AND purpose IN ('attachment', 'inline', 'cover')",
    )
    .bind(page_id)
    .fetch_one(&mut **tx)
    .await?;
    let shown = i64::try_from(shown_pictures(tx, page_id, &body).await?.len()).unwrap_or(i64::MAX);
    let (copy, title) = place(
        tx,
        writer,
        page_id,
        to,
        title,
        Take::Shown,
        body,
        as_template,
    )
    .await?;
    let left = LeftOut {
        embeds,
        files: (files - shown).max(0),
    };
    Ok((copy, title, left))
}

async fn body_of(
    tx: &mut sqlx::Transaction<'_, sqlx::Postgres>,
    page_id: Uuid,
) -> Result<String, AppError> {
    sqlx::query_scalar::<_, String>(
        "SELECT body FROM project_pages WHERE id = $1 AND archived_at IS NULL FOR SHARE",
    )
    .bind(page_id)
    .fetch_optional(&mut **tx)
    .await?
    .ok_or(AppError::NotFound("page"))
}

/// `body` without the lines that embed a thing outside `space`, and how
/// many there were. An embed names its thing by id in its address; a file
/// of the page itself (`/files/…`) is no thing and stays.
async fn without_foreign_embeds(
    connection: &mut sqlx::PgConnection,
    body: &str,
    space: Uuid,
) -> Result<(String, usize), AppError> {
    let mut named: Vec<(usize, Vec<Uuid>)> = Vec::new();
    for (at, line) in body.lines().enumerate() {
        let Some((href, _)) = crate::page_blocks::embed_of(line) else {
            continue;
        };
        if href.starts_with("/files/") {
            continue;
        }
        let ids = ids_in(&href);
        if !ids.is_empty() {
            named.push((at, ids));
        }
    }
    if named.is_empty() {
        return Ok((body.to_owned(), 0));
    }
    let all = named
        .iter()
        .flat_map(|(_, ids)| ids.iter().copied())
        .collect::<Vec<_>>();
    // A space is a thing too, and an address names the space its thing is
    // in: only the things in a space count.
    let foreign = sqlx::query_scalar::<_, Uuid>(
        "SELECT id FROM things \
         WHERE id = ANY($1) AND kind::text <> 'project' AND space_id IS DISTINCT FROM $2",
    )
    .bind(&all)
    .bind(space)
    .fetch_all(&mut *connection)
    .await?;
    let dropped = named
        .iter()
        .filter(|(_, ids)| ids.iter().any(|id| foreign.contains(id)))
        .map(|(at, _)| *at)
        .collect::<Vec<_>>();
    if dropped.is_empty() {
        return Ok((body.to_owned(), 0));
    }
    let kept = body
        .lines()
        .enumerate()
        .filter(|(at, _)| !dropped.contains(at))
        .map(|(_, line)| line)
        .collect::<Vec<_>>()
        .join("\n");
    Ok((kept, dropped.len()))
}

/// Every id an address names.
fn ids_in(href: &str) -> Vec<Uuid> {
    href.split(|character: char| !(character.is_ascii_hexdigit() || character == '-'))
        .filter(|part| part.len() == 36)
        .filter_map(|part| Uuid::parse_str(part).ok())
        .collect()
}

#[allow(clippy::too_many_arguments)]
async fn place(
    tx: &mut sqlx::Transaction<'_, sqlx::Postgres>,
    writer: Writer,
    page_id: Uuid,
    to: Uuid,
    title: &str,
    take: Take,
    mut body: String,
    as_template: bool,
) -> Result<(Uuid, String), AppError> {
    // Each file the page keeps gets a row of its own on the copy, and the
    // text names the copy's: removing a picture from one page leaves the
    // other's, and the copy's files are read with the copy's access.
    let files = match take {
        Take::Whole => {
            sqlx::query_scalar::<_, Uuid>(
                "SELECT id FROM files \
                 WHERE thing_kind = 'page' AND thing_id = $1 AND removed_at IS NULL \
                   AND purpose IN ('attachment', 'inline', 'cover') \
                 ORDER BY created_at, id",
            )
            .bind(page_id)
            .fetch_all(&mut **tx)
            .await?
        }
        Take::Shown => shown_pictures(tx, page_id, &body).await?,
    }
    .into_iter()
    .map(|old| (old, Uuid::now_v7()))
    .collect::<Vec<_>>();
    for (old, new) in &files {
        body = body.replace(&old.to_string(), &new.to_string());
    }
    let title = super::free_page_title(tx, to, title).await?;
    let input = PageInput {
        title: Some(title.clone()),
        body: Some(body),
        is_template: as_template.then_some(true),
        ..PageInput::default()
    };
    let copy = super::create_page(tx, writer, to, &input).await?;
    crate::files::copy_to_thing(tx, "page", &files, copy, to, writer.actor_id).await?;
    Ok((copy, title))
}

#[cfg(test)]
mod tests {
    use super::ids_in;

    #[test]
    fn an_address_names_each_id_in_it() {
        let space = "018f3b1c-7a2e-7c11-9d55-2f7b6a1e0c01";
        let sheet = "018f3b1c-7a2e-7c11-9d55-2f7b6a1e0c02";
        let found = ids_in(&format!("/s/{space}/sheets/{sheet}?chart={sheet}"));
        assert_eq!(found.len(), 3);
        assert_eq!(found[0].to_string(), space);
        assert_eq!(found[1].to_string(), sheet);
        assert!(ids_in("/files/not-an-id").is_empty());
    }
}
