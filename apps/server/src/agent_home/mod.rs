//! Agent homes in Messages: any agent a person pins opens as its own place,
//! with its chat (the DM between them), side chats (named threads in that
//! DM), an Activity timeline and the views the agent declares for itself.
//!
//! Nothing here knows any particular agent. The pins are each person's own;
//! the views are the agent's, set by it or by whoever manages it
//! (`access::may_manage_account`). Activity is read from what the workspace
//! already records (runs, requests, reply requests, tasks and the event
//! log), each row checked against the reader: `run_visible_to`,
//! `request_visible_to`, `conversation_visible_to`, `subject_visible_to`
//! and `delivery_visible`. A reader sees no more of an agent's work through
//! its home than they would see by opening each thing.

pub mod ops;

use chrono::{DateTime, Utc};
use rmcp::schemars::{self, JsonSchema};
use serde::{Deserialize, Serialize};
use sqlx::{FromRow, Postgres, Transaction};
use uuid::Uuid;

use crate::{
    accounts,
    error::AppError,
    events::{self, Audience, NewEvent, catalog},
};

/// How far the caller's credential reaches, bound into every Activity
/// read: a token's or an app's limits and an older one-space credential
/// ([`crate::access::Bounds`]), and an agent's connection, whose rules
/// decide the spaces it reaches. A row outside it isn't shown, whatever
/// the account itself could see.
#[derive(Clone, Debug, Default)]
pub struct Reach {
    pub spaces: Option<Vec<Uuid>>,
    pub direct: Option<Vec<Uuid>>,
    pub connection: Option<Uuid>,
}

impl Reach {
    pub fn of(caller: &crate::access::Caller) -> Self {
        let bounds = crate::access::Bounds::of(caller);
        Self {
            spaces: bounds.spaces,
            direct: bounds.direct,
            connection: caller.connection_id,
        }
    }

    /// The SQL condition for a row in `space` (or in none, the direct
    /// scope standing for none) about `conversation`, with the reach bound
    /// as parameters `$first` (spaces), `$first+1` (direct) and `$first+2`
    /// (connection).
    pub fn condition(space: &str, conversation: &str, first: usize) -> String {
        let (spaces, direct, connection) = (first, first + 1, first + 2);
        format!(
            "(credential_reaches({space}, {conversation}, ${spaces}::uuid[], ${direct}::uuid[]) \
             AND (${connection}::uuid IS NULL OR {space} IS NULL OR {space} = direct_scope_id() \
                  OR agent_connection_can_access(${connection}, {space})))"
        )
    }
}

/// The most agents one person keeps pinned in a workspace.
pub const MAX_PINS: i64 = 50;
/// The most views an agent declares for its home (the table's CHECK too).
pub const MAX_VIEWS: usize = 20;
/// The newest facts an Activity read looks through for one page.
const SCAN: i64 = 1_000;

/// An agent as its home shows it.
#[derive(Clone, Debug, Serialize, JsonSchema, FromRow)]
#[serde(rename_all = "camelCase")]
pub struct AgentCard {
    #[schemars(with = "String")]
    pub id: Uuid,
    /// Its name in this workspace.
    pub name: String,
}

/// A view an agent declares for its home: a link to something in the
/// workspace (drawn live where the app can draw it), or a panel of a
/// connected module. Exactly one of `href` and `panel`.
#[derive(Clone, Debug, Deserialize, Serialize, JsonSchema, PartialEq, Eq)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct AgentHomeView {
    /// A short key, unique in the home: lower case, digits, - and _.
    pub key: String,
    /// What the nav calls it (at most 60 characters).
    pub label: String,
    /// An icon name the app knows, such as "file", "table" or "chart".
    /// Left out or unknown, a plain one is drawn.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub icon: Option<String>,
    /// The app's own address for it, starting with "/" (a page, a
    /// collection view, a dashboard, a sheet...). The reader's own access
    /// decides what it shows.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub href: Option<String>,
    /// A panel of a connected module, drawn in the home.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub panel: Option<AgentHomePanel>,
}

/// A connected module's panel, declared for the `agent.home` slot.
#[derive(Clone, Debug, Deserialize, Serialize, JsonSchema, PartialEq, Eq)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct AgentHomePanel {
    /// The connected module's id (module_panel_list gives it).
    pub module: String,
    /// The panel's key in its manifest.
    pub panel: String,
}

fn one_line(value: &str, max: usize) -> bool {
    let length = value.chars().count();
    length >= 1 && length <= max && value == value.trim() && !value.chars().any(char::is_control)
}

fn simple_key(value: &str, max: usize) -> bool {
    let mut chars = value.chars();
    value.len() <= max
        && chars.next().is_some_and(|first| first.is_ascii_lowercase())
        && chars.all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == '-' || c == '_')
}

/// An address inside the app: one leading "/", no scheme, host or
/// backslash, no control characters.
fn app_address(value: &str) -> bool {
    value.len() <= 500
        && value.starts_with('/')
        && !value.starts_with("//")
        && !value.contains('\\')
        && !value.contains("://")
        && !value.chars().any(|c| c.is_control() || c.is_whitespace())
}

/// Checks a declared list, saying which field is wrong.
pub fn validate_views(views: &[AgentHomeView]) -> Result<(), (&'static str, &'static str)> {
    if views.len() > MAX_VIEWS {
        return Err(("views", "An agent's home holds at most 20 views."));
    }
    let mut keys = std::collections::HashSet::new();
    for view in views {
        if !simple_key(&view.key, 40) {
            return Err((
                "views.key",
                "Use a key of lower-case letters, digits, - and _, starting with a letter, up to 40 characters.",
            ));
        }
        if !keys.insert(view.key.as_str()) {
            return Err(("views.key", "Each view needs its own key."));
        }
        if !one_line(&view.label, 60) {
            return Err((
                "views.label",
                "Use a label of one line, up to 60 characters.",
            ));
        }
        if view
            .icon
            .as_deref()
            .is_some_and(|icon| !simple_key(icon, 40))
        {
            return Err((
                "views.icon",
                "Use an icon name such as file, table or chart.",
            ));
        }
        match (&view.href, &view.panel) {
            (Some(href), None) if app_address(href) => {}
            (Some(_), None) => {
                return Err((
                    "views.href",
                    "Use the app's own address for it: the path of its link, starting with one /.",
                ));
            }
            (None, Some(panel)) => {
                if !one_line(&panel.module, 80) || !one_line(&panel.panel, 80) {
                    return Err((
                        "views.panel",
                        "Name the connected module and its panel, each up to 80 characters.",
                    ));
                }
            }
            _ => {
                return Err((
                    "views",
                    "Give each view either an href or a panel, not both.",
                ));
            }
        }
    }
    Ok(())
}

/// The agent `agent` as `workspace` names it, when it is an agent or app
/// account that is a member there. People have no home here: their DMs
/// stay ordinary conversations.
pub async fn agent_in(
    transaction: &mut Transaction<'_, Postgres>,
    workspace: Uuid,
    agent: Uuid,
) -> Result<Option<AgentCard>, AppError> {
    let Some(account) = accounts::load(transaction, agent).await? else {
        return Ok(None);
    };
    // kind-check: mechanical (a home is the place of an account that has an owner: an agent or app)
    if !account.kind.has_owner() {
        return Ok(None);
    }
    Ok(sqlx::query_as::<_, AgentCard>(&format!(
        r#"
        SELECT membership.actor_id AS id, COALESCE({name}, 'Agent') AS name
        FROM organization_memberships membership
        JOIN actors account ON account.id = membership.actor_id AND account.status = 'active'
        WHERE membership.organization_id = $1 AND membership.actor_id = $2
          AND membership.enabled
        "#,
        name = events::activity::name_of("membership.actor_id"),
    ))
    .bind(workspace)
    .bind(agent)
    .fetch_optional(&mut **transaction)
    .await?)
}

/// The most agents [`agents_in`] lists.
pub const MAX_LISTED_AGENTS: i64 = 500;

/// Every account with a home in `workspace` ([`agent_in`] for each): its
/// agents and apps that are members there, by name.
pub async fn agents_in(
    transaction: &mut Transaction<'_, Postgres>,
    workspace: Uuid,
) -> Result<Vec<AgentCard>, AppError> {
    Ok(sqlx::query_as::<_, AgentCard>(&format!(
        r#"
        SELECT membership.actor_id AS id, COALESCE({name}, 'Agent') AS name
        FROM organization_memberships membership
        JOIN actors account ON account.id = membership.actor_id
        WHERE membership.organization_id = $1 AND membership.enabled
          AND account.status = 'active'
          AND account.account_kind IN ('agent', 'app') -- kind-check: mechanical (a home is the place of an account that has an owner)
        ORDER BY lower(COALESCE({name}, 'Agent')), membership.actor_id
        LIMIT {MAX_LISTED_AGENTS}
        "#,
        name = events::activity::name_of("membership.actor_id"),
    ))
    .bind(workspace)
    .fetch_all(&mut **transaction)
    .await?)
}

/// Is `agent` pinned by `account` in `workspace`?
pub async fn is_pinned(
    transaction: &mut Transaction<'_, Postgres>,
    workspace: Uuid,
    account: Uuid,
    agent: Uuid,
) -> Result<bool, AppError> {
    Ok(sqlx::query_scalar::<_, bool>(
        "SELECT EXISTS (SELECT 1 FROM agent_home_pins \
         WHERE workspace_id = $1 AND account_id = $2 AND agent_id = $3)",
    )
    .bind(workspace)
    .bind(account)
    .bind(agent)
    .fetch_one(&mut **transaction)
    .await?)
}

/// One pinned agent.
#[derive(Clone, Debug, FromRow)]
pub struct PinRow {
    pub agent_id: Uuid,
    pub name: String,
    pub position: i32,
}

/// `account`'s pinned agents in `workspace`, in their order; agents no
/// longer in the workspace are left out.
pub async fn pins(
    transaction: &mut Transaction<'_, Postgres>,
    workspace: Uuid,
    account: Uuid,
) -> Result<Vec<PinRow>, AppError> {
    Ok(sqlx::query_as::<_, PinRow>(&format!(
        r#"
        SELECT pin.agent_id, COALESCE({name}, 'Agent') AS name, pin.position
        FROM agent_home_pins pin
        JOIN organization_memberships membership
          ON membership.organization_id = pin.workspace_id
         AND membership.actor_id = pin.agent_id AND membership.enabled
        WHERE pin.workspace_id = $1 AND pin.account_id = $2
        ORDER BY pin.position, pin.created_at, pin.agent_id
        LIMIT {MAX_PINS}
        "#,
        name = events::activity::name_of("pin.agent_id"),
    ))
    .bind(workspace)
    .bind(account)
    .fetch_all(&mut **transaction)
    .await?)
}

/// Pin `agent` for `account` (at `position`, else after the others), or
/// unpin it. Says whether anything changed.
pub async fn set_pin(
    transaction: &mut Transaction<'_, Postgres>,
    workspace: Uuid,
    account: Uuid,
    agent: Uuid,
    pinned: bool,
    position: Option<i32>,
) -> Result<bool, AppError> {
    let changed = if pinned {
        // One pin change at a time for this person here, so two at once
        // can't both pass the limit: their own membership row is the lock.
        sqlx::query(
            "SELECT 1 FROM organization_memberships \
             WHERE organization_id = $1 AND actor_id = $2 FOR NO KEY UPDATE",
        )
        .bind(workspace)
        .bind(account)
        .execute(&mut **transaction)
        .await?;
        let count = sqlx::query_scalar::<_, i64>(
            // As `pins` lists them: an agent no longer here takes no slot.
            "SELECT count(*) FROM agent_home_pins pin \
             JOIN organization_memberships membership \
               ON membership.organization_id = pin.workspace_id \
              AND membership.actor_id = pin.agent_id AND membership.enabled \
             WHERE pin.workspace_id = $1 AND pin.account_id = $2",
        )
        .bind(workspace)
        .bind(account)
        .fetch_one(&mut **transaction)
        .await?;
        if count >= MAX_PINS && !is_pinned(transaction, workspace, account, agent).await? {
            return Err(AppError::Validation("pins"));
        }
        // A slot an agent no longer here held is taken back for good, so
        // that agent coming back can't push this pin off the list.
        sqlx::query(
            "DELETE FROM agent_home_pins pin \
             WHERE pin.workspace_id = $1 AND pin.account_id = $2 AND pin.agent_id <> $3 \
               AND (SELECT count(*) FROM agent_home_pins kept \
                    WHERE kept.workspace_id = $1 AND kept.account_id = $2) >= $4 \
               AND NOT EXISTS (SELECT 1 FROM organization_memberships membership \
                               WHERE membership.organization_id = pin.workspace_id \
                                 AND membership.actor_id = pin.agent_id AND membership.enabled)",
        )
        .bind(workspace)
        .bind(account)
        .bind(agent)
        .bind(MAX_PINS)
        .execute(&mut **transaction)
        .await?;
        sqlx::query(
            r#"
            INSERT INTO agent_home_pins (workspace_id, account_id, agent_id, position)
            VALUES ($1, $2, $3, COALESCE($4, (
                SELECT LEAST(COALESCE(max(position) + 1, 0), 999) FROM agent_home_pins
                WHERE workspace_id = $1 AND account_id = $2)))
            ON CONFLICT (workspace_id, account_id, agent_id)
            DO UPDATE SET position = COALESCE($4, agent_home_pins.position)
            WHERE agent_home_pins.position IS DISTINCT FROM COALESCE($4, agent_home_pins.position)
            "#,
        )
        .bind(workspace)
        .bind(account)
        .bind(agent)
        .bind(position.map(|p| p.clamp(0, 999)))
        .execute(&mut **transaction)
        .await?
        .rows_affected()
            > 0
    } else {
        sqlx::query(
            "DELETE FROM agent_home_pins WHERE workspace_id = $1 AND account_id = $2 AND agent_id = $3",
        )
        .bind(workspace)
        .bind(account)
        .bind(agent)
        .execute(&mut **transaction)
        .await?
        .rows_affected()
            > 0
    };
    if changed {
        events::emit(
            transaction,
            NewEvent {
                id: Uuid::now_v7(),
                ty: &catalog::AGENT_HOME_PINS_CHANGED,
                workspace_id: Some(workspace),
                space_id: None,
                thing: None,
                access_thing: None,
                version: None,
                changes: &[],
                audience: Audience::Account(account),
                payload: serde_json::json!({ "agentId": agent }),
                actor: None,
            },
        )
        .await?;
    }
    Ok(changed)
}

/// The views `agent` declares in `workspace`, and their version (0 before
/// any were set).
pub async fn views(
    transaction: &mut Transaction<'_, Postgres>,
    workspace: Uuid,
    agent: Uuid,
) -> Result<(Vec<AgentHomeView>, i64), AppError> {
    let row = sqlx::query_as::<_, (serde_json::Value, i64)>(
        "SELECT views, version FROM agent_home_views WHERE workspace_id = $1 AND agent_id = $2",
    )
    .bind(workspace)
    .bind(agent)
    .fetch_optional(&mut **transaction)
    .await?;
    Ok(match row {
        // Stored by `set_views` alone, after `validate_views`: a row that
        // no longer reads is shown as no views rather than failing the home.
        Some((value, version)) => (serde_json::from_value(value).unwrap_or_default(), version),
        None => (Vec::new(), 0),
    })
}

/// Replace `agent`'s declared views in `workspace`. `expected` is the
/// version the writer read (0 before any); a stale one is a conflict.
/// Returns the new version.
pub async fn set_views(
    transaction: &mut Transaction<'_, Postgres>,
    workspace: Uuid,
    agent: Uuid,
    writer: Uuid,
    list: &[AgentHomeView],
    expected: Option<i64>,
) -> Result<i64, AppError> {
    let value = serde_json::to_value(list).map_err(|_| AppError::Internal("views"))?;
    let current = sqlx::query_scalar::<_, i64>(
        "SELECT version FROM agent_home_views WHERE workspace_id = $1 AND agent_id = $2 FOR UPDATE",
    )
    .bind(workspace)
    .bind(agent)
    .fetch_optional(&mut **transaction)
    .await?
    .unwrap_or(0);
    let conflict = |current_version| AppError::VersionConflict {
        resource: "agent home views",
        current_version,
    };
    if let Some(expected) = expected
        && expected != current
    {
        return Err(conflict(current));
    }
    // The check holds in the write too: two first writers both read no
    // row (nothing to lock), and the second meets the first's row here.
    let checked = expected.map(|_| current);
    let version = sqlx::query_scalar::<_, i64>(
        r#"
        INSERT INTO agent_home_views (workspace_id, agent_id, views, updated_by_account_id)
        VALUES ($1, $2, $3, $4)
        ON CONFLICT (workspace_id, agent_id) DO UPDATE
           SET views = EXCLUDED.views, version = agent_home_views.version + 1,
               updated_by_account_id = EXCLUDED.updated_by_account_id, updated_at = now()
         WHERE $5::bigint IS NULL OR agent_home_views.version = $5
        RETURNING version
        "#,
    )
    .bind(workspace)
    .bind(agent)
    .bind(value)
    .bind(writer)
    .bind(checked)
    .fetch_optional(&mut **transaction)
    .await?
    .ok_or_else(|| conflict(current + 1))?;
    events::emit(
        transaction,
        NewEvent {
            id: Uuid::now_v7(),
            ty: &catalog::AGENT_HOME_VIEWS_CHANGED,
            workspace_id: Some(workspace),
            space_id: None,
            thing: None,
            access_thing: None,
            version: Some(version),
            changes: &["views"],
            audience: Audience::Workspace,
            payload: serde_json::json!({ "agentId": agent }),
            actor: None,
        },
    )
    .await?;
    Ok(version)
}

/// A reply someone asked the agent for, still open.
#[derive(Clone, Debug, Serialize, JsonSchema, FromRow)]
#[serde(rename_all = "camelCase")]
pub struct OpenReply {
    #[schemars(with = "String")]
    pub id: Uuid,
    /// pending (asked, not taken up yet) or claimed (working on it).
    pub status: String,
    #[schemars(with = "String")]
    pub conversation_id: Uuid,
    /// The conversation's kind: channel, thread, dm or group.
    pub conversation_kind: String,
    /// Its space; none for a DM or group, or a thread under one.
    #[schemars(with = "Option<String>")]
    pub space_id: Option<Uuid>,
    /// A thread's conversation.
    #[schemars(with = "Option<String>")]
    pub parent_id: Option<Uuid>,
    /// The conversation's name, as the reader may see it.
    pub place: Option<String>,
    #[schemars(with = "String")]
    pub message_id: Uuid,
    pub asked_at: DateTime<Utc>,
}

/// The replies `agent` was asked for and hasn't finished, in conversations
/// `viewer` can read (in `workspace`, or DMs and groups), newest first.
pub async fn open_replies(
    transaction: &mut Transaction<'_, Postgres>,
    workspace: Uuid,
    agent: Uuid,
    viewer: Uuid,
    reach: &Reach,
) -> Result<Vec<OpenReply>, AppError> {
    Ok(sqlx::query_as::<_, OpenReply>(&format!(
        r#"
        SELECT request.id, request.status, request.conversation_id,
               held.kind::text AS conversation_kind, held.project_id AS space_id,
               held.parent_channel_id AS parent_id,
               (SELECT thing.title FROM things thing
                WHERE thing.id = request.conversation_id AND thing.deleted_at IS NULL) AS place,
               request.message_id, request.created_at AS asked_at
        FROM reply_requests request
        -- visibility: every row is checked with conversation_visible_to below.
        JOIN conversations held ON held.id = request.conversation_id
        WHERE request.agent_actor_id = $2
          AND request.status IN ('pending', 'claimed')
          AND held.workspace_id IN ($1, direct_scope_id())
          AND conversation_visible_to(held.id, $3)
          AND {reach}
        ORDER BY request.created_at DESC
        LIMIT 50
        "#,
        reach = Reach::condition("held.project_id", "held.id", 4),
    ))
    .bind(workspace)
    .bind(agent)
    .bind(viewer)
    .bind(&reach.spaces)
    .bind(&reach.direct)
    .bind(reach.connection)
    .fetch_all(&mut **transaction)
    .await?)
}

/// A task the agent holds that is under way.
#[derive(Clone, Debug, Serialize, JsonSchema, FromRow)]
#[serde(rename_all = "camelCase")]
pub struct WorkingTask {
    #[schemars(with = "String")]
    pub id: Uuid,
    pub title: Option<String>,
    /// started, review or verification.
    pub status: Option<String>,
    #[schemars(with = "Option<String>")]
    pub space_id: Option<Uuid>,
    pub updated_at: DateTime<Utc>,
}

/// Tasks assigned to `agent` in `workspace` that are under way, that
/// `viewer` may see, most recently changed first.
pub async fn working_tasks(
    transaction: &mut Transaction<'_, Postgres>,
    workspace: Uuid,
    agent: Uuid,
    viewer: Uuid,
    reach: &Reach,
) -> Result<Vec<WorkingTask>, AppError> {
    Ok(sqlx::query_as::<_, WorkingTask>(&format!(
        r#"
        SELECT thing.id, thing.title, thing.status, thing.space_id, thing.updated_at
        FROM things thing
        WHERE thing.workspace_id = $1 AND thing.kind = 'task' AND thing.owner_account_id = $2
          AND thing.status IN ('started', 'review', 'verification')
          AND thing.archived_at IS NULL AND thing.deleted_at IS NULL
          AND subject_visible_to('task', thing.id, $3)
          AND {reach}
        ORDER BY thing.updated_at DESC
        LIMIT 20
        "#,
        reach = Reach::condition("thing.space_id", "NULL::uuid", 4),
    ))
    .bind(workspace)
    .bind(agent)
    .bind(viewer)
    .bind(&reach.spaces)
    .bind(&reach.direct)
    .bind(reach.connection)
    .fetch_all(&mut **transaction)
    .await?)
}

/// Something the agent did, from the log.
#[derive(Clone, Debug, Serialize, JsonSchema)]
#[serde(rename_all = "camelCase")]
pub struct AgentActivityEntry {
    /// Its place in the log: pass the last one as `before` for older ones.
    pub position: i64,
    pub at: DateTime<Utc>,
    /// The event's type, such as `task.updated`.
    #[serde(rename = "type")]
    pub event_type: String,
    /// In a few words: "A task changed".
    pub summary: String,
    /// The kind of thing it is about, such as task, page or message.
    pub thing_kind: Option<String>,
    #[schemars(with = "Option<String>")]
    pub thing_id: Option<Uuid>,
    /// The thing's title now, where it has one.
    pub title: Option<String>,
    #[schemars(with = "Option<String>")]
    pub space_id: Option<Uuid>,
    #[schemars(with = "Option<String>")]
    pub conversation_id: Option<Uuid>,
    /// That conversation's kind: channel, thread, dm or group.
    pub conversation_kind: Option<String>,
    /// A thread's conversation.
    #[schemars(with = "Option<String>")]
    pub conversation_parent_id: Option<Uuid>,
    /// The conversation's name, for something said in one.
    pub place: Option<String>,
    /// Keys of what changed ("status", "title", a field id).
    pub changed: Vec<String>,
}

#[derive(FromRow)]
struct EntryRow {
    position: i64,
    created_at: DateTime<Utc>,
    #[sqlx(rename = "type")]
    event_type: String,
    thing_kind: Option<String>,
    thing_id: Option<Uuid>,
    title: Option<String>,
    space_id: Option<Uuid>,
    conversation_id: Option<Uuid>,
    conversation_kind: Option<String>,
    conversation_parent_id: Option<Uuid>,
    place: Option<String>,
    changes: Vec<String>,
    visible: bool,
}

/// What `agent` did in `workspace` (and in DMs and groups) that `viewer`
/// may see (`delivery_visible`, the rule that decides who hears an event),
/// newest first, before `before`. Facts addressed to one account (its
/// wake-ups) are left out. Returns the entries and where to read on from,
/// when there may be more.
pub async fn activity(
    transaction: &mut Transaction<'_, Postgres>,
    workspace: Uuid,
    agent: Uuid,
    viewer: Uuid,
    reach: &Reach,
    before: Option<i64>,
    limit: i64,
) -> Result<(Vec<AgentActivityEntry>, Option<i64>), AppError> {
    let limit = limit.clamp(1, 200);
    let rows = sqlx::query_as::<_, EntryRow>(&format!(
        r#"
        SELECT fact.position, fact.created_at, fact.type,
               fact.thing_kind::text AS thing_kind, fact.thing_id,
               (SELECT thing.title FROM things thing
                WHERE thing.id = fact.thing_id AND thing.deleted_at IS NULL) AS title,
               fact.space_id, fact.conversation_id,
               -- visibility: the row is shown only when `visible` below holds.
               held.kind::text AS conversation_kind,
               held.parent_channel_id AS conversation_parent_id,
               (SELECT thing.title FROM things thing
                WHERE thing.id = fact.conversation_id AND thing.deleted_at IS NULL) AS place,
               fact.changes,
               (delivery_visible($3, fact) AND {reach}) AS visible
        FROM events fact
        LEFT JOIN conversations held ON held.id = fact.conversation_id
        WHERE fact.actor_account_id = $2
          AND fact.workspace_id IN ($1, direct_scope_id())
          AND fact.class = 'fact'
          AND fact.audience <> 'account'
          AND ($4::bigint IS NULL OR fact.position < $4)
        ORDER BY fact.position DESC
        LIMIT $5
        "#,
        reach = Reach::condition("fact.space_id", "fact.conversation_id", 6),
    ))
    .bind(workspace)
    .bind(agent)
    .bind(viewer)
    .bind(before)
    .bind(SCAN)
    .bind(&reach.spaces)
    .bind(&reach.direct)
    .bind(reach.connection)
    .fetch_all(&mut **transaction)
    .await?;
    let scanned = rows.len() as i64;
    let oldest_scanned = rows.last().map(|row| row.position);
    let mut entries = Vec::new();
    let mut last_kept = None;
    let mut stopped = false;
    for row in rows {
        if !row.visible {
            continue;
        }
        if entries.len() as i64 >= limit {
            stopped = true;
            break;
        }
        last_kept = Some(row.position);
        entries.push(AgentActivityEntry {
            summary: catalog::get(&row.event_type)
                .map_or_else(|| row.event_type.clone(), |ty| ty.summary.to_owned()),
            position: row.position,
            at: row.created_at,
            event_type: row.event_type,
            thing_kind: row.thing_kind,
            thing_id: row.thing_id,
            title: row.title,
            space_id: row.space_id,
            conversation_id: row.conversation_id,
            conversation_kind: row.conversation_kind,
            conversation_parent_id: row.conversation_parent_id,
            place: row.place,
            changed: row.changes,
        });
    }
    // More may be older: the page filled before the scan ended (read on from
    // its last entry), or the scan was full (read on from where it ended).
    let next = if stopped {
        last_kept
    } else if scanned >= SCAN {
        oldest_scanned
    } else {
        None
    };
    Ok((entries, next))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn link(key: &str, href: &str) -> AgentHomeView {
        AgentHomeView {
            key: key.into(),
            label: "Plan".into(),
            icon: None,
            href: Some(href.into()),
            panel: None,
        }
    }

    #[test]
    fn views_take_app_addresses_and_panels_only() {
        assert!(validate_views(&[link("plan", "/tasks/AWD-1")]).is_ok());
        for bad in [
            "https://elsewhere.example/x",
            "//elsewhere.example/x",
            "javascript:alert(1)",
            "/a b",
            "/a\\b",
            "/x?u=https://e.example",
        ] {
            assert!(validate_views(&[link("plan", bad)]).is_err(), "{bad}");
        }
        let panel = AgentHomeView {
            key: "machine".into(),
            label: "Machine".into(),
            icon: Some("server".into()),
            href: None,
            panel: Some(AgentHomePanel {
                module: "host".into(),
                panel: "status".into(),
            }),
        };
        assert!(validate_views(std::slice::from_ref(&panel)).is_ok());
        let both = AgentHomeView {
            href: Some("/x".into()),
            ..panel.clone()
        };
        assert!(validate_views(&[both]).is_err());
        let neither = AgentHomeView {
            panel: None,
            ..panel
        };
        assert!(validate_views(&[neither]).is_err());
    }

    #[test]
    fn view_keys_are_simple_and_unique() {
        assert!(validate_views(&[link("Plan", "/x")]).is_err());
        assert!(validate_views(&[link("plan", "/x"), link("plan", "/y")]).is_err());
        let many = (0..=MAX_VIEWS)
            .map(|i| link(&format!("v{i}"), "/x"))
            .collect::<Vec<_>>();
        assert!(validate_views(&many).is_err());
    }
}
