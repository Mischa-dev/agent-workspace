//! What is wrong with the server, as operations: `server_problem_list`,
//! `server_problem_hide` and `server_first_look_set`. For the accounts that
//! run the server; whoever looks first may read the list and nothing more.

use chrono::{DateTime, Utc};
use rmcp::schemars::{self, JsonSchema};
use serde::{Deserialize, Serialize};
use serde_json::json;
use sqlx::FromRow;
use uuid::Uuid;

use crate::{
    error::AppError,
    notifications::{self, kind},
    ops::{
        DenyReason, Idempotency, OpCall, OpError, OpKind, Operation, Perm, Registry, Target,
        Targeted, refs::IdRef,
    },
    server_status,
};

/// How far back the list shows problems that cleared.
const CLEARED_DAYS: i32 = 7;
const MOST_CLEARED: i64 = 20;

pub fn register_ops(registry: &mut Registry) {
    registry
        .add::<ServerProblemList>()
        .add::<ServerProblemHide>()
        .add::<ServerFirstLookSet>();
}

/// One thing wrong with the server, from when it was first seen to when it
/// cleared.
#[derive(Debug, Serialize, JsonSchema)]
#[serde(rename_all = "camelCase")]
pub struct ServerProblemView {
    #[schemars(with = "String")]
    pub id: Uuid,
    /// What kind of problem: job_dead, job_failing, sweep_failing,
    /// sweep_row_failing, retention_behind, events_lag, events_parked,
    /// agent_webhooks_failing, backup or disk_low.
    pub key: String,
    /// Which one: the background job's kind, or what is wrong with the
    /// backup.
    pub subject: String,
    /// What it is, in a few words.
    pub headline: String,
    /// What it means for the people using the server.
    pub meaning: String,
    /// What the server recorded, copied from its errors.
    pub detail: String,
    pub first_seen_at: String,
    pub last_seen_at: String,
    /// When it stopped; left out while it goes on.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub cleared_at: Option<String>,
    /// An operator hid it.
    pub hidden: bool,
    /// When whoever looks first was asked about it; left out if they weren't.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub asked_at: Option<String>,
    /// Whether they answered.
    pub answered: bool,
}

/// Who looks at a new problem before the operators are told.
#[derive(Debug, FromRow, Serialize, JsonSchema)]
#[serde(rename_all = "camelCase")]
pub struct FirstLookView {
    #[schemars(with = "String")]
    pub account_id: Uuid,
    pub name: String,
}

#[derive(FromRow)]
struct ProblemRow {
    id: Uuid,
    key: String,
    subject: String,
    detail: String,
    first_seen_at: DateTime<Utc>,
    last_seen_at: DateTime<Utc>,
    cleared_at: Option<DateTime<Utc>>,
    hidden_at: Option<DateTime<Utc>>,
    asked_at: Option<DateTime<Utc>>,
    answered: bool,
}

const SELECT: &str = "SELECT problem.id, problem.key, problem.subject, problem.detail, \
     problem.first_seen_at, problem.last_seen_at, problem.cleared_at, problem.hidden_at, \
     problem.asked_at, problem.answered_at IS NOT NULL AS answered \
     FROM server_problems problem";

impl From<ProblemRow> for ServerProblemView {
    fn from(row: ProblemRow) -> Self {
        let words = super::words(&row.key, &row.subject);
        Self {
            id: row.id,
            headline: words.headline,
            meaning: words.meaning,
            key: row.key,
            subject: row.subject,
            detail: row.detail,
            first_seen_at: row.first_seen_at.to_rfc3339(),
            last_seen_at: row.last_seen_at.to_rfc3339(),
            cleared_at: row.cleared_at.map(|at| at.to_rfc3339()),
            hidden: row.hidden_at.is_some(),
            asked_at: row.asked_at.map(|at| at.to_rfc3339()),
            answered: row.answered,
        }
    }
}

/// The accounts that run the server may; `also` names one more who may.
pub(crate) async fn require_operator(
    call: &mut OpCall<'_>,
    also: Option<Uuid>,
) -> Result<(), OpError> {
    let account = call.account_id();
    let config = call.state.config.clone();
    let tx = call.tx().await?;
    if also == Some(account)
        || server_status::operators(tx, &config)
            .await?
            .contains(&account)
    {
        return Ok(());
    }
    Err(OpError::Denied {
        reason: DenyReason::Rule,
        message: "Only the people who run this server can see or change this.".into(),
    })
}

/// Who looks first, as long as whoever set that still runs the server: the
/// same rule the round asks by, so nobody keeps the list after it stops.
async fn first_look(call: &mut OpCall<'_>) -> Result<Option<FirstLookView>, OpError> {
    let workspace = call.ctx.workspace_id;
    let config = call.state.config.clone();
    let tx = call.tx().await?;
    let operators = server_status::operators(tx, &config).await?;
    let Some((looker, _)) = super::first_look(tx, &operators).await? else {
        return Ok(None);
    };
    Ok(sqlx::query_as::<_, FirstLookView>(
        "SELECT $2 AS account_id, display_name AS name FROM account_profile($2, $1)",
    )
    .bind(workspace)
    .bind(looker)
    .fetch_optional(&mut **tx)
    .await
    .map_err(AppError::from)?)
}

/// What is wrong with the server now, and what was lately.
pub struct ServerProblemList;

#[derive(Debug, Default, Deserialize, Serialize, JsonSchema)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct ServerProblemListInput {}

impl Targeted for ServerProblemListInput {
    fn target(&self) -> Target {
        Target::Workspace(None)
    }
}

#[derive(Debug, Serialize, JsonSchema)]
#[serde(rename_all = "camelCase")]
pub struct ServerProblemListOutput {
    /// What is wrong now, the longest-standing first.
    pub open: Vec<ServerProblemView>,
    /// What cleared in the last week, the latest first.
    pub cleared: Vec<ServerProblemView>,
    /// Who looks first; null when the operators are told straight away.
    pub first_look: Option<FirstLookView>,
    /// How many minutes they have before the operators are told anyway.
    pub first_look_minutes: i32,
}

impl Operation for ServerProblemList {
    const NAME: &'static str = "server_problem_list";
    const KIND: OpKind = OpKind::Query;
    const MODULE: &'static str = "workspace";
    const PERMISSION: Option<Perm> = None;
    const IDEMPOTENCY: Idempotency = Idempotency::None;
    const TITLE: &'static str = "List the server's problems";
    const DESCRIPTION: &'static str = "What is wrong with the server this workspace runs on: \
        background work that fails, late updates, a missed backup, low disk space. Each has what \
        it means and what the server recorded, and clears by itself once it stops. Only for the \
        accounts that run the server and whoever they set to look first.";

    type Input = ServerProblemListInput;
    type Output = ServerProblemListOutput;

    async fn run(
        call: &mut OpCall<'_>,
        _input: ServerProblemListInput,
    ) -> Result<ServerProblemListOutput, OpError> {
        let first_look = first_look(call).await?;
        require_operator(call, first_look.as_ref().map(|look| look.account_id)).await?;
        let tx = call.tx().await?;
        let open = sqlx::query_as::<_, ProblemRow>(&format!(
            "{SELECT} WHERE problem.cleared_at IS NULL ORDER BY problem.first_seen_at, problem.id"
        ))
        .fetch_all(&mut **tx)
        .await
        .map_err(AppError::from)?;
        let cleared = sqlx::query_as::<_, ProblemRow>(&format!(
            "{SELECT} WHERE problem.cleared_at > now() - make_interval(days => $1) \
             ORDER BY problem.cleared_at DESC, problem.id LIMIT $2"
        ))
        .bind(CLEARED_DAYS)
        .bind(MOST_CLEARED)
        .fetch_all(&mut **tx)
        .await
        .map_err(AppError::from)?;
        Ok(ServerProblemListOutput {
            open: open.into_iter().map(Into::into).collect(),
            cleared: cleared.into_iter().map(Into::into).collect(),
            first_look,
            first_look_minutes: super::LOOK_FIRST_MINUTES,
        })
    }
}

/// Stop hearing about one problem.
pub struct ServerProblemHide;

#[derive(Debug, Deserialize, Serialize, JsonSchema)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct ServerProblemHideInput {
    /// The problem, from server_problem_list.
    pub problem_id: IdRef,
    /// false shows it again.
    #[serde(default = "yes")]
    pub hidden: bool,
}

const fn yes() -> bool {
    true
}

impl Targeted for ServerProblemHideInput {
    fn target(&self) -> Target {
        Target::Workspace(None)
    }
}

impl Operation for ServerProblemHide {
    const NAME: &'static str = "server_problem_hide";
    const KIND: OpKind = OpKind::Change;
    const MODULE: &'static str = "workspace";
    const PERMISSION: Option<Perm> = None;
    const IDEMPOTENCY: Idempotency = Idempotency::Dispatcher;
    const TITLE: &'static str = "Hide a server problem";
    const DESCRIPTION: &'static str = "Stop hearing about one of the server's problems, for \
        everyone who runs it, or show it again with hidden: false. It stays hidden while it goes \
        on; if it clears and comes back later, it is told again. Hiding fixes nothing. Only for \
        the accounts that run the server.";
    const EMITS: &'static [&'static str] = &["notification.changed"];

    type Input = ServerProblemHideInput;
    type Output = ServerProblemView;

    async fn run(
        call: &mut OpCall<'_>,
        input: ServerProblemHideInput,
    ) -> Result<ServerProblemView, OpError> {
        require_operator(call, None).await?;
        let id = input.problem_id.id();
        let account = call.account_id();
        let tx = call.tx().await?;
        let changed = sqlx::query(
            r#"
            UPDATE server_problems
            SET hidden_at = CASE WHEN $2 THEN COALESCE(hidden_at, now()) END,
                hidden_by_account_id = CASE WHEN $2 THEN COALESCE(hidden_by_account_id, $3) END
            WHERE id = $1 AND cleared_at IS NULL
            "#,
        )
        .bind(id)
        .bind(input.hidden)
        .bind(account)
        .execute(&mut **tx)
        .await
        .map_err(AppError::from)?;
        if changed.rows_affected() == 0 {
            return Err(OpError::not_found("That problem"));
        }
        if input.hidden {
            notifications::withdraw(tx, kind::SERVER_PROBLEM, &[id]).await?;
        }
        let row = sqlx::query_as::<_, ProblemRow>(&format!("{SELECT} WHERE problem.id = $1"))
            .bind(id)
            .fetch_one(&mut **tx)
            .await
            .map_err(AppError::from)?;
        call.audit_target("server_problem", id, json!({ "hidden": input.hidden }));
        Ok(row.into())
    }
}

/// Who looks at a new problem first.
pub struct ServerFirstLookSet;

#[derive(Debug, Deserialize, Serialize, JsonSchema)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct ServerFirstLookSetInput {
    /// The account to ask, such as an agent (it must take reply requests);
    /// null for nobody.
    #[serde(default)]
    pub account: Option<IdRef>,
}

impl Targeted for ServerFirstLookSetInput {
    fn target(&self) -> Target {
        Target::Workspace(None)
    }
}

#[derive(Debug, Serialize, JsonSchema)]
#[serde(rename_all = "camelCase")]
pub struct ServerFirstLookOutput {
    /// Who looks first now; null when nobody does.
    pub first_look: Option<FirstLookView>,
}

impl Operation for ServerFirstLookSet {
    const NAME: &'static str = "server_first_look_set";
    const KIND: OpKind = OpKind::Change;
    const MODULE: &'static str = "workspace";
    const PERMISSION: Option<Perm> = None;
    const IDEMPOTENCY: Idempotency = Idempotency::Dispatcher;
    const TITLE: &'static str = "Set who looks at server problems first";
    const DESCRIPTION: &'static str = "Have an agent, or another account that takes reply \
        requests, look at a new problem with the server before the people who run it are told. They get a message from you in your DM \
        asking for the likely cause, and the operators are told anyway when no answer comes \
        within half an hour. It gives them no new rights beyond reading the list. Leave account \
        out or pass null for nobody. Only for the accounts that run the server.";
    const EMITS: &'static [&'static str] = &["server_first_look.changed"];

    type Input = ServerFirstLookSetInput;
    type Output = ServerFirstLookOutput;

    async fn run(
        call: &mut OpCall<'_>,
        input: ServerFirstLookSetInput,
    ) -> Result<ServerFirstLookOutput, OpError> {
        require_operator(call, None).await?;
        let caller = call.account_id();
        let workspace = call.ctx.workspace_id;
        let account = input.account.map(IdRef::id);
        let tx = call.tx().await?;
        if let Some(account) = account {
            if account == caller {
                return Err(OpError::invalid(
                    "account",
                    "You're told anyway. Pick someone else, or nobody.",
                ));
            }
            let takes_requests = sqlx::query_scalar::<_, bool>(
                "SELECT actor.accepts_reply_requests FROM organization_memberships member \
                 JOIN actors actor ON actor.id = member.actor_id AND actor.status = 'active' \
                 WHERE member.organization_id = $1 AND member.actor_id = $2 AND member.enabled",
            )
            .bind(workspace)
            .bind(account)
            .fetch_optional(&mut **tx)
            .await
            .map_err(AppError::from)?;
            match takes_requests {
                None => return Err(OpError::not_found("That account")),
                // Its answer is known by the request it answers; without
                // one the operators would always wait the full time.
                Some(false) => {
                    return Err(OpError::invalid(
                        "account",
                        "That account doesn't take reply requests, so nobody could tell when it \
                         has answered. Pick one that does, such as an agent.",
                    ));
                }
                Some(true) => {}
            }
        }
        sqlx::query(
            r#"
            INSERT INTO server_first_look (account_id, set_by_account_id) VALUES ($1, $2)
            ON CONFLICT (only_row) DO UPDATE
            SET account_id = EXCLUDED.account_id,
                set_by_account_id = EXCLUDED.set_by_account_id, set_at = now()
            "#,
        )
        .bind(account)
        .bind(caller)
        .execute(&mut **tx)
        .await
        .map_err(AppError::from)?;
        // Their other devices hear of it. The envelope needs a space: the
        // workspace's own.
        let space = crate::spaces::workspace::ensure(tx, workspace).await?;
        crate::events::notice::send(
            tx,
            space,
            crate::events::notice::Notice::ServerFirstLookChanged(
                crate::events::notice::ServerFirstLookChangedPayload { actor_id: caller },
            ),
        )
        .await?;
        call.audit_target(
            "account",
            account.unwrap_or(caller),
            json!({ "looks_first": account.is_some() }),
        );
        Ok(ServerFirstLookOutput {
            first_look: first_look(call).await?,
        })
    }
}
