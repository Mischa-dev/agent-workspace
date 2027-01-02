//! What an agent does on a reply request while people wait (AWD-350): the
//! answer as it is being written, the steps of the work behind it, and one
//! line saying what it is doing now. Any agent reports them the same way,
//! whatever runs it: `reply_stream` for the words, `reply_progress_report`
//! for the line and the steps.
//!
//! The words are shown as they come and kept only until the message that
//! holds them is sent (`reply_drafts`); the steps are kept with the request
//! (`reply_work`) and fold into the answer. Both are read through the
//! conversation, so a DM's are its members' alone. Changes reach open
//! browsers as `reply.live` frames; one that is lost costs nothing, since
//! the next says where its words go and `reply_work_get` has everything.

use chrono::{DateTime, Utc};
use rmcp::schemars::{self, JsonSchema};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use sqlx::{FromRow, Postgres, Transaction};
use uuid::Uuid;

use crate::{AppState, error::AppError, realtime::ephemeral::EphemeralFrame};

/// The most steps kept for one request; older ones are only counted.
pub(crate) const MAX_STEPS: usize = 200;
/// The most steps one report names.
pub(crate) const MAX_STEPS_PER_REPORT: usize = 50;
const MAX_STEP_ID: usize = 100;
const MAX_STEP_TITLE: usize = 200;
const MAX_STEP_DETAIL: usize = 2_000;
const MAX_STEP_KIND: usize = 40;
/// The most bytes of detail kept for one request's steps: past it, the
/// oldest steps keep their titles alone.
const MAX_DETAIL_BYTES: usize = 128 * 1024;
/// The longest answer that can be shown as it is written: a message's own
/// limit.
pub(crate) const MAX_DRAFT_CHARACTERS: usize = 20_000;
/// The most bytes of words or steps one live frame carries, as JSON writes
/// them, so that it fits a notification with the ids and the line beside it.
const BYTES_PER_FRAME: usize = 5_000;
/// The id a step made from a plain progress line starts with.
const LINE: &str = "line-";

/// How a step stands.
#[derive(Clone, Copy, Debug, Default, Deserialize, Eq, JsonSchema, PartialEq, Serialize)]
#[serde(rename_all = "snake_case")]
pub(crate) enum StepState {
    #[default]
    Running,
    Done,
    Failed,
}

/// One step of the work, as an agent reports it.
#[derive(Clone, Debug, Deserialize, JsonSchema, Serialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub(crate) struct StepInput {
    /// Your own id for the step, up to 100 characters. Naming it again
    /// changes that step.
    pub id: String,
    /// What the step does, in a few words ("Read the deploy notes"), up to
    /// 200 characters. Needed the first time.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub title: Option<String>,
    /// More, shown when someone opens the step: the command, the path, what
    /// came back. Up to 2,000 characters; leave out anything private.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub detail: Option<String>,
    /// What sort of step: read, edit, run, search, web, message, think or
    /// any short word. It only picks the icon.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub kind: Option<String>,
    /// running (the default for a new step), done or failed.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub state: Option<StepState>,
}

/// One step as kept and shown.
#[derive(Clone, Debug, Deserialize, Eq, JsonSchema, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct ReplyStep {
    pub id: String,
    pub title: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub detail: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub kind: Option<String>,
    pub state: StepState,
    /// When it started.
    pub at: DateTime<Utc>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub ended_at: Option<DateTime<Utc>>,
}

/// The steps kept, and how many there were in all.
#[derive(Clone, Debug, Default, PartialEq)]
pub(crate) struct Steps {
    pub kept: Vec<ReplyStep>,
    pub count: usize,
}

/// One line of text: control characters become spaces, secrets are taken
/// out, and it is cut to `most` characters.
fn one_line(text: &str, most: usize) -> Option<String> {
    let line = text
        .split(|c: char| c.is_control() || c.is_whitespace())
        .filter(|word| !word.is_empty())
        .collect::<Vec<_>>()
        .join(" ");
    let line = cut(&crate::run_log::redact(&line), most);
    (!line.is_empty()).then_some(line)
}

fn cut(text: &str, most: usize) -> String {
    if text.chars().count() <= most {
        return text.to_owned();
    }
    let mut short = text.chars().take(most - 1).collect::<String>();
    short.push('…');
    short
}

fn detail_of(text: &str) -> Option<String> {
    let text = text
        .chars()
        .filter(|c| !c.is_control() || matches!(c, '\n' | '\t'))
        .collect::<String>();
    let text = cut(crate::run_log::redact(text.trim()).trim(), MAX_STEP_DETAIL);
    (!text.is_empty()).then_some(text)
}

/// A step's title as a progress line.
pub(crate) fn step_line(title: &str) -> Option<String> {
    one_line(title, MAX_STEP_TITLE)
}

/// The field a report got wrong.
pub(crate) type Refused = &'static str;

impl Steps {
    /// Take in the steps a report names: a known id changes that step, a
    /// new one is added. Gives the ids of those that changed.
    pub(crate) fn report(
        &mut self,
        reported: &[StepInput],
        now: DateTime<Utc>,
    ) -> Result<Vec<String>, Refused> {
        if reported.len() > MAX_STEPS_PER_REPORT {
            return Err("steps");
        }
        let mut changed: Vec<String> = Vec::new();
        if !reported.is_empty() {
            // The lines it told before it named steps are over.
            for line in &mut self.kept {
                if line.id.starts_with(LINE) && line.state == StepState::Running {
                    line.state = StepState::Done;
                    line.ended_at = Some(now);
                    changed.push(line.id.clone());
                }
            }
        }
        for step in reported {
            let id = step.id.trim();
            if id.is_empty()
                || id.chars().count() > MAX_STEP_ID
                || id.chars().any(char::is_control)
                || id.starts_with(LINE)
            {
                return Err("steps.id");
            }
            let title = step
                .title
                .as_deref()
                .and_then(|title| one_line(title, MAX_STEP_TITLE));
            let detail = step.detail.as_deref().and_then(detail_of);
            let kind = step
                .kind
                .as_deref()
                .and_then(|kind| one_line(kind, MAX_STEP_KIND))
                .map(|kind| kind.to_lowercase());
            if let Some(known) = self.kept.iter_mut().find(|known| known.id == id) {
                let before = known.clone();
                if let Some(title) = title {
                    known.title = title;
                }
                known.detail = detail.or_else(|| known.detail.take());
                known.kind = kind.or_else(|| known.kind.take());
                if let Some(state) = step.state {
                    known.state = state;
                }
                known.ended_at = match known.state {
                    StepState::Running => None,
                    _ => known.ended_at.or(Some(now)),
                };
                if *known != before && !changed.iter().any(|seen| seen == id) {
                    changed.push(id.to_owned());
                }
                continue;
            }
            let state = step.state.unwrap_or_default();
            self.add(ReplyStep {
                id: id.to_owned(),
                title: title.ok_or("steps.title")?,
                detail,
                kind,
                state,
                at: now,
                ended_at: (state != StepState::Running).then_some(now),
            });
            changed.push(id.to_owned());
        }
        self.trim_details();
        Ok(changed)
    }

    /// Let go of the oldest details once there are more than are kept.
    fn trim_details(&mut self) {
        let mut room = MAX_DETAIL_BYTES;
        for step in self.kept.iter_mut().rev() {
            let bytes = step.detail.as_ref().map_or(0, String::len);
            if bytes > room {
                step.detail = None;
                room = 0;
            } else {
                room -= bytes;
            }
        }
    }

    /// A plain progress line from an agent that reports no steps: the line
    /// it had is done, and this one is what it does now. The same line
    /// again changes nothing.
    pub(crate) fn line(&mut self, line: &str, now: DateTime<Utc>) -> Vec<String> {
        let Some(title) = one_line(line, MAX_STEP_TITLE) else {
            return Vec::new();
        };
        if self.kept.iter().any(|step| !step.id.starts_with(LINE)) {
            return Vec::new();
        }
        let mut changed = Vec::new();
        if let Some(last) = self.kept.last_mut() {
            if last.title == title {
                return Vec::new();
            }
            if last.state == StepState::Running {
                last.state = StepState::Done;
                last.ended_at = Some(now);
                changed.push(last.id.clone());
            }
        }
        let id = format!("{LINE}{}", self.count + 1);
        self.add(ReplyStep {
            id: id.clone(),
            title,
            detail: None,
            kind: None,
            state: StepState::Running,
            at: now,
            ended_at: None,
        });
        changed.push(id);
        changed
    }

    fn add(&mut self, step: ReplyStep) {
        self.kept.push(step);
        self.count += 1;
        if self.kept.len() > MAX_STEPS {
            self.kept.remove(0);
        }
    }

    /// Nothing runs once the work has ended.
    fn ended(mut self, at: Option<DateTime<Utc>>) -> Self {
        for step in &mut self.kept {
            if step.state == StepState::Running {
                step.state = StepState::Done;
                step.ended_at = at;
            }
        }
        self
    }
}

/// Where `after` differs from `before`: the place, in the UTF-16 units a
/// browser counts in, and what stands there now to the end. `None` when
/// nothing changed.
fn changed_words<'a>(before: &str, after: &'a str) -> Option<(usize, &'a str)> {
    if before == after {
        return None;
    }
    let same = before
        .chars()
        .zip(after.chars())
        .take_while(|(old, new)| old == new)
        .map(|(_, new)| new);
    let (mut bytes, mut units) = (0, 0);
    for character in same {
        bytes += character.len_utf8();
        units += character.len_utf16();
    }
    Some((units, &after[bytes..]))
}

/// `words` from `at` as the pieces its frames carry, in order. Even no
/// words make one piece: the end was taken back.
fn pieces(at: usize, words: &str) -> Vec<(usize, &str)> {
    let mut pieces = Vec::new();
    let (mut at, mut rest) = (at, words);
    loop {
        let mut bytes = 0;
        let end = rest
            .char_indices()
            .find(|(_, character)| {
                bytes += match character {
                    '"' | '\\' | '\n' | '\r' | '\t' => 2,
                    control if control.is_control() => 6,
                    other => other.len_utf8(),
                };
                bytes > BYTES_PER_FRAME
            })
            .map_or(rest.len(), |(end, _)| end);
        let (piece, tail) = rest.split_at(end);
        pieces.push((at, piece));
        at += piece.encode_utf16().count();
        rest = tail;
        if rest.is_empty() {
            return pieces;
        }
    }
}

/// `steps` as its frames carry them, in order. No steps make one batch: the
/// line alone.
fn batches(steps: Vec<ReplyStep>) -> Vec<Vec<ReplyStep>> {
    let mut batches = vec![Vec::new()];
    let mut bytes = 0;
    for step in steps {
        let size = serde_json::to_string(&step).map_or(0, |step| step.len() + 1);
        if bytes > 0 && bytes + size > BYTES_PER_FRAME {
            batches.push(Vec::new());
            bytes = 0;
        }
        bytes += size;
        if let Some(batch) = batches.last_mut() {
            batch.push(step);
        }
    }
    batches
}

/// A claimed request, held while its work changes, and who hears of it.
#[derive(Debug, FromRow)]
pub(crate) struct Held {
    pub request_id: Uuid,
    pub agent_id: Uuid,
    pub generation: i32,
    pub workspace_id: Uuid,
    /// The conversation it was asked in; its rows are kept under it.
    pub asked_in: Uuid,
    /// Where the answer goes: the conversation, or the tag's thread.
    pub answers_in: Uuid,
    pub space: Uuid,
    pub root: Uuid,
    pub restricted: bool,
    pub progress_at: Option<DateTime<Utc>>,
    pub lease_expires_at: DateTime<Utc>,
}

/// Lock the claim `generation` of a request for its agent. `None` when the
/// agent holds no such live claim, or can't see the conversation any more.
pub(crate) async fn hold(
    transaction: &mut Transaction<'_, Postgres>,
    request_id: Uuid,
    agent_id: Uuid,
    generation: Option<i32>,
    reach: &crate::access::Bounds,
) -> Result<Option<Held>, AppError> {
    Ok(sqlx::query_as::<_, Held>(
        &format!(
        r#"
        SELECT request.id AS request_id, request.agent_actor_id AS agent_id,
               request.generation, request.workspace_id,
               request.conversation_id AS asked_in, place.id AS answers_in,
               COALESCE(place.project_id, direct_scope_id()) AS space,
               COALESCE(place.parent_channel_id, place.id) AS root,
               COALESCE(parent.visibility, place.visibility) <> 'project' AS restricted,
               request.progress_at, request.lease_expires_at
        FROM reply_requests request
        JOIN conversations place ON place.id = {answers_in}
        LEFT JOIN conversations parent ON parent.id = place.parent_channel_id
        WHERE request.id = $1 AND request.agent_actor_id = $2
          AND ($3::integer IS NULL OR request.generation = $3)
          AND request.status = 'claimed' AND request.lease_expires_at > clock_timestamp()
          AND place.archived_at IS NULL
          AND conversation_visible_to(place.id, $2)
          AND conversation_visible_to(request.conversation_id, $2)
          AND credential_reaches(request.project_id, request.conversation_id, $4::uuid[], $5::uuid[])
        FOR UPDATE OF request
        "#,
            answers_in = super::place::ANSWERS_IN,
        ),
    )
    .bind(request_id)
    .bind(agent_id)
    .bind(generation)
    .bind(&reach.spaces)
    .bind(&reach.direct)
    .fetch_optional(&mut **transaction)
    .await?)
}

impl Held {
    fn frame(&self, changes: Value) -> EphemeralFrame {
        let mut payload = json!({
            "conversationId": self.answers_in,
            "requestId": self.request_id,
            "agentId": self.agent_id,
            "generation": self.generation,
        });
        if let (Some(payload), Value::Object(changes)) = (payload.as_object_mut(), changes) {
            payload.extend(changes);
        }
        EphemeralFrame::ReplyLive {
            space: self.space,
            root: self.root,
            restricted: self.restricted,
            payload,
        }
    }
}

/// What open browsers are told once a change is saved.
#[derive(Debug, Default)]
pub(crate) struct Told(Vec<EphemeralFrame>);

impl Told {
    pub(crate) async fn publish(self, state: &AppState) {
        for frame in self.0 {
            crate::realtime::ephemeral::publish(state, frame).await;
        }
    }
}

/// Save the answer as far as it is written, and say what changed. The
/// whole text is given each time, so a call that is lost or repeated does
/// no harm.
pub(crate) async fn write_draft(
    transaction: &mut Transaction<'_, Postgres>,
    held: &Held,
    text: &str,
) -> Result<(usize, Told), AppError> {
    let before = sqlx::query_scalar::<_, String>(
        "SELECT body FROM reply_drafts WHERE request_id = $1 AND generation = $2",
    )
    .bind(held.request_id)
    .bind(held.generation)
    .fetch_optional(&mut **transaction)
    .await?
    .unwrap_or_default();
    let Some((at, words)) = changed_words(&before, text) else {
        return Ok((0, Told::default()));
    };
    sqlx::query(
        r#"
        INSERT INTO reply_drafts (request_id, workspace_id, conversation_id, generation, body)
        VALUES ($1, $2, $3, $4, $5)
        ON CONFLICT (request_id) DO UPDATE
        SET generation = EXCLUDED.generation, body = EXCLUDED.body, updated_at = now()
        "#,
    )
    .bind(held.request_id)
    .bind(held.workspace_id)
    .bind(held.asked_in)
    .bind(held.generation)
    .bind(text)
    .execute(&mut **transaction)
    .await?;
    let told = pieces(at, words)
        .into_iter()
        .map(|(at, words)| held.frame(json!({ "text": { "at": at, "words": words } })))
        .collect();
    Ok((words.len(), Told(told)))
}

#[derive(FromRow)]
struct WorkRow {
    steps: Value,
    step_count: i32,
}

/// The steps kept for a request's claim `generation`.
async fn steps_of(
    executor: impl sqlx::PgExecutor<'_>,
    request_id: Uuid,
    generation: i32,
) -> Result<Steps, AppError> {
    Ok(sqlx::query_as::<_, WorkRow>(
        "SELECT steps, step_count FROM reply_work WHERE request_id = $1 AND generation = $2",
    )
    .bind(request_id)
    .bind(generation)
    .fetch_optional(executor)
    .await?
    .map(|row| Steps {
        kept: serde_json::from_value(row.steps).unwrap_or_default(),
        count: usize::try_from(row.step_count).unwrap_or(0),
    })
    .unwrap_or_default())
}

/// Why a report wasn't taken.
#[derive(Debug)]
pub(crate) enum ReportError {
    Refused(Refused),
    App(AppError),
}

impl From<AppError> for ReportError {
    fn from(error: AppError) -> Self {
        Self::App(error)
    }
}

impl From<sqlx::Error> for ReportError {
    fn from(error: sqlx::Error) -> Self {
        Self::App(error.into())
    }
}

/// Save what the agent says it is doing: the line people see, the steps it
/// names, or both. A line from an agent that says nothing of steps is a step
/// of its own; with steps given, even none, it is only the line.
pub(crate) async fn record_work(
    transaction: &mut Transaction<'_, Postgres>,
    held: &Held,
    line: Option<&str>,
    reported: Option<&[StepInput]>,
) -> Result<Told, ReportError> {
    let now = Utc::now();
    let mut steps = steps_of(&mut **transaction, held.request_id, held.generation).await?;
    let changed = match reported {
        Some(reported) => steps.report(reported, now).map_err(ReportError::Refused)?,
        None => line.map(|line| steps.line(line, now)).unwrap_or_default(),
    };
    if !changed.is_empty() {
        sqlx::query(
            r#"
            INSERT INTO reply_work (request_id, workspace_id, conversation_id, generation, steps,
                                    step_count)
            VALUES ($1, $2, $3, $4, $5, $6)
            ON CONFLICT (request_id) DO UPDATE
            SET generation = EXCLUDED.generation, steps = EXCLUDED.steps,
                step_count = EXCLUDED.step_count, updated_at = now()
            "#,
        )
        .bind(held.request_id)
        .bind(held.workspace_id)
        .bind(held.asked_in)
        .bind(held.generation)
        .bind(serde_json::to_value(&steps.kept).map_err(|_| AppError::Internal("encode steps"))?)
        .bind(i32::try_from(steps.count).unwrap_or(i32::MAX))
        .execute(&mut **transaction)
        .await?;
    }
    // The words of a step's detail are read when someone opens it.
    let shown = steps
        .kept
        .iter()
        .filter(|step| changed.contains(&step.id))
        .map(|step| ReplyStep {
            detail: None,
            ..step.clone()
        })
        .collect::<Vec<_>>();
    if shown.is_empty() && line.is_none() {
        return Ok(Told::default());
    }
    let mut frames = Vec::new();
    for batch in batches(shown) {
        let mut changes = json!({ "stepCount": steps.count, "steps": batch });
        if let Some(line) = line {
            changes["progress"] = json!(line);
        }
        frames.push(held.frame(changes));
    }
    Ok(Told(frames))
}

/// The work on one reply request, as anyone in its conversation sees it.
#[derive(Clone, Debug, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "camelCase")]
pub(crate) struct ReplyWork {
    #[schemars(with = "String")]
    pub request_id: Uuid,
    #[schemars(with = "String")]
    pub agent_id: Uuid,
    /// Where the answer goes.
    #[schemars(with = "String")]
    pub conversation_id: Uuid,
    /// pending, claimed (being worked on), replied, passed, released,
    /// expired, superseded or cancelled.
    pub status: String,
    pub generation: i32,
    /// What the agent says it is doing, while it works.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub progress: Option<String>,
    /// The answer as far as it is written, while it works.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub draft: Option<String>,
    /// The latest steps, oldest first.
    pub steps: Vec<ReplyStep>,
    /// How many steps there were in all.
    pub step_count: i32,
    /// When the agent took it up.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub started_at: Option<DateTime<Utc>>,
    /// When the work ended, however it ended.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub ended_at: Option<DateTime<Utc>>,
    /// The message that answered it.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[schemars(with = "Option<String>")]
    pub reply_message_id: Option<Uuid>,
}

#[derive(FromRow)]
struct ReplyWorkRow {
    agent_actor_id: Uuid,
    answers_in: Uuid,
    status: String,
    generation: i32,
    progress_text: Option<String>,
    draft: Option<String>,
    claimed_at: Option<DateTime<Utc>>,
    settled_at: Option<DateTime<Utc>>,
    reply_message_id: Option<Uuid>,
    answer_removed: bool,
}

/// The work on a request, for a viewer who sees its conversation.
pub(crate) async fn work_of(
    transaction: &mut Transaction<'_, Postgres>,
    request_id: Uuid,
    viewer: Uuid,
) -> Result<Option<ReplyWork>, AppError> {
    let Some(row) = sqlx::query_as::<_, ReplyWorkRow>(&format!(
        r#"
        SELECT request.agent_actor_id,
               {answers_in} AS answers_in,
               request.status, request.generation,
               CASE WHEN request.status = 'claimed' THEN request.progress_text END
                   AS progress_text,
               CASE WHEN request.status = 'claimed' THEN draft.body END AS draft,
               request.claimed_at, request.settled_at, request.reply_message_id,
               COALESCE(answer.removed_at IS NOT NULL, false) AS answer_removed
        FROM reply_requests request
        LEFT JOIN reply_drafts draft
          ON draft.request_id = request.id AND draft.generation = request.generation
        LEFT JOIN messages answer ON answer.id = request.reply_message_id
        WHERE request.id = $1 AND conversation_visible_to(request.conversation_id, $2)
        "#,
        answers_in = super::place::ANSWERS_IN,
    ))
    .bind(request_id)
    .bind(viewer)
    .fetch_optional(&mut **transaction)
    .await?
    else {
        return Ok(None);
    };
    let mut steps = steps_of(&mut **transaction, request_id, row.generation).await?;
    if row.status != "claimed" {
        steps = steps.ended(row.settled_at);
    }
    // The work behind an answer that was removed went with it.
    if row.answer_removed {
        steps = Steps::default();
    }
    Ok(Some(ReplyWork {
        request_id,
        agent_id: row.agent_actor_id,
        conversation_id: row.answers_in,
        status: row.status,
        generation: row.generation,
        progress: row.progress_text,
        draft: row.draft,
        step_count: i32::try_from(steps.count).unwrap_or(i32::MAX),
        steps: steps.kept,
        started_at: row.claimed_at,
        ended_at: row.settled_at,
        reply_message_id: row.reply_message_id,
    }))
}

/// The work behind an answer, on the message that is the answer: enough to
/// say "Worked 2m, 6 steps". The steps are read when someone opens it.
#[derive(Clone, Debug, Deserialize, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct AnswerWork {
    pub request_id: Uuid,
    pub steps: i32,
    pub seconds: i64,
}

/// Say, on each message that answered a reply request, how long the agent
/// worked and in how many steps. The caller has read these messages for a
/// viewer who sees them.
pub(crate) async fn attach_answer_work(
    pool: &sqlx::PgPool,
    entries: &mut [crate::conversations::TimelineEntryView],
) -> Result<(), AppError> {
    let answers = entries
        .iter()
        .filter_map(|entry| entry.message.as_ref())
        .filter(|message| message.removed.is_none())
        .map(|message| message.id)
        .collect::<Vec<_>>();
    if answers.is_empty() {
        return Ok(());
    }
    // One message can answer several requests: the one with the most work
    // speaks for it.
    let mut work = sqlx::query_as::<_, (Uuid, Uuid, i32, i64)>(
        r#"
        SELECT DISTINCT ON (request.reply_message_id)
               request.reply_message_id, request.id, work.step_count,
               COALESCE(extract(epoch FROM request.settled_at - request.claimed_at), 0)::bigint
        FROM reply_requests request
        JOIN reply_work work
          ON work.request_id = request.id AND work.generation = request.generation
        WHERE request.reply_message_id = ANY($1) AND request.status = 'replied'
          AND work.step_count > 0
        ORDER BY request.reply_message_id, work.step_count DESC, request.id
        "#,
    )
    .bind(&answers)
    .fetch_all(crate::db::scoped(pool))
    .await?
    .into_iter()
    .map(|(message, request_id, steps, seconds)| {
        (
            message,
            AnswerWork {
                request_id,
                steps,
                seconds,
            },
        )
    })
    .collect::<std::collections::HashMap<_, _>>();
    for message in entries
        .iter_mut()
        .filter_map(|entry| entry.message.as_mut())
    {
        message.work = work.remove(&message.id);
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn step(id: &str, title: Option<&str>, state: Option<StepState>) -> StepInput {
        StepInput {
            id: id.to_owned(),
            title: title.map(str::to_owned),
            detail: None,
            kind: None,
            state,
        }
    }

    #[test]
    fn a_step_named_again_changes_instead_of_repeating() {
        let now = Utc::now();
        let mut steps = Steps::default();
        let changed = steps
            .report(
                &[
                    step("a", Some("Read the notes"), None),
                    step("b", Some("Run the tests"), None),
                ],
                now,
            )
            .expect("taken");
        assert_eq!(changed, ["a", "b"]);
        let changed = steps
            .report(&[step("a", None, Some(StepState::Done))], now)
            .expect("taken");
        assert_eq!(changed, ["a"]);
        assert_eq!(steps.count, 2);
        assert_eq!(steps.kept[0].title, "Read the notes");
        assert_eq!(steps.kept[0].ended_at, Some(now));
        // The same thing said twice is no change.
        assert!(
            steps
                .report(&[step("a", None, Some(StepState::Done))], Utc::now())
                .expect("taken")
                .is_empty()
        );
    }

    #[test]
    fn a_new_step_says_what_it_does() {
        let mut steps = Steps::default();
        assert_eq!(
            steps.report(&[step("a", None, None)], Utc::now()),
            Err("steps.title")
        );
        assert_eq!(
            steps.report(&[step(" ", Some("Read"), None)], Utc::now()),
            Err("steps.id")
        );
        assert!(steps.kept.is_empty());
    }

    #[test]
    fn plain_lines_are_steps_until_an_agent_names_its_own() {
        let now = Utc::now();
        let mut steps = Steps::default();
        steps.line("Reading the notes", now);
        assert!(steps.line("Reading the  notes", now).is_empty());
        assert_eq!(steps.line("Running the tests", now).len(), 2);
        assert_eq!(steps.count, 2);
        assert_eq!(steps.kept[0].state, StepState::Done);
        assert_eq!(steps.kept[1].state, StepState::Running);
        steps
            .report(&[step("tool", Some("Search the web"), None)], now)
            .expect("taken");
        assert!(steps.line("Writing it up", now).is_empty());
    }

    #[test]
    fn every_frame_fits_a_notification() {
        let held = Held {
            request_id: Uuid::now_v7(),
            agent_id: Uuid::now_v7(),
            generation: i32::MAX,
            workspace_id: Uuid::now_v7(),
            asked_in: Uuid::now_v7(),
            answers_in: Uuid::now_v7(),
            space: Uuid::now_v7(),
            root: Uuid::now_v7(),
            restricted: false,
            progress_at: None,
            lease_expires_at: Utc::now(),
        };
        let size = |changes: Value| {
            serde_json::to_string(&held.frame(changes))
                .expect("a frame as JSON")
                .len()
        };
        for letter in ["語", "\u{1f600}", "\"", "a"] {
            let line = letter.repeat(200);
            let mut steps = Steps::default();
            let reported = (0..MAX_STEPS_PER_REPORT)
                .map(|index| step(&format!("{index}{}", letter.repeat(90)), Some(&line), None))
                .collect::<Vec<_>>();
            steps.report(&reported, Utc::now()).expect("taken");
            let batches = batches(steps.kept.clone());
            assert_eq!(batches.concat(), steps.kept);
            for batch in batches {
                let changes = json!({"stepCount": 50, "steps": batch, "progress": line});
                assert!(size(changes) < 7_300, "{letter}");
            }
            let words = letter.repeat(MAX_DRAFT_CHARACTERS);
            let pieces = pieces(0, &words);
            assert_eq!(
                pieces.iter().map(|(_, piece)| *piece).collect::<String>(),
                words
            );
            for (at, piece) in pieces {
                assert!(
                    size(json!({"at": at, "text": piece, "length": 20_000})) < 7_300,
                    "{letter}"
                );
            }
        }
    }

    #[test]
    fn old_steps_are_counted_and_let_go() {
        let mut steps = Steps::default();
        for index in 0..MAX_STEPS + 5 {
            steps
                .report(
                    &[step(&format!("s{index}"), Some("Read"), None)],
                    Utc::now(),
                )
                .expect("taken");
        }
        assert_eq!(steps.kept.len(), MAX_STEPS);
        assert_eq!(steps.count, MAX_STEPS + 5);
        assert_eq!(steps.kept[0].id, "s5");
    }

    #[test]
    fn long_details_leave_the_oldest_steps_with_their_titles() {
        let mut steps = Steps::default();
        for index in 0..MAX_STEPS {
            steps
                .report(
                    &[StepInput {
                        detail: Some("d".repeat(MAX_STEP_DETAIL)),
                        ..step(&format!("s{index}"), Some("Run"), None)
                    }],
                    Utc::now(),
                )
                .expect("taken");
        }
        let kept = steps
            .kept
            .iter()
            .filter_map(|step| step.detail.as_ref())
            .map(String::len)
            .sum::<usize>();
        assert!(kept <= MAX_DETAIL_BYTES && kept > MAX_DETAIL_BYTES / 2);
        assert!(steps.kept[0].detail.is_none());
        assert!(steps.kept[MAX_STEPS - 1].detail.is_some());
    }

    #[test]
    fn a_step_never_shows_a_secret_or_a_second_line() {
        let mut steps = Steps::default();
        steps
            .report(
                &[StepInput {
                    detail: Some("curl -H 'Authorization: Bearer abcdef1234567890abcdef'".into()),
                    ..step("a", Some("Call\nthe  service"), None)
                }],
                Utc::now(),
            )
            .expect("taken");
        assert_eq!(steps.kept[0].title, "Call the service");
        assert!(
            !steps.kept[0]
                .detail
                .as_deref()
                .unwrap_or_default()
                .contains("abcdef1234567890")
        );
    }

    /// What a browser does with the pieces: keep up to `at`, then add.
    fn apply(shown: &str, at: usize, words: &str) -> String {
        let mut units = shown.encode_utf16().take(at).collect::<Vec<_>>();
        assert_eq!(units.len(), at, "a piece starts where the text already is");
        units.extend(words.encode_utf16());
        String::from_utf16(&units).expect("text")
    }

    #[test]
    fn the_pieces_of_a_change_give_the_new_words() {
        let long = "Bonjour été 🎉 ".repeat(900);
        for (before, after) in [
            ("", "Hello"),
            ("Hello", "Hello there"),
            ("Hello 🎉 wrld", "Hello 🎉 world"),
            ("Hello there", "Hello"),
            ("Same", "Other"),
            ("", long.as_str()),
        ] {
            let (at, words) = changed_words(before, after).expect("changed");
            let mut shown = before.to_owned();
            for (at, words) in pieces(at, words) {
                assert!(words.len() <= BYTES_PER_FRAME);
                shown = apply(&shown, at, words);
            }
            assert_eq!(shown, after);
        }
        assert_eq!(changed_words("Same", "Same"), None);
    }
}
