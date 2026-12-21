//! The host interface's server side: what a running bundle may ask for.
//!
//! A bundle runs in an isolated frame with no sign-in of its own. It asks
//! the page around it (the trusted viewer), and the viewer asks here, as
//! the person looking at it. Every answer is narrowed three ways:
//!
//! 1. to what the **design on screen declared** (a binding, a channel, a
//!    poll of that revision's manifest), so a bundle can't reach for
//!    anything its saved design didn't name;
//! 2. to what the **viewer may read** themselves, so opening an artifact
//!    never shows someone a sheet they couldn't open;
//! 3. for bindings, to what **whoever saved the design could read** when
//!    they saved it and still can, so nobody can write a bundle that reads
//!    data through its viewers that its author never had.
//!
//! Nothing here writes to a bound source. A what-if in a bundle stays in
//! the browser; responses and votes are the only things a bundle sends,
//! and only an artifact someone kept collects them.

use std::collections::BTreeMap;

use rmcp::schemars::{self, JsonSchema};
use serde::Serialize;
use sqlx::{FromRow, PgConnection};
use uuid::Uuid;

use super::manifest::{Binding, BindingSource, Manifest, Poll, PollResults, Problem};
use crate::error::AppError;

/// The most keys one viewer's state holds for one artifact.
pub const MAX_STATE_KEYS: i64 = 200;
/// The most responses one artifact collects.
pub const MAX_RESPONSES: i64 = 100_000;
/// The most bytes one response or one state value holds, as JSON text.
pub const MAX_RESPONSE_BYTES: usize = 16 * 1024;
pub const MAX_STATE_BYTES: usize = 32 * 1024;

/// How a binding stands for the person looking.
#[derive(Clone, Copy, Debug, Serialize, JsonSchema, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
#[schemars(rename = "ArtifactBindingState")]
pub enum BindingState {
    /// Its values are in the answer.
    Ok,
    /// The source isn't there any more, or the viewer can't see it.
    Unavailable,
    /// The source's module is off where the source lives.
    ModuleOff,
    /// The source is there, but the range or name the binding reads isn't.
    RangeMissing,
    /// Whoever saved this design can no longer read the source: someone
    /// who can must save the design again before it reads.
    NeedsReview,
}

/// A binding's values as one viewer reads them.
#[derive(Clone, Debug, Serialize, JsonSchema)]
#[serde(rename_all = "camelCase")]
#[schemars(rename = "ArtifactBindingValue")]
pub struct BindingValue {
    pub name: String,
    pub state: BindingState,
    /// The values row by row (numbers, text, true/false, null for an empty
    /// cell, and an error's text such as #DIV/0!). Never formulas.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub rows: Option<Vec<Vec<serde_json::Value>>>,
    /// The read stopped at the most cells one read returns.
    pub truncated: bool,
    /// The source's title, when the viewer can see it.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub source_title: Option<String>,
    /// Where the values came from, such as Budget!A1:D20.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub source_range: Option<String>,
    /// The source's revision when it was read: a different number later
    /// means the values may have changed.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub source_revision: Option<i64>,
}

impl BindingValue {
    fn without_values(name: &str, state: BindingState) -> Self {
        Self {
            name: name.to_owned(),
            state,
            rows: None,
            truncated: false,
            source_title: None,
            source_range: None,
            source_revision: None,
        }
    }
}

#[derive(FromRow)]
struct SheetFacts {
    space_id: Uuid,
    name: String,
    revision: i64,
    open: bool,
    seen: bool,
}

async fn sheet_facts(
    connection: &mut PgConnection,
    sheet_id: Uuid,
    reader: Uuid,
) -> Result<Option<SheetFacts>, AppError> {
    Ok(sqlx::query_as::<_, SheetFacts>(
        "SELECT sheet.project_id AS space_id, sheet.name, sheet.revision, \
                sheet.archived_at IS NULL AS open, \
                subject_visible_to('sheet', sheet.id, $2) AS seen \
         FROM sheets sheet WHERE sheet.id = $1",
    )
    .bind(sheet_id)
    .bind(reader)
    .fetch_optional(&mut *connection)
    .await?)
}

/// Whether `reader` can read the sheet now: it is there, open, seen by
/// them, and Sheets is on for them where it lives.
async fn sheet_readable(
    connection: &mut PgConnection,
    sheet_id: Uuid,
    module: &str,
    reader: Uuid,
) -> Result<Result<SheetFacts, BindingState>, AppError> {
    let Some(facts) = sheet_facts(connection, sheet_id, reader).await? else {
        return Ok(Err(BindingState::Unavailable));
    };
    if !facts.seen || !facts.open {
        return Ok(Err(BindingState::Unavailable));
    }
    let on = crate::modules::state::for_project(connection, facts.space_id, reader)
        .await?
        .is_some_and(|modules| modules.contains(module));
    if !on {
        return Ok(Err(BindingState::ModuleOff));
    }
    Ok(Ok(facts))
}

async fn locate(
    connection: &mut PgConnection,
    source: &BindingSource,
) -> Result<Option<crate::sheets::ranges::Located>, AppError> {
    use crate::sheets::ranges;
    match source {
        BindingSource::SheetRange {
            sheet_id,
            tab,
            range,
        } => ranges::locate_block(connection, *sheet_id, tab.as_deref(), range).await,
        BindingSource::SheetNamedRange { sheet_id, name } => {
            // Only a named range answers: a name that also reads as a block
            // (`A1:B2`) isn't one.
            Ok(ranges::resolve(connection, *sheet_id, name)
                .await?
                .filter(|located| located.name.is_some()))
        }
    }
}

/// What is wrong with a design's bindings for whoever is saving it: each
/// source must be something they can read now, and each range must be
/// there. A binding gives a design's viewers nothing its author lacked.
pub(crate) async fn check_bindings(
    connection: &mut PgConnection,
    saver: Uuid,
    manifest: &Manifest,
) -> Result<Vec<Problem>, AppError> {
    let mut problems = Vec::new();
    for (index, binding) in manifest.bindings.iter().enumerate() {
        let at = format!("manifest.bindings[{index}].source");
        let (_, sheet_id) = binding.source.thing();
        match sheet_readable(connection, sheet_id, binding.source.module(), saver).await? {
            Err(BindingState::ModuleOff) => problems.push(Problem {
                at,
                message: "Sheets is off where that sheet lives, so it can't be bound.".into(),
            }),
            Err(_) => problems.push(Problem {
                at,
                message: "That sheet isn't here, or you can't see it. A design can only bind \
                          a source you can read yourself."
                    .into(),
            }),
            Ok(_) => {
                if locate(connection, &binding.source).await?.is_none() {
                    problems.push(Problem {
                        at,
                        message: "The sheet has no such tab, range or named range.".into(),
                    });
                }
            }
        }
    }
    Ok(problems)
}

/// The bindings of a design that `reader` could have written themselves:
/// each one's source is something they can read now, and its range is
/// there. A copy made from a link keeps these and drops the rest, so it
/// names no sheet, tab or range its copier can't open.
pub(crate) async fn readable_bindings(
    connection: &mut PgConnection,
    reader: Uuid,
    manifest: &Manifest,
) -> Result<Vec<Binding>, AppError> {
    let mut kept = Vec::new();
    for binding in &manifest.bindings {
        let (_, sheet_id) = binding.source.thing();
        if sheet_readable(connection, sheet_id, binding.source.module(), reader)
            .await?
            .is_ok()
            && locate(connection, &binding.source).await?.is_some()
        {
            kept.push(binding.clone());
        }
    }
    Ok(kept)
}

/// One binding's values as `viewer` reads them now. `approver` is whoever
/// saved the design that declares it.
pub(crate) async fn read_binding(
    connection: &mut PgConnection,
    viewer: Uuid,
    approver: Uuid,
    binding: &Binding,
) -> Result<BindingValue, AppError> {
    let (_, sheet_id) = binding.source.thing();
    let module = binding.source.module();
    let facts = match sheet_readable(connection, sheet_id, module, viewer).await? {
        Ok(facts) => facts,
        Err(state) => return Ok(BindingValue::without_values(&binding.name, state)),
    };
    if approver != viewer
        && sheet_readable(connection, sheet_id, module, approver)
            .await?
            .is_err()
    {
        return Ok(BindingValue::without_values(
            &binding.name,
            BindingState::NeedsReview,
        ));
    }
    let Some(located) = locate(connection, &binding.source).await? else {
        return Ok(BindingValue {
            source_title: Some(facts.name),
            ..BindingValue::without_values(&binding.name, BindingState::RangeMissing)
        });
    };
    let block =
        crate::sheets::ranges::read_range(connection, located.tab_id, located.range).await?;
    Ok(BindingValue {
        name: binding.name.clone(),
        state: BindingState::Ok,
        rows: Some(
            block
                .rows
                .iter()
                .map(|row| {
                    row.iter()
                        .map(crate::sheets::engine::Value::to_json)
                        .collect()
                })
                .collect(),
        ),
        truncated: block.truncated,
        source_title: Some(facts.name),
        source_range: Some(match &located.name {
            Some(name) => name.clone(),
            None => format!("{}!{}", located.tab, located.range.name()),
        }),
        source_revision: Some(facts.revision),
    })
}

/// The manifest of one of an artifact's designs, and who saved it.
pub(crate) async fn design_manifest(
    connection: &mut PgConnection,
    artifact_id: Uuid,
    revision: i32,
) -> Result<Option<(Manifest, Uuid)>, AppError> {
    Ok(sqlx::query_as::<_, (sqlx::types::Json<Manifest>, Uuid)>(
        "SELECT manifest, created_by_actor_id FROM artifact_revisions \
         WHERE artifact_id = $1 AND revision = $2",
    )
    .bind(artifact_id)
    .bind(revision)
    .fetch_optional(&mut *connection)
    .await?
    .map(|(manifest, saver)| (manifest.0, saver)))
}

/// A viewer's own state for an artifact: every key they keep.
pub(crate) async fn state_of(
    connection: &mut PgConnection,
    artifact_id: Uuid,
    viewer: Uuid,
) -> Result<BTreeMap<String, serde_json::Value>, AppError> {
    Ok(sqlx::query_as::<_, (String, serde_json::Value)>(
        "SELECT key, value FROM artifact_state WHERE artifact_id = $1 AND actor_id = $2",
    )
    .bind(artifact_id)
    .bind(viewer)
    .fetch_all(&mut *connection)
    .await?
    .into_iter()
    .collect())
}

/// Whether a state key is one a bundle may use.
pub(crate) fn valid_state_key(key: &str) -> bool {
    !key.is_empty()
        && key.len() <= 100
        && key
            .bytes()
            .all(|byte| byte.is_ascii_alphanumeric() || matches!(byte, b'_' | b'.' | b':' | b'-'))
}

/// Keeps (or with `None`, forgets) one of a viewer's state values.
pub(crate) async fn set_state(
    connection: &mut PgConnection,
    artifact_id: Uuid,
    viewer: Uuid,
    key: &str,
    value: Option<&serde_json::Value>,
) -> Result<(), AppError> {
    let Some(value) = value.filter(|value| !value.is_null()) else {
        sqlx::query(
            "DELETE FROM artifact_state WHERE artifact_id = $1 AND actor_id = $2 AND key = $3",
        )
        .bind(artifact_id)
        .bind(viewer)
        .bind(key)
        .execute(&mut *connection)
        .await?;
        return Ok(());
    };
    let held = sqlx::query_scalar::<_, i64>(
        "SELECT count(*) FROM artifact_state \
         WHERE artifact_id = $1 AND actor_id = $2 AND key <> $3",
    )
    .bind(artifact_id)
    .bind(viewer)
    .bind(key)
    .fetch_one(&mut *connection)
    .await?;
    if held >= MAX_STATE_KEYS {
        return Err(AppError::Conflict(
            "artifact_state_full",
            "This artifact already keeps as many values for you as it can.",
        ));
    }
    sqlx::query(
        "INSERT INTO artifact_state (artifact_id, actor_id, key, workspace_id, space_id, value) \
         SELECT artifact.id, $2, $3, artifact.workspace_id, artifact.space_id, $4 \
         FROM artifacts artifact WHERE artifact.id = $1 \
         ON CONFLICT (artifact_id, actor_id, key) \
         DO UPDATE SET value = EXCLUDED.value, updated_at = now()",
    )
    .bind(artifact_id)
    .bind(viewer)
    .bind(key)
    .bind(value)
    .execute(&mut *connection)
    .await?;
    Ok(())
}

/// Why an artifact isn't collecting right now, if it isn't.
pub(crate) fn not_collecting(retention: &str, archived: bool) -> Option<AppError> {
    if archived {
        return Some(AppError::Conflict(
            "artifact_archived",
            "This artifact is archived, so it isn't collecting anything.",
        ));
    }
    (retention == "scratch").then_some(AppError::Conflict(
        "artifact_scratch",
        "A scratch artifact expires, so it doesn't collect responses or votes. Keep it first.",
    ))
}

/// Appends one response on a channel the design on screen declares.
/// Returns its id.
pub(crate) async fn respond(
    connection: &mut PgConnection,
    artifact_id: Uuid,
    revision: i32,
    channel: &str,
    actor: Uuid,
    payload: &serde_json::Value,
) -> Result<Uuid, AppError> {
    let count = sqlx::query_scalar::<_, i64>(
        "SELECT count(*) FROM artifact_responses WHERE artifact_id = $1",
    )
    .bind(artifact_id)
    .fetch_one(&mut *connection)
    .await?;
    if count >= MAX_RESPONSES {
        return Err(AppError::Conflict(
            "artifact_responses_full",
            "This artifact has collected as many responses as one holds.",
        ));
    }
    let id = Uuid::now_v7();
    sqlx::query(
        "INSERT INTO artifact_responses \
           (id, artifact_id, workspace_id, space_id, revision, channel, actor_id, payload) \
         SELECT $1, artifact.id, artifact.workspace_id, artifact.space_id, $3, $4, $5, $6 \
         FROM artifacts artifact WHERE artifact.id = $2",
    )
    .bind(id)
    .bind(artifact_id)
    .bind(revision)
    .bind(channel)
    .bind(actor)
    .bind(payload)
    .execute(&mut *connection)
    .await?;
    Ok(id)
}

/// One collected response, as those who manage responses read it.
#[derive(Clone, Debug, Serialize, JsonSchema, FromRow)]
#[serde(rename_all = "camelCase")]
#[schemars(rename = "ArtifactResponseView")]
pub struct ResponseView {
    #[schemars(with = "String")]
    pub id: Uuid,
    pub channel: String,
    /// The design that was on screen when it was sent.
    pub revision: i32,
    #[schemars(with = "String")]
    pub sent_by: Uuid,
    pub sent_by_name: String,
    pub sent_at: String,
    pub payload: serde_json::Value,
    /// approved or declined. Left out while it waits for a decision.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub review: Option<String>,
    /// Who decided, and when.
    #[serde(skip_serializing_if = "Option::is_none")]
    #[schemars(with = "Option<String>")]
    pub reviewed_by: Option<Uuid>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub reviewed_by_name: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub reviewed_at: Option<String>,
}

/// The decisions a response can be in, as a filter names them.
pub(crate) const REVIEWS: [&str; 3] = ["waiting", "approved", "declined"];

fn response_select() -> String {
    let sender = super::name_sql("response.workspace_id", "response.actor_id");
    let reviewer = super::name_sql("response.workspace_id", "response.reviewed_by");
    format!(
        r#"SELECT response.id, response.channel, response.revision,
                  response.actor_id AS sent_by,
                  {sender} AS sent_by_name,
                  to_char(response.created_at AT TIME ZONE 'UTC',
                          'YYYY-MM-DD"T"HH24:MI:SS.MS"Z"') AS sent_at,
                  response.payload, response.review, response.reviewed_by,
                  CASE WHEN response.reviewed_by IS NULL THEN NULL ELSE {reviewer} END
                      AS reviewed_by_name,
                  to_char(response.reviewed_at AT TIME ZONE 'UTC',
                          'YYYY-MM-DD"T"HH24:MI:SS.MS"Z"') AS reviewed_at
           FROM artifact_responses response"#
    )
}

/// An artifact's responses, oldest first, after `after` (a response id).
/// `review` narrows them to one of [`REVIEWS`].
pub(crate) async fn responses(
    connection: &mut PgConnection,
    artifact_id: Uuid,
    channel: Option<&str>,
    review: Option<&str>,
    after: Option<Uuid>,
    limit: i64,
) -> Result<Vec<ResponseView>, AppError> {
    Ok(sqlx::query_as::<_, ResponseView>(&format!(
        r#"{}
           WHERE response.artifact_id = $1
             AND ($2::text IS NULL OR response.channel = $2)
             AND ($3::uuid IS NULL OR response.id > $3)
             AND ($5::text IS NULL OR COALESCE(response.review, 'waiting') = $5)
           ORDER BY response.id LIMIT $4"#,
        response_select()
    ))
    .bind(artifact_id)
    .bind(channel)
    .bind(after)
    .bind(limit.clamp(1, 500))
    .bind(review)
    .fetch_all(&mut *connection)
    .await?)
}

/// How many of an artifact's responses still wait for a decision.
pub(crate) async fn responses_waiting(
    connection: &mut PgConnection,
    artifact_id: Uuid,
) -> Result<i64, AppError> {
    Ok(sqlx::query_scalar::<_, i64>(
        "SELECT count(*) FROM artifact_responses WHERE artifact_id = $1 AND review IS NULL",
    )
    .bind(artifact_id)
    .fetch_one(&mut *connection)
    .await?)
}

/// Records `by`'s decision about one response: approved, declined, or
/// none (it waits again). What was sent is not touched. Answers the
/// response as it now reads and whether the decision changed; `None` when
/// the artifact holds no such response.
pub(crate) async fn review(
    connection: &mut PgConnection,
    artifact_id: Uuid,
    response_id: Uuid,
    decision: Option<&str>,
    by: Uuid,
) -> Result<Option<(ResponseView, bool)>, AppError> {
    // The row is held while it is read and written, so two reviewers
    // deciding at once each see what the other left.
    let Some(before) = sqlx::query_scalar::<_, Option<String>>(
        "SELECT review FROM artifact_responses WHERE id = $1 AND artifact_id = $2 FOR UPDATE",
    )
    .bind(response_id)
    .bind(artifact_id)
    .fetch_optional(&mut *connection)
    .await?
    else {
        return Ok(None);
    };
    let changed = before.as_deref() != decision;
    if changed {
        sqlx::query(
            "UPDATE artifact_responses \
             SET review = $2, \
                 reviewed_by = CASE WHEN $2::text IS NULL THEN NULL ELSE $3 END, \
                 reviewed_at = CASE WHEN $2::text IS NULL THEN NULL ELSE now() END \
             WHERE id = $1",
        )
        .bind(response_id)
        .bind(decision)
        .bind(by)
        .execute(&mut *connection)
        .await?;
    }
    let view =
        sqlx::query_as::<_, ResponseView>(&format!("{} WHERE response.id = $1", response_select()))
            .bind(response_id)
            .fetch_one(&mut *connection)
            .await?;
    Ok(Some((view, changed)))
}

/// One response as an automation's action text may mention it.
pub(crate) struct RuleResponse {
    pub channel: String,
    pub sent_by_name: String,
    /// approved, declined or waiting.
    pub review: String,
    /// What was sent, as compact JSON.
    pub text: String,
}

/// A response for a rule of the space it is in, read when the rule acts.
/// The caller has already held the rule's maker to the role that reads
/// responses (`webhooks::visible_to`).
pub(crate) async fn response_for_rule(
    pool: &sqlx::PgPool,
    space_id: Uuid,
    artifact_id: Uuid,
    response_id: Uuid,
) -> Result<Option<RuleResponse>, AppError> {
    let sender = super::name_sql("response.workspace_id", "response.actor_id");
    Ok(
        sqlx::query_as::<_, (String, String, String, serde_json::Value)>(&format!(
            "SELECT response.channel, {sender}, COALESCE(response.review, 'waiting'), \
                    response.payload \
             FROM artifact_responses response \
             WHERE response.id = $1 AND response.artifact_id = $2 AND response.space_id = $3"
        ))
        .bind(response_id)
        .bind(artifact_id)
        .bind(space_id)
        .fetch_optional(crate::db::scoped(pool))
        .await?
        .map(|(channel, sent_by_name, review, payload)| RuleResponse {
            channel,
            sent_by_name,
            review,
            text: payload.to_string(),
        }),
    )
}

/// How many responses each channel holds.
pub(crate) async fn response_counts(
    connection: &mut PgConnection,
    artifact_id: Uuid,
) -> Result<BTreeMap<String, i64>, AppError> {
    Ok(sqlx::query_as::<_, (String, i64)>(
        "SELECT channel, count(*) FROM artifact_responses WHERE artifact_id = $1 GROUP BY channel",
    )
    .bind(artifact_id)
    .fetch_all(&mut *connection)
    .await?
    .into_iter()
    .collect())
}

/// What casting a vote did.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Voted {
    Cast,
    Changed,
    /// The same choice again.
    Same,
}

/// Casts `actor`'s one vote in a poll, or changes it where the poll lets
/// votes change.
pub(crate) async fn vote(
    connection: &mut PgConnection,
    artifact_id: Uuid,
    poll: &Poll,
    choice: &str,
    actor: Uuid,
) -> Result<Voted, AppError> {
    let held = sqlx::query_scalar::<_, String>(
        "SELECT choice FROM artifact_votes \
         WHERE artifact_id = $1 AND poll = $2 AND actor_id = $3 FOR UPDATE",
    )
    .bind(artifact_id)
    .bind(&poll.id)
    .bind(actor)
    .fetch_optional(&mut *connection)
    .await?;
    match held {
        Some(held) if held == choice => Ok(Voted::Same),
        Some(_) if !poll.changeable => Err(AppError::Conflict(
            "artifact_voted",
            "You already voted in this poll, and its votes can't be changed.",
        )),
        Some(_) => {
            sqlx::query(
                "UPDATE artifact_votes SET choice = $4, updated_at = now() \
                 WHERE artifact_id = $1 AND poll = $2 AND actor_id = $3",
            )
            .bind(artifact_id)
            .bind(&poll.id)
            .bind(actor)
            .bind(choice)
            .execute(&mut *connection)
            .await?;
            Ok(Voted::Changed)
        }
        None => {
            // Two first votes side by side: the primary key lets one in,
            // and the other finds it and is told it voted.
            let cast = sqlx::query(
                "INSERT INTO artifact_votes \
                   (artifact_id, poll, actor_id, workspace_id, space_id, choice) \
                 SELECT artifact.id, $2, $3, artifact.workspace_id, artifact.space_id, $4 \
                 FROM artifacts artifact WHERE artifact.id = $1 \
                 ON CONFLICT (artifact_id, poll, actor_id) DO NOTHING",
            )
            .bind(artifact_id)
            .bind(&poll.id)
            .bind(actor)
            .bind(choice)
            .execute(&mut *connection)
            .await?
            .rows_affected();
            if cast == 1 {
                Ok(Voted::Cast)
            } else {
                Err(AppError::Conflict(
                    "artifact_voted",
                    "You already voted in this poll.",
                ))
            }
        }
    }
}

/// A poll as one viewer sees it.
#[derive(Clone, Debug, Serialize, JsonSchema)]
#[serde(rename_all = "camelCase")]
#[schemars(rename = "ArtifactPollView")]
pub struct PollView {
    pub id: String,
    /// What the viewer picked, if they voted.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub my_choice: Option<String>,
    /// Whether the viewer may still vote or change their vote.
    pub can_vote: bool,
    /// Votes per choice, when the viewer may see the tally.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub tally: Option<BTreeMap<String, i64>>,
    /// How many voted, when the viewer may see the tally.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub total: Option<i64>,
}

/// The design's polls as `viewer` sees them: their own vote always, the
/// tally only where the poll shows it to them. Nobody is shown who picked
/// what.
pub(crate) async fn polls(
    connection: &mut PgConnection,
    artifact_id: Uuid,
    manifest: &Manifest,
    viewer: Uuid,
    manages: bool,
    collecting: bool,
) -> Result<Vec<PollView>, AppError> {
    if manifest.polls.is_empty() {
        return Ok(Vec::new());
    }
    let mine = sqlx::query_as::<_, (String, String)>(
        "SELECT poll, choice FROM artifact_votes WHERE artifact_id = $1 AND actor_id = $2",
    )
    .bind(artifact_id)
    .bind(viewer)
    .fetch_all(&mut *connection)
    .await?
    .into_iter()
    .collect::<BTreeMap<_, _>>();
    let counts = sqlx::query_as::<_, (String, String, i64)>(
        "SELECT poll, choice, count(*) FROM artifact_votes \
         WHERE artifact_id = $1 GROUP BY poll, choice",
    )
    .bind(artifact_id)
    .fetch_all(&mut *connection)
    .await?;
    Ok(manifest
        .polls
        .iter()
        .map(|poll| {
            let my_choice = mine.get(&poll.id).cloned();
            let shown = match poll.results {
                PollResults::Everyone => true,
                PollResults::Voters => my_choice.is_some() || manages,
                PollResults::Managers => manages,
            };
            let tally = shown.then(|| {
                // Every declared choice, so a choice nobody picked reads 0;
                // a vote for a choice a later design dropped isn't shown.
                poll.choices
                    .iter()
                    .map(|choice| {
                        let count = counts
                            .iter()
                            .find(|(id, picked, _)| *id == poll.id && picked == choice)
                            .map_or(0, |(_, _, count)| *count);
                        (choice.clone(), count)
                    })
                    .collect::<BTreeMap<_, _>>()
            });
            PollView {
                id: poll.id.clone(),
                can_vote: collecting && (my_choice.is_none() || poll.changeable),
                total: tally.as_ref().map(|tally| tally.values().sum()),
                tally,
                my_choice,
            }
        })
        .collect())
}
