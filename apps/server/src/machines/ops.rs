//! machine_report (an agent sends its machine's latest report),
//! machine_list (an agent's machines, for itself or someone who manages
//! it) and machine_delete (drop one). Reports stay in their row: no event,
//! notification or log carries their text.

use rmcp::schemars::{self, JsonSchema};
use serde::{Deserialize, Serialize};
use serde_json::json;
use sqlx::FromRow;
use uuid::Uuid;

use crate::{
    access,
    error::AppError,
    events,
    ops::{
        Idempotency, OpCall, OpError, OpKind, Operation, Perm, Registry, Target, Targeted,
        refs::IdRef,
    },
};

pub fn register_ops(registry: &mut Registry) {
    registry
        .add::<MachineReport>()
        .add::<MachineList>()
        .add::<MachineDelete>();
}

/// The most machines one account keeps in a workspace.
const MOST_MACHINES: i64 = 20;
/// The largest report kept, measured as the table stores it (its check is
/// `pg_column_size(report) <= 262144`), so a report that passes here is kept.
const LARGEST_REPORT: i32 = 256 * 1024;
/// The report formats this view draws. Others are refused, so a view never
/// meets a shape it can't read.
const FORMATS: &[&str] = &["machine-report/1"];

#[derive(Debug, Serialize, JsonSchema, FromRow)]
#[serde(rename_all = "camelCase")]
pub struct MachineView {
    #[schemars(with = "String")]
    pub id: Uuid,
    #[schemars(with = "String")]
    pub account_id: Uuid,
    pub name: String,
    /// The report as the agent sent it (machine-report/1).
    pub report: serde_json::Value,
    /// When it was last reported, as RFC 3339.
    pub reported_at: String,
}

/// What machine_report answers: which row it kept, never the report back, so
/// neither the agent's context nor the request receipts hold a copy.
#[derive(Debug, Serialize, JsonSchema, FromRow)]
#[serde(rename_all = "camelCase")]
pub struct MachineReported {
    #[schemars(with = "String")]
    pub id: Uuid,
    pub name: String,
    /// When it was reported, as RFC 3339.
    pub reported_at: String,
}

const SELECT: &str = "SELECT id, account_id, name, report, \
    to_char(reported_at AT TIME ZONE 'UTC', 'YYYY-MM-DD\"T\"HH24:MI:SS\"Z\"') AS reported_at \
    FROM agent_machines";

/// The account a call acts on: the caller's own, or one it manages. A shared
/// agent held to whoever asked it (K1.25) also needs them to manage that
/// account, or its own report would reach anyone who can ask it.
async fn account_for(call: &mut OpCall<'_>, account: Option<Uuid>) -> Result<Uuid, OpError> {
    let caller = call.ctx.caller.clone();
    let account = account.unwrap_or(caller.account_id);
    // Someone who can't manage it doesn't learn whether it reports a machine.
    let hidden = || OpError::not_found("That account");
    let tx = call.tx().await?;
    if account != caller.account_id
        && access::may_manage_account(tx, &caller, account)
            .await?
            .is_err()
    {
        return Err(hidden());
    }
    if let Some(requester) = crate::replies::asker::read_bound(tx, caller.account_id).await? {
        let asker = access::Caller::person(requester, caller.kind);
        if access::may_manage_account(tx, &asker, account)
            .await?
            .is_err()
        {
            return Err(hidden());
        }
    }
    Ok(account)
}

/// Says a machine of an agent's changed: ids only, so a view can look again.
async fn changed(
    tx: &mut sqlx::PgConnection,
    workspace_id: Uuid,
    actor: Uuid,
    account: Uuid,
    machine: Uuid,
) -> Result<(), AppError> {
    let mut event = events::NewEvent::thing(
        &events::catalog::MACHINE_CHANGED,
        Uuid::nil(),
        "account",
        account,
    )
    .workspace(workspace_id)
    .actor(actor)
    .audience(events::Audience::Workspace)
    .payload(json!({ "machine": machine }));
    event.space_id = None;
    events::emit(tx, event).await?;
    Ok(())
}

fn machine_name(given: &str) -> Result<String, OpError> {
    let name = given.trim();
    if name.is_empty() || name.chars().count() > 100 || name.chars().any(char::is_control) {
        return Err(OpError::invalid(
            "machine",
            "Name the machine in one line of at most 100 characters, such as its host name.",
        ));
    }
    Ok(name.to_owned())
}

// --- machine_report ------------------------------------------------------------------

pub struct MachineReport;

#[derive(Debug, Deserialize, Serialize, JsonSchema)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct MachineReportInput {
    /// The machine's name, such as its host name. One agent may report
    /// several machines; each name keeps its own latest report.
    pub machine: String,
    /// The report: a JSON object whose format is machine-report/1, with
    /// machine (name, os, arch, cpus, uptimeSeconds, load, memory, disks),
    /// processes, services, deploys, tunnels, jobs, ports, changes (each with
    /// its undo), recent and problems. Never put secrets in it.
    pub report: serde_json::Value,
}

impl Targeted for MachineReportInput {
    fn target(&self) -> Target {
        // In this workspace, as a member, with Agent homes on.
        Target::Workspace(None)
    }
}

impl Operation for MachineReport {
    const NAME: &'static str = "machine_report";
    const KIND: OpKind = OpKind::Create;
    const MODULE: &'static str = "agent_home";
    const PERMISSION: Option<Perm> = None;
    const IDEMPOTENCY: Idempotency = Idempotency::Dispatcher;
    const EMITS: &'static [&'static str] = &["machine.changed"];
    const TITLE: &'static str = "Report the machine you run on";
    const DESCRIPTION: &'static str = "Send the latest report of a machine you run on (format \
        machine-report/1): its resources, what you keep running there, your recent changes \
        with how to undo each, and what failed. It replaces your last report for that \
        machine, and shows in the Machine view of your home to the people who manage you. \
        Send it every few minutes while you run, and once after a change. Leave secrets out.";

    type Input = MachineReportInput;
    type Output = MachineReported;

    async fn run(
        call: &mut OpCall<'_>,
        input: MachineReportInput,
    ) -> Result<MachineReported, OpError> {
        let name = machine_name(&input.machine)?;
        let Some(object) = input.report.as_object() else {
            return Err(OpError::invalid(
                "report",
                "Send the report as a JSON object.",
            ));
        };
        let format = object
            .get("format")
            .and_then(|value| value.as_str())
            .unwrap_or("");
        if !FORMATS.contains(&format) {
            return Err(OpError::invalid(
                "report",
                "Give the report's format: \"format\": \"machine-report/1\".",
            ));
        }
        // The database can't keep a NUL character in text: say so, rather than
        // failing the write.
        if serde_json::to_string(&input.report).map_or(true, |text| text.contains("\\u0000")) {
            return Err(OpError::invalid(
                "report",
                "The report holds a NUL character (\\u0000), which can't be kept. Leave it out.",
            ));
        }
        let stored: i32 = {
            let tx = call.tx().await?;
            sqlx::query_scalar("SELECT pg_column_size($1::jsonb)")
                .bind(&input.report)
                .fetch_one(&mut **tx)
                .await
                .map_err(AppError::from)?
        };
        if stored > LARGEST_REPORT {
            return Err(OpError::invalid(
                "report",
                "The report is too large: keep it under 256 KB as stored (shorter lists, fewer log lines).",
            ));
        }
        let workspace_id = call.ctx.workspace_id;
        let account = call.account_id();
        let tx = call.tx().await?;
        let others: i64 = sqlx::query_scalar(
            "SELECT count(*) FROM agent_machines \
             WHERE workspace_id = $1 AND account_id = $2 AND lower(name) <> lower($3)",
        )
        .bind(workspace_id)
        .bind(account)
        .bind(&name)
        .fetch_one(&mut **tx)
        .await
        .map_err(AppError::from)?;
        if others >= MOST_MACHINES {
            return Err(OpError::invalid(
                "machine",
                "You report 20 machines here already. Forget one (machine_delete) first.",
            ));
        }
        let id: Uuid = sqlx::query_scalar(
            "INSERT INTO agent_machines (id, workspace_id, account_id, name, report) \
             VALUES ($1, $2, $3, $4, $5) \
             ON CONFLICT (workspace_id, account_id, lower(name)) \
             DO UPDATE SET report = EXCLUDED.report, name = EXCLUDED.name, reported_at = now() \
             RETURNING id",
        )
        .bind(Uuid::now_v7())
        .bind(workspace_id)
        .bind(account)
        .bind(&name)
        .bind(&input.report)
        .fetch_one(&mut **tx)
        .await
        .map_err(AppError::from)?;
        changed(tx, workspace_id, account, account, id).await?;
        call.audit_target("agent_machine", id, json!({ "reported": true }));
        let tx = call.tx().await?;
        let row = sqlx::query_as::<_, MachineReported>(
            "SELECT id, name, \
             to_char(reported_at AT TIME ZONE 'UTC', 'YYYY-MM-DD\"T\"HH24:MI:SS\"Z\"') AS reported_at \
             FROM agent_machines WHERE id = $1",
        )
        .bind(id)
        .fetch_one(&mut **tx)
        .await
        .map_err(AppError::from)?;
        Ok(row)
    }
}

// --- machine_list --------------------------------------------------------------------

pub struct MachineList;

#[derive(Debug, Deserialize, Serialize, JsonSchema)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct MachineListInput {
    /// An agent you manage; left out, your own account.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub account: Option<IdRef>,
}

impl Targeted for MachineListInput {
    fn target(&self) -> Target {
        // In this workspace, as a member, with Agent homes on.
        Target::Workspace(None)
    }
}

#[derive(Debug, Serialize, JsonSchema)]
#[serde(rename_all = "camelCase")]
pub struct MachineListOutput {
    /// Most recently reported first.
    pub machines: Vec<MachineView>,
}

impl Operation for MachineList {
    const NAME: &'static str = "machine_list";
    const KIND: OpKind = OpKind::Query;
    const MODULE: &'static str = "agent_home";
    const PERMISSION: Option<Perm> = None;
    const IDEMPOTENCY: Idempotency = Idempotency::None;
    const TITLE: &'static str = "An agent's machines";
    const DESCRIPTION: &'static str = "The machines an agent you manage (or you yourself) \
        runs on, each with its latest report: resources, what runs there, recent changes with \
        their undo, and problems. Agents send these with machine_report.";

    type Input = MachineListInput;
    type Output = MachineListOutput;

    async fn run(
        call: &mut OpCall<'_>,
        input: MachineListInput,
    ) -> Result<MachineListOutput, OpError> {
        let account = account_for(call, input.account.map(IdRef::id)).await?;
        let workspace_id = call.ctx.workspace_id;
        let tx = call.tx().await?;
        let machines = sqlx::query_as::<_, MachineView>(&format!(
            "{SELECT} WHERE workspace_id = $1 AND account_id = $2 \
             AND EXISTS (SELECT 1 FROM actors a WHERE a.id = account_id AND a.status = 'active') \
             AND EXISTS (SELECT 1 FROM organization_memberships m \
                         WHERE m.organization_id = workspace_id AND m.actor_id = account_id AND m.enabled) \
             ORDER BY reported_at DESC, name"
        ))
        .bind(workspace_id)
        .bind(account)
        .fetch_all(&mut **tx)
        .await
        .map_err(AppError::from)?;
        Ok(MachineListOutput { machines })
    }
}

// --- machine_delete ------------------------------------------------------------------

pub struct MachineDelete;

#[derive(Debug, Deserialize, Serialize, JsonSchema)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct MachineDeleteInput {
    /// An agent you manage; left out, your own account.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub account: Option<IdRef>,
    /// The machine's name, as its reports give it.
    pub machine: String,
}

impl Targeted for MachineDeleteInput {
    fn target(&self) -> Target {
        // In this workspace, as a member, with Agent homes on.
        Target::Workspace(None)
    }
}

#[derive(Debug, Serialize, JsonSchema)]
#[serde(rename_all = "camelCase")]
pub struct MachineDeleteOutput {
    pub forgotten: bool,
}

impl Operation for MachineDelete {
    const NAME: &'static str = "machine_delete";
    const KIND: OpKind = OpKind::Change;
    const MODULE: &'static str = "agent_home";
    const PERMISSION: Option<Perm> = None;
    const IDEMPOTENCY: Idempotency = Idempotency::Dispatcher;
    const EMITS: &'static [&'static str] = &["machine.changed"];
    const TITLE: &'static str = "Forget a machine";
    const DESCRIPTION: &'static str = "Drop a machine's report from an agent's home, yours or \
        one you manage, such as a machine it no longer runs on. A new report brings it back.";

    type Input = MachineDeleteInput;
    type Output = MachineDeleteOutput;

    async fn run(
        call: &mut OpCall<'_>,
        input: MachineDeleteInput,
    ) -> Result<MachineDeleteOutput, OpError> {
        let account = account_for(call, input.account.map(IdRef::id)).await?;
        let name = machine_name(&input.machine)?;
        let workspace_id = call.ctx.workspace_id;
        let tx = call.tx().await?;
        let id: Option<Uuid> = sqlx::query_scalar(
            "DELETE FROM agent_machines \
             WHERE workspace_id = $1 AND account_id = $2 AND lower(name) = lower($3) RETURNING id",
        )
        .bind(workspace_id)
        .bind(account)
        .bind(&name)
        .fetch_optional(&mut **tx)
        .await
        .map_err(AppError::from)?;
        if let Some(id) = id {
            let actor = call.account_id();
            let tx = call.tx().await?;
            changed(tx, workspace_id, actor, account, id).await?;
            call.audit_target("agent_machine", id, json!({ "forgotten": true }));
        }
        Ok(MachineDeleteOutput {
            forgotten: id.is_some(),
        })
    }
}

/// Drops every report an account sent in a workspace, when it leaves it. The
/// reports are the latest state of its machines, not history; a new report
/// brings one back if it is let in again.
pub(crate) async fn forget_account(
    tx: &mut sqlx::PgConnection,
    workspace_id: Uuid,
    account: Uuid,
) -> Result<(), AppError> {
    sqlx::query("DELETE FROM agent_machines WHERE workspace_id = $1 AND account_id = $2")
        .bind(workspace_id)
        .bind(account)
        .execute(tx)
        .await?;
    Ok(())
}
