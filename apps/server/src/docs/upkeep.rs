//! Documents that say when they are out of date (AWD-353), and reports that
//! file and put themselves away.
//!
//! Why a document may be out of date is one rule, `doc_out_of_date` in the
//! database, read by the Docs list, the page and the tools alike: someone
//! said so, another document replaced it, the work a report was about has
//! finished since, or nobody has changed or checked it in 120 days. "Still
//! right" starts that clock again.
//!
//! A report is a document written once, about a moment: findings, a summary,
//! an audit. Whoever makes one says so, and it files itself in the folder
//! its topic names. When nobody has touched it for a while (30 days unless
//! the space chose otherwise) it is archived, never deleted, and once only:
//! brought back, it stays. A guide, a skill, a pinned page, a page with
//! pages inside it and a report about open work are left alone.

use chrono::{DateTime, Utc};
use rmcp::schemars::{self, JsonSchema};
use serde::{Deserialize, Serialize};
use sqlx::{FromRow, PgConnection, PgPool, Postgres, Transaction};
use uuid::Uuid;

use super::{DocKind, Found};
use crate::{
    error::AppError,
    jobs::JobRegistry,
    memory::{self, PageInput, Writer},
};

const PUT_AWAY_KIND: &str = "docs.put_away";
const PUT_AWAY_BATCH: i64 = 100;
/// How long an untouched report stays, unless the space chose.
pub const REPORTS_KEPT_DAYS: i32 = 30;
/// How long the Docs page lists what was put away.
const SHOWN_DAYS: i32 = 30;

/// Why a document may be out of date.
#[derive(Clone, Copy, Debug, Deserialize, Eq, JsonSchema, PartialEq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum OutOfDate {
    /// Another document replaced it.
    Replaced,
    /// Someone said it is.
    Marked,
    /// It is a report, and the work it is about has finished since.
    WorkFinished,
    /// Nobody has changed it or said it is still right in 120 days.
    Unchecked,
}

impl OutOfDate {
    pub(super) fn parse(key: &str) -> Option<Self> {
        match key {
            "replaced" => Some(Self::Replaced),
            "marked" => Some(Self::Marked),
            "work_finished" => Some(Self::WorkFinished),
            "unchecked" => Some(Self::Unchecked),
            _ => None,
        }
    }
}

/// The document to read instead.
#[derive(Clone, Debug, Serialize, JsonSchema)]
#[serde(rename_all = "camelCase")]
pub struct ReplacedBy {
    #[schemars(with = "String")]
    pub id: Uuid,
    pub kind: DocKind,
    pub title: String,
}

/// What is known about a document beside its text.
#[derive(Clone, Debug, Default, Serialize, JsonSchema)]
#[serde(rename_all = "camelCase")]
pub struct Upkeep {
    /// Set when it may be out of date, and why.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub out_of_date: Option<OutOfDate>,
    /// The document to read instead, when you can see it.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub replaced_by: Option<ReplacedBy>,
    /// It is a report: written once, and put away when nobody touches it.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub report: bool,
    /// When someone last said it is still right.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub checked_at: Option<DateTime<Utc>>,
}

/// What is known about one document `viewer` can see.
pub async fn of(
    connection: &mut PgConnection,
    id: Uuid,
    changed_at: DateTime<Utc>,
    viewer: Uuid,
) -> Result<Upkeep, AppError> {
    let (reason, report, checked_at, replaced_by) =
        sqlx::query_as::<_, (Option<String>, bool, Option<DateTime<Utc>>, Option<Uuid>)>(
            "SELECT doc_out_of_date($1, $2), \
                    COALESCE(upkeep.report_by_account_id IS NOT NULL, false), \
                    upkeep.checked_at, upkeep.replaced_by_id \
             FROM (SELECT $1::uuid AS id) asked \
             LEFT JOIN doc_upkeep upkeep ON upkeep.thing_id = asked.id",
        )
        .bind(id)
        .bind(changed_at)
        .fetch_one(&mut *connection)
        .await?;
    let replaced_by = match replaced_by {
        Some(other) => super::find(connection, other, viewer)
            .await?
            .map(|found| ReplacedBy {
                id: found.id,
                kind: found.kind,
                title: found.title,
            }),
        None => None,
    };
    Ok(Upkeep {
        out_of_date: reason.as_deref().and_then(OutOfDate::parse),
        replaced_by,
        report,
        checked_at,
    })
}

/// What someone says about a document.
#[derive(Clone, Copy, Debug, Deserialize, Eq, JsonSchema, PartialEq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum Mark {
    /// Someone read it and it is still right.
    StillRight,
    /// It is no longer right. An edit afterwards answers this.
    OutOfDate,
    /// It is a report: written once, about a moment.
    Report,
    /// It isn't a report: keep it.
    NotReport,
}

/// Keeps what someone said about a document.
pub async fn mark(
    transaction: &mut Transaction<'_, Postgres>,
    doc: &Found,
    by: Uuid,
    mark: Mark,
    replaced_by: Option<Uuid>,
) -> Result<(), AppError> {
    sqlx::query(
        "INSERT INTO doc_upkeep (thing_id, thing_kind, workspace_id, space_id) \
         VALUES ($1, $2, $3, $4) ON CONFLICT (thing_id) DO NOTHING",
    )
    .bind(doc.id)
    .bind(doc.kind.key())
    .bind(doc.workspace_id)
    .bind(doc.space_id)
    .execute(&mut **transaction)
    .await?;
    match mark {
        Mark::StillRight => sqlx::query(
            "UPDATE doc_upkeep SET checked_at = now(), checked_by_account_id = $2, \
                 outdated_at = NULL, outdated_by_account_id = NULL, replaced_by_id = NULL, \
                 updated_at = now() WHERE thing_id = $1",
        )
        .bind(doc.id)
        .bind(by),
        Mark::OutOfDate => sqlx::query(
            "UPDATE doc_upkeep SET outdated_at = now(), outdated_by_account_id = $2, \
                 replaced_by_id = $3, updated_at = now() WHERE thing_id = $1",
        )
        .bind(doc.id)
        .bind(by)
        .bind(replaced_by),
        Mark::Report => sqlx::query(
            "UPDATE doc_upkeep SET report_by_account_id = $2, put_away_at = NULL, \
                 updated_at = now() WHERE thing_id = $1",
        )
        .bind(doc.id)
        .bind(by),
        Mark::NotReport => sqlx::query(
            "UPDATE doc_upkeep SET report_by_account_id = NULL, updated_at = now() \
             WHERE thing_id = $1",
        )
        .bind(doc.id),
    }
    .execute(&mut **transaction)
    .await?;
    Ok(())
}

/// A folder of the tree, as a topic to file things under.
#[derive(Clone, Debug, FromRow)]
pub struct Topic {
    pub id: Uuid,
    pub title: String,
}

/// The space's folders `viewer` sees that are open to the whole space, the
/// ones nearest the top first.
pub async fn topics(
    connection: &mut PgConnection,
    space_id: Uuid,
    viewer: Uuid,
) -> Result<Vec<Topic>, AppError> {
    Ok(sqlx::query_as::<_, Topic>(
        "SELECT folder.id, folder.title FROM doc_folders folder \
         LEFT JOIN doc_places place ON place.thing_id = folder.id \
         WHERE folder.space_id = $1 AND folder.archived_at IS NULL \
           AND doc_open_to(folder.id, $2) AND doc_open_to(folder.id, NULL) \
         ORDER BY place.parent_id IS NOT NULL, folder.created_at, folder.id",
    )
    .bind(space_id)
    .bind(viewer)
    .fetch_all(connection)
    .await?)
}

/// The words of a name that say what it is about, without a plural's `s`.
fn words(name: &str) -> Vec<String> {
    const SMALL: [&str; 14] = [
        "a", "an", "and", "for", "from", "in", "of", "on", "or", "our", "the", "to", "with", "we",
    ];
    name.split(|character: char| !character.is_alphanumeric())
        .filter(|word| !word.is_empty())
        .map(str::to_lowercase)
        .filter(|word| !SMALL.contains(&word.as_str()))
        .map(|word| match word.strip_suffix('s') {
            Some(one) if one.chars().count() >= 3 && !one.ends_with('s') => one.to_owned(),
            _ => word,
        })
        .collect()
}

/// The topic a report's title names: the folder every word of whose name is
/// in the title, the most telling (longest) one when several are.
fn topic_named_in<'a>(title: &str, topics: &'a [Topic]) -> Option<&'a Topic> {
    let title = words(title);
    topics
        .iter()
        .map(|topic| (words(&topic.title), topic))
        .filter(|(name, _)| !name.is_empty() && name.iter().all(|word| title.contains(word)))
        // The first of equals: `max_by_key` would take the last.
        .rev()
        .max_by_key(|(name, _)| name.len())
        .map(|(_, topic)| topic)
}

/// Where a new document goes: the folder its topic names, made at the top
/// when there is none, or, for a report that names no topic, the folder its
/// title names. `None` leaves it at the top. The caller holds the tree's
/// lock and may edit documents here.
pub async fn folder_for(
    transaction: &mut Transaction<'_, Postgres>,
    (workspace_id, space_id): (Uuid, Uuid),
    by: Uuid,
    topic: Option<&str>,
    title: &str,
) -> Result<Option<Topic>, AppError> {
    let topics = topics(transaction, space_id, by).await?;
    let Some(name) = topic else {
        return Ok(topic_named_in(title, &topics).cloned());
    };
    if let Some(found) = topics
        .iter()
        .find(|topic| words(&topic.title) == words(name))
    {
        return Ok(Some(found.clone()));
    }
    let made = Topic {
        id: Uuid::now_v7(),
        title: name.to_owned(),
    };
    sqlx::query(
        "INSERT INTO doc_folders (id, workspace_id, space_id, title, created_by_account_id, \
             updated_by_account_id) VALUES ($1, $2, $3, $4, $5, $5)",
    )
    .bind(made.id)
    .bind(workspace_id)
    .bind(space_id)
    .bind(&made.title)
    .bind(by)
    .execute(&mut **transaction)
    .await?;
    Ok(Some(made))
}

/// How long a space keeps an untouched report; none keeps them for good.
pub async fn reports_kept_days(
    connection: &mut PgConnection,
    space_id: Uuid,
) -> Result<Option<i32>, AppError> {
    Ok(sqlx::query_scalar::<_, Option<i32>>(
        "SELECT reports_kept_days FROM doc_settings WHERE space_id = $1",
    )
    .bind(space_id)
    .fetch_optional(connection)
    .await?
    .unwrap_or(Some(REPORTS_KEPT_DAYS)))
}

/// A report the app archived, to look through and bring back.
#[derive(Clone, Debug, FromRow, Serialize, JsonSchema)]
#[serde(rename_all = "camelCase")]
pub struct PutAway {
    /// Bring the page back with page_update: archived false.
    #[schemars(with = "String")]
    pub id: Uuid,
    pub title: String,
    pub version: i64,
    pub put_away_at: DateTime<Utc>,
}

/// The reports the app archived lately that are still away, that `viewer`
/// could open, the last one first.
pub async fn put_away_lately(
    connection: &mut PgConnection,
    space_id: Uuid,
    viewer: Uuid,
) -> Result<Vec<PutAway>, AppError> {
    Ok(sqlx::query_as::<_, PutAway>(
        "SELECT page.id, page.title, page.version, upkeep.put_away_at \
         FROM doc_upkeep upkeep \
         JOIN project_pages page ON page.id = upkeep.thing_id \
         WHERE upkeep.space_id = $1 AND page.archived_at IS NOT NULL \
           AND upkeep.put_away_at > now() - make_interval(days => $2) \
           AND doc_open_to(page.id, $3) \
         ORDER BY upkeep.put_away_at DESC, page.id LIMIT 50",
    )
    .bind(space_id)
    .bind(SHOWN_DAYS)
    .bind(viewer)
    .fetch_all(connection)
    .await?)
}

pub fn register_jobs(registry: &mut JobRegistry) {
    registry.register(PUT_AWAY_KIND, |context| async move {
        put_away(&context.state.pool).await?;
        Ok(())
    });
    registry.every(PUT_AWAY_KIND, std::time::Duration::from_secs(60 * 60));
}

/// Archives the reports nobody has touched for as long as their space keeps
/// them. Returns how many it looked at.
pub async fn put_away(pool: &PgPool) -> Result<usize, AppError> {
    let about_open_work = crate::links::PAGE_ABOUT_OPEN_WORK;
    let due = sqlx::query_as::<_, (Uuid, Uuid, Uuid)>(&format!(
        r#"
        SELECT page.id, upkeep.space_id, upkeep.workspace_id
        FROM doc_upkeep upkeep
        JOIN project_pages page
          ON page.id = upkeep.thing_id AND page.project_id = upkeep.space_id
        JOIN projects space ON space.id = upkeep.space_id AND space.archived_at IS NULL
        LEFT JOIN doc_settings settings ON settings.space_id = upkeep.space_id
        WHERE upkeep.report_by_account_id IS NOT NULL AND upkeep.put_away_at IS NULL
          AND page.archived_at IS NULL AND NOT page.is_guide AND NOT page.is_template
          AND page.skill_description IS NULL AND page.memory_for_kind IS NULL
          AND (settings.space_id IS NULL OR settings.reports_kept_days IS NOT NULL)
          AND GREATEST(page.updated_at, upkeep.checked_at)
              < now() - make_interval(days => COALESCE(settings.reports_kept_days, $1))
          AND NOT EXISTS (SELECT 1 FROM project_pages inside
                          WHERE inside.parent_page_id = page.id AND inside.archived_at IS NULL)
          AND NOT EXISTS (SELECT 1 FROM conversation_pins pin
                          WHERE pin.target_kind = 'page' AND pin.target_id = page.id)
          AND NOT {about_open_work}
        ORDER BY page.updated_at, page.id
        LIMIT $2
        "#,
    ))
    .bind(REPORTS_KEPT_DAYS)
    .bind(PUT_AWAY_BATCH)
    .fetch_all(crate::db::scoped(pool))
    .await?;
    for (page, space, workspace) in &due {
        let archived = crate::tenancy::scoped(
            crate::tenancy::Tenancy::Workspace {
                account: None,
                workspace: *workspace,
            },
            put_one_away(pool, *space, *page),
        )
        .await;
        if let Err(error) = archived {
            crate::jobs::row_failed(pool, PUT_AWAY_KIND, *page, error).await?;
        }
    }
    Ok(due.len())
}

/// Whether `account` can edit pages in the space as things stand now.
async fn may_edit(
    transaction: &mut Transaction<'_, Postgres>,
    account: Uuid,
    space_id: Uuid,
) -> Result<bool, AppError> {
    match memory::project_access(
        &mut **transaction,
        account,
        space_id,
        crate::policy::Action::PageEdit,
    )
    .await
    {
        Ok(_) => Ok(true),
        Err(AppError::NotFound(_) | AppError::Forbidden) => Ok(false),
        Err(error) => Err(error),
    }
}

async fn put_one_away(pool: &PgPool, space_id: Uuid, page_id: Uuid) -> Result<(), AppError> {
    let mut transaction = crate::db::scoped_tx(pool).await?;
    // As whoever called it a report, or whoever chose how long the space
    // keeps them, while that account can still edit the page.
    let accounts = sqlx::query_as::<_, (Uuid, String, bool)>(
        "SELECT account.id, account.kind, doc_open_to(upkeep.thing_id, account.id) \
         FROM doc_upkeep upkeep \
         LEFT JOIN doc_settings settings ON settings.space_id = upkeep.space_id \
         JOIN actors account \
           ON account.id IN (upkeep.report_by_account_id, settings.updated_by_account_id) \
         WHERE upkeep.thing_id = $1 AND upkeep.space_id = $2 AND upkeep.put_away_at IS NULL \
           AND upkeep.report_by_account_id IS NOT NULL \
         ORDER BY account.id = upkeep.report_by_account_id DESC \
         FOR UPDATE OF upkeep",
    )
    .bind(page_id)
    .bind(space_id)
    .fetch_all(&mut *transaction)
    .await?;
    if accounts.is_empty() {
        return Ok(());
    }
    let mut writer = None;
    for (account, kind, open) in accounts {
        if open && may_edit(&mut transaction, account, space_id).await? {
            writer = Some((account, kind));
            break;
        }
    }
    let Some((account, kind)) = writer else {
        // Nobody is left to put it away as, so it stays, as a page.
        sqlx::query(
            "UPDATE doc_upkeep SET report_by_account_id = NULL, updated_at = now() \
             WHERE thing_id = $1",
        )
        .bind(page_id)
        .execute(&mut *transaction)
        .await?;
        transaction.commit().await?;
        return Ok(());
    };
    sqlx::query(
        "UPDATE doc_upkeep SET put_away_at = now(), updated_at = now() WHERE thing_id = $1",
    )
    .bind(page_id)
    .execute(&mut *transaction)
    .await?;
    memory::update_page(
        &mut transaction,
        Writer {
            actor_id: account,
            actor_kind: crate::conversations::parse_actor_kind(&kind)?,
            via_grant_id: None,
            confined_project: None,
        },
        space_id,
        page_id,
        &PageInput {
            archived: Some(true),
            note: Some("Put away: a report nobody touched for a while".to_owned()),
            ..PageInput::default()
        },
    )
    .await?;
    transaction.commit().await?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn topics(names: &[&str]) -> Vec<Topic> {
        names
            .iter()
            .map(|name| Topic {
                id: Uuid::now_v7(),
                title: (*name).to_owned(),
            })
            .collect()
    }

    #[test]
    fn a_report_goes_to_the_topic_its_title_names() {
        let topics = topics(&["Research", "Designs", "Speed", "Speed research", "The app"]);
        let filed = |title: &str| topic_named_in(title, &topics).map(|topic| topic.title.as_str());
        assert_eq!(filed("Research: how others do it"), Some("Research"));
        // One design is a design, and small words don't decide.
        assert_eq!(filed("A design for the board"), Some("Designs"));
        assert_eq!(
            filed("Research into the speed of search"),
            Some("Speed research")
        );
        // A word that only looks like one doesn't count, nor does nothing.
        assert_eq!(filed("Researching speeds"), Some("Speed"));
        assert_eq!(filed("Notes from Monday"), None);
        assert_eq!(filed(""), None);
    }

    #[test]
    fn names_differ_only_by_their_telling_words() {
        assert_eq!(words("The Designs"), words("design"));
        assert_eq!(words("Access"), ["access"]);
        assert_ne!(words("Bus"), words("Bu"));
    }
}
