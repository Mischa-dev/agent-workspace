//! Manage a start call in a space. The owner controls the ceiling. A
//! manager can narrow it here without changing the agent's memberships.
use crate::events::chat_wakes::{WakeHistory, history};
use rmcp::schemars::{self, JsonSchema};
use serde::{Deserialize, Serialize};
use serde_json::json;
use sqlx::{FromRow, PgConnection};
use uuid::Uuid;

use crate::{
    access,
    accounts::{self, Owner},
    delivery::{
        chat,
        connections::{self, Connection},
        read,
    },
    error::AppError,
    ops::{Idempotency, OpCall, OpError, OpKind, Operation, Perm, Target, Targeted, refs::IdRef},
};

pub struct AgentWakeGet;
pub struct AgentWakeSet;
pub struct AgentWakeClaim;

#[derive(Debug, Deserialize, Serialize, JsonSchema)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct AgentWakeGetInput {
    pub connection_id: IdRef,
    pub space: IdRef,
}

#[derive(Debug, Deserialize, Serialize, JsonSchema)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct AgentWakeSetInput {
    pub connection_id: IdRef,
    pub space: IdRef,
    pub expected_version: i64,
    /// The accountVersion from agent_wake_get, to detect edits made in other spaces.
    pub account_version: i64,
    /// Leave out to keep the account rule.
    pub ceiling: Option<WakeCeiling>,
    /// Leave out to restore the original subscription filters here.
    pub project: Option<ProjectWakes>,
}

#[derive(Debug, Deserialize, Serialize, JsonSchema)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct WakeCeiling {
    pub guidance: String,
    /// everyone, owner (you), team (you and your own agents), or selected.
    pub mode: String,
    /// For selected, accounts from this space. Selections outside it are retained.
    pub senders: Vec<IdRef>,
}

#[derive(Debug, Deserialize, Serialize, JsonSchema)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct ProjectWakes {
    pub follow_ups: bool,
    pub observe_only: bool,
    pub future_mentions: bool,
    pub mentions: Vec<IdRef>,
    /// Also hear original untagged posts by people in these channels only.
    pub all_messages: Vec<IdRef>,
    /// Left out, inherit the account ceiling. Otherwise intersect with it.
    pub senders: Option<Vec<IdRef>>,
    pub guidance: String,
}

#[derive(Debug, Serialize, JsonSchema, FromRow)]
#[serde(rename_all = "camelCase")]
pub struct WakeChannel {
    #[schemars(with = "String")]
    id: Uuid,
    name: String,
    accessible: bool,
    mentions: bool,
    all_messages: bool,
    manual_mentions: bool,
}

#[derive(Debug, Serialize, JsonSchema, FromRow)]
#[serde(rename_all = "camelCase")]
pub struct WakeSender {
    #[schemars(with = "String")]
    id: Uuid,
    name: String,
    handle: String,
    kind: String,
    allowed: bool,
    selected: bool,
    here: bool,
    mine: bool,
    me: bool,
}

#[derive(Debug, Serialize, JsonSchema)]
#[serde(rename_all = "camelCase")]
pub struct AgentWakeView {
    follow_ups: bool,
    observe_only: bool,
    owner_guidance: String,
    version: i64,
    account_version: i64,
    can_set_ceiling: bool,
    /// Only the ceiling editor sees whether selections outside this list remain.
    #[serde(skip_serializing_if = "Option::is_none")]
    retains_other_senders: Option<bool>,
    mode: String,
    my_rule: bool,
    managed: bool,
    future_mentions: bool,
    inherit: bool,
    guidance: String,
    channels: Vec<WakeChannel>,
    senders: Vec<WakeSender>,
    recent: Vec<WakeHistory>,
    paused: bool,
    accepts_replies: bool,
}

impl Targeted for AgentWakeGetInput {
    fn target(&self) -> Target {
        Target::Space(self.space.id())
    }
}
impl Targeted for AgentWakeSetInput {
    fn target(&self) -> Target {
        Target::Space(self.space.id())
    }
}

async fn managed(call: &mut OpCall<'_>, id: Uuid) -> Result<(Connection, bool), OpError> {
    let caller = call.ctx.caller.clone();
    let workspace = call.ctx.workspace_id;
    let tx = call.tx().await?;
    let connection = connections::load_any(tx, id)
        .await?
        .filter(|c| {
            c.is_call()
                && c.webhook_url.is_some()
                && c.subscription_key.is_none()
                && c.state != "removed"
                && (c.reaches_all || c.home_workspace_id == workspace)
        })
        .ok_or_else(|| OpError::not_found("That start call"))?;
    if access::may_manage_account(tx, &caller, connection.account_id)
        .await?
        .is_err()
    {
        return Err(OpError::not_found("That start call"));
    }
    let owner = accounts::load(tx, connection.account_id)
        .await?
        .and_then(|a| a.owner);
    let can_set = match owner {
        Some(Owner::Account(id)) => id == caller.account_id,
        Some(Owner::Workspace(id)) if id == workspace => access::check(
            tx,
            &caller,
            access::Need::permission(Perm::AgentsManageAny).writing(true),
            access::Target::Workspace(id),
        )
        .await?
        .is_ok(),
        _ => false,
    };
    Ok((
        connection,
        can_set && caller.limits.is_none() && caller.confined_space.is_none(),
    ))
}

async fn load(
    db: &mut PgConnection,
    c: &Connection,
    space: Uuid,
    workspace: Uuid,
    viewer: Uuid,
    can_set_ceiling: bool,
) -> Result<AgentWakeView, AppError> {
    #[derive(FromRow)]
    struct Policy {
        mode: String,
        account_version: i64,
        my_rule: bool,
        accepts_replies: bool,
        managed: bool,
        future_mentions: bool,
        inherit: bool,
        guidance: String,
        follow_ups: bool,
        observe_only: bool,
        owner_guidance: String,
        selection_size: Option<i32>,
    }
    let Policy {
        mode,
        account_version,
        my_rule,
        accepts_replies,
        managed,
        future_mentions,
        inherit,
        guidance,
        follow_ups,
        observe_only,
        owner_guidance,
        selection_size,
    } = sqlx::query_as::<_, Policy>(
        "SELECT a.wake_mode AS mode, a.wake_version AS account_version,
                COALESCE(a.wake_owner=$4,false) AS my_rule,
                a.accepts_reply_requests AS accepts_replies,
                w.connection_id IS NOT NULL AS managed,
                COALESCE(w.future_mentions,false) AS future_mentions,
                w.senders IS NULL AS inherit, COALESCE(w.guidance,'') AS guidance,
                COALESCE(w.follow_ups,false) AS follow_ups,
                COALESCE(w.observe_only,true) AS observe_only,
                CASE WHEN $5 AND a.wake_mode='selected' THEN (SELECT count(DISTINCT sid)::int FROM unnest(a.wake_senders) sid) END AS selection_size,
                CASE WHEN $5 THEN a.wake_guidance ELSE '' END AS owner_guidance
         FROM actors a LEFT JOIN agent_chat_wakes w ON w.connection_id=$2 AND w.space_id=$3
         WHERE a.id=$1",
    )
    .bind(c.account_id)
    .bind(c.id)
    .bind(space)
    .bind(viewer)
    .bind(can_set_ceiling)
    .fetch_one(&mut *db)
    .await?;
    let channels = sqlx::query_as::<_, WakeChannel>(
        r#"SELECT ch.id,ch.name,conversation_visible_to(ch.id,$3) AS accessible,
            COALESCE(ch.id=ANY(w.mentions),false) AS mentions,
            COALESCE(ch.id=ANY(w.all_messages),false) AS all_messages,
            CASE WHEN EXISTS (SELECT 1 FROM event_subscriptions s WHERE s.connection_id=$2)
              THEN EXISTS (SELECT 1 FROM event_subscriptions s WHERE s.connection_id=$2
                AND (s.workspace_ids IS NULL OR ch.workspace_id=ANY(s.workspace_ids))
                AND (s.space_ids IS NULL OR ch.project_id=ANY(s.space_ids))
                AND (s.conversation_ids IS NULL OR ch.id=ANY(s.conversation_ids))
                AND ((s.kinds && ARRAY['*','message.*','message.mentioned']) AND
                       (s.reasons IS NULL OR 'mentioned'=ANY(s.reasons))
                  OR (s.kinds && ARRAY['*','reply.*','reply.requested']) AND
                       (s.reasons IS NULL OR 'reply_required'=ANY(s.reasons))))
              ELSE true END AS manual_mentions
           FROM conversations ch LEFT JOIN agent_chat_wakes w ON w.connection_id=$2 AND w.space_id=$1
           WHERE ch.project_id=$1 AND ch.kind='channel' AND ch.archived_at IS NULL
             AND conversation_visible_to(ch.id,$4) ORDER BY lower(ch.name),ch.id"#,
    )
    .bind(space)
    .bind(c.id)
    .bind(c.account_id)
    .bind(viewer)
    .fetch_all(&mut *db).await?;
    let senders = sqlx::query_as::<_, WakeSender>(
        r#"SELECT a.id,m.display_name AS name,m.handle,a.account_kind AS kind,
              COALESCE(chat_sender_allowed(recipient,a),false) AS allowed,
              a.id=ANY(recipient.wake_senders) AS selected,
              COALESCE(a.id=ANY(w.senders),false) AS here,
              COALESCE(a.owner_account_id=$4 AND a.account_kind='agent',false) AS mine,
              a.id=$4 AS me
           FROM project_memberships m JOIN actors a ON a.id=m.actor_id
           JOIN actors recipient ON recipient.id=$3
           LEFT JOIN agent_chat_wakes w ON w.connection_id=$2 AND w.space_id=$1
           WHERE m.project_id=$1 AND m.enabled AND a.status='active' AND a.id<>$3
           ORDER BY a.id=$4 DESC,lower(m.display_name),a.id"#,
    )
    .bind(space)
    .bind(c.id)
    .bind(c.account_id)
    .bind(viewer)
    .fetch_all(&mut *db)
    .await?;
    let recent = history(db, c, space, viewer).await?;
    let paused = crate::statuses::paused_in(db, c.account_id)
        .await?
        .iter()
        .any(|p| p.is_none_or(|id| id == workspace));
    Ok(AgentWakeView {
        follow_ups,
        observe_only,
        owner_guidance,
        version: c.version,
        account_version,
        can_set_ceiling,
        retains_other_senders: selection_size
            .map(|size| size as usize > senders.iter().filter(|s| s.selected).count()),
        my_rule,
        accepts_replies,
        mode,
        managed,
        future_mentions,
        inherit,
        guidance,
        channels,
        senders,
        recent,
        paused,
    })
}

impl Operation for AgentWakeGet {
    const NAME: &'static str = "agent_wake_get";
    const KIND: OpKind = OpKind::Describe;
    const MODULE: &'static str = "agents";
    const PERMISSION: Option<Perm> = Some(Perm::AgentsManage);
    const IDEMPOTENCY: Idempotency = Idempotency::None;
    const TITLE: &'static str = "Inspect chat wake rules";
    const DESCRIPTION: &'static str = "See a managed account's sender ceiling, this space's channel rules and recent start call and reply activity.";
    type Input = AgentWakeGetInput;
    type Output = AgentWakeView;
    async fn run(call: &mut OpCall<'_>, input: Self::Input) -> Result<Self::Output, OpError> {
        let (c, owner) = managed(call, input.connection_id.id()).await?;
        let (workspace, viewer) = (call.ctx.workspace_id, call.account_id());
        Ok(load(
            call.tx().await?,
            &c,
            input.space.id(),
            workspace,
            viewer,
            owner,
        )
        .await?)
    }
}

fn checked(ids: Vec<IdRef>, allowed: &[Uuid]) -> Result<Vec<Uuid>, OpError> {
    if ids.len() > 500 || ids.iter().any(|id| !allowed.contains(&id.id())) {
        return Err(OpError::invalid(
            "project",
            "Choose up to 500 available accounts or channels in this space.",
        ));
    }
    Ok(ids.into_iter().map(IdRef::id).collect())
}

impl Operation for AgentWakeSet {
    const NAME: &'static str = "agent_wake_set";
    const KIND: OpKind = OpKind::Change;
    const MODULE: &'static str = "agents";
    const PERMISSION: Option<Perm> = Some(Perm::AgentsManage);
    const IDEMPOTENCY: Idempotency = Idempotency::Dispatcher;
    const EMITS: &'static [&'static str] = &["connection.changed"];
    const TITLE: &'static str = "Set chat wake rules";
    const DESCRIPTION: &'static str = "Replace chat filters for this start call in one space or restore its subscriptions. Only the owner can change the account ceiling. Does not grant access or change an external routine.";
    type Input = AgentWakeSetInput;
    type Output = AgentWakeView;
    async fn run(call: &mut OpCall<'_>, input: Self::Input) -> Result<Self::Output, OpError> {
        let (workspace, viewer, space) =
            (call.ctx.workspace_id, call.account_id(), input.space.id());
        let id = input.connection_id.id();
        // A delegated app may not expand an existing destination past
        // the grant which set it up. Keep these changes in settings.
        if call.ctx.caller.limits.is_some() || call.ctx.caller.confined_space.is_some() {
            return Err(OpError::invalid(
                "connectionId",
                "Change wake rules in account settings.",
            ));
        }
        let mut c = super::managed_connection(call, id).await?;
        let (_, owner) = managed(call, id).await?;
        if input.expected_version != c.version {
            return Err(AppError::VersionConflict {
                resource: "connection",
                current_version: c.version,
            }
            .into());
        }
        let tx = call.tx().await?;
        let current =
            sqlx::query_scalar::<_, i64>("SELECT wake_version FROM actors WHERE id=$1 FOR UPDATE")
                .bind(c.account_id)
                .fetch_one(&mut **tx)
                .await
                .map_err(AppError::from)?;
        if current != input.account_version {
            return Err(AppError::VersionConflict {
                resource: "wake rule",
                current_version: current,
            }
            .into());
        }
        let view = load(tx, &c, space, workspace, viewer, owner).await?;
        let members = view.senders.iter().map(|s| s.id).collect::<Vec<_>>();
        let changing = input.ceiling.is_some();
        if let Some(ceiling) = input.ceiling {
            if !owner
                || !matches!(
                    ceiling.mode.as_str(),
                    "everyone" | "owner" | "team" | "selected"
                )
            {
                return Err(OpError::invalid(
                    "ceiling",
                    "Only the account owner can set the sender rule.",
                ));
            }
            if ceiling.guidance.chars().count() > 1500 {
                return Err(OpError::invalid(
                    "guidance",
                    "Keep guidance within 1500 characters.",
                ));
            }
            let mut ids = checked(ceiling.senders, &members)?;
            if ceiling.mode == "selected" {
                let others = sqlx::query_scalar::<_, Uuid>(
                    "SELECT unnest(wake_senders) FROM actors WHERE id=$1 AND wake_mode='selected'",
                )
                .bind(c.account_id)
                .fetch_all(&mut **tx)
                .await
                .map_err(AppError::from)?;
                ids.extend(others.into_iter().filter(|id| !members.contains(id)));
                if ids.is_empty() {
                    return Err(OpError::invalid("senders", "Select at least one sender."));
                }
                if ids.len() > 500 {
                    return Err(OpError::invalid(
                        "senders",
                        "Select up to 500 accounts across all spaces.",
                    ));
                }
            } else {
                ids.clear();
            }
            sqlx::query("UPDATE actors SET wake_mode=$2,
                wake_owner=CASE WHEN wake_mode=$2 AND wake_owner IS NOT NULL THEN wake_owner ELSE $3 END,
                wake_senders=$4,wake_guidance=$5,wake_version=wake_version+1 WHERE id=$1",
            )
            .bind(c.account_id)
            .bind(ceiling.mode)
            .bind(viewer)
            .bind(ids)
            .bind(ceiling.guidance.trim())
            .execute(&mut **tx)
            .await
            .map_err(AppError::from)?;
        }
        let managed_here = input.project.is_some();
        if let Some(project) = input.project {
            let channels = view
                .channels
                .iter()
                .filter(|ch| ch.accessible)
                .map(|ch| ch.id)
                .collect::<Vec<_>>();
            let mut mentions = checked(project.mentions, &channels)?;
            let mut all = checked(project.all_messages, &channels)?;
            // Only edit the channels available to both accounts. Preserve
            // the rest without putting their identities in the response.
            if let Some((old_mentions, old_all)) = sqlx::query_as::<_, (Vec<Uuid>, Vec<Uuid>)>(
                "SELECT mentions,all_messages FROM agent_chat_wakes WHERE connection_id=$1 AND space_id=$2 AND workspace_id=$3",
            )
            .bind(id).bind(space).bind(workspace)
            .fetch_optional(&mut **tx).await.map_err(AppError::from)? {
                mentions.extend(old_mentions.into_iter().filter(|id| !channels.contains(id)));
                all.extend(old_all.into_iter().filter(|id| !channels.contains(id)));
                if mentions.len() > 500 || all.len() > 500 {
                    return Err(OpError::invalid("project", "Select up to 500 channels per list, including saved channels outside this view."));
                }
            }
            let senders = project
                .senders
                .map(|ids| checked(ids, &members))
                .transpose()?;
            if senders.as_ref().is_some_and(Vec::is_empty)
                || project.guidance.chars().count() > 1500
            {
                return Err(OpError::invalid(
                    "project",
                    "Choose at least one sender or inherit. Keep guidance within 1500 characters.",
                ));
            }
            let member = sqlx::query_scalar::<_, bool>(
                "SELECT EXISTS (SELECT 1 FROM project_memberships m JOIN projects p ON p.id=m.project_id
                WHERE m.project_id=$1 AND m.actor_id=$2 AND m.enabled AND p.organization_id=$3 AND p.archived_at IS NULL)",
            )
            .bind(space)
            .bind(c.account_id)
            .bind(workspace)
            .fetch_one(&mut **tx)
            .await
            .map_err(AppError::from)?;
            if !member {
                return Err(OpError::invalid(
                    "space",
                    "The account must belong to this space.",
                ));
            }
            sqlx::query(
                "INSERT INTO agent_chat_wakes AS old (workspace_id,space_id,connection_id,future_mentions,mentions,all_messages,senders,guidance,follow_ups,observe_only)
                 VALUES ($1,$2,$3,$4,$5,$6,$7,$8,$9,$10)
                 ON CONFLICT (connection_id,space_id) DO UPDATE SET
                    future_mentions=$4,mentions=$5,all_messages=$6,senders=$7,
                    guidance=$8,follow_ups=$9,observe_only=$10,
                    optional_since=CASE WHEN
                      (old.future_mentions,old.senders,old.follow_ups,old.observe_only)
                      IS DISTINCT FROM ($4,$7,$9,$10)
                    THEN now() ELSE old.optional_since END,
                    channel_since=COALESCE((
                      SELECT jsonb_object_agg(ch, CASE
                        WHEN (ch=ANY($5),ch=ANY($6)) IS DISTINCT FROM
                             (ch=ANY(old.mentions),ch=ANY(old.all_messages))
                        THEN to_jsonb(now()) ELSE old.channel_since->ch::text END)
                      FROM unnest($5 || $6) ch
                    ), '{}'::jsonb)",
            )
            .bind(workspace)
            .bind(space)
            .bind(id)
            .bind(project.future_mentions)
            .bind(mentions)
            .bind(all)
            .bind(senders)
            .bind(project.guidance.trim())
            .bind(project.follow_ups)
            .bind(project.observe_only)
            .execute(&mut **tx)
            .await
            .map_err(AppError::from)?;
        } else {
            sqlx::query(
                "DELETE FROM agent_chat_wakes WHERE connection_id=$1 AND space_id=$2 AND workspace_id=$3",
            )
            .bind(id)
            .bind(space)
            .bind(workspace)
            .execute(&mut **tx)
            .await
            .map_err(AppError::from)?;
        }
        c.version = sqlx::query_scalar(
                "UPDATE agent_connections SET version=version+1,updated_at=now() WHERE id=$1 RETURNING version",
            )
        .bind(id)
        .fetch_one(&mut **tx)
        .await
        .map_err(AppError::from)?;
        super::changed(tx, &c).await?;
        let result = load(tx, &c, space, workspace, viewer, owner).await?;
        call.audit_target(
            "connection",
            id,
            json!({
                "space":space,"managed":managed_here,"ceilingChanged":changing,"version":c.version
            }),
        );
        Ok(result)
    }
}

#[derive(Debug, Deserialize, Serialize, JsonSchema)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct AgentWakeClaimInput {
    pub space: IdRef,
    pub connection_id: IdRef,
    /// The evt_ id from the start call.
    pub event_id: String,
}
impl Targeted for AgentWakeClaimInput {
    fn target(&self) -> Target {
        Target::Space(self.space.id())
    }
}

#[derive(Debug, Serialize, JsonSchema)]
#[serde(rename_all = "camelCase")]
pub struct WakeWork {
    pub attention: String,
    pub reply_required: bool,
    pub owner_guidance: String,
    pub guidance: String,
    pub conversation_id: String,
    pub message_id: String,
    pub reply_request_id: String,
}

impl Operation for AgentWakeClaim {
    const NAME: &'static str = "agent_wake_claim";
    const EMITS: &'static [&'static str] = &["connection.changed"];
    const KIND: OpKind = OpKind::Change;
    const MODULE: &'static str = "agents";
    const PERMISSION: Option<Perm> = Some(Perm::ProjectsView);
    const IDEMPOTENCY: Idempotency = Idempotency::Dispatcher;
    const TITLE: &'static str = "Take a chat wake once";
    const DESCRIPTION: &'static str = "As the recipient of a managed start call, take one event while it is still allowed. Use a fresh request id per run. For delivery_pending, acknowledge the POST first and retry with the same request id after one second, up to five retries. Stop on a missing event. Use reply_claim and reply_send. Pass quietly with reply_pass for optional attention. Release required asks with a reason if blocked. Guidance is advisory.";
    type Input = AgentWakeClaimInput;
    type Output = WakeWork;
    async fn run(call: &mut OpCall<'_>, input: Self::Input) -> Result<Self::Output, OpError> {
        let missing = || OpError::not_found("That wake");
        let id = input.connection_id.id();
        let event_id = input
            .event_id
            .strip_prefix("evt_")
            .and_then(|s| s.parse::<Uuid>().ok())
            .ok_or_else(missing)?;
        let (account, workspace, space) =
            (call.account_id(), call.ctx.workspace_id, input.space.id());
        let tx = call.tx().await?;
        let c = connections::load_shared(tx, id)
            .await?
            .filter(|c| {
                c.is_call()
                    && !c.lapsed()
                    && c.subscription_key.is_none()
                    && c.account_id == account
                    && c.state == "active"
                    && c.webhook_url.is_some()
            })
            .ok_or_else(missing)?;
        if !connections::reach(tx, &c).await?.contains(&workspace)
            || crate::statuses::paused_in(tx, account)
                .await?
                .iter()
                .any(|p| p.is_none_or(|w| w == workspace))
        {
            return Err(missing());
        }
        let chat::Receipt {
            position,
            guidance,
            owner_guidance,
            attention,
            pending,
        } = chat::receipt(tx, id, event_id, space, workspace, account)
            .await?
            .ok_or_else(missing)?;
        let event = crate::events::logged_at(tx, position)
            .await
            .map_err(AppError::from)?
            .ok_or_else(missing)?;
        if chat::decisions(tx, id, vec![position])
            .await?
            .get(&position)
            .map(String::as_str)
            != Some(attention.as_str())
        {
            return Err(missing());
        }
        if c.made_through_app {
            let Some(limit) = crate::delivery::push::app_limit(tx, &c).await? else {
                return Err(missing());
            };
            if !read::within_limits(&limit, &event) {
                return Err(missing());
            }
        }
        if let Some(module) = crate::automations::in_project_kind(
            crate::modules::manifest::of_event(&event.event_type),
            false,
        ) && !crate::modules::state::in_space(tx, workspace, space)
            .await?
            .contains(&module.id)
        {
            return Err(missing());
        }
        // The receiver can run before the sender records its response.
        // Return promptly after all current permission checks. Waiting here
        // would hold the locks that the sender needs to confirm delivery.
        // This refusal rolls back the request ID and creates no reply.
        if pending {
            return Err(OpError::DeliveryPending);
        }
        let conversation = event
            .access_thing_id
            .or(event.conversation_id)
            .ok_or_else(missing)?;
        let thing = event.thing_id.ok_or_else(missing)?;
        let (message_id, request) = if attention == "optional" {
            let request =
                crate::replies::optional_chat_request(tx, space, conversation, thing, account)
                    .await?
                    .ok_or_else(missing)?;
            (thing.to_string(), request)
        } else {
            (
                event.payload["messageId"]
                    .as_str()
                    .ok_or_else(missing)?
                    .to_owned(),
                thing,
            )
        };
        let work = WakeWork {
            reply_required: attention == "required",
            attention,
            owner_guidance,
            guidance,
            conversation_id: conversation.to_string(),
            message_id,
            reply_request_id: request.to_string(),
        };
        sqlx::query(
                "UPDATE deliveries SET wake_taken_at=now() WHERE connection_id=$1 AND event_position=$2",
            )
        .bind(id)
        .bind(position)
        .execute(&mut **tx)
        .await
        .map_err(AppError::from)?;
        super::changed(tx, &c).await?;
        call.audit_target("connection", id, json!({"event":event_id,"space":space}));
        Ok(work)
    }
}
