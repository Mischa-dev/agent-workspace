//! AWD-231: a task drafted from someone's own words, on the workspace's
//! model (the gateway AWD-57 shares with the assistant). `task_draft` makes
//! nothing: it answers a title, description, criteria, type, priority and
//! labels for the person to change or throw away before they create the
//! task themselves.
//!
//! The model sees the words, the space's name, its types, labels and
//! priorities, and recent task titles there (so the draft reads like the
//! space's own tasks): only what anyone who may create a task there already
//! sees. Names it answers that the space doesn't have are dropped. Nothing
//! is stored but the call's usage row, which holds no text.

use rmcp::schemars::{self, JsonSchema};
use serde::{Deserialize, Serialize};
use serde_json::json;
use uuid::Uuid;

use super::{
    gateway::{self, AiError, Scope, Tier},
    prompts,
};
use crate::{
    error::AppError,
    ops::{
        Idempotency, OpCall, OpError, OpKind, Operation, Perm, Registry, Target, Targeted,
        error::ConflictReason, refs::IdRef,
    },
};

/// The most words a draft is made from.
pub const MAX_WORDS_CHARS: usize = 6_000;
/// Recent titles shown to the model as the space's style.
const RECENT_TITLES: i64 = 15;
const PRIORITIES: [&str; 5] = ["no_priority", "low", "medium", "high", "urgent"];

pub fn register_ops(registry: &mut Registry) {
    registry.add::<TaskDraft>();
}

#[derive(Debug, Deserialize, Serialize, JsonSchema)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct TaskDraftInput {
    /// The space the task will be in: its id, link or key.
    pub space_id: IdRef,
    /// What the task is about, in the person's own words: a rough line or
    /// a few paragraphs (1 to 6,000 characters).
    pub words: String,
}

impl Targeted for TaskDraftInput {
    fn target(&self) -> Target {
        Target::Space(self.space_id.id())
    }
}

#[derive(Debug, Serialize, JsonSchema)]
#[serde(rename_all = "camelCase")]
pub struct DraftLabel {
    #[schemars(with = "String")]
    pub id: Uuid,
    pub name: String,
    /// `#rrggbb`.
    pub color: String,
}

#[derive(Debug, Serialize, JsonSchema)]
#[serde(rename_all = "camelCase")]
pub struct DraftType {
    #[schemars(with = "String")]
    pub id: Uuid,
    pub name: String,
}

/// What `task_draft` answers.
#[derive(Debug, Serialize, JsonSchema)]
pub struct TaskDrafted {
    /// The draft, shown once: a retry of the same request answers null.
    pub draft: Option<TaskDraftView>,
}

/// A task to review; nothing has been created.
#[derive(Debug, Serialize, JsonSchema)]
#[serde(rename_all = "camelCase")]
pub struct TaskDraftView {
    pub title: String,
    /// Markdown; empty when the title says it all.
    pub description: String,
    /// Suggested acceptance criteria (none for a small or vague task).
    pub criteria: Vec<String>,
    /// One of the space's task types, when one fits.
    #[serde(rename = "type")]
    pub kind: Option<DraftType>,
    /// no_priority, low, medium, high or urgent.
    pub priority: String,
    /// Labels the space already has.
    pub labels: Vec<DraftLabel>,
}

#[derive(Debug, Deserialize)]
struct Reply {
    title: String,
    description: String,
    criteria: Vec<String>,
    #[serde(rename = "type")]
    kind: Option<String>,
    priority: String,
    labels: Vec<String>,
}

/// What the model is told about the space.
struct SpaceFacts {
    name: String,
    types: Vec<(Uuid, String)>,
    labels: Vec<(Uuid, String, String)>,
    recent_titles: Vec<String>,
}

async fn space_facts(pool: &sqlx::PgPool, space_id: Uuid) -> Result<SpaceFacts, AppError> {
    crate::db::scoped_one(pool, async |connection| {
        let name = sqlx::query_scalar::<_, String>("SELECT name FROM projects WHERE id = $1")
            .bind(space_id)
            .fetch_one(&mut *connection)
            .await?;
        let types = sqlx::query_as::<_, (Uuid, String)>(
            "SELECT id, name FROM work_item_types WHERE project_id = $1 AND enabled \
             ORDER BY position, id LIMIT 50",
        )
        .bind(space_id)
        .fetch_all(&mut *connection)
        .await?;
        let labels = sqlx::query_as::<_, (Uuid, String, String)>(
            "SELECT id, name, color FROM project_labels WHERE project_id = $1 AND archived_at IS NULL \
             ORDER BY name LIMIT 200",
        )
        .bind(space_id)
        .fetch_all(&mut *connection)
        .await?;
        let recent_titles = sqlx::query_scalar::<_, String>(
            "SELECT left(title, 200) FROM task_rows WHERE project_id = $1 AND archived_at IS NULL \
             ORDER BY created_at DESC LIMIT $2",
        )
        .bind(space_id)
        .bind(RECENT_TITLES)
        .fetch_all(&mut *connection)
        .await?;
        Ok::<_, sqlx::Error>(SpaceFacts {
            name,
            types,
            labels,
            recent_titles,
        })
    })
    .await
    .map_err(AppError::from)
}

/// The model's refusal in the operation's terms: what to do next, never a
/// provider's words.
fn refusal(error: AiError) -> OpError {
    let conflict = |code: &'static str, error: &AiError| OpError::Conflict {
        reason: ConflictReason::State { code },
        message: error.message().into(),
        current: None,
    };
    match error {
        AiError::App(error) => error.into(),
        AiError::Provider(super::providers::ProviderError::RateLimited) => OpError::RateLimited {
            retry_after_seconds: 30,
        },
        AiError::NotConfigured(_) => conflict("model_not_set_up", &error),
        AiError::OverBudget { .. } => conflict("model_budget_reached", &error),
        AiError::Provider(_) => conflict("model_failed", &error),
        AiError::InvalidOutput => conflict("model_answer_unusable", &error),
    }
}

/// Keeps a line to `max` characters.
fn clip(text: &str, max: usize) -> String {
    text.trim().chars().take(max).collect()
}

/// The reply, kept to what the space has and the task fields allow.
fn shape(reply: Reply, facts: &SpaceFacts) -> TaskDraftView {
    let kind = reply.kind.as_deref().and_then(|wanted| {
        facts
            .types
            .iter()
            .find(|(_, name)| name.eq_ignore_ascii_case(wanted.trim()))
            .map(|(id, name)| DraftType {
                id: *id,
                name: name.clone(),
            })
    });
    let mut labels: Vec<DraftLabel> = Vec::new();
    for wanted in &reply.labels {
        if let Some((id, name, color)) = facts
            .labels
            .iter()
            .find(|(_, name, _)| name.eq_ignore_ascii_case(wanted.trim()))
            && !labels.iter().any(|label| label.id == *id)
        {
            labels.push(DraftLabel {
                id: *id,
                name: name.clone(),
                color: color.clone(),
            });
        }
    }
    labels.truncate(3);
    let priority = if PRIORITIES.contains(&reply.priority.as_str()) {
        reply.priority
    } else {
        "no_priority".to_owned()
    };
    let title = clip(&reply.title, 240);
    TaskDraftView {
        title,
        description: clip(&reply.description, 20_000),
        criteria: reply
            .criteria
            .iter()
            .map(|criterion| clip(criterion, 1_000))
            .filter(|criterion| !criterion.is_empty())
            .take(5)
            .collect(),
        kind,
        priority,
        labels,
    }
}

/// Drafts a task.
pub struct TaskDraft;

impl Operation for TaskDraft {
    const NAME: &'static str = "task_draft";
    const KIND: OpKind = OpKind::Suggest;
    const MODULE: &'static str = "suggestions";
    const PERMISSION: Option<Perm> = Some(Perm::TasksCreate);
    const IDEMPOTENCY: Idempotency = Idempotency::Dispatcher;
    const EMITS: &'static [&'static str] = &["task.drafted"];
    // The draft isn't kept to replay to a retry: it holds the person's
    // words, which stay out of every stored row. A retry whose first
    // answer was lost hears `draft: null` and writes it up again.
    const SHOWN_ONCE: &'static [&'static str] = &["draft"];
    // A draft is for a person to read; as an automation step it would
    // only spend the workspace's model budget.
    const AUTOMATION: bool = false;
    // Its reads are short and apart, and the model call holds no
    // connection: a reviewer's hold is used in a short transaction first.
    const OWN_TRANSACTION: bool = true;
    const MAX_BODY_BYTES: usize = 64 * 1024;
    const TITLE: &'static str = "Draft a task";
    const DESCRIPTION: &'static str = "Draft a task from rough words, with the workspace's \
        model: a title in the space's style, a description, suggested acceptance criteria, \
        and the type, priority and labels that fit. Creates nothing; pass what you keep to \
        task_create. Fails when the workspace has no model set up. The draft is shown once: \
        a retry with the same clientRequestId answers draft: null, so ask again.";

    type Input = TaskDraftInput;
    type Output = TaskDrafted;

    async fn run(call: &mut OpCall<'_>, input: TaskDraftInput) -> Result<TaskDrafted, OpError> {
        let space_id = call.ctx.space_id.ok_or(OpError::Unavailable)?;
        let words = input.words.trim();
        if words.is_empty() || words.chars().count() > MAX_WORDS_CHARS {
            return Err(OpError::invalid(
                "words",
                "Describe the task in 1 to 6,000 characters.",
            ));
        }
        // Read in a short transaction of their own: none is held while the
        // model thinks.
        let mut facts = space_facts(&call.state.pool, space_id).await?;
        // Recent titles only for someone who may read the space's tasks:
        // making tasks doesn't by itself let them see others'.
        let reads_tasks = {
            let mut connection = crate::db::scoped_tx(&call.state.pool)
                .await
                .map_err(|error| OpError::logged("task_draft", &error.into()))?;
            let held = crate::access::holding(
                &mut connection,
                &call.ctx.caller,
                crate::access::Scope::Space(space_id),
            )
            .await
            .map_err(|error| OpError::logged("task_draft", &error))?;
            connection
                .commit()
                .await
                .map_err(|error| OpError::logged("task_draft", &error.into()))?;
            held.is_some_and(|holding| {
                holding
                    .permissions()
                    .contains(crate::policy::Permission::TasksView)
            })
        };
        if !reads_tasks {
            facts.recent_titles.clear();
        }
        let scope = Scope {
            organization_id: call.ctx.workspace_id,
            project_id: Some(space_id),
            actor_id: Some(call.account_id()),
        };
        let answer = gateway::run::<Reply>(
            call.state,
            scope,
            &prompts::TASK_DRAFT,
            &json!({
                "words": words,
                "project": facts.name,
                "types": facts.types.iter().map(|(_, name)| name).collect::<Vec<_>>(),
                "labels": facts.labels.iter().map(|(_, name, _)| name).collect::<Vec<_>>(),
                "priorities": PRIORITIES,
                "recentTitles": facts.recent_titles,
            }),
            Tier::Quick,
        )
        .await
        .map_err(refusal)?;
        // Told to the one who asked only: ids, never the words.
        let account = call.account_id();
        let tx = call.tx().await?;
        crate::events::emit(
            tx,
            crate::events::NewEvent::thing(
                &crate::events::catalog::TASK_DRAFTED,
                space_id,
                "space",
                space_id,
            )
            .audience(crate::events::Audience::Account(account)),
        )
        .await?;
        call.audit_target("space", space_id, json!({"drafted": "task"}));
        Ok(TaskDrafted {
            draft: Some(shape(answer.value, &facts)),
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn facts() -> SpaceFacts {
        SpaceFacts {
            name: "Acme".to_owned(),
            types: vec![(Uuid::from_u128(1), "Bug".to_owned())],
            labels: vec![
                (Uuid::from_u128(2), "web".to_owned(), "#112233".to_owned()),
                (
                    Uuid::from_u128(3),
                    "export".to_owned(),
                    "#445566".to_owned(),
                ),
            ],
            recent_titles: vec![],
        }
    }

    #[test]
    fn a_draft_keeps_only_the_names_the_space_has() {
        let draft = shape(
            Reply {
                title: "  Fix export  ".to_owned(),
                description: String::new(),
                criteria: vec!["".to_owned(), "Works".to_owned()],
                kind: Some("bug".to_owned()),
                priority: "sometime".to_owned(),
                labels: vec![
                    "WEB".to_owned(),
                    "made-up".to_owned(),
                    "web".to_owned(),
                    "export".to_owned(),
                ],
            },
            &facts(),
        );
        assert_eq!(draft.title, "Fix export");
        assert_eq!(draft.criteria, vec!["Works".to_owned()]);
        assert_eq!(draft.kind.map(|kind| kind.name), Some("Bug".to_owned()));
        assert_eq!(draft.priority, "no_priority");
        assert_eq!(
            draft
                .labels
                .iter()
                .map(|label| label.name.as_str())
                .collect::<Vec<_>>(),
            vec!["web", "export"]
        );
    }
}
