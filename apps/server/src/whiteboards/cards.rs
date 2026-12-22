//! Cards on a board (AWD-340): an element that stands for another thing of
//! the workspace (a page, a sheet, a task, an artifact). The element keeps
//! the thing's kind and id under `customData.resource` and nothing else of
//! it: no title, no preview. Whoever looks at the board is shown the card
//! as themselves, so someone who can't open the thing sees that a card is
//! there and nothing of what it names. A board's picture (a shared link, a
//! preview) draws the card's box alone.
//!
//! The board's cards are its derived `embeds` links, so the thing lists the
//! board under what refers to it, to those who can see both.

use serde_json::{Map, Value};
use sqlx::PgConnection;
use uuid::Uuid;

use crate::error::AppError;

/// The cards one board links, however many it draws.
const MAX_CARDS: i64 = 500;

/// The thing an element is a card of.
pub fn card_of(data: &Map<String, Value>) -> Option<Uuid> {
    data.get("customData")?
        .get("resource")?
        .get("id")?
        .as_str()?
        .parse()
        .ok()
}

/// Whether a write of these elements, over these stored copies, can have
/// changed which things the board has cards of.
pub fn touched<'a>(
    written: impl IntoIterator<Item = &'a Map<String, Value>>,
    stored: impl IntoIterator<Item = &'a Value>,
) -> bool {
    written.into_iter().any(|data| card_of(data).is_some())
        || stored
            .into_iter()
            .any(|data| data.as_object().and_then(card_of).is_some())
}

/// Makes the board's derived links the things its live cards name. An id
/// that is no thing of this workspace links nothing.
pub async fn sync(
    connection: &mut PgConnection,
    whiteboard_id: Uuid,
    by: Uuid,
) -> Result<(), AppError> {
    let targets = sqlx::query_scalar::<_, String>(
        "SELECT DISTINCT data->'customData'->'resource'->>'id' FROM whiteboard_elements \
         WHERE whiteboard_id = $1 AND NOT is_deleted \
           AND data->'customData'->'resource'->>'id' IS NOT NULL \
         LIMIT $2",
    )
    .bind(whiteboard_id)
    .bind(MAX_CARDS)
    .fetch_all(&mut *connection)
    .await?
    .into_iter()
    .filter_map(|id| id.parse::<Uuid>().ok())
    .map(|id| (id, Vec::new()))
    .collect::<Vec<_>>();
    crate::links::set_derived(connection, whiteboard_id, "embeds", &targets, Some(by)).await
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::*;

    #[test]
    fn a_card_names_its_thing_and_anything_else_is_no_card() {
        let id = Uuid::now_v7();
        let card =
            json!({"type": "rectangle", "customData": {"resource": {"kind": "page", "id": id}}});
        assert_eq!(card.as_object().and_then(card_of), Some(id));
        for other in [
            json!({"type": "rectangle"}),
            json!({"type": "rectangle", "customData": {"resource": {"kind": "page", "id": "not an id"}}}),
            json!({"type": "rectangle", "customData": {"other": true}}),
        ] {
            assert_eq!(other.as_object().and_then(card_of), None, "{other}");
        }
        let plain = json!({"type": "text"});
        // Removing a card is a write of the card: its stored copy says so.
        assert!(touched([plain.as_object().expect("object")], [&card]));
        assert!(!touched([plain.as_object().expect("object")], [&plain]));
    }
}
