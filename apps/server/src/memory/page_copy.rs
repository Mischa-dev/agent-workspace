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
    /// The text alone, which is all a link opens. The page's pictures and
    /// attachments stay with it: a link serves none of them, so a copy made
    /// from one holds none, whether or not the text shows them.
    Text,
}

/// Makes the copy in `to` and answers its id and title. The caller has
/// checked the reader may open `page_id` (`Take::Whole`) or holds a link
/// that opens it (`Take::Text`), and may edit pages in `to`. `title` is the
/// copy's; where another page there has it, it is numbered.
pub(crate) async fn copy_page(
    tx: &mut sqlx::Transaction<'_, sqlx::Postgres>,
    writer: Writer,
    page_id: Uuid,
    to: Uuid,
    title: &str,
    take: Take,
) -> Result<(Uuid, String), AppError> {
    let mut body = sqlx::query_scalar::<_, String>(
        "SELECT body FROM project_pages WHERE id = $1 AND archived_at IS NULL FOR SHARE",
    )
    .bind(page_id)
    .fetch_optional(&mut **tx)
    .await?
    .ok_or(AppError::NotFound("page"))?;
    // Each file the page keeps gets a row of its own on the copy, and the
    // text names the copy's: removing a picture from one page leaves the
    // other's, and the copy's files are read with the copy's access.
    let files = sqlx::query_scalar::<_, Uuid>(
        "SELECT id FROM files \
         WHERE thing_kind = 'page' AND thing_id = $1 AND removed_at IS NULL \
           AND purpose IN ('attachment', 'inline', 'cover') AND $2 \
         ORDER BY created_at, id",
    )
    .bind(page_id)
    .bind(take == Take::Whole)
    .fetch_all(&mut **tx)
    .await?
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
        ..PageInput::default()
    };
    let copy = super::create_page(tx, writer, to, &input).await?;
    crate::files::copy_to_thing(tx, "page", &files, copy, to, writer.actor_id).await?;
    Ok((copy, title))
}
