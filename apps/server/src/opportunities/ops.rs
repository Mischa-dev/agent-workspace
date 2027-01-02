//! The opportunities module's operations: record, teach, list, get, update,
//! respond (four-part feedback) and promote (into a task). Seeing one needs
//! "See tasks" in its space; changing one, "Suggest task changes"; promoting
//! it, "Create tasks". A private one is found only by who recorded it, its
//! holder and who it is for.

use std::borrow::Cow;

use chrono::{DateTime, Utc};
use rmcp::schemars::{self, JsonSchema};
use serde::{Deserialize, Serialize};
use serde_json::json;
use sqlx::PgConnection;
use uuid::Uuid;

use super::{
    Execution, Filter, Interest, New, NewFeedback, Origin, Outcome, Permission, Row, Stage, Timing,
    Wait,
};
use crate::{
    error::AppError,
    events::catalog,
    ops::{
        DenyReason, Idempotency, OpCall, OpError, OpKind, Operation, Perm, Registry, Target,
        Targeted, refs::IdRef,
    },
    work_item_commands::{
        AllocatedNumberMetadata, CommandActor, CreateWorkItemCommand, CreateWorkItemOutcome,
        NewTaskFields, create_work_item,
    },
};

pub fn register_ops(registry: &mut Registry) {
    registry
        .add::<OpportunityRecord>()
        .add::<OpportunityTeach>()
        .add::<OpportunityList>()
        .add::<OpportunityGet>()
        .add::<OpportunityUpdate>()
        .add::<OpportunityRespond>()
        .add::<OpportunityPromote>();
}

const MODULE: &str = "opportunities";
const MAX_TITLE: usize = 240;
const MAX_DETAIL: usize = 8000;
const MAX_WHY: usize = 2000;
const MAX_KIND: usize = 40;
const MAX_NOTE: usize = 2000;
const MAX_WAIT_NOTE: usize = 500;
const MAX_DATA_BYTES: usize = 8192;
/// Most feedback entries an opportunity's answer carries.
const FEEDBACK_SHOWN: i64 = 20;

fn invalid(field: &'static str, message: impl Into<Cow<'static, str>>) -> OpError {
    OpError::Invalid {
        field: Cow::Borrowed(field),
        message: message.into(),
    }
}

fn title_of(value: &str) -> Result<String, OpError> {
    let value = value.trim();
    if value.is_empty() || value.chars().count() > MAX_TITLE || value.chars().any(char::is_control)
    {
        return Err(invalid(
            "title",
            format!("Give it a title of 1 to {MAX_TITLE} characters, on one line."),
        ));
    }
    Ok(value.to_owned())
}

fn text_of(field: &'static str, value: &str, most: usize) -> Result<String, OpError> {
    if value.chars().count() > most {
        return Err(invalid(
            field,
            format!("{field} holds at most {most} characters."),
        ));
    }
    Ok(value.trim().to_owned())
}

fn kind_of(value: &str) -> Result<String, OpError> {
    let value = value.trim();
    if value.chars().count() > MAX_KIND || value.chars().any(char::is_control) {
        return Err(invalid(
            "kind",
            format!("A kind is a word or two, at most {MAX_KIND} characters."),
        ));
    }
    Ok(value.to_owned())
}

fn time_of(field: &'static str, value: &str) -> Result<Option<DateTime<Utc>>, OpError> {
    let value = value.trim();
    if value.is_empty() {
        return Ok(None);
    }
    DateTime::parse_from_rfc3339(value)
        .map(|time| Some(time.with_timezone(&Utc)))
        .map_err(|_| {
            invalid(
                field,
                "Give a time as RFC 3339, such as 2026-12-24T09:00:00Z.",
            )
        })
}

fn event_of(value: &str) -> Result<Option<String>, OpError> {
    let value = value.trim();
    if value.is_empty() {
        return Ok(None);
    }
    let good = value.len() <= 80
        && value
            .bytes()
            .all(|byte| byte.is_ascii_lowercase() || byte == b'_' || byte == b'.');
    if !good {
        return Err(invalid(
            "waitEvent",
            "Name an event type as the event list does, such as task.updated.",
        ));
    }
    Ok(Some(value.to_owned()))
}

fn confidence_of(value: f32) -> Result<f32, OpError> {
    if !(0.0..=1.0).contains(&value) {
        return Err(invalid("confidence", "Give confidence from 0 to 1."));
    }
    Ok(value)
}

fn data_of(value: serde_json::Value) -> Result<serde_json::Value, OpError> {
    let size = serde_json::to_vec(&value).map_or(usize::MAX, |bytes| bytes.len());
    if !value.is_object() || size > MAX_DATA_BYTES {
        return Err(data_too_big());
    }
    Ok(value)
}

/// `data` fits as the table measures it: the text of a jsonb has spaces
/// and written-out numbers, so it can be longer than what was sent.
async fn data_fits(
    connection: &mut PgConnection,
    data: Option<&serde_json::Value>,
) -> Result<(), OpError> {
    let Some(data) = data else {
        return Ok(());
    };
    let size = sqlx::query_scalar::<_, i32>("SELECT octet_length($1::jsonb::text)")
        .bind(data)
        .fetch_one(connection)
        .await
        .map_err(AppError::from)?;
    if usize::try_from(size).is_ok_and(|size| size <= MAX_DATA_BYTES) {
        Ok(())
    } else {
        Err(data_too_big())
    }
}

fn data_too_big() -> OpError {
    invalid(
        "data",
        "data is an object of at most 8 KB: keep anything bigger in a page and link it.",
    )
}

// What one is about, as written.
#[derive(Clone, Debug, Deserialize, Serialize, JsonSchema)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
#[schemars(rename = "OpportunityAboutInput")]
pub struct AboutInput {
    /// The kind of thing, such as message, task or page.
    pub kind: String,
    /// Its id, or a link to it.
    pub id: IdRef,
}

fn about_of(about: Option<AboutInput>) -> Result<Option<(String, Uuid)>, OpError> {
    let Some(about) = about else {
        return Ok(None);
    };
    let kind = about.kind.trim().to_ascii_lowercase();
    if kind.is_empty()
        || kind.len() > 40
        || !kind
            .bytes()
            .all(|byte| byte.is_ascii_lowercase() || byte == b'_')
    {
        return Err(invalid(
            "about",
            "Say what it is about with a kind such as message, task or page.",
        ));
    }
    Ok(Some((kind, about.id.id())))
}

/// An account in the space: "me", an id, or an @handle. Someone who isn't
/// in the space is refused, since they couldn't see it.
async fn account_in(
    connection: &mut PgConnection,
    space: Uuid,
    caller: Uuid,
    field: &'static str,
    written: &str,
) -> Result<Uuid, OpError> {
    let written = written.trim();
    if written.eq_ignore_ascii_case("me") {
        return Ok(caller);
    }
    let found = sqlx::query_scalar::<_, Uuid>(
        "SELECT membership.actor_id FROM project_memberships membership \
         JOIN actors actor ON actor.id = membership.actor_id AND actor.status = 'active' \
         WHERE membership.project_id = $1 AND membership.enabled \
           AND (membership.actor_id::text = $2 OR lower(membership.handle) = lower($3)) \
         LIMIT 1",
    )
    .bind(space)
    .bind(written)
    .bind(written.trim_start_matches('@'))
    .fetch_optional(&mut *connection)
    .await
    .map_err(AppError::from)?;
    found.ok_or_else(|| {
        invalid(
            field,
            "Name someone in this space: me, their @handle, or their id.",
        )
    })
}

/// Who a call about a private opportunity may be shown to, or None when
/// it is about none: the people of the one it changes (`id`), or of the one
/// it would write down. A review guard asks nobody else. A call that would
/// make a shared one private counts as private already.
pub(crate) async fn kept_to(
    connection: &mut PgConnection,
    space: Option<Uuid>,
    caller: Uuid,
    operation: &str,
    id: Option<Uuid>,
    input: &serde_json::Value,
) -> Result<Option<Vec<Uuid>>, AppError> {
    let asked = input.get("private").and_then(serde_json::Value::as_bool);
    if let Some(id) = id {
        let row = super::get(connection, id, caller).await?;
        return Ok(row
            .filter(|row| row.private || asked == Some(true))
            .map(|row| row.audience()));
    }
    let private = match operation {
        "opportunity_teach" => asked != Some(false),
        "opportunity_record" => asked == Some(true),
        _ => false,
    };
    if !private {
        return Ok(None);
    }
    let mut people = vec![caller];
    for field in ["holder", "forAccount"] {
        if let (Some(space), Some(written)) =
            (space, input.get(field).and_then(serde_json::Value::as_str))
        {
            // One it can't name is refused when the call runs.
            match account_in(connection, space, caller, field, written).await {
                Ok(account) => people.push(account),
                Err(OpError::Invalid { .. }) => {}
                Err(_) => return Err(AppError::Internal("naming a private opportunity's people")),
            }
        }
    }
    Ok(Some(people))
}

// One opportunity, as answered (field notes are plain comments: the
// public API document has a size budget).
#[derive(Debug, Serialize, JsonSchema)]
#[serde(rename_all = "camelCase")]
pub struct OpportunityView {
    #[schemars(with = "String")]
    pub id: Uuid,
    #[schemars(with = "String")]
    pub space_id: Uuid,
    pub title: String,
    pub detail: String,
    pub why: String,
    pub kind: String,
    pub origin: Origin,
    pub stage: Stage,
    // Closed: dismissed, done, promoted or expired.
    pub closed: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub confidence: Option<f32>,
    // Whose agenda it is on.
    #[serde(skip_serializing_if = "Option::is_none")]
    #[schemars(with = "Option<String>")]
    pub holder_id: Option<Uuid>,
    // Who it is for.
    #[serde(skip_serializing_if = "Option::is_none")]
    #[schemars(with = "Option<String>")]
    pub for_account_id: Option<Uuid>,
    pub private: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub about: Option<AboutView>,
    // What it waits for; missing when nothing.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub wait: Option<WaitView>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub expires_at: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub outcome: Option<Outcome>,
    pub outcome_note: String,
    // The task it became.
    #[serde(skip_serializing_if = "Option::is_none")]
    #[schemars(with = "Option<String>")]
    pub task_id: Option<Uuid>,
    #[schemars(with = "serde_json::Map<String, serde_json::Value>")]
    pub data: serde_json::Value,
    pub version: i64,
    #[schemars(with = "String")]
    pub created_by: Uuid,
    pub created_at: String,
    pub updated_at: String,
    // Feedback, newest first (opportunity_get only).
    #[serde(skip_serializing_if = "Option::is_none")]
    pub feedback: Option<Vec<FeedbackView>>,
}

#[derive(Debug, Serialize, JsonSchema)]
#[serde(rename_all = "camelCase")]
#[schemars(rename = "OpportunityAbout")]
pub struct AboutView {
    pub kind: String,
    #[schemars(with = "String")]
    pub id: Uuid,
}

#[derive(Debug, Serialize, JsonSchema)]
#[serde(rename_all = "camelCase")]
#[schemars(rename = "OpportunityWait")]
pub struct WaitView {
    // When the server wakes it (opportunity.due to its holder).
    #[serde(skip_serializing_if = "Option::is_none")]
    pub until: Option<String>,
    // An event type its holder watches for.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub event: Option<String>,
    // A thing its holder watches.
    #[serde(skip_serializing_if = "Option::is_none")]
    #[schemars(with = "Option<String>")]
    pub thing_id: Option<Uuid>,
    pub note: String,
}

#[derive(Debug, Serialize, JsonSchema)]
#[serde(rename_all = "camelCase")]
#[schemars(rename = "OpportunityFeedback")]
pub struct FeedbackView {
    #[schemars(with = "String")]
    pub id: Uuid,
    #[schemars(with = "String")]
    pub by: Uuid,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub interest: Option<Interest>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub timing: Option<Timing>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub execution: Option<Execution>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub permission: Option<Permission>,
    pub note: String,
    pub created_at: String,
}

fn view(row: Row) -> OpportunityView {
    let stage = row.stage();
    let wait = (row.wait_until.is_some()
        || row.wait_event.is_some()
        || row.wait_thing_id.is_some()
        || !row.wait_note.is_empty())
    .then(|| WaitView {
        until: row.wait_until.map(|time| time.to_rfc3339()),
        event: row.wait_event.clone(),
        thing_id: row.wait_thing_id,
        note: row.wait_note.clone(),
    });
    OpportunityView {
        id: row.id,
        space_id: row.space_id,
        title: row.title,
        detail: row.detail,
        why: row.why,
        kind: row.kind,
        origin: if row.origin == "taught" {
            Origin::Taught
        } else {
            Origin::Noticed
        },
        stage,
        closed: stage.closed(),
        confidence: row.confidence,
        holder_id: row.holder_account_id,
        for_account_id: row.for_account_id,
        private: row.private,
        about: row
            .about_kind
            .zip(row.about_id)
            .map(|(kind, id)| AboutView { kind, id }),
        wait,
        expires_at: row.expires_at.map(|time| time.to_rfc3339()),
        outcome: row.outcome.as_deref().and_then(|outcome| match outcome {
            "worked" => Some(Outcome::Worked),
            "partly" => Some(Outcome::Partly),
            "did_not_work" => Some(Outcome::DidNotWork),
            "unknown" => Some(Outcome::Unknown),
            _ => None,
        }),
        outcome_note: row.outcome_note,
        task_id: row.task_id,
        data: row.data,
        version: row.version,
        created_by: row.created_by_actor_id,
        created_at: row.created_at.to_rfc3339(),
        updated_at: row.updated_at.to_rfc3339(),
        feedback: None,
    }
}

fn feedback_view(row: super::FeedbackRow) -> FeedbackView {
    FeedbackView {
        id: row.id,
        by: row.actor_id,
        interest: row.interest.as_deref().and_then(Interest::parse),
        timing: row.timing.as_deref().and_then(Timing::parse),
        execution: row.execution.as_deref().and_then(Execution::parse),
        permission: row.permission.as_deref().and_then(Permission::parse),
        note: row.note,
        created_at: row.created_at.to_rfc3339(),
    }
}

async fn read_back(connection: &mut PgConnection, id: Uuid, viewer: Uuid) -> Result<Row, OpError> {
    super::get(connection, id, viewer)
        .await?
        .ok_or(OpError::Unavailable)
}

/// The opportunity the call is about, locked, as the caller may see it.
async fn locked(call: &mut OpCall<'_>, id: Uuid) -> Result<Row, OpError> {
    let viewer = call.account_id();
    let tx = call.tx().await?;
    super::lock(tx, id, viewer)
        .await?
        .ok_or(OpError::not_found("That opportunity"))
}

fn check_version(row: &Row, expected: Option<i64>) -> Result<(), OpError> {
    match expected {
        Some(expected) if expected != row.version => Err(AppError::VersionConflict {
            resource: "opportunity",
            current_version: row.version,
        }
        .into()),
        _ => Ok(()),
    }
}

// ---------------------------------------------------------------------------
// opportunity_record

pub struct OpportunityRecord;

#[derive(Debug, Deserialize, Serialize, JsonSchema)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct OpportunityRecordInput {
    /// The space it belongs to: its id, link or key.
    #[serde(alias = "projectId")]
    pub space_id: IdRef,
    /// What might be worth doing, in one line.
    pub title: String,
    /// What was seen.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub detail: Option<String>,
    /// Why it might matter.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub why: Option<String>,
    /// A category of your own, such as fix, follow_up or idea.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub kind: Option<String>,
    /// Where it starts (default noticed).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub stage: Option<Stage>,
    /// How sure you are, 0 to 1.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub confidence: Option<f32>,
    /// Whose agenda it is on: me, an @handle or an id in the space.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub holder: Option<String>,
    /// Who it is for: me, an @handle or an id in the space.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub for_account: Option<String>,
    /// Kept from the rest of the space.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub private: Option<bool>,
    /// What it is about.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub about: Option<AboutInput>,
    /// Wait until then (RFC 3339): its holder hears opportunity.due.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub wait_until: Option<String>,
    /// An event type its holder watches for.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub wait_event: Option<String>,
    /// A thing its holder watches.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub wait_thing_id: Option<IdRef>,
    /// What it waits for, in words.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub wait_note: Option<String>,
    /// When it expires (RFC 3339).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub expires_at: Option<String>,
    /// Anything else to keep with it: an object of at most 8 KB.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[schemars(with = "Option<serde_json::Map<String, serde_json::Value>>")]
    pub data: Option<serde_json::Value>,
}

impl Targeted for OpportunityRecordInput {
    fn target(&self) -> Target {
        Target::Space(self.space_id.id())
    }
}

impl Operation for OpportunityRecord {
    const NAME: &'static str = "opportunity_record";
    const KIND: OpKind = OpKind::Create;
    const MODULE: &'static str = MODULE;
    const PERMISSION: Option<Perm> = Some(Perm::TasksSuggest);
    const IDEMPOTENCY: Idempotency = Idempotency::Dispatcher;
    const TITLE: &'static str = "Record an opportunity";
    const DESCRIPTION: &'static str = "Write down something that might be worth doing, lighter \
        than a task: what was seen, why it matters, whose agenda it is on, what it waits for \
        and when it expires.";
    const EMITS: &'static [&'static str] = &["opportunity.recorded"];

    type Input = OpportunityRecordInput;
    type Output = OpportunityView;

    async fn run(
        call: &mut OpCall<'_>,
        input: OpportunityRecordInput,
    ) -> Result<OpportunityView, OpError> {
        let stage = input.stage.unwrap_or(Stage::Noticed);
        if !stage.settable() {
            return Err(invalid(
                "stage",
                "Start it noticed, checked, revisit, investigating, suggested, done or \
                 dismissed: opportunity_promote makes one a task.",
            ));
        }
        let new = new_of(
            call,
            Fields {
                title: input.title,
                detail: input.detail,
                why: input.why,
                kind: input.kind,
                about: input.about,
                holder: input.holder,
                for_account: input.for_account,
            },
            Origin::Noticed,
            stage,
            input.private.unwrap_or(false),
        )
        .await?;
        let new = New {
            confidence: input.confidence.map(confidence_of).transpose()?,
            wait: Wait {
                until: time_of("waitUntil", input.wait_until.as_deref().unwrap_or_default())?,
                event: event_of(input.wait_event.as_deref().unwrap_or_default())?,
                thing_id: input.wait_thing_id.map(IdRef::id),
                note: text_of(
                    "waitNote",
                    input.wait_note.as_deref().unwrap_or_default(),
                    MAX_WAIT_NOTE,
                )?,
            },
            expires_at: time_of("expiresAt", input.expires_at.as_deref().unwrap_or_default())?,
            data: input.data.map(data_of).transpose()?.unwrap_or(json!({})),
            ..new
        };
        let viewer = call.account_id();
        let tx = call.tx().await?;
        data_fits(tx, Some(&new.data)).await?;
        super::insert(tx, &new).await?;
        let row = read_back(tx, new.id, viewer).await?;
        super::announce(tx, &row, &catalog::OPPORTUNITY_RECORDED, &[], Some(viewer)).await?;
        call.audit_target("opportunity", row.id, json!({ "stage": row.stage }));
        Ok(view(row))
    }
}

/// What record and teach share.
struct Fields {
    title: String,
    detail: Option<String>,
    why: Option<String>,
    kind: Option<String>,
    about: Option<AboutInput>,
    holder: Option<String>,
    for_account: Option<String>,
}

async fn new_of(
    call: &mut OpCall<'_>,
    fields: Fields,
    origin: Origin,
    stage: Stage,
    private: bool,
) -> Result<New, OpError> {
    let space_id = call.ctx.space_id.ok_or(OpError::Unavailable)?;
    let workspace_id = call.ctx.workspace_id;
    let caller = call.account_id();
    let title = title_of(&fields.title)?;
    let detail = text_of(
        "detail",
        fields.detail.as_deref().unwrap_or_default(),
        MAX_DETAIL,
    )?;
    let why = text_of("why", fields.why.as_deref().unwrap_or_default(), MAX_WHY)?;
    let kind = kind_of(fields.kind.as_deref().unwrap_or_default())?;
    let about = about_of(fields.about)?;
    let tx = call.tx().await?;
    let holder = match fields.holder.as_deref() {
        Some(holder) => Some(account_in(tx, space_id, caller, "holder", holder).await?),
        None => None,
    };
    let for_account = match fields.for_account.as_deref() {
        Some(account) => Some(account_in(tx, space_id, caller, "forAccount", account).await?),
        None => None,
    };
    Ok(New {
        id: Uuid::now_v7(),
        workspace_id,
        space_id,
        title,
        detail,
        why,
        kind,
        origin,
        stage,
        confidence: None,
        holder,
        for_account,
        private,
        about,
        wait: Wait::default(),
        expires_at: None,
        data: json!({}),
        created_by: caller,
    })
}

// ---------------------------------------------------------------------------
// opportunity_teach

pub struct OpportunityTeach;

#[derive(Debug, Deserialize, Serialize, JsonSchema)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct OpportunityTeachInput {
    /// The space it belongs to: its id, link or key.
    #[serde(alias = "projectId")]
    pub space_id: IdRef,
    /// Who you are teaching: an @handle or id in the space.
    pub holder: String,
    /// What they missed, in one line.
    pub title: String,
    /// More of what you mean.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub detail: Option<String>,
    /// Why it matters to you: what they should learn from it.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub why: Option<String>,
    /// A category of your own.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub kind: Option<String>,
    /// What it is about.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub about: Option<AboutInput>,
    /// What they may do with ones like it next time.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub permission: Option<Permission>,
    /// false shares it with the space; by default only you and them.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub private: Option<bool>,
}

impl Targeted for OpportunityTeachInput {
    fn target(&self) -> Target {
        Target::Space(self.space_id.id())
    }
}

impl Operation for OpportunityTeach {
    const NAME: &'static str = "opportunity_teach";
    const KIND: OpKind = OpKind::Create;
    const MODULE: &'static str = MODULE;
    const PERMISSION: Option<Perm> = Some(Perm::TasksSuggest);
    const IDEMPOTENCY: Idempotency = Idempotency::Dispatcher;
    const TITLE: &'static str = "Teach with an opportunity";
    const DESCRIPTION: &'static str = "Write down something you wish someone had noticed or \
        suggested: it goes on their agenda as an example to learn from, and they hear \
        opportunity.taught.";
    const EMITS: &'static [&'static str] = &[
        "opportunity.recorded",
        "opportunity.taught",
        "opportunity.responded",
    ];

    type Input = OpportunityTeachInput;
    type Output = OpportunityView;

    async fn run(
        call: &mut OpCall<'_>,
        input: OpportunityTeachInput,
    ) -> Result<OpportunityView, OpError> {
        let new = new_of(
            call,
            Fields {
                title: input.title,
                detail: input.detail,
                why: input.why,
                kind: input.kind,
                about: input.about,
                holder: Some(input.holder),
                for_account: Some("me".to_owned()),
            },
            Origin::Taught,
            Stage::Noticed,
            input.private.unwrap_or(true),
        )
        .await?;
        let viewer = call.account_id();
        let tx = call.tx().await?;
        super::insert(tx, &new).await?;
        let row = read_back(tx, new.id, viewer).await?;
        super::announce(tx, &row, &catalog::OPPORTUNITY_RECORDED, &[], Some(viewer)).await?;
        super::address(tx, &row, &catalog::OPPORTUNITY_TAUGHT, Some(viewer)).await?;
        if let Some(permission) = input.permission {
            let feedback = NewFeedback {
                permission: Some(permission),
                ..NewFeedback::default()
            };
            super::insert_feedback(tx, &row, viewer, &feedback).await?;
            super::announce(
                tx,
                &row,
                &catalog::OPPORTUNITY_RESPONDED,
                &["permission"],
                Some(viewer),
            )
            .await?;
        }
        call.audit_target("opportunity", row.id, json!({ "origin": "taught" }));
        Ok(view(row))
    }
}

// ---------------------------------------------------------------------------
// opportunity_list

pub struct OpportunityList;

#[derive(Debug, Deserialize, Serialize, JsonSchema)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct OpportunityListInput {
    /// The space: its id, link or key.
    #[serde(alias = "projectId")]
    pub space_id: IdRef,
    /// Only these stages.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub stages: Vec<Stage>,
    /// Only those on this agenda: me, an @handle or an id.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub holder: Option<String>,
    /// Only those for this account: me, an @handle or an id.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub for_account: Option<String>,
    /// Only noticed ones, or only taught ones.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub origin: Option<Origin>,
    /// Include closed ones.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub include_closed: bool,
    /// Only ones not waiting.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub ready: bool,
    /// How many (default 50, at most 200).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub limit: Option<u16>,
    /// nextCursor from the previous page.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub cursor: Option<String>,
}

impl Targeted for OpportunityListInput {
    fn target(&self) -> Target {
        Target::Space(self.space_id.id())
    }
}

#[derive(Debug, Serialize, JsonSchema)]
#[serde(rename_all = "camelCase")]
pub struct OpportunityListOutput {
    pub opportunities: Vec<OpportunityView>,
    /// Pass it as cursor for the rest; missing when this is the end.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub next_cursor: Option<String>,
}

impl Operation for OpportunityList {
    const NAME: &'static str = "opportunity_list";
    const KIND: OpKind = OpKind::Query;
    const MODULE: &'static str = MODULE;
    const PERMISSION: Option<Perm> = Some(Perm::TasksView);
    const IDEMPOTENCY: Idempotency = Idempotency::None;
    const TITLE: &'static str = "List opportunities";
    const DESCRIPTION: &'static str = "List a space's open opportunities, most recently changed \
        first.";

    type Input = OpportunityListInput;
    type Output = OpportunityListOutput;

    async fn run(
        call: &mut OpCall<'_>,
        input: OpportunityListInput,
    ) -> Result<OpportunityListOutput, OpError> {
        let paging = crate::mcp::common::Paging::from(
            input.cursor.as_deref(),
            i64::from(input.limit.unwrap_or(50).clamp(1, 200)),
        )
        .ok_or_else(|| invalid("cursor", crate::mcp::common::CURSOR_MESSAGE))?;
        let space_id = input.space_id.id();
        let viewer = call.account_id();
        let tx = call.tx().await?;
        let holder = match input.holder.as_deref() {
            Some(holder) => Some(account_in(tx, space_id, viewer, "holder", holder).await?),
            None => None,
        };
        let for_account = match input.for_account.as_deref() {
            Some(account) => Some(account_in(tx, space_id, viewer, "forAccount", account).await?),
            None => None,
        };
        let filter = Filter {
            space_id,
            stages: input
                .stages
                .iter()
                .map(|stage| stage.key().to_owned())
                .collect(),
            holder,
            for_account,
            origin: input.origin.map(|origin| origin.key().to_owned()),
            include_closed: input.include_closed,
            ready_only: input.ready,
        };
        let bound = crate::replies::asker::read_bound(tx, viewer).await?;
        let rows = super::list(tx, viewer, bound, &filter, paging.fetch(), paging.offset).await?;
        let (rows, next_cursor) = paging.page(rows);
        Ok(OpportunityListOutput {
            opportunities: rows.into_iter().map(view).collect(),
            next_cursor,
        })
    }
}

// ---------------------------------------------------------------------------
// opportunity_get

pub struct OpportunityGet;

#[derive(Debug, Deserialize, Serialize, JsonSchema)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct OpportunityRefInput {
    /// The opportunity: its id.
    pub opportunity_id: IdRef,
}

impl Targeted for OpportunityRefInput {
    fn target(&self) -> Target {
        Target::thing("opportunity", self.opportunity_id.id())
    }
}

impl Operation for OpportunityGet {
    const NAME: &'static str = "opportunity_get";
    const KIND: OpKind = OpKind::Describe;
    const MODULE: &'static str = MODULE;
    const PERMISSION: Option<Perm> = Some(Perm::TasksView);
    const IDEMPOTENCY: Idempotency = Idempotency::None;
    const TITLE: &'static str = "Get an opportunity";
    const DESCRIPTION: &'static str = "Read one opportunity with its feedback, newest first.";

    type Input = OpportunityRefInput;
    type Output = OpportunityView;

    async fn run(
        call: &mut OpCall<'_>,
        input: OpportunityRefInput,
    ) -> Result<OpportunityView, OpError> {
        let viewer = call.account_id();
        let tx = call.tx().await?;
        let row = super::get(tx, input.opportunity_id.id(), viewer)
            .await?
            .ok_or(OpError::not_found("That opportunity"))?;
        let feedback = super::feedback_of(tx, row.id, FEEDBACK_SHOWN).await?;
        let mut answer = view(row);
        answer.feedback = Some(feedback.into_iter().map(feedback_view).collect());
        Ok(answer)
    }
}

// ---------------------------------------------------------------------------
// opportunity_update

pub struct OpportunityUpdate;

#[derive(Debug, Deserialize, Serialize, JsonSchema)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct OpportunityUpdateInput {
    /// The opportunity: its id.
    pub opportunity_id: IdRef,
    /// The version you last read; a change made since is refused.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub expected_version: Option<i64>,
    /// Move it; a closed one can be opened again.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub stage: Option<Stage>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub title: Option<String>,
    /// What was seen.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub detail: Option<String>,
    /// Why it might matter.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub why: Option<String>,
    /// A category of your own, such as fix, follow_up or idea.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub kind: Option<String>,
    /// How sure you are, 0 to 1.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub confidence: Option<f32>,
    /// Move it to another agenda: me, an @handle or an id; "none" takes it
    /// off every agenda.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub holder: Option<String>,
    /// Kept from the rest of the space. Only who wrote it down and who it
    /// is for may change this.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub private: Option<bool>,
    /// RFC 3339; "" stops waiting on a time.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub wait_until: Option<String>,
    /// An event type; "" clears it.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub wait_event: Option<String>,
    /// A thing's id; "" clears it.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub wait_thing_id: Option<String>,
    /// "" clears it.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub wait_note: Option<String>,
    /// RFC 3339; "" keeps it from expiring.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub expires_at: Option<String>,
    /// How it went.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub outcome: Option<Outcome>,
    /// How it went, in words.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub outcome_note: Option<String>,
    /// Replaces what is kept with it: an object of at most 8 KB.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[schemars(with = "Option<serde_json::Map<String, serde_json::Value>>")]
    pub data: Option<serde_json::Value>,
}

impl Targeted for OpportunityUpdateInput {
    fn target(&self) -> Target {
        Target::thing("opportunity", self.opportunity_id.id())
    }
}

impl Operation for OpportunityUpdate {
    const NAME: &'static str = "opportunity_update";
    const KIND: OpKind = OpKind::Change;
    const MODULE: &'static str = MODULE;
    const PERMISSION: Option<Perm> = Some(Perm::TasksSuggest);
    const IDEMPOTENCY: Idempotency = Idempotency::Dispatcher;
    const TITLE: &'static str = "Change an opportunity";
    const DESCRIPTION: &'static str = "Move an opportunity on, change what it waits for or when \
        it expires, hand it to another agenda, or say how it went.";
    const EMITS: &'static [&'static str] = &["opportunity.updated"];

    type Input = OpportunityUpdateInput;
    type Output = OpportunityView;

    async fn run(
        call: &mut OpCall<'_>,
        input: OpportunityUpdateInput,
    ) -> Result<OpportunityView, OpError> {
        if input.stage.is_some_and(|stage| !stage.settable()) {
            return Err(invalid(
                "stage",
                "opportunity_promote makes one a task, and the server expires ones whose time \
                 ran out: move it to another stage.",
            ));
        }
        let title = input.title.as_deref().map(title_of).transpose()?;
        let detail = input
            .detail
            .as_deref()
            .map(|value| text_of("detail", value, MAX_DETAIL))
            .transpose()?;
        let why = input
            .why
            .as_deref()
            .map(|value| text_of("why", value, MAX_WHY))
            .transpose()?;
        let kind = input.kind.as_deref().map(kind_of).transpose()?;
        let confidence = input.confidence.map(confidence_of).transpose()?;
        let wait_until = input
            .wait_until
            .as_deref()
            .map(|value| time_of("waitUntil", value))
            .transpose()?;
        let wait_event = input.wait_event.as_deref().map(event_of).transpose()?;
        let wait_thing = input
            .wait_thing_id
            .as_deref()
            .map(|value| match value.trim() {
                "" => Ok(None),
                written => crate::ops::refs::parse_id(written)
                    .map(Some)
                    .ok_or_else(|| invalid("waitThingId", "Give the thing's id.")),
            })
            .transpose()?;
        let wait_note = input
            .wait_note
            .as_deref()
            .map(|value| text_of("waitNote", value, MAX_WAIT_NOTE))
            .transpose()?;
        let expires_at = input
            .expires_at
            .as_deref()
            .map(|value| time_of("expiresAt", value))
            .transpose()?;
        let outcome_note = input
            .outcome_note
            .as_deref()
            .map(|value| text_of("outcomeNote", value, MAX_NOTE))
            .transpose()?;
        let data = input.data.map(data_of).transpose()?;
        let current = locked(call, input.opportunity_id.id()).await?;
        check_version(&current, input.expected_version)?;
        let viewer = call.account_id();
        // Anyone who changes tasks here may move a shared one on, but not
        // hide it from everybody else. Its holder alone isn't enough: anyone
        // may put it on their own agenda first.
        if input
            .private
            .is_some_and(|private| private != current.private)
            && current.created_by_actor_id != viewer
            && current.for_account_id != Some(viewer)
        {
            return Err(OpError::Denied {
                reason: DenyReason::Rule,
                message: Cow::Borrowed(
                    "Only who wrote it down and who it is for choose whether it is private.",
                ),
            });
        }
        let space = current.space_id;
        let tx = call.tx().await?;
        data_fits(tx, data.as_ref()).await?;
        let holder = match input.holder.as_deref().map(str::trim) {
            Some(none) if none.eq_ignore_ascii_case("none") => Some(None),
            Some(holder) => Some(Some(account_in(tx, space, viewer, "holder", holder).await?)),
            None => None,
        };
        let mut changes: Vec<&str> = Vec::new();
        for (given, key) in [
            (input.stage.is_some(), "stage"),
            (title.is_some(), "title"),
            (detail.is_some(), "detail"),
            (why.is_some(), "why"),
            (kind.is_some(), "kind"),
            (confidence.is_some(), "confidence"),
            (holder.is_some(), "holder"),
            (input.private.is_some(), "private"),
            (wait_until.is_some(), "waitUntil"),
            (wait_event.is_some(), "waitEvent"),
            (wait_thing.is_some(), "waitThingId"),
            (wait_note.is_some(), "waitNote"),
            (expires_at.is_some(), "expiresAt"),
            (input.outcome.is_some(), "outcome"),
            (outcome_note.is_some(), "outcomeNote"),
            (data.is_some(), "data"),
        ] {
            if given {
                changes.push(key);
            }
        }
        if changes.is_empty() {
            return Err(invalid("stage", "Say what to change."));
        }
        let before = super::audiences(&current);
        // Opened again: a wait or an expiry already past is over, or the
        // next round of the sweep would close it once more.
        let reopened =
            current.closed_at.is_some() && input.stage.is_some_and(|stage| !stage.closed());
        sqlx::query(
            "UPDATE opportunities SET \
                 stage = COALESCE($2, stage), \
                 closed_at = CASE WHEN $2 IS NULL THEN closed_at \
                                  WHEN $3 THEN COALESCE(closed_at, now()) ELSE NULL END, \
                 title = COALESCE($4, title), detail = COALESCE($5, detail), \
                 why = COALESCE($6, why), kind = COALESCE($7, kind), \
                 confidence = COALESCE($8, confidence), \
                 holder_account_id = CASE WHEN $9 THEN $10 ELSE holder_account_id END, \
                 private = COALESCE($11, private), \
                 wait_until = CASE WHEN $12 THEN $13 \
                                   WHEN $24 AND wait_until <= now() THEN NULL \
                                   ELSE wait_until END, \
                 wait_event = CASE WHEN $14 THEN $15 ELSE wait_event END, \
                 wait_thing_id = CASE WHEN $16 THEN $17 ELSE wait_thing_id END, \
                 wait_note = COALESCE($18, wait_note), \
                 expires_at = CASE WHEN $19 THEN $20 \
                                   WHEN $24 AND expires_at <= now() THEN NULL \
                                   ELSE expires_at END, \
                 outcome = COALESCE($21, outcome), \
                 outcome_note = COALESCE($22, outcome_note), \
                 data = COALESCE($23, data), \
                 version = version + 1, updated_at = now() \
             WHERE id = $1",
        )
        .bind(current.id)
        .bind(input.stage.map(Stage::key))
        .bind(input.stage.is_some_and(Stage::closed))
        .bind(title)
        .bind(detail)
        .bind(why)
        .bind(kind)
        .bind(confidence)
        .bind(holder.is_some())
        .bind(holder.flatten())
        .bind(input.private)
        .bind(wait_until.is_some())
        .bind(wait_until.flatten())
        .bind(wait_event.is_some())
        .bind(wait_event.flatten())
        .bind(wait_thing.is_some())
        .bind(wait_thing.flatten())
        .bind(wait_note)
        .bind(expires_at.is_some())
        .bind(expires_at.flatten())
        .bind(input.outcome.map(Outcome::key))
        .bind(outcome_note)
        .bind(data)
        .bind(reopened)
        .execute(&mut **tx)
        .await
        .map_err(AppError::from)?;
        // The updater may have taken it out of their own sight (moved a
        // private one to someone else's agenda): read it back as written.
        let row = sqlx::query_as::<_, Row>(&format!(
            "SELECT {} FROM opportunities o WHERE o.id = $1",
            super::COLUMNS
        ))
        .bind(current.id)
        .fetch_one(&mut **tx)
        .await
        .map_err(AppError::from)?;
        // Who could see it before and can't now (it was made private, or
        // moved off their agenda) hears that it changed too.
        super::announce_to(
            tx,
            &row,
            &catalog::OPPORTUNITY_UPDATED,
            &changes,
            Some(viewer),
            &before,
        )
        .await?;
        call.audit_target(
            "opportunity",
            row.id,
            json!({ "changes": changes, "stage": row.stage }),
        );
        Ok(view(row))
    }
}

// ---------------------------------------------------------------------------
// opportunity_respond

pub struct OpportunityRespond;

#[derive(Debug, Deserialize, Serialize, JsonSchema)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct OpportunityRespondInput {
    /// The opportunity: its id.
    pub opportunity_id: IdRef,
    /// Was it worth noticing: yes, maybe or no.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub interest: Option<Interest>,
    /// Did it come at the right time: right, too_early or too_late.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub timing: Option<Timing>,
    /// Was it done well: good, okay or poor.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub execution: Option<Execution>,
    /// What its holder may do with ones like it next time: just_do,
    /// tell_me, ask_first or never.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub permission: Option<Permission>,
    /// Anything else, in words.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub note: Option<String>,
}

impl Targeted for OpportunityRespondInput {
    fn target(&self) -> Target {
        Target::thing("opportunity", self.opportunity_id.id())
    }
}

impl Operation for OpportunityRespond {
    const NAME: &'static str = "opportunity_respond";
    const KIND: OpKind = OpKind::Change;
    const MODULE: &'static str = MODULE;
    const PERMISSION: Option<Perm> = Some(Perm::TasksSuggest);
    const IDEMPOTENCY: Idempotency = Idempotency::Dispatcher;
    const TITLE: &'static str = "Give feedback on an opportunity";
    const DESCRIPTION: &'static str = "Say how an opportunity landed: interest, timing, \
        execution and permission, any of them, plus a note. Its holder hears \
        opportunity.responded.";
    const EMITS: &'static [&'static str] = &["opportunity.responded"];

    type Input = OpportunityRespondInput;
    type Output = OpportunityView;

    async fn run(
        call: &mut OpCall<'_>,
        input: OpportunityRespondInput,
    ) -> Result<OpportunityView, OpError> {
        let feedback = NewFeedback {
            interest: input.interest,
            timing: input.timing,
            execution: input.execution,
            permission: input.permission,
            note: text_of("note", input.note.as_deref().unwrap_or_default(), MAX_NOTE)?,
        };
        if feedback.is_empty() {
            return Err(invalid(
                "interest",
                "Give at least one of interest, timing, execution, permission or a note.",
            ));
        }
        let row = locked(call, input.opportunity_id.id()).await?;
        let viewer = call.account_id();
        let tx = call.tx().await?;
        let id = super::insert_feedback(tx, &row, viewer, &feedback).await?;
        let parts: Vec<&str> = [
            (feedback.interest.is_some(), "interest"),
            (feedback.timing.is_some(), "timing"),
            (feedback.execution.is_some(), "execution"),
            (feedback.permission.is_some(), "permission"),
            (!feedback.note.is_empty(), "note"),
        ]
        .into_iter()
        .filter_map(|(given, key)| given.then_some(key))
        .collect();
        super::announce(
            tx,
            &row,
            &catalog::OPPORTUNITY_RESPONDED,
            &parts,
            Some(viewer),
        )
        .await?;
        let rows = super::feedback_of(tx, row.id, FEEDBACK_SHOWN).await?;
        call.audit_target("opportunity", row.id, json!({ "feedbackId": id }));
        let mut answer = view(row);
        answer.feedback = Some(rows.into_iter().map(feedback_view).collect());
        Ok(answer)
    }
}

// ---------------------------------------------------------------------------
// opportunity_promote

pub struct OpportunityPromote;

#[derive(Debug, Deserialize, Serialize, JsonSchema)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct OpportunityPromoteInput {
    /// The opportunity: its id.
    pub opportunity_id: IdRef,
    /// The task's title; left out, the opportunity's.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub title: Option<String>,
    /// The task's description; left out, the opportunity's detail and why.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub description: Option<String>,
}

impl Targeted for OpportunityPromoteInput {
    fn target(&self) -> Target {
        Target::thing("opportunity", self.opportunity_id.id())
    }
}

#[derive(Debug, Serialize, JsonSchema)]
#[serde(rename_all = "camelCase")]
#[schemars(rename = "OpportunityPromoted")]
pub struct Promoted {
    pub opportunity: OpportunityView,
    #[schemars(with = "String")]
    pub task_id: Uuid,
    // The task's key, such as AWD-12.
    pub task_key: String,
}

impl Operation for OpportunityPromote {
    const NAME: &'static str = "opportunity_promote";
    const KIND: OpKind = OpKind::Create;
    const MODULE: &'static str = MODULE;
    const PERMISSION: Option<Perm> = Some(Perm::TasksCreate);
    const IDEMPOTENCY: Idempotency = Idempotency::Dispatcher;
    const TITLE: &'static str = "Make a task of an opportunity";
    const DESCRIPTION: &'static str = "Make a task from the opportunity, link the two, and close \
        it as promoted. Everyone in the space sees the task, a private one's too.";
    const EMITS: &'static [&'static str] = &["task.created", "opportunity.updated"];

    type Input = OpportunityPromoteInput;
    type Output = Promoted;

    async fn run(
        call: &mut OpCall<'_>,
        input: OpportunityPromoteInput,
    ) -> Result<Promoted, OpError> {
        let current = locked(call, input.opportunity_id.id()).await?;
        if current.task_id.is_some() {
            return Err(OpError::Conflict {
                reason: crate::ops::error::ConflictReason::State { code: "promoted" },
                message: Cow::Borrowed("It is already a task."),
                current: None,
            });
        }
        let title = match input.title.as_deref() {
            Some(title) => title_of(title)?,
            None => current.title.clone(),
        };
        let description = match input.description {
            Some(description) => text_of("description", &description, MAX_DETAIL)?,
            None => [current.detail.as_str(), current.why.as_str()]
                .into_iter()
                .filter(|part| !part.is_empty())
                .collect::<Vec<_>>()
                .join("\n\n"),
        };
        let actor = CommandActor::from(call.ctx);
        let viewer = call.account_id();
        let tx = call.tx().await?;
        let outcome = create_work_item(
            tx,
            &actor,
            CreateWorkItemCommand {
                collection_id: None,
                field_values: None,
                title: &title,
                description: &description,
                type_id: None,
                status_id: None,
                priority: "no_priority",
                assignee_actor_id: None,
                parent_work_item_id: None,
                label_ids: &[],
                acceptance_criteria: &[],
                board_placement: None,
                fields: NewTaskFields::default(),
                activity_summary: "Task created",
                activity_metadata: json!({ "opportunityId": current.id }),
                activity_number_metadata: AllocatedNumberMetadata::Omit,
                audit_action: "work_item.created",
                audit_metadata: json!({ "opportunityId": current.id }),
            },
        )
        .await?;
        let CreateWorkItemOutcome::Created {
            work_item_id,
            number,
            ..
        } = outcome
        else {
            return Err(AppError::Internal("an opportunity's task was refused").into());
        };
        sqlx::query(
            "UPDATE opportunities SET task_id = $2, stage = 'promoted', \
                 closed_at = COALESCE(closed_at, now()), wait_until = NULL, \
                 version = version + 1, updated_at = now() \
             WHERE id = $1",
        )
        .bind(current.id)
        .bind(work_item_id)
        .execute(&mut **tx)
        .await
        .map_err(AppError::from)?;
        let row = read_back(tx, current.id, viewer).await?;
        super::announce(
            tx,
            &row,
            &catalog::OPPORTUNITY_UPDATED,
            &["stage", "task"],
            Some(viewer),
        )
        .await?;
        let project_key =
            sqlx::query_scalar::<_, String>("SELECT project_key FROM projects WHERE id = $1")
                .bind(row.space_id)
                .fetch_one(&mut **tx)
                .await
                .map_err(AppError::from)?;
        call.audit_target("opportunity", row.id, json!({ "taskId": work_item_id }));
        Ok(Promoted {
            opportunity: view(row),
            task_id: work_item_id,
            task_key: format!("{project_key}-{number}"),
        })
    }
}
