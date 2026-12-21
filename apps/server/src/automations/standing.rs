//! Standing jobs (AWD-353): every rule that runs on a schedule, across the
//! spaces its reader sees, with how each one last went. A job is the same
//! rule the space's settings show; this only looks at them together, and at
//! whether whoever a job asked did answer.

use chrono::{DateTime, Utc};
use rmcp::schemars::{self, JsonSchema};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use sqlx::FromRow;
use uuid::Uuid;

use super::{Action, NOTIFICATION_KIND, RULE_SELECT, RuleRow, SUBJECT_KIND, Trigger};
use crate::{
    AppState,
    error::AppError,
    notifications::{self, NewNotification},
    ops::{Idempotency, OpCall, OpError, OpKind, Operation, Perm, Target, Targeted},
    policy::Permission,
    spaces::SpaceKind,
};

const MAX_JOBS: i64 = 200;

/// How a job is doing.
#[derive(Clone, Copy, Debug, Eq, JsonSchema, Ord, PartialEq, PartialOrd, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum JobState {
    /// Its last run didn't do what it is for; `problem` says why.
    Failed,
    /// It ran, and whoever it asked is still on it.
    Working,
    /// Its last run did what it is for.
    Fine,
    /// It hasn't run yet.
    New,
    /// Someone turned it off.
    Off,
}

/// How far whoever a job asked has got.
#[derive(Clone, Debug, FromRow)]
struct Answer {
    message_id: Uuid,
    agent_actor_id: Uuid,
    status: String,
    reason: Option<String>,
    unresponsive: bool,
    reply_message_id: Option<Uuid>,
}

/// How a job is doing, and what went wrong. Pure, so every end a run can
/// come to is tested without a clock or a database.
fn state_of(
    enabled: bool,
    disabled_reason: Option<&str>,
    last: Option<(&str, Option<&str>, &Value)>,
    answers: &[Answer],
) -> (JobState, Option<String>) {
    if !enabled {
        // The server turned it off, or a person did.
        return match disabled_reason {
            Some(reason) => (JobState::Failed, Some(reason.to_owned())),
            None => (JobState::Off, None),
        };
    }
    let Some((state, detail, results)) = last else {
        return (JobState::New, None);
    };
    match state {
        "pending" => return (JobState::Working, None),
        "succeeded" => {}
        _ => {
            let failed = results.as_array().and_then(|results| {
                results
                    .iter()
                    .find(|result| result["ok"] == json!(false))
                    .and_then(|result| result["detail"].as_str())
            });
            let why = failed.or(detail).unwrap_or("It didn't finish.");
            return (JobState::Failed, Some(why.to_owned()));
        }
    }
    let mut waiting = false;
    for answer in answers {
        let problem = match answer.status.as_str() {
            "pending" if answer.unresponsive => "Nobody picked it up.",
            "pending" | "claimed" => {
                waiting = true;
                continue;
            }
            "expired" => "It was picked up and never answered.",
            "released" | "passed" => "It was handed back without an answer.",
            "cancelled" => "It was stopped before it was answered.",
            // Answered, or folded into a newer message to the same agent.
            _ => continue,
        };
        let said = answer.reason.as_deref().filter(|reason| !reason.is_empty());
        return (
            JobState::Failed,
            Some(said.map_or_else(|| problem.to_owned(), |said| format!("{problem} {said}"))),
        );
    }
    if waiting {
        (JobState::Working, None)
    } else {
        (JobState::Fine, None)
    }
}

/// The space a job is in.
#[derive(Clone, Debug, Serialize, JsonSchema)]
#[serde(rename_all = "camelCase")]
pub struct JobSpace {
    #[schemars(with = "String")]
    pub id: Uuid,
    pub name: String,
    /// It is your own space, which only you see.
    pub yours: bool,
}

#[derive(Clone, Debug, Serialize, JsonSchema)]
#[serde(rename_all = "camelCase")]
pub struct JobPerson {
    #[schemars(with = "String")]
    pub id: Uuid,
    pub name: String,
}

/// Where a job asks or posts.
#[derive(Clone, Debug, Serialize, JsonSchema)]
#[serde(rename_all = "camelCase")]
pub struct JobConversation {
    #[schemars(with = "String")]
    pub id: Uuid,
    /// channel, thread, dm or group.
    pub kind: String,
    /// The space it is in; none for a DM or group.
    #[serde(skip_serializing_if = "Option::is_none")]
    #[schemars(with = "Option<String>")]
    pub space_id: Option<Uuid>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub name: Option<String>,
}

/// A job's last run.
#[derive(Clone, Debug, Serialize, JsonSchema)]
#[serde(rename_all = "camelCase")]
pub struct JobRun {
    #[schemars(with = "String")]
    pub id: Uuid,
    pub at: DateTime<Utc>,
    /// The message it sent whoever it asked, when you can read it.
    #[serde(skip_serializing_if = "Option::is_none")]
    #[schemars(with = "Option<String>")]
    pub message_id: Option<Uuid>,
    /// The answer, once there is one you can read.
    #[serde(skip_serializing_if = "Option::is_none")]
    #[schemars(with = "Option<String>")]
    pub answer_message_id: Option<Uuid>,
}

/// When a job runs, as a schedule trigger holds it.
#[derive(Clone, Debug, Serialize, JsonSchema)]
#[serde(rename_all = "camelCase")]
pub struct JobSchedule {
    /// daily, weekly or monthly.
    pub frequency: String,
    pub every: u32,
    pub weekdays: Vec<u32>,
    pub month_day: Option<u32>,
    /// Local time in timezone, HH:MM.
    pub time: String,
    pub timezone: String,
}

impl JobSchedule {
    fn of(trigger: Trigger) -> Option<Self> {
        let Trigger::Schedule {
            frequency,
            every,
            weekdays,
            month_day,
            time,
            timezone,
        } = trigger
        else {
            return None;
        };
        Some(Self {
            frequency,
            every,
            weekdays,
            month_day,
            time,
            timezone,
        })
    }
}

/// One standing job.
#[derive(Clone, Debug, Serialize, JsonSchema)]
#[serde(rename_all = "camelCase")]
pub struct Job {
    /// The rule behind it: automation_update, automation_run_start and the
    /// rest take it with its space.
    #[schemars(with = "String")]
    pub id: Uuid,
    pub name: String,
    pub space: JobSpace,
    pub schedule: JobSchedule,
    /// What it does, in order: ask_agent, notify, launch and the rest.
    pub does: Vec<String>,
    pub enabled: bool,
    pub state: JobState,
    /// What went wrong, when it failed.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub problem: Option<String>,
    /// Who it asks, when it asks someone.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub asks: Option<JobPerson>,
    /// What it asks them.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub prompt: Option<String>,
    /// Where it asks or posts, when you can see it.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub conversation: Option<JobConversation>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub last_run: Option<JobRun>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub next_run_at: Option<DateTime<Utc>>,
    /// Who made it, and so who it acts as.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub made_by: Option<JobPerson>,
    pub version: i64,
    /// You made it, so you may change it and run it now.
    pub can_edit: bool,
    /// You may turn it off or remove it.
    pub can_manage: bool,
}

pub(crate) struct JobList;

#[derive(Debug, Deserialize, Serialize, JsonSchema)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub(crate) struct JobListInput {}

impl Targeted for JobListInput {
    fn target(&self) -> Target {
        Target::Workspace(None)
    }
}

#[derive(Debug, Serialize, JsonSchema)]
#[serde(rename_all = "camelCase")]
pub(crate) struct JobListView {
    /// The ones that failed first, then by when they run next.
    pub jobs: Vec<Job>,
}

#[derive(FromRow)]
struct LastRun {
    rule_id: Uuid,
    id: Uuid,
    state: String,
    detail: Option<String>,
    results: Value,
    created_at: DateTime<Utc>,
}

impl Operation for JobList {
    const NAME: &'static str = "automation_job_list";
    const KIND: OpKind = OpKind::Query;
    const MODULE: &'static str = "automations";
    const PERMISSION: Option<Perm> = None;
    const IDEMPOTENCY: Idempotency = Idempotency::None;
    const TITLE: &'static str = "List standing jobs";
    const DESCRIPTION: &'static str = "What happens on a schedule in the workspace's spaces you \
        see, such as asking an agent every morning what changed: when each runs, who it asks, \
        where, and how it last went (failed, with the problem; working; fine; new; off). Make \
        one with automation_create: a schedule trigger and an ask_agent action, in a project's \
        channel, or in your own space (space_personal_get) to be answered in a DM.";

    type Input = JobListInput;
    type Output = JobListView;

    async fn run(call: &mut OpCall<'_>, _input: JobListInput) -> Result<JobListView, OpError> {
        let workspace = call.ctx.workspace_id;
        let caller = call.ctx.caller.clone();
        let viewer = caller.account_id;
        let spaces =
            crate::search::reachable_projects(&call.state.pool, viewer, caller.connection_id)
                .await?;
        let bounds = crate::access::Bounds::of(&caller);
        let spaces = spaces
            .into_iter()
            .filter(|space| bounds.reaches_space(*space))
            .collect::<Vec<_>>();
        let tx = call.tx().await?;
        let rules = sqlx::query_as::<_, RuleRow>(&format!(
            "{RULE_SELECT} WHERE rule.organization_id = $1 AND rule.project_id = ANY($2) \
               AND rule.trigger_kind = 'schedule' \
             ORDER BY rule.next_run_at NULLS LAST, rule.created_at, rule.id LIMIT $3"
        ))
        .bind(workspace)
        .bind(&spaces)
        .bind(MAX_JOBS)
        .fetch_all(&mut **tx)
        .await
        .map_err(AppError::from)?;
        let ids = rules.iter().map(|rule| rule.id).collect::<Vec<_>>();
        let runs = sqlx::query_as::<_, LastRun>(
            "SELECT DISTINCT ON (rule_id) rule_id, id, state, detail, results, created_at \
             FROM automation_runs WHERE rule_id = ANY($1) \
             ORDER BY rule_id, created_at DESC, id DESC",
        )
        .bind(&ids)
        .fetch_all(&mut **tx)
        .await
        .map_err(AppError::from)?;
        let asked = runs
            .iter()
            .flat_map(|run| asked_in(&run.results))
            .collect::<Vec<_>>();
        let answers = sqlx::query_as::<_, Answer>(
            "SELECT request.message_id, request.agent_actor_id, request.status, request.reason, \
                    request.unresponsive_at IS NOT NULL AS unresponsive, \
                    request.reply_message_id \
             FROM reply_requests request \
             WHERE request.message_id = ANY($1) \
               AND conversation_visible_to(request.conversation_id, $2)",
        )
        .bind(
            asked
                .iter()
                .map(|(message, _)| *message)
                .collect::<Vec<_>>(),
        )
        .bind(viewer)
        .fetch_all(&mut **tx)
        .await
        .map_err(AppError::from)?;

        let places = sqlx::query_as::<_, (Uuid, String, bool)>(
            "SELECT id, name, kind = $2 AND owner_actor_id = $3 FROM projects WHERE id = ANY($1)",
        )
        .bind(rules.iter().map(|rule| rule.project_id).collect::<Vec<_>>())
        .bind(SpaceKind::Personal.stored())
        .bind(viewer)
        .fetch_all(&mut **tx)
        .await
        .map_err(AppError::from)?;
        let actions = rules
            .iter()
            .map(|rule| rule.actions().unwrap_or_default())
            .collect::<Vec<_>>();
        let people = sqlx::query_as::<_, (Uuid, String)>(
            "SELECT DISTINCT ON (membership.actor_id) membership.actor_id, \
                    membership.display_name \
             FROM project_memberships membership \
             JOIN projects space ON space.id = membership.project_id \
             WHERE membership.actor_id = ANY($1) AND space.organization_id = $2 \
             ORDER BY membership.actor_id, membership.enabled DESC",
        )
        .bind(
            actions
                .iter()
                .filter_map(|actions| asks(actions))
                .collect::<Vec<_>>(),
        )
        .bind(workspace)
        .fetch_all(&mut **tx)
        .await
        .map_err(AppError::from)?;
        let conversations = sqlx::query_as::<_, (Uuid, String, Option<Uuid>, Option<String>)>(
            "SELECT conversation.id, conversation.kind, conversation.project_id, \
                    conversation.name \
             FROM conversations conversation \
             WHERE conversation.id = ANY($1) AND conversation_visible_to(conversation.id, $2)",
        )
        .bind(
            actions
                .iter()
                .filter_map(|actions| talks_in(actions))
                .collect::<Vec<_>>(),
        )
        .bind(viewer)
        .fetch_all(&mut **tx)
        .await
        .map_err(AppError::from)?;
        let mut held = std::collections::HashMap::new();
        for (space, ..) in &places {
            let mut may = [false; 2];
            for (index, permission) in [Permission::TasksEdit, Permission::ProjectsManage]
                .into_iter()
                .enumerate()
            {
                may[index] = caller.can_write
                    && crate::access::check(
                        tx,
                        &caller,
                        crate::access::Need::permission(permission),
                        crate::access::Target::Space(*space),
                    )
                    .await?
                    .is_ok();
            }
            held.insert(*space, may);
        }

        let mut jobs = Vec::with_capacity(rules.len());
        for (rule, actions) in rules.into_iter().zip(actions) {
            let Some((_, space_name, yours)) =
                places.iter().find(|(id, ..)| *id == rule.project_id)
            else {
                continue;
            };
            let Some(schedule) = rule.trigger().ok().and_then(JobSchedule::of) else {
                continue;
            };
            let run = runs.iter().find(|run| run.rule_id == rule.id);
            let asked = run.map(|run| asked_in(&run.results)).unwrap_or_default();
            let answers = answers
                .iter()
                .filter(|answer| asked.contains(&(answer.message_id, answer.agent_actor_id)))
                .cloned()
                .collect::<Vec<_>>();
            let (state, problem) = state_of(
                rule.enabled,
                rule.disabled_reason.as_deref(),
                run.map(|run| (run.state.as_str(), run.detail.as_deref(), &run.results)),
                &answers,
            );
            let [may_edit, may_manage] = held.get(&rule.project_id).copied().unwrap_or_default();
            let mine = rule.owner_actor_id == viewer;
            jobs.push(Job {
                id: rule.id,
                space: JobSpace {
                    id: rule.project_id,
                    name: space_name.clone(),
                    yours: *yours,
                },
                schedule,
                does: actions
                    .iter()
                    .map(|action| action.kind().to_owned())
                    .collect(),
                prompt: prompt(&actions),
                enabled: rule.enabled,
                state,
                problem,
                asks: asks(&actions).and_then(|id| {
                    let (_, name) = people.iter().find(|(person, _)| *person == id)?;
                    Some(JobPerson {
                        id,
                        name: name.clone(),
                    })
                }),
                conversation: talks_in(&actions).and_then(|id| {
                    let (_, kind, space_id, name) =
                        conversations.iter().find(|(found, ..)| *found == id)?;
                    Some(JobConversation {
                        id,
                        kind: kind.clone(),
                        space_id: *space_id,
                        name: name.clone(),
                    })
                }),
                last_run: run.map(|run| JobRun {
                    id: run.id,
                    at: run.created_at,
                    message_id: answers.first().map(|answer| answer.message_id),
                    answer_message_id: answers.iter().find_map(|answer| answer.reply_message_id),
                }),
                next_run_at: rule.next_run_at,
                made_by: rule.owner_name.clone().map(|name| JobPerson {
                    id: rule.owner_actor_id,
                    name,
                }),
                version: rule.version,
                can_edit: mine && may_edit,
                can_manage: (mine && may_edit) || may_manage,
                name: rule.name,
            });
        }
        // Stable, so each group keeps the order of what runs next.
        jobs.sort_by_key(|job| job.state != JobState::Failed);
        Ok(JobListView { jobs })
    }
}

/// The messages a run sent and who each asked.
fn asked_in(results: &Value) -> Vec<(Uuid, Uuid)> {
    let id = |value: &Value| value.as_str().and_then(|id| id.parse::<Uuid>().ok());
    results
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(|result| Some((id(&result["messageId"])?, id(&result["accountId"])?)))
        .collect()
}

/// Who the first ask-an-agent action asks.
fn asks(actions: &[Action]) -> Option<Uuid> {
    actions.iter().find_map(|action| match action {
        Action::AskAgent { account_id, .. } => Some(*account_id),
        _ => None,
    })
}

/// What that action asks.
fn prompt(actions: &[Action]) -> Option<String> {
    actions.iter().find_map(|action| match action {
        Action::AskAgent { prompt, .. } => Some(prompt.clone()),
        _ => None,
    })
}

/// The first conversation an action talks in.
fn talks_in(actions: &[Action]) -> Option<Uuid> {
    actions.iter().find_map(|action| match action {
        Action::AskAgent {
            conversation_id, ..
        } => *conversation_id,
        Action::PostMessage {
            conversation_id, ..
        } => Some(*conversation_id),
        _ => None,
    })
}

/// Tells a job's maker that a run failed: nobody is watching at the hour it
/// runs. One line per job in the inbox, however often it fails.
pub(super) async fn tell_the_maker(
    state: &AppState,
    rule: &RuleRow,
    run_id: Uuid,
) -> Result<(), AppError> {
    let mut transaction = crate::db::scoped_tx(&state.pool).await?;
    if !sqlx::query_scalar::<_, bool>("SELECT actor_can_access_project($1, NULL, $2)")
        .bind(rule.owner_actor_id)
        .bind(rule.project_id)
        .fetch_one(&mut *transaction)
        .await?
    {
        return Ok(());
    }
    let notification = NewNotification {
        project_id: rule.project_id,
        recipient_actor_id: rule.owner_actor_id,
        kind: NOTIFICATION_KIND,
        subject_kind: SUBJECT_KIND,
        subject_id: rule.id,
        actor_id: None,
        conversation_id: None,
        message_id: None,
        work_item_id: None,
        agent_run_id: None,
        pull_request_id: None,
        detail: json!({
            "title": format!("The standing job \u{201c}{}\u{201d} failed", rule.name),
            "preview": "Open it to see why, or ask it to fix this.",
            "href": crate::addresses::link(
                state,
                Some(rule.organization_id),
                &crate::addresses::Target::Jobs,
            ),
            "ruleId": rule.id,
        }),
        group_key: format!("automation-failed:{}", rule.id),
        dedupe_key: format!("automation-failed:{run_id}"),
    };
    if notifications::deliver(&mut transaction, &notification).await? {
        notifications::announce(&mut transaction, rule.project_id, rule.owner_actor_id).await?;
    }
    transaction.commit().await?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn answer(status: &str, reason: Option<&str>, unresponsive: bool) -> Answer {
        Answer {
            message_id: Uuid::nil(),
            agent_actor_id: Uuid::nil(),
            status: status.to_owned(),
            reason: reason.map(str::to_owned),
            unresponsive,
            reply_message_id: None,
        }
    }

    #[test]
    fn a_job_is_fine_only_when_what_it_asked_for_came_back() {
        let results = json!([{ "kind": "ask_agent", "ok": true, "detail": "Asked." }]);
        let after =
            |answers: &[Answer]| state_of(true, None, Some(("succeeded", None, &results)), answers);
        assert_eq!(after(&[]).0, JobState::Fine);
        assert_eq!(after(&[answer("replied", None, false)]).0, JobState::Fine);
        assert_eq!(
            after(&[answer("superseded", None, false)]).0,
            JobState::Fine
        );
        assert_eq!(
            after(&[answer("pending", None, false)]).0,
            JobState::Working
        );
        assert_eq!(after(&[answer("claimed", None, true)]).0, JobState::Working);
        for (status, unresponsive) in [
            ("pending", true),
            ("expired", false),
            ("released", false),
            ("passed", false),
            ("cancelled", false),
        ] {
            let (state, problem) = after(&[answer(status, None, unresponsive)]);
            assert_eq!(state, JobState::Failed, "{status}");
            assert!(problem.is_some(), "{status}");
        }
        assert_eq!(
            after(&[answer("released", Some("No access to the board."), false)])
                .1
                .as_deref(),
            Some("It was handed back without an answer. No access to the board.")
        );
    }

    #[test]
    fn a_job_says_why_it_stopped() {
        let results = json!([
            { "kind": "notify", "ok": true, "detail": "Notified 1 person." },
            { "kind": "ask_agent", "ok": false, "detail": "That conversation is gone." },
        ]);
        let ran = |state| state_of(true, None, Some((state, None, &results)), &[]);
        assert_eq!(
            ran("partial"),
            (
                JobState::Failed,
                Some("That conversation is gone.".to_owned())
            )
        );
        assert_eq!(ran("pending").0, JobState::Working);
        assert_eq!(
            state_of(
                true,
                None,
                Some(("skipped", Some("Off here."), &json!([]))),
                &[]
            ),
            (JobState::Failed, Some("Off here.".to_owned()))
        );
        assert_eq!(state_of(true, None, None, &[]).0, JobState::New);
        assert_eq!(state_of(false, None, None, &[]).0, JobState::Off);
        assert_eq!(
            state_of(false, Some("Its maker left."), None, &[]),
            (JobState::Failed, Some("Its maker left.".to_owned()))
        );
    }
}
