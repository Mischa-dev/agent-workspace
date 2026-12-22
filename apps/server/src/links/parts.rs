//! The parts of a thing a link names (AWD-340): a sheet's chart, named
//! range, cells or tab, a collection's view, an artifact's design, a
//! whiteboard's frame, a page's block.
//!
//! A link is still between two things; `links.parts` adds which parts of the
//! target the source names, as `<kind>:<key>` with the key as an address
//! writes it (percent-encoded). Links found in text get theirs from the
//! address's query (`text_link_parts` in SQL); derived links are given
//! theirs by whoever derives them, built with [`named_range`] and
//! [`cells`].
//!
//! [`describe`] turns the stored entries into what a reader is shown: each
//! part's name as the target has it now, or that it is gone. It reads the
//! target's own rows, so the caller has already checked that the reader
//! can see the target.

use std::collections::{BTreeMap, BTreeSet};

use sqlx::PgConnection;
use uuid::Uuid;

use crate::error::AppError;
use crate::modules::contract::{LinkPart, LinkPartKind};

/// The most parts one link keeps (the column's own limit).
pub const MAX_PARTS: usize = 24;

fn encode(value: &str) -> String {
    url::form_urlencoded::byte_serialize(value.as_bytes()).collect()
}

fn decode(value: &str) -> String {
    url::form_urlencoded::parse(format!("v={value}").as_bytes())
        .next()
        .map(|(_, value)| value.into_owned())
        .unwrap_or_default()
}

/// The stored entry for a sheet's named range.
pub fn named_range(name: &str) -> String {
    format!("name:{}", encode(name))
}

/// The stored entry for a block of cells on a tab named `tab` (the first
/// tab when there is none).
pub fn cells(tab: Option<&str>, range: &str) -> String {
    format!(
        "cells:{}!{}",
        tab.map(encode).unwrap_or_default(),
        encode(range)
    )
}

/// A stored entry, read.
#[derive(Debug, Clone, PartialEq, Eq)]
enum Stored {
    Chart(Uuid),
    Range(String),
    /// The tab by id (an address) or by name (a binding); empty is the first tab.
    Cells {
        tab: String,
        range: String,
    },
    Tab(Uuid),
    View(Uuid),
    Design(i32),
    Frame(String),
    Block(String),
}

fn read(entry: &str) -> Option<Stored> {
    let (kind, key) = entry.split_once(':')?;
    Some(match kind {
        "chart" => Stored::Chart(key.parse().ok()?),
        "name" => Stored::Range(decode(key)),
        "cells" => {
            let (tab, range) = key.split_once('!')?;
            Stored::Cells {
                tab: decode(tab),
                range: decode(range).to_uppercase(),
            }
        }
        "tab" => Stored::Tab(key.parse().ok()?),
        "view" => Stored::View(key.parse().ok()?),
        "design" => Stored::Design(key.parse().ok()?),
        "frame" => Stored::Frame(key.to_owned()),
        "block" => Stored::Block(key.to_owned()),
        _ => return None,
    })
}

/// Whether a thing of this kind has parts of that kind: a `?view=` on a
/// task's address is no part of the task.
fn belongs(target_kind: &str, part: &Stored) -> bool {
    matches!(
        (target_kind, part),
        (
            "sheet",
            Stored::Chart(_) | Stored::Range(_) | Stored::Cells { .. } | Stored::Tab(_)
        ) | ("collection", Stored::View(_))
            | ("artifact", Stored::Design(_))
            | ("whiteboard", Stored::Frame(_))
            | ("page", Stored::Block(_))
    )
}

fn part(kind: LinkPartKind, key: String, found: Option<String>) -> LinkPart {
    LinkPart {
        kind,
        key,
        gone: found.is_none(),
        label: found.unwrap_or_default(),
    }
}

/// The longest label a block is given: enough to tell it from its
/// neighbours in a list of links.
const BLOCK_LABEL: usize = 60;

/// How a page's block starts: its first line of text, cut short. Empty for
/// a block with no words (a rule, an empty paragraph).
fn block_label(block: &crate::page_docs::tree::Block) -> String {
    let text = crate::page_docs::comments::block_text(block);
    let line = crate::page_docs::comments::squash(text.lines().next().unwrap_or_default());
    if line.chars().count() <= BLOCK_LABEL {
        return line;
    }
    let mut cut = line.chars().take(BLOCK_LABEL - 1).collect::<String>();
    cut.truncate(cut.trim_end().len());
    cut.push('…');
    cut
}

/// What each stored entry names in the target as it is now, by entry.
/// Entries that are no part of a thing of this kind are left out.
pub async fn describe(
    connection: &mut PgConnection,
    viewer: Uuid,
    target_kind: &str,
    target: Uuid,
    entries: &BTreeSet<String>,
) -> Result<BTreeMap<String, LinkPart>, AppError> {
    let stored = entries
        .iter()
        .filter_map(|entry| Some((entry.clone(), read(entry)?)))
        .filter(|(_, part)| belongs(target_kind, part))
        .collect::<Vec<_>>();
    if stored.is_empty() {
        return Ok(BTreeMap::new());
    }
    let uuids = |pick: fn(&Stored) -> Option<Uuid>| {
        stored
            .iter()
            .filter_map(|(_, part)| pick(part))
            .collect::<Vec<_>>()
    };
    let mut names: BTreeMap<String, String> = BTreeMap::new();
    let mut tabs: Vec<(Uuid, String)> = Vec::new();
    match target_kind {
        "sheet" => {
            let charts = uuids(|part| match part {
                Stored::Chart(id) => Some(*id),
                _ => None,
            });
            if !charts.is_empty() {
                for (id, title) in sqlx::query_as::<_, (Uuid, String)>(
                    "SELECT id, title FROM sheet_charts WHERE sheet_id = $1 AND id = ANY($2)",
                )
                .bind(target)
                .bind(&charts)
                .fetch_all(&mut *connection)
                .await?
                {
                    names.insert(id.to_string(), title);
                }
            }
            let ranges = stored
                .iter()
                .filter_map(|(_, part)| match part {
                    Stored::Range(name) => Some(name.to_lowercase()),
                    _ => None,
                })
                .collect::<Vec<_>>();
            if !ranges.is_empty() {
                for name in sqlx::query_scalar::<_, String>(
                    "SELECT name FROM sheet_named_ranges \
                     WHERE sheet_id = $1 AND lower(name) = ANY($2)",
                )
                .bind(target)
                .bind(&ranges)
                .fetch_all(&mut *connection)
                .await?
                {
                    names.insert(name.to_lowercase(), name);
                }
            }
            if stored
                .iter()
                .any(|(_, part)| matches!(part, Stored::Cells { .. } | Stored::Tab(_)))
            {
                tabs = sqlx::query_as::<_, (Uuid, String)>(
                    "SELECT id, name FROM sheet_tabs WHERE sheet_id = $1 ORDER BY position",
                )
                .bind(target)
                .fetch_all(&mut *connection)
                .await?;
            }
        }
        "collection" => {
            // Someone's own view keeps its name to them.
            for (id, name) in sqlx::query_as::<_, (Uuid, String)>(
                "SELECT id, CASE WHEN owner_actor_id IS NULL OR owner_actor_id = $3 \
                                 THEN name ELSE '' END \
                 FROM collection_views WHERE collection_id = $1 AND id = ANY($2)",
            )
            .bind(target)
            .bind(uuids(|part| match part {
                Stored::View(id) => Some(*id),
                _ => None,
            }))
            .bind(viewer)
            .fetch_all(&mut *connection)
            .await?
            {
                names.insert(id.to_string(), name);
            }
        }
        "artifact" => {
            let designs = stored
                .iter()
                .filter_map(|(_, part)| match part {
                    Stored::Design(number) => Some(*number),
                    _ => None,
                })
                .collect::<Vec<_>>();
            for number in sqlx::query_scalar::<_, i32>(
                "SELECT revision FROM artifact_revisions \
                 WHERE artifact_id = $1 AND revision = ANY($2)",
            )
            .bind(target)
            .bind(&designs)
            .fetch_all(&mut *connection)
            .await?
            {
                names.insert(number.to_string(), String::new());
            }
        }
        "whiteboard" => {
            let frames = stored
                .iter()
                .filter_map(|(_, part)| match part {
                    Stored::Frame(id) => Some(id.clone()),
                    _ => None,
                })
                .collect::<Vec<_>>();
            for (id, name) in sqlx::query_as::<_, (String, Option<String>)>(
                "SELECT element_id, data->>'name' FROM whiteboard_elements \
                 WHERE whiteboard_id = $1 AND element_id = ANY($2) AND NOT is_deleted",
            )
            .bind(target)
            .bind(&frames)
            .fetch_all(&mut *connection)
            .await?
            {
                names.insert(id, name.unwrap_or_default());
            }
        }
        "page" => {
            // A block is named by how it starts, as the page has it now.
            // The reader of this list can open the page (the caller keeps
            // only targets the viewer sees), so its words are theirs to read.
            let wanted = stored
                .iter()
                .filter_map(|(_, part)| match part {
                    Stored::Block(id) => Some(id.as_str()),
                    _ => None,
                })
                .collect::<BTreeSet<_>>();
            if !wanted.is_empty() {
                let blocks = crate::page_docs::store::blocks_on(&mut *connection, target)
                    .await?
                    .unwrap_or_default();
                for block in &blocks {
                    if let Some(id) = block.id.as_deref().filter(|id| wanted.contains(id)) {
                        names.insert(id.to_owned(), block_label(block));
                    }
                }
            }
        }
        _ => {}
    }
    let tab_named = |wanted: &str| -> Option<String> {
        if wanted.is_empty() {
            return tabs.first().map(|(_, name)| name.clone());
        }
        match wanted.parse::<Uuid>() {
            Ok(id) => tabs
                .iter()
                .find(|(tab, _)| *tab == id)
                .map(|(_, name)| name.clone()),
            Err(_) => tabs
                .iter()
                .find(|(_, name)| name.eq_ignore_ascii_case(wanted))
                .map(|(_, name)| name.clone()),
        }
    };
    Ok(stored
        .into_iter()
        .map(|(entry, stored)| {
            let described = match stored {
                Stored::Chart(id) => part(
                    LinkPartKind::Chart,
                    id.to_string(),
                    names.get(&id.to_string()).cloned(),
                ),
                Stored::Range(name) => {
                    let found = names.get(&name.to_lowercase()).cloned();
                    part(LinkPartKind::Range, found.clone().unwrap_or(name), found)
                }
                Stored::Cells { tab, range } => {
                    let found = tab_named(&tab).map(|name| format!("{name}!{range}"));
                    part(LinkPartKind::Cells, found.clone().unwrap_or(range), found)
                }
                Stored::Tab(id) => part(
                    LinkPartKind::Tab,
                    id.to_string(),
                    tab_named(&id.to_string()),
                ),
                Stored::View(id) => part(
                    LinkPartKind::View,
                    id.to_string(),
                    names.get(&id.to_string()).cloned(),
                ),
                Stored::Design(number) => part(
                    LinkPartKind::Design,
                    number.to_string(),
                    names.get(&number.to_string()).cloned(),
                ),
                Stored::Frame(id) => {
                    let found = names.get(&id).cloned();
                    part(LinkPartKind::Frame, id, found)
                }
                Stored::Block(id) => {
                    let found = names.get(&id).cloned();
                    part(LinkPartKind::Block, id, found)
                }
            };
            (entry, described)
        })
        .collect())
}

#[cfg(test)]
mod tests {
    use super::{Stored, belongs, cells, named_range, read};

    #[test]
    fn a_built_entry_reads_back() {
        assert_eq!(
            read(&named_range("Budget total")),
            Some(Stored::Range("Budget total".to_owned()))
        );
        assert_eq!(
            read(&cells(Some("Q1 & Q2"), "a1:b9")),
            Some(Stored::Cells {
                tab: "Q1 & Q2".to_owned(),
                range: "A1:B9".to_owned()
            })
        );
        assert_eq!(
            read(&cells(None, "A1:B9")),
            Some(Stored::Cells {
                tab: String::new(),
                range: "A1:B9".to_owned()
            })
        );
    }

    #[test]
    fn an_address_entry_reads_as_the_browser_wrote_it() {
        // URLSearchParams writes a space as + and a colon as %3A.
        assert_eq!(
            read("name:Budget+total"),
            Some(Stored::Range("Budget total".to_owned()))
        );
        let tab = uuid::Uuid::from_u128(7);
        assert_eq!(
            read(&format!("cells:{tab}!A1%3AB3")),
            Some(Stored::Cells {
                tab: tab.to_string(),
                range: "A1:B3".to_owned()
            })
        );
        assert_eq!(read("design:3"), Some(Stored::Design(3)));
        assert_eq!(read("design:three"), None);
        assert_eq!(read("colour:red"), None);
    }

    #[test]
    fn a_part_belongs_to_one_kind_of_thing() {
        let view = Stored::View(uuid::Uuid::nil());
        assert!(belongs("collection", &view));
        assert!(!belongs("task", &view));
        assert!(!belongs("sheet", &Stored::Design(1)));
        assert!(belongs("sheet", &Stored::Range("Totals".to_owned())));
    }
}
