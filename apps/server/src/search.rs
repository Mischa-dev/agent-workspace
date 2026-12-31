//! Full-text search across messages, thread outcomes, tasks, pages,
//! decisions, collection records, whiteboards, sheets, file names and
//! attached links. Results only ever include what the viewer can
//! see: messages, threads and message files go through
//! `conversation_visible_to`, and a decision from a private conversation
//! stays as private as it.
//!
//! Settled knowledge ranks first: decisions, then pages, thread outcomes and
//! tasks, then raw messages. Newer comes before older, and a short text about
//! the words before a long one that mentions them.
//!
//! Each kind is a source (K3.17): a query over the indexed search column its
//! own rows keep, with its own access rule. A search is one query over the
//! sources asked for, ranked together (K3.18). There is no second copy of
//! the text to fall behind or to forget a removal: a removed message, an
//! archived page or a lost membership leaves the results at once.

use axum::{Json, Router, extract::State, routing::get};
use chrono::{DateTime, Utc};
use serde::{Deserialize, Serialize};
use sqlx::{FromRow, PgPool};
use uuid::Uuid;

use crate::{
    AppState,
    addresses::{Addresses, Place, Target},
    auth::AuthenticatedActor,
    error::{ApiQuery, AppError},
    modules::state::ProjectModules,
};

pub mod grammar;
pub mod ops;
pub mod quick;

pub const MAX_QUERY_CHARACTERS: usize = 200;

pub fn router() -> Router<AppState> {
    Router::new().route("/api/v1/search", get(search_http))
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum SearchKind {
    Messages,
    Threads,
    Tasks,
    Pages,
    Decisions,
    /// A collection's records (AWD-110).
    Records,
    /// Boards by title and the text on them (K3.6).
    Whiteboards,
    /// Sheets by name, tab names and text cells (K3.6).
    Sheets,
    /// Artifacts by title and summary (AWD-340).
    Artifacts,
    Files,
    /// Attached links (AWD-339), by title, host and address.
    Links,
}

impl SearchKind {
    pub const ALL: [Self; 11] = [
        Self::Decisions,
        Self::Pages,
        Self::Threads,
        Self::Tasks,
        Self::Records,
        Self::Whiteboards,
        Self::Sheets,
        Self::Artifacts,
        Self::Messages,
        Self::Files,
        Self::Links,
    ];

    /// The module whose manifest lists this kind.
    pub fn module(self) -> Option<&'static str> {
        crate::modules::manifest::of_search(self.name()).map(|manifest| manifest.id.as_str())
    }

    /// The kind's name, as search results and module manifests use it.
    pub fn name(self) -> &'static str {
        match self {
            Self::Messages => "messages",
            Self::Threads => "threads",
            Self::Tasks => "tasks",
            Self::Pages => "pages",
            Self::Decisions => "decisions",
            Self::Records => "records",
            Self::Whiteboards => "whiteboards",
            Self::Sheets => "sheets",
            Self::Artifacts => "artifacts",
            Self::Files => "files",
            Self::Links => "links",
        }
    }

    /// The kind's source: its best matches, ranked, in the columns every
    /// source shares. `{projects}` is where it may look.
    fn source(self) -> &'static str {
        match self {
            Self::Messages => MESSAGES_SQL,
            Self::Threads => THREADS_SQL,
            Self::Tasks => TASKS_SQL,
            Self::Pages => PAGES_SQL,
            Self::Decisions => DECISIONS_SQL,
            Self::Records => RECORDS_SQL,
            Self::Whiteboards => WHITEBOARDS_SQL,
            Self::Sheets => SHEETS_SQL,
            Self::Artifacts => ARTIFACTS_SQL,
            Self::Files => FILES_SQL,
            Self::Links => LINKS_SQL,
        }
    }

    pub fn parse(value: &str) -> Option<Self> {
        match value.trim().to_ascii_lowercase().as_str() {
            "message" | "messages" => Some(Self::Messages),
            "thread" | "threads" => Some(Self::Threads),
            "task" | "tasks" => Some(Self::Tasks),
            "page" | "pages" => Some(Self::Pages),
            "decision" | "decisions" => Some(Self::Decisions),
            "record" | "records" => Some(Self::Records),
            "whiteboard" | "whiteboards" | "board" | "boards" => Some(Self::Whiteboards),
            "sheet" | "sheets" => Some(Self::Sheets),
            "artifact" | "artifacts" => Some(Self::Artifacts),
            "file" | "files" => Some(Self::Files),
            "link" | "links" => Some(Self::Links),
            _ => None,
        }
    }
}

#[derive(Clone, Debug, Default)]
pub struct SearchFilter {
    /// Only these conversations and their threads.
    pub conversation_ids: Option<Vec<Uuid>>,
    /// Only what these accounts wrote (assigned, for tasks; last changed, for
    /// pages, records and sheets).
    pub author_ids: Option<Vec<Uuid>>,
    pub since: Option<DateTime<Utc>>,
    pub until: Option<DateTime<Utc>>,
    /// The grammar's `has:` and `is:` filters, as `has:file`, `is:dm`.
    pub flags: Vec<String>,
    /// The caller's credential reaches one project only: workspace boards,
    /// which are in no project, are out of its reach.
    pub confined: bool,
    /// Only what lives in this workspace: its spaces, its own boards, DMs
    /// and groups kept there, and the caller's personal DMs and groups,
    /// which belong to no workspace. Applied inside each source, before the
    /// limit, so another workspace's better matches can't crowd it out
    /// (AWD-224). The caller still narrows `projects` to the workspace.
    pub workspace: Option<Uuid>,
    /// The limit is for each kind, so that one kind's many matches leave the
    /// others theirs.
    pub limit_each_kind: bool,
}

impl SearchFilter {
    /// Whether anything besides the words narrows the search.
    pub fn narrows(&self) -> bool {
        self.conversation_ids.is_some()
            || self.author_ids.is_some()
            || self.since.is_some()
            || self.until.is_some()
            || !self.flags.is_empty()
    }

    /// Of `kinds`, those this filter can find anything in. Only messages
    /// carry `has:`, `is:unread` and `is:saved`; `is:thread` and `is:dm`
    /// also keep threads and files sent there. With no words, only
    /// conversations' messages, threads and files are listed.
    fn kinds_for(&self, text: &str, kinds: &[SearchKind]) -> Vec<SearchKind> {
        let messages_only = self
            .flags
            .iter()
            .any(|flag| flag.starts_with("has:") || flag == "is:unread" || flag == "is:saved");
        let in_conversations = text.is_empty()
            || self
                .flags
                .iter()
                .any(|flag| flag == "is:thread" || flag == "is:dm");
        kinds
            .iter()
            .copied()
            .filter(|kind| !messages_only || *kind == SearchKind::Messages)
            .filter(|kind| {
                !in_conversations
                    || matches!(
                        kind,
                        SearchKind::Messages
                            | SearchKind::Threads
                            | SearchKind::Files
                            | SearchKind::Links
                    )
            })
            .collect()
    }
}

/// A query in the search grammar, made into what [`search`] takes: its
/// words, kinds and filter. `None` when a filter names nothing the viewer
/// can see (an `in:#channel` they can't read, a `from:` no one has), so
/// nothing can match.
pub struct Resolved {
    pub text: String,
    pub kinds: Vec<SearchKind>,
    pub filter: SearchFilter,
}

/// Turns parsed grammar into a search: `from:` and `in:` are looked up
/// among the spaces searched, `in:` only among conversations the viewer
/// can read. `kinds` (from a separate argument) and `kind:` both narrow.
pub async fn resolve(
    pool: &PgPool,
    viewer: Uuid,
    projects: &[Uuid],
    parsed: &grammar::ParsedQuery,
    kinds: &[SearchKind],
    mut filter: SearchFilter,
) -> Result<Option<Resolved>, AppError> {
    let mut chosen = kinds.to_vec();
    if !parsed.kinds.is_empty() {
        let named = parsed
            .kinds
            .iter()
            .filter_map(|kind| SearchKind::parse(kind))
            .collect::<Vec<_>>();
        chosen = if chosen.is_empty() {
            named
        } else {
            chosen
                .into_iter()
                .filter(|kind| named.contains(kind))
                .collect()
        };
        if chosen.is_empty() {
            return Ok(None);
        }
    }
    if !parsed.from.is_empty() {
        let handles = parsed
            .from
            .iter()
            .filter(|handle| *handle != "me")
            .cloned()
            .collect::<Vec<_>>();
        let mut authors = sqlx::query_scalar::<_, Uuid>(
            "SELECT DISTINCT actor_id FROM project_memberships \
             WHERE project_id = ANY($1) AND enabled AND lower(handle) = ANY($2)",
        )
        .bind(projects)
        .bind(&handles)
        .fetch_all(crate::db::scoped(pool))
        .await?;
        if parsed.from.iter().any(|handle| handle == "me") {
            authors.push(viewer);
        }
        let Some(authors) = narrow(filter.author_ids.take(), authors) else {
            return Ok(None);
        };
        filter.author_ids = Some(authors);
    }
    if !(parsed.in_channels.is_empty() && parsed.in_people.is_empty()) {
        let places = sqlx::query_scalar::<_, Uuid>(
            r#"
            SELECT conversation.id
            FROM conversations conversation
            WHERE COALESCE(conversation.project_id, direct_scope_id()) = ANY($2)
              AND conversation.archived_at IS NULL
              AND conversation_visible_to(conversation.id, $1)
              AND (
                  (conversation.kind = 'channel'
                   AND (lower(conversation.name) = ANY($3)
                        OR lower(replace(conversation.name, ' ', '-')) = ANY($3)))
                  -- A DM is in no space (K4.15): the other person goes by
                  -- their handle in any workspace.
                  OR (conversation.kind = 'dm' AND EXISTS (
                      SELECT 1
                      FROM conversation_members them
                      JOIN organization_actor_profiles person ON person.actor_id = them.actor_id
                      WHERE them.conversation_id = conversation.id
                        AND them.actor_id <> $1
                        AND lower(person.handle) = ANY($4)))
              )
            "#,
        )
        .bind(viewer)
        .bind(projects)
        .bind(&parsed.in_channels)
        .bind(&parsed.in_people)
        .fetch_all(crate::db::scoped(pool))
        .await?;
        let Some(places) = narrow(filter.conversation_ids.take(), places) else {
            return Ok(None);
        };
        filter.conversation_ids = Some(places);
    }
    let day = |value: &Option<String>| {
        value
            .as_deref()
            .and_then(|day| chrono::NaiveDate::parse_from_str(day, "%Y-%m-%d").ok())
            .and_then(|day| day.and_hms_opt(0, 0, 0))
            .map(|time| time.and_utc())
    };
    if let Some(after) = day(&parsed.after) {
        filter.since = Some(filter.since.map_or(after, |since| since.max(after)));
    }
    if let Some(before) = day(&parsed.before) {
        let until = before - chrono::Duration::microseconds(1);
        filter.until = Some(filter.until.map_or(until, |current| current.min(until)));
    }
    filter
        .flags
        .extend(parsed.has.iter().map(|has| format!("has:{has}")));
    filter
        .flags
        .extend(parsed.is.iter().map(|is| format!("is:{is}")));
    Ok(Some(Resolved {
        text: parsed.text.clone(),
        kinds: chosen,
        filter,
    }))
}

/// `found` within `already`, when both narrow; `None` when nothing is left.
fn narrow(already: Option<Vec<Uuid>>, mut found: Vec<Uuid>) -> Option<Vec<Uuid>> {
    if let Some(already) = already {
        found.retain(|id| already.contains(id));
    }
    found.sort_unstable();
    found.dedup();
    (!found.is_empty()).then_some(found)
}

#[derive(Clone, Debug, FromRow, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct SearchHit {
    pub kind: String,
    pub id: Uuid,
    pub title: String,
    /// A thread's or task's status, or "superseded" for a replaced decision.
    pub status: Option<String>,
    pub snippet: String,
    /// None for a workspace's own board, which is in no project.
    pub project_id: Option<Uuid>,
    pub workspace_id: Uuid,
    pub project_name: String,
    pub conversation_id: Option<Uuid>,
    pub conversation_name: Option<String>,
    pub author: Option<String>,
    pub at: String,
    /// The path in the web app.
    #[sqlx(default)]
    pub path: String,
    #[serde(skip)]
    pub rank: f32,
    /// Where the hit opens, as the query found it: [`SearchHit::target`].
    #[serde(skip)]
    pub link_kind: String,
    #[serde(skip)]
    pub link_id: Uuid,
    #[serde(skip)]
    pub link_child: Option<Uuid>,
}

impl SearchHit {
    /// Link to the evidence itself. For a message, `path` is its conversation.
    pub(crate) fn open_path(&self) -> String {
        if self.kind == "message" {
            format!("{}#message-{}", self.path, self.id)
        } else {
            self.path.clone()
        }
    }

    /// Where the hit opens, and the anchor in it (`#message-<id>`).
    fn target(&self) -> (Target, Option<String>) {
        let message = self.link_child.map(|id| format!("#message-{id}"));
        if self.link_kind == "whiteboard" {
            return (Target::Whiteboard(self.link_id), None);
        }
        // Every other kind lives in a space; only a workspace's own board
        // has none.
        let space = self.project_id.unwrap_or_default();
        match self.link_kind.as_str() {
            "direct" => (
                Target::Direct {
                    id: self.link_id,
                    thread: None,
                },
                message,
            ),
            "thread" => (Target::space(space, Place::Thread(self.link_id)), message),
            "channel" => (Target::space(space, Place::Channel(self.link_id)), message),
            "page" => (Target::page(space, self.link_id), None),
            "sheet" => (Target::space(space, Place::Sheet(self.link_id)), None),
            "artifact" => (Target::space(space, Place::Artifact(self.link_id)), None),
            "decision" => (
                Target::space(space, Place::Decisions),
                Some(format!("#{}", self.link_id)),
            ),
            "record" => match self.link_child {
                Some(record) => (
                    Target::space(
                        space,
                        Place::Record {
                            collection: self.link_id,
                            record,
                        },
                    ),
                    None,
                ),
                None => (Target::space(space, Place::Collection(self.link_id)), None),
            },
            _ => (Target::task(space, self.link_id), None),
        }
    }

    fn link(&mut self, addresses: Addresses) {
        let (target, anchor) = self.target();
        self.path = format!(
            "{}{}",
            addresses.in_workspace(self.workspace_id, &target),
            anchor.unwrap_or_default()
        );
    }
}

/// The same fall with age as [`FRESH_SQL`].
pub(crate) fn freshness(at: DateTime<Utc>, now: DateTime<Utc>) -> f32 {
    let days = (now - at).num_hours().max(0) as f32 / 24.0;
    0.2 + 0.8 * (-days / 45.0).exp()
}

/// When a hit last changed, from the text PostgreSQL wrote it as.
pub(crate) fn changed_at(hit: &SearchHit) -> Option<DateTime<Utc>> {
    DateTime::parse_from_str(&hit.at, "%Y-%m-%d %H:%M:%S%.f%#z")
        .ok()
        .map(|at| at.to_utc())
}

/// A task's key and its title, which search writes as one; any other thing's
/// title alone.
pub(crate) fn task_title(hit: &SearchHit) -> (Option<&str>, &str) {
    match hit.title.split_once(' ') {
        Some((key, title)) if hit.kind == "task" => (Some(key), title),
        _ => (None, &hit.title),
    }
}

#[allow(clippy::too_many_arguments)]
pub async fn search(
    pool: &PgPool,
    addresses: Addresses,
    viewer: Uuid,
    projects: &[Uuid],
    text: &str,
    kinds: &[SearchKind],
    filter: &SearchFilter,
    limit: i64,
) -> Result<Vec<SearchHit>, AppError> {
    match find(pool, viewer, projects, text, kinds, filter, limit, false).await? {
        Found::Hits(mut hits) => {
            for hit in &mut hits {
                hit.link(addresses);
            }
            Ok(hits)
        }
        Found::Plan(_) => Ok(Vec::new()),
    }
}

/// PostgreSQL's plan for the statement [`search`] runs, as JSON (`EXPLAIN
/// (FORMAT JSON)`), for the tests that hold its index use; `Null` when
/// nothing would be searched.
pub async fn explain(
    pool: &PgPool,
    viewer: Uuid,
    projects: &[Uuid],
    text: &str,
    kinds: &[SearchKind],
) -> Result<serde_json::Value, AppError> {
    match find(
        pool,
        viewer,
        projects,
        text,
        kinds,
        &SearchFilter::default(),
        20,
        true,
    )
    .await?
    {
        Found::Plan(plan) => Ok(plan),
        Found::Hits(_) => Ok(serde_json::Value::Null),
    }
}

enum Found {
    Hits(Vec<SearchHit>),
    Plan(serde_json::Value),
}

#[allow(clippy::too_many_arguments)]
async fn find(
    pool: &PgPool,
    viewer: Uuid,
    projects: &[Uuid],
    text: &str,
    kinds: &[SearchKind],
    filter: &SearchFilter,
    limit: i64,
    explain: bool,
) -> Result<Found, AppError> {
    let text = text.trim();
    if (text.is_empty() && !filter.narrows()) || text.chars().count() > MAX_QUERY_CHARACTERS {
        return Err(AppError::Validation("query"));
    }
    let limit = limit.clamp(1, 100);
    let kinds = filter.kinds_for(
        text,
        if kinds.is_empty() {
            &SearchKind::ALL[..]
        } else {
            kinds
        },
    );
    let kinds = kinds.as_slice();
    if kinds.is_empty() {
        return Ok(Found::Hits(Vec::new()));
    }
    // An agent held to its requester (K1.25) searches only what they could
    // too: spaces they can read, and ($14) the conversations, pages and
    // boards each source checks for them as well as for the agent.
    let (requester, projects) = {
        let mut connection = crate::db::scoped_tx(pool).await?;
        let requester = crate::replies::asker::read_bound(&mut connection, viewer).await?;
        let projects = match requester {
            Some(requester) => {
                sqlx::query_scalar::<_, Uuid>(
                    "SELECT id FROM unnest($1::uuid[]) id \
                     WHERE id = direct_scope_id() OR space_readable_by(id, $2)",
                )
                .bind(projects)
                .bind(requester)
                .fetch_all(&mut *connection)
                .await?
            }
            None => projects.to_vec(),
        };
        connection.commit().await?;
        (requester, projects)
    };
    let projects = &projects[..];
    // AWD-75: each kind searches only where its module is on.
    let modules = {
        let mut connection = crate::db::scoped_tx(pool).await?;
        ProjectModules::load(&mut connection, viewer, projects).await?
    };
    // Tasks, and files attached to tasks, come only from projects where the
    // viewer (and an app's limit) still sees tasks, and Tasks is on.
    let task_projects = if kinds.contains(&SearchKind::Tasks)
        || kinds.contains(&SearchKind::Files)
        || kinds.contains(&SearchKind::Links)
    {
        modules.with(
            &projects_showing_tasks(pool, viewer, projects).await?,
            "tasks",
        )
    } else {
        Vec::new()
    };
    // A page's record gives way to the page only where this search finds pages.
    let docs_projects = modules.with(projects, "pages");
    let page_projects = if kinds.contains(&SearchKind::Pages) {
        docs_projects.clone()
    } else {
        Vec::new()
    };
    // Files sent in a conversation come only from projects whose conversations
    // show: DMs with Messages on, a project's channels with Channels on.
    let conversation_projects =
        if kinds.contains(&SearchKind::Files) || kinds.contains(&SearchKind::Links) {
            modules.with_conversations(projects)
        } else {
            Vec::new()
        };
    // Workspace boards (in no project) come from the workspaces of the
    // projects searched, where Whiteboards is on for the viewer; the board's
    // own rule (`whiteboard_visible_to`) decides each one.
    let board_module = SearchKind::Whiteboards.module();
    let board_workspaces = if let (true, false, Some(board_module)) = (
        kinds.contains(&SearchKind::Whiteboards),
        filter.confined,
        board_module,
    ) {
        let mut connection = crate::db::scoped_tx(pool).await?;
        let on = crate::modules::state::by_workspace(&mut connection, viewer)
            .await?
            .into_iter()
            .filter(|(_, set)| set.contains(board_module))
            .map(|(workspace, _)| workspace)
            .collect::<Vec<_>>();
        sqlx::query_scalar::<_, Uuid>(
            "SELECT DISTINCT organization_id FROM projects \
             WHERE id = ANY($1) AND organization_id = ANY($2)",
        )
        .bind(projects)
        .bind(&on)
        .fetch_all(&mut *connection)
        .await?
        .into_iter()
        .filter(|workspace| filter.workspace.is_none_or(|only| only == *workspace))
        .collect()
    } else {
        Vec::new()
    };
    // A task's words are matched across its title and its description as one
    // document, which no index holds; the tasks with any of the query's words
    // in either are found through each column's own index first.
    let task_words = if kinds.contains(&SearchKind::Tasks) && !looks_like_task_key(text) {
        let tree = sqlx::query_scalar::<_, Option<String>>(
            "SELECT querytree(search_tsquery('english', $1))",
        )
        .bind(text)
        .fetch_one(crate::db::scoped(pool))
        .await?;
        tree.as_deref().and_then(any_of_the_words)
    } else {
        None
    };
    // One query: each kind's source finds its best matches against its own
    // indexed column with its own access rule, and one ranking orders them
    // all (K3.18).
    let mut arms = Vec::new();
    let mut arm_projects = Vec::new();
    let mut seen = Vec::new();
    for kind in kinds {
        if seen.contains(kind) {
            continue;
        }
        seen.push(*kind);
        let projects = match kind {
            SearchKind::Messages | SearchKind::Threads => modules.with_conversations(projects),
            SearchKind::Tasks => task_projects.clone(),
            SearchKind::Pages | SearchKind::Decisions => docs_projects.clone(),
            SearchKind::Records => modules.with(projects, "collections"),
            // Kinds since K3.6 follow the module whose manifest lists them.
            SearchKind::Whiteboards | SearchKind::Sheets | SearchKind::Artifacts => kind
                .module()
                .map(|module| modules.with(projects, module))
                .unwrap_or_default(),
            // Files hang off messages and tasks.
            SearchKind::Files => modules.keep(projects, |set, direct| {
                set.allows_conversations_in(if direct { "direct" } else { "standard" })
                    || (!direct && set.contains("tasks"))
            }),
            // Links hang off messages, tasks and pages; each part of the
            // source checks its own module (the conversation and task
            // projects above, and the page part), so every project goes in.
            SearchKind::Links => projects.to_vec(),
        };
        if projects.is_empty()
            && !(*kind == SearchKind::Whiteboards && !board_workspaces.is_empty())
        {
            continue;
        }
        let parameter = format!("${}", FIRST_PROJECTS_PARAMETER + arm_projects.len());
        arms.push(format!(
            "({})",
            kind.source()
                .trim()
                .replace("{no_words}", if text.is_empty() { "true" } else { "false" })
                .replace(
                    "{task_candidates}",
                    if task_words.is_some() {
                        TASK_CANDIDATES_SQL
                    } else {
                        ""
                    }
                )
                .replace("{newest_messages}", NEWEST_MESSAGES)
                .replace("{projects}", &parameter)
        ));
        arm_projects.push(projects);
    }
    if arms.is_empty() {
        return Ok(Found::Hits(Vec::new()));
    }
    let sql = freshened(&format!(
        "SELECT * FROM ({}) hit ORDER BY hit.rank DESC, hit.at COLLATE \"C\" DESC{}",
        arms.join("\nUNION ALL\n"),
        if filter.limit_each_kind {
            ""
        } else {
            " LIMIT $7"
        }
    ));
    macro_rules! bound {
        ($query:expr) => {{
            let mut query = $query
                .bind(viewer)
                .bind(text)
                .bind(filter.conversation_ids.as_deref())
                .bind(filter.author_ids.as_deref())
                .bind(filter.since)
                .bind(filter.until)
                .bind(limit)
                .bind(&task_projects[..])
                .bind(&conversation_projects[..])
                .bind(&board_workspaces[..])
                .bind(&filter.flags[..])
                .bind(filter.workspace)
                .bind(task_words.as_deref())
                .bind(requester)
                .bind(&page_projects[..]);
            for projects in &arm_projects {
                query = query.bind(&projects[..]);
            }
            query
        }};
    }
    if explain {
        let explained = format!("EXPLAIN (FORMAT JSON) {sql}");
        return Ok(Found::Plan(
            bound!(sqlx::query_scalar::<_, serde_json::Value>(&explained))
                .fetch_one(crate::db::scoped(pool))
                .await?,
        ));
    }
    let mut hits = bound!(sqlx::query_as::<_, SearchHit>(&sql))
        .fetch_all(crate::db::scoped(pool))
        .await?;
    // A DM or group is in no space, so a credential's limit can't narrow it
    // by `projects`: a kept one follows its workspace's limit, as opening it
    // would (`access::direct_grant_allows`).
    hits.retain(|hit| {
        hit.project_id != Some(crate::spaces::DIRECT)
            || !crate::policy::agent_limit_hides_direct(
                viewer,
                hit.workspace_id,
                crate::policy::Permission::ProjectsView,
            )
    });
    Ok(Found::Hits(hits))
}

// Every source shares the query's parameters: $1 viewer, $2 text ('' when
// only filters narrow it, for the kinds that allow that), $3 conversations,
// $4 authors, $5 since, $6 until, $7 limit. Unused ones are compared
// against NULL so the planner drops them. Files also read $8, the projects
// where the viewer still sees tasks (`projects_showing_tasks`), for files
// attached to tasks, and $9, the projects whose conversations show with the
// modules on for the viewer, for files sent in a conversation; whiteboards
// read $10, the workspaces whose own boards show; messages, threads and
// files read $11, the grammar's `has:` and `is:` filters; messages,
// threads and files read $12, the one workspace a search is kept to, for
// DMs and groups kept there (personal ones, in the direct scope, show in
// every workspace, as they do in Messages; a space's rows are kept by
// `{projects}`), and tasks read $13, any of the query's words
// (`any_of_the_words`). Every source that reads a conversation, page or
// board checks $14 too: the account an agent held to its requester (K1.25)
// is reading for, NULL otherwise, so it finds nothing they couldn't open.
// Records read $15, the projects this search finds pages in.
// `{projects}` becomes the source's own list of projects, from $16 on. `{no_words}` is `true` when only filters narrow
// the search, and `false` otherwise, so the planner keeps the words'
// condition whole and can look it up in the column's index; the text
// match may be checked before the row rules because it is marked
// LEAKPROOF (deploy/redhat/app-role.sql).
const FIRST_PROJECTS_PARAMETER: usize = 16;

/// What a match's rank is multiplied by for its age: 1 for today, about
/// half after a month and a half, and never under a fifth, so that an old
/// match is still found by words nothing newer has.
const FRESH_SQL: &str =
    "(0.2 + 0.8 * exp(-greatest(extract(epoch FROM now() - {column}), 0) / 3888000))";

/// The query with each `{fresh:<column>}` written out as [`FRESH_SQL`].
fn freshened(sql: &str) -> String {
    let mut parts = sql.split("{fresh:");
    let mut written = parts.next().unwrap_or_default().to_owned();
    for part in parts {
        let (column, rest) = part.split_once('}').unwrap_or((part, ""));
        written.push_str(&FRESH_SQL.replace("{column}", column));
        written.push_str(rest);
    }
    written
}

/// The tasks with any of the query's words in their title or their
/// description, each found through its column's index: a superset of the
/// tasks the whole query matches, which the source then checks against
/// the two as one document.
const TASK_CANDIDATES_SQL: &str = r#"
      AND item.id IN (
          SELECT candidate.id FROM task_rows candidate
          WHERE candidate.record_search_vector @@ $13::tsquery
            AND candidate.project_id = ANY({projects})
          UNION
          SELECT candidate.id FROM task_rows candidate
          WHERE candidate.description_vector @@ $13::tsquery
            AND candidate.project_id = ANY({projects}))"#;

/// Whether the search could be a task's key (`FLT-204`), which finds the
/// task whatever its words.
fn looks_like_task_key(text: &str) -> bool {
    text.rsplit_once('-').is_some_and(|(key, number)| {
        !key.is_empty()
            && !number.is_empty()
            && number.chars().all(|c| c.is_ascii_digit())
            && !key.chars().any(char::is_whitespace)
    })
}

/// A query that matches whatever has any of the words of `tree`, the
/// indexable part of a query as PostgreSQL's `querytree` gives it (its
/// negated words left out): each word, with its prefix and weight marks,
/// joined by `|`. None when it has no word, as for a query of only
/// negated words, which no index can narrow.
fn any_of_the_words(tree: &str) -> Option<String> {
    let mut words = Vec::new();
    let mut chars = tree.chars().peekable();
    while let Some(c) = chars.next() {
        if c != '\'' {
            continue;
        }
        let mut word = String::from('\'');
        loop {
            match chars.next() {
                // An unclosed word: not a query PostgreSQL wrote.
                None => return None,
                Some('\'') if chars.peek() == Some(&'\'') => {
                    chars.next();
                    word.push_str("''");
                }
                Some('\'') => {
                    word.push('\'');
                    break;
                }
                Some(other) => word.push(other),
            }
        }
        if chars.peek() == Some(&':') {
            chars.next();
            word.push(':');
            while let Some(mark) = chars.next_if(|mark| matches!(mark, '*' | 'A'..='D')) {
                word.push(mark);
            }
        }
        words.push(word);
    }
    (!words.is_empty()).then(|| words.join(" | "))
}

/// The most messages one search weighs up. Only the newest are: a common
/// word is in tens of thousands, and an old message has to be a far better
/// match to be worth showing first ([`FRESH_SQL`]).
const NEWEST_MESSAGES: &str = "5000";

/// Messages, in steps, because the access rule costs a fraction of a
/// millisecond a row and a common word matches tens of thousands: `open`
/// settles once per conversation what depends on nothing else, `matched`
/// finds the messages by the index and every cheap condition, `newest` keeps
/// the latest, and the access rule is then asked best match first, only
/// until there are enough.
///
/// `open` leaves out most of what the access rule would refuse (a
/// conversation for its members only, a guest's other channels), so that
/// others' messages don't use up the newest. The rule still decides every
/// row: `open` may only leave out what it would.
const MESSAGES_SQL: &str = r#"
    WITH query AS (SELECT search_tsquery('english', $2) AS q),
    mine AS MATERIALIZED (
        SELECT seat.conversation_id FROM conversation_members seat WHERE seat.actor_id = $1
    ),
    guest_in AS MATERIALIZED (
        SELECT membership.organization_id FROM organization_memberships membership
        WHERE membership.actor_id = $1 AND role_is_guest(membership.role_id)
    ),
    open AS MATERIALIZED (
        SELECT conversation.id
        -- visibility: `best` below asks the access rule of every row it keeps
        FROM conversations conversation
        LEFT JOIN conversations parent ON parent.id = conversation.parent_channel_id
        WHERE conversation.archived_at IS NULL
          AND ($12::uuid IS NULL OR conversation.project_id IS NOT NULL OR conversation.workspace_id IN ($12, direct_scope_id()))
          AND (COALESCE(conversation.parent_channel_id, conversation.id) IN (SELECT conversation_id FROM mine)
               OR COALESCE(parent.visibility, conversation.visibility) = 'subject'
               OR (conversation.project_id IS NOT NULL
                   AND COALESCE(parent.visibility, conversation.visibility) = 'project'
                   AND conversation.workspace_id NOT IN (SELECT organization_id FROM guest_in)))
          AND ($3::uuid[] IS NULL OR conversation.id = ANY($3) OR conversation.parent_channel_id = ANY($3))
          AND ('is:thread' <> ALL($11) OR conversation.kind = 'thread')
    ),
    matched AS MATERIALIZED (
        SELECT message.id
        FROM query, messages message
        CROSS JOIN LATERAL (SELECT message.project_id IS NULL AS direct) space
        WHERE ({no_words} OR message.search_vector @@ query.q)
          -- IS TRUE keeps this a lookup in a hash, never a join in an order of
          -- the planner's choosing.
          AND (message.conversation_id IN (SELECT open.id FROM open)) IS TRUE
          AND message.removed_at IS NULL
          AND COALESCE(message.project_id, direct_scope_id()) = ANY({projects})
          AND ($4::uuid[] IS NULL OR message.author_actor_id = ANY($4))
          AND ($5::timestamptz IS NULL OR message.created_at >= $5)
          AND ($6::timestamptz IS NULL OR message.created_at <= $6)
          -- $11 (messages only): the grammar's has: and is: filters.
          AND ('has:file' <> ALL($11) OR EXISTS (
              SELECT 1 FROM files attached
              WHERE attached.message_id = message.id AND attached.removed_at IS NULL))
          AND ('has:link' <> ALL($11) OR message.plain_text ~* 'https?://' OR EXISTS (
              SELECT 1 FROM link_attachments attached_link
              WHERE attached_link.message_id = message.id AND attached_link.removed_at IS NULL))
          AND ('has:reaction' <> ALL($11) OR EXISTS (
              SELECT 1 FROM message_reactions reaction WHERE reaction.message_id = message.id))
          AND ('has:pin' <> ALL($11) OR EXISTS (
              SELECT 1 FROM conversation_pins pin
              WHERE pin.target_kind = 'message' AND pin.target_id = message.id))
          AND ('has:task' <> ALL($11) OR EXISTS (
              SELECT 1 FROM links link
              JOIN things target ON target.id = link.to_thing_id
              WHERE link.source_kind = 'message' AND link.source_id = message.id
                AND target.kind = 'task'))
          AND ('is:dm' <> ALL($11) OR space.direct)
          AND ('is:saved' <> ALL($11) OR EXISTS (
              SELECT 1 FROM saved_items saved
              WHERE saved.actor_id = $1 AND saved.message_id = message.id))
          AND ('is:unread' <> ALL($11) OR (
              message.author_actor_id IS DISTINCT FROM $1
              AND NOT EXISTS (
                  SELECT 1
                  FROM conversation_entries entry
                  JOIN conversation_read_states state
                    ON state.conversation_id = entry.conversation_id AND state.actor_id = $1
                  WHERE entry.message_id = message.id
                    AND entry.sequence <= state.highest_seen_sequence)))
    ),
    -- A message's id is made from the time it was sent.
    newest AS MATERIALIZED (
        SELECT matched.id FROM matched ORDER BY matched.id DESC LIMIT {newest_messages}
    ),
    best AS MATERIALIZED (
        SELECT ranked.id, ranked.rank
        FROM (
            SELECT message.id, message.conversation_id, message.created_at,
                   (CASE WHEN $2 = '' THEN 0
                         ELSE ts_rank(message.search_vector, query.q, 1) * {fresh:message.created_at} END)::real AS rank
            FROM query, newest
            JOIN messages message ON message.id = newest.id
            ORDER BY rank DESC, message.created_at DESC
            -- Keeps the order apart from the access rule, which is then asked
            -- of one row after another until the limit is reached.
            OFFSET 0
        ) ranked
        WHERE conversation_visible_to(ranked.conversation_id, $1)
          AND ($14::uuid IS NULL OR conversation_visible_to(ranked.conversation_id, $14))
        LIMIT $7
    )
    SELECT 'message' AS kind, message.id,
           COALESCE(author.display_name, 'Someone') || ' in ' ||
               CASE WHEN conversation.kind = 'dm' THEN 'a DM' ELSE conversation_title(conversation) END AS title,
           NULL::text AS status,
           CASE WHEN $2 = '' THEN left(message.plain_text, 300)
                ELSE ts_headline('english', message.plain_text, query.q,
                                 'MaxWords=40, MinWords=12, StartSel=**, StopSel=**') END AS snippet,
           COALESCE(message.project_id, direct_scope_id()) AS project_id,
           -- A DM or group is kept where its conversation says (ruling R20).
           COALESCE(project.organization_id, conversation.workspace_id) AS workspace_id,
           COALESCE(project.name, 'Messages') AS project_name,
           conversation.id AS conversation_id, conversation_title(conversation) AS conversation_name,
           author.display_name AS author, message.created_at::text AS at,
           CASE WHEN space.direct THEN 'direct'
                WHEN conversation.kind = 'thread' THEN 'thread' ELSE 'channel' END AS link_kind,
           CASE WHEN space.direct
                THEN COALESCE(conversation.parent_channel_id, conversation.id)
                ELSE conversation.id END AS link_id,
           NULL::uuid AS link_child,
           best.rank
    FROM query, best
    JOIN messages message ON message.id = best.id
    -- visibility: `best` kept only what the access rule allows
    JOIN conversations conversation ON conversation.id = message.conversation_id
    LEFT JOIN projects project ON project.id = message.project_id
    CROSS JOIN LATERAL (SELECT message.project_id IS NULL AS direct) space
    LEFT JOIN LATERAL place_profile(message.project_id, message.author_actor_id) author ON true
"#;

const THREADS_SQL: &str = r#"
    WITH query AS (SELECT search_tsquery('english', $2) AS q)
    SELECT 'thread' AS kind, thread.id,
           thread.name AS title, thread.thread_status AS status,
           COALESCE(thread.thread_outcome, '') AS snippet,
           COALESCE(thread.project_id, direct_scope_id()) AS project_id,
           COALESCE(project.organization_id, thread.workspace_id) AS workspace_id,
           COALESCE(project.name, 'Messages') AS project_name,
           parent.id AS conversation_id, parent.name AS conversation_name,
           NULL::text AS author,
           latest.at::text AS at,
           CASE WHEN space.direct THEN 'direct' ELSE 'thread' END AS link_kind,
           CASE WHEN space.direct THEN parent.id ELSE thread.id END AS link_id,
           NULL::uuid AS link_child,
           (CASE WHEN $2 = '' THEN 0
                 ELSE ts_rank(to_tsvector('english', thread.name || ' ' || COALESCE(thread.thread_outcome, '')),
                              query.q, 1) * 1.5 * {fresh:latest.at} END)::real AS rank
    FROM query, conversations thread
    JOIN conversations parent ON parent.id = thread.parent_channel_id
    LEFT JOIN projects project ON project.id = thread.project_id
    CROSS JOIN LATERAL (SELECT thread.project_id IS NULL AS direct) space
    CROSS JOIN LATERAL (
        SELECT COALESCE(thread.thread_status_changed_at, thread.created_at) AS at
    ) latest
    WHERE thread.kind = 'thread'
      AND COALESCE(thread.project_id, direct_scope_id()) = ANY({projects})
      AND ($12::uuid IS NULL OR thread.project_id IS NOT NULL OR thread.workspace_id IN ($12, direct_scope_id()))
      AND thread.archived_at IS NULL
      -- A CASE, so that the access rule, which costs far more than the words,
      -- is asked only of the threads that have them.
      AND CASE WHEN {no_words}
                 OR to_tsvector('english', thread.name || ' ' || COALESCE(thread.thread_outcome, '')) @@ query.q
               THEN conversation_visible_to(thread.id, $1)
                AND ($14::uuid IS NULL OR conversation_visible_to(thread.id, $14))
               ELSE false END
      AND ($3::uuid[] IS NULL OR parent.id = ANY($3) OR thread.id = ANY($3))
      AND ($4::uuid[] IS NULL OR thread.thread_status_changed_by_actor_id = ANY($4))
      AND ($5::timestamptz IS NULL OR thread.created_at >= $5)
      AND ($6::timestamptz IS NULL OR thread.created_at <= $6)
      -- $11 (threads only): is:dm keeps threads in DMs and groups.
      AND ('is:dm' <> ALL($11) OR space.direct)
    ORDER BY rank DESC, thread.created_at DESC
    LIMIT $7
"#;

const TASKS_SQL: &str = r#"
    WITH query AS (SELECT search_tsquery('english', $2) AS q)
    SELECT 'task' AS kind, item.id,
           project.project_key || '-' || item.number::text || ' ' || item.title AS title,
           status.name AS status,
           ts_headline('english', regexp_replace(item.description, '\*\*|__|`', '', 'g'), query.q,
                       'MaxWords=30, MinWords=8, StartSel=**, StopSel=**') AS snippet,
           item.project_id, project.organization_id AS workspace_id, project.name AS project_name,
           NULL::uuid AS conversation_id, NULL::text AS conversation_name,
           NULL::text AS author, item.updated_at::text AS at,
           'task' AS link_kind, item.id AS link_id,
           NULL::uuid AS link_child,
           (CASE WHEN key.matches THEN 10
                 ELSE ts_rank(item.search_vector, query.q, 1) * 1.3 * {fresh:item.updated_at} END)::real AS rank
    FROM query, task_rows item
    JOIN projects project ON project.id = item.project_id
    JOIN work_item_statuses status
      ON status.project_id = item.project_id AND status.id = item.status_id
    -- A key such as FLT-204 (any case) finds its task, whatever its words.
    CROSS JOIN LATERAL (
        SELECT upper(btrim($2)) = project.project_key || '-' || item.number::text AS matches
    ) key
    -- A task's words are its record's and its description's, matched as one
    -- document (task_rows.search_vector joins the two), so a search whose
    -- words are split between the title and the description still finds it.
    WHERE (item.search_vector @@ query.q OR key.matches)
      {task_candidates}
      AND item.project_id = ANY({projects})
      AND item.archived_at IS NULL
      AND $3::uuid[] IS NULL
      AND ($4::uuid[] IS NULL OR item.assignee_actor_id = ANY($4))
      AND ($5::timestamptz IS NULL OR item.updated_at >= $5)
      AND ($6::timestamptz IS NULL OR item.created_at <= $6)
      AND $1::uuid IS NOT NULL
    ORDER BY rank DESC
    LIMIT $7
"#;

const PAGES_SQL: &str = r#"
    WITH query AS (SELECT search_tsquery('english', $2) AS q)
    SELECT 'page' AS kind, page.id, page.title, NULL::text AS status,
           ts_headline('english', regexp_replace(page.body, '\*\*|__|`', '', 'g'), query.q,
                       'MaxWords=40, MinWords=12, StartSel=**, StopSel=**') AS snippet,
           page.project_id, project.organization_id AS workspace_id, project.name AS project_name,
           NULL::uuid AS conversation_id, NULL::text AS conversation_name,
           editor.display_name AS author, page.updated_at::text AS at,
           'page' AS link_kind, page.id AS link_id,
           NULL::uuid AS link_child,
           (ts_rank(page.search_vector, query.q, 1) * 1.6 * {fresh:page.updated_at})::real AS rank
    FROM query, project_pages page
    JOIN projects project ON project.id = page.project_id
    LEFT JOIN project_memberships editor
      ON editor.project_id = page.project_id AND editor.actor_id = page.updated_by_actor_id
    WHERE page.search_vector @@ query.q
      AND page.project_id = ANY({projects})
      AND page.archived_at IS NULL
      AND (page.memory_for_kind IS DISTINCT FROM 'conversation' OR page_visible_to(page.id, $1))
      AND ($14::uuid IS NULL OR page_visible_to(page.id, $14))
      AND module_part_on('page', page.id) AND module_part_on('skill', page.id)
      AND $3::uuid[] IS NULL
      AND ($4::uuid[] IS NULL OR page.updated_by_actor_id = ANY($4))
      AND ($5::timestamptz IS NULL OR page.updated_at >= $5)
      AND ($6::timestamptz IS NULL OR page.created_at <= $6)
      AND $1::uuid IS NOT NULL
    ORDER BY rank DESC
    LIMIT $7
"#;

const DECISIONS_SQL: &str = r#"
    WITH query AS (SELECT search_tsquery('english', $2) AS q)
    SELECT 'decision' AS kind, decision.id,
           decision.title AS title,
           CASE WHEN decision.status = 'superseded' THEN 'superseded' END AS status,
           left(decision.detail, 400) AS snippet,
           decision.project_id, project.organization_id AS workspace_id,
           project.name AS project_name,
           decision.source_conversation_id AS conversation_id, source.name AS conversation_name,
           decider.display_name AS author, decision.created_at::text AS at,
           'decision' AS link_kind,
           decision.id AS link_id, NULL::uuid AS link_child,
           (ts_rank(decision.search_vector, query.q, 1) * {fresh:decision.created_at}
               * CASE WHEN decision.status = 'active' THEN 2.0 ELSE 0.8 END)::real AS rank
    FROM query, project_decisions decision
    JOIN projects project ON project.id = decision.project_id
    LEFT JOIN conversations source ON source.id = decision.source_conversation_id
    LEFT JOIN project_memberships decider
      ON decider.project_id = decision.project_id AND decider.actor_id = decision.decided_by_actor_id
    WHERE decision.search_vector @@ query.q
      AND decision.project_id = ANY({projects})
      AND (decision.source_conversation_id IS NULL
           OR conversation_visible_to(decision.source_conversation_id, $1))
      AND (decision.source_conversation_id IS NULL OR $14::uuid IS NULL
           OR conversation_visible_to(decision.source_conversation_id, $14))
      AND ($3::uuid[] IS NULL OR decision.source_conversation_id = ANY($3))
      AND ($4::uuid[] IS NULL OR decision.decided_by_actor_id = ANY($4))
      AND ($5::timestamptz IS NULL OR decision.created_at >= $5)
      AND ($6::timestamptz IS NULL OR decision.created_at <= $6)
    ORDER BY rank DESC
    LIMIT $7
"#;

/// A collection's records (AWD-110), by title and text values, in
/// collections that aren't archived. The author filter is who changed it last.
const RECORDS_SQL: &str = r#"
    WITH query AS (SELECT search_tsquery('english', $2) AS q)
    SELECT 'record' AS kind, record.id,
           CASE WHEN record.title = '' THEN 'Untitled #' || record.number::text
                ELSE record.title END AS title,
           NULL::text AS status,
           'In ' || collection.name AS snippet,
           record.project_id, project.organization_id AS workspace_id, project.name AS project_name,
           NULL::uuid AS conversation_id, NULL::text AS conversation_name,
           editor.display_name AS author, record.updated_at::text AS at,
           'record' AS link_kind,
           record.collection_id AS link_id, record.id AS link_child,
           (ts_rank(record.search_vector, query.q, 1) * 1.2 * {fresh:record.updated_at})::real AS rank
    FROM query, collection_records record
    JOIN collections collection
      ON collection.project_id = record.project_id AND collection.id = record.collection_id
    JOIN projects project ON project.id = record.project_id
    LEFT JOIN project_memberships editor
      ON editor.project_id = record.project_id AND editor.actor_id = record.updated_by_actor_id
    WHERE record.search_vector @@ query.q
      AND record.project_id = ANY({projects})
      AND record.archived_at IS NULL
      AND collection.archived_at IS NULL
      -- M1.6: a built module switched off hides its collections' records.
      AND module_part_on('collection', collection.id)
      -- A task's record (the built-in Tasks collection) is found as the task.
      AND NOT collection.acts_like_task
      -- A page's record is found by its own fields; by the page's words, the
      -- page is, where this search finds pages.
      AND NOT (collection.builtin IS NOT DISTINCT FROM 'pages'
               AND record.project_id = ANY($15)
               AND EXISTS (
          SELECT 1 FROM project_pages page
          WHERE page.id = record.id AND page.archived_at IS NULL
            AND page.search_vector @@ query.q))
      AND $3::uuid[] IS NULL
      AND ($4::uuid[] IS NULL OR record.updated_by_actor_id = ANY($4))
      AND ($5::timestamptz IS NULL OR record.updated_at >= $5)
      AND ($6::timestamptz IS NULL OR record.created_at <= $6)
      AND $1::uuid IS NOT NULL
    ORDER BY rank DESC
    LIMIT $7
"#;

/// Whiteboards by title and the text on them, in projects searched and,
/// as `$10`, the workspaces whose own boards show. Deleted boards aren't
/// found; each board passes its own rule.
const WHITEBOARDS_SQL: &str = r#"
    WITH query AS (
        SELECT search_tsquery('simple', $2) AS q,
               '%' || replace(replace(replace($2, '\', '\\'), '%', '\%'), '_', '\_') || '%'
                   AS pattern
    )
    SELECT 'whiteboard' AS kind, board.id, board.title, NULL::text AS status,
           CASE WHEN board.text_content = '' THEN ''
                ELSE ts_headline('simple', board.text_content, query.q,
                                 'MaxWords=30, MinWords=8, StartSel=**, StopSel=**') END AS snippet,
           board.project_id, board.organization_id AS workspace_id,
           COALESCE(project.name, 'Workspace') AS project_name,
           NULL::uuid AS conversation_id, NULL::text AS conversation_name,
           COALESCE(profile.display_name, account.display_name) AS author,
           board.updated_at::text AS at,
           'whiteboard' AS link_kind, board.id AS link_id, NULL::uuid AS link_child,
           (CASE WHEN board.search_vector @@ query.q
                 THEN ts_rank(board.search_vector, query.q, 1) * 1.2 ELSE 0.02 END
               * {fresh:board.updated_at})::real AS rank
    FROM query, whiteboards board
    LEFT JOIN projects project ON project.id = board.project_id
    LEFT JOIN organization_actor_profiles profile
      ON profile.organization_id = board.organization_id
     AND profile.actor_id = COALESCE(board.updated_by_actor_id, board.created_by_actor_id)
    LEFT JOIN users account
      ON account.actor_id = COALESCE(board.updated_by_actor_id, board.created_by_actor_id)
    WHERE (board.search_vector @@ query.q OR board.title ILIKE query.pattern)
      AND board.deleted_at IS NULL
      AND (board.project_id = ANY({projects})
           OR (board.project_id IS NULL AND board.organization_id = ANY($10)))
      AND whiteboard_visible_to(board.id, $1)
      AND ($14::uuid IS NULL OR whiteboard_visible_to(board.id, $14))
      AND $3::uuid[] IS NULL
      AND ($4::uuid[] IS NULL OR COALESCE(board.updated_by_actor_id, board.created_by_actor_id) = ANY($4))
      AND ($5::timestamptz IS NULL OR board.updated_at >= $5)
      AND ($6::timestamptz IS NULL OR board.created_at <= $6)
    ORDER BY rank DESC, board.updated_at DESC
    LIMIT $7
"#;

/// Sheets by name, description, tab names and text cells, in projects
/// where Sheets is on. Archived sheets aren't found.
const SHEETS_SQL: &str = r#"
    WITH query AS (SELECT search_tsquery('simple', $2) AS q)
    SELECT 'sheet' AS kind, sheet.id, sheet.name AS title, NULL::text AS status,
           CASE WHEN sheet.text_content = '' THEN sheet.description
                ELSE ts_headline('simple', sheet.text_content, query.q,
                                 'MaxWords=30, MinWords=8, StartSel=**, StopSel=**') END AS snippet,
           sheet.project_id, project.organization_id AS workspace_id, project.name AS project_name,
           NULL::uuid AS conversation_id, NULL::text AS conversation_name,
           editor.display_name AS author, sheet.updated_at::text AS at,
           'sheet' AS link_kind, sheet.id AS link_id, NULL::uuid AS link_child,
           (ts_rank(sheet.search_vector, query.q, 1) * 1.2 * {fresh:sheet.updated_at})::real AS rank
    FROM query, sheets sheet
    JOIN projects project ON project.id = sheet.project_id
    LEFT JOIN project_memberships editor
      ON editor.project_id = sheet.project_id AND editor.actor_id = sheet.updated_by_actor_id
    WHERE sheet.search_vector @@ query.q
      AND sheet.project_id = ANY({projects})
      AND sheet.archived_at IS NULL
      AND $3::uuid[] IS NULL
      AND ($4::uuid[] IS NULL OR sheet.updated_by_actor_id = ANY($4))
      AND ($5::timestamptz IS NULL OR sheet.updated_at >= $5)
      AND ($6::timestamptz IS NULL OR sheet.created_at <= $6)
      AND $1::uuid IS NOT NULL
    ORDER BY rank DESC
    LIMIT $7
"#;

/// Artifacts by title and summary, in projects where Artifacts is on.
/// Archived artifacts aren't found. Anyone who reads the space reads its
/// artifacts, so the list of projects is the whole access rule.
const ARTIFACTS_SQL: &str = r#"
    WITH query AS (SELECT search_tsquery('simple', $2) AS q)
    SELECT 'artifact' AS kind, artifact.id, artifact.title, NULL::text AS status,
           COALESCE(artifact.summary, '') AS snippet,
           artifact.space_id AS project_id, artifact.workspace_id, project.name AS project_name,
           NULL::uuid AS conversation_id, NULL::text AS conversation_name,
           editor.display_name AS author, artifact.updated_at::text AS at,
           'artifact' AS link_kind, artifact.id AS link_id, NULL::uuid AS link_child,
           (ts_rank(artifact.search_vector, query.q, 1) * 1.2 * {fresh:artifact.updated_at})::real AS rank
    FROM query, artifacts artifact
    JOIN projects project ON project.id = artifact.space_id
    LEFT JOIN project_memberships editor
      ON editor.project_id = artifact.space_id
     AND editor.actor_id = COALESCE(artifact.updated_by_actor_id, artifact.created_by_actor_id)
    WHERE artifact.search_vector @@ query.q
      AND artifact.space_id = ANY({projects})
      AND artifact.archived_at IS NULL
      AND $3::uuid[] IS NULL
      AND ($4::uuid[] IS NULL
           OR COALESCE(artifact.updated_by_actor_id, artifact.created_by_actor_id) = ANY($4))
      AND ($5::timestamptz IS NULL OR artifact.updated_at >= $5)
      AND ($6::timestamptz IS NULL OR artifact.created_at <= $6)
      AND $1::uuid IS NOT NULL
    ORDER BY rank DESC
    LIMIT $7
"#;

/// Files by name, on messages the viewer can see and on tasks.
const FILES_SQL: &str = r#"
    WITH query AS (
        SELECT search_tsquery('simple', $2) AS q,
               '%' || replace(replace(replace($2, '\', '\\'), '%', '\%'), '_', '\_') || '%'
                   AS pattern
    )
    SELECT 'file' AS kind, file.id, file.name AS title, NULL::text AS status,
           CASE WHEN file.message_id IS NOT NULL THEN
                    'In ' || CASE WHEN conversation.kind = 'dm' THEN 'a DM' ELSE conversation_title(conversation) END
                ELSE 'On ' || project.project_key || '-' || item.number::text || ' ' || item.title
           END AS snippet,
           COALESCE(file.project_id, direct_scope_id()) AS project_id,
           COALESCE(project.organization_id, file.organization_id) AS workspace_id,
           COALESCE(project.name, 'Messages') AS project_name,
           conversation.id AS conversation_id, conversation_title(conversation) AS conversation_name,
           uploader.display_name AS author, file.created_at::text AS at,
           CASE WHEN file.message_id IS NULL THEN 'task'
                WHEN space.direct THEN 'direct'
                WHEN conversation.kind = 'thread' THEN 'thread' ELSE 'channel' END AS link_kind,
           CASE WHEN file.message_id IS NULL THEN file.work_item_id
                WHEN space.direct
                THEN COALESCE(conversation.parent_channel_id, conversation.id)
                ELSE conversation.id END AS link_id,
           file.message_id AS link_child,
           (CASE WHEN file.search_vector @@ query.q
                 THEN ts_rank(file.search_vector, query.q, 1) * 1.2 ELSE 0.02 END
               * {fresh:file.created_at})::real AS rank
    FROM query, files file
    LEFT JOIN projects project ON project.id = file.project_id
    CROSS JOIN LATERAL (SELECT file.project_id IS NULL AS direct) space
    LEFT JOIN conversations conversation ON conversation.id = file.conversation_id
    LEFT JOIN messages message ON message.id = file.message_id
    LEFT JOIN task_rows item
      ON item.project_id = file.project_id AND item.id = file.work_item_id
    LEFT JOIN LATERAL place_profile(file.project_id, file.uploaded_by_actor_id) uploader ON true
    WHERE (file.search_vector @@ query.q OR file.name ILIKE query.pattern)
      AND COALESCE(file.project_id, direct_scope_id()) = ANY({projects})
      AND ($12::uuid IS NULL OR file.project_id IS NOT NULL OR COALESCE(conversation.workspace_id, file.organization_id) IN ($12, direct_scope_id()))
      AND file.attached_at IS NOT NULL
      AND file.removed_at IS NULL
      -- A page's own files are found through the page (C1.28 adds them).
      AND file.thing_id IS NULL
      AND (file.conversation_id IS NULL OR (
          message.removed_at IS NULL
          AND conversation.archived_at IS NULL
          AND conversation_visible_to(conversation.id, $1)
          AND ($14::uuid IS NULL OR conversation_visible_to(conversation.id, $14))
      ))
      AND (file.work_item_id IS NULL OR item.archived_at IS NULL)
      -- $8 (files only): projects where the viewer still sees tasks, so a
      -- task's file never names a task they can't open.
      AND (file.work_item_id IS NULL OR file.project_id = ANY($8))
      -- $9 (files only): projects whose conversations show (Messages for DMs,
      -- Channels for a project), so a file never names a conversation whose
      -- module is off.
      AND (file.conversation_id IS NULL OR COALESCE(file.project_id, direct_scope_id()) = ANY($9))
      AND ($3::uuid[] IS NULL OR conversation.id = ANY($3) OR conversation.parent_channel_id = ANY($3))
      AND ($4::uuid[] IS NULL OR file.uploaded_by_actor_id = ANY($4))
      AND ($5::timestamptz IS NULL OR file.created_at >= $5)
      AND ($6::timestamptz IS NULL OR file.created_at <= $6)
      -- $11 (files only): is:thread and is:dm keep files sent there.
      AND ('is:thread' <> ALL($11) OR conversation.kind = 'thread')
      AND ('is:dm' <> ALL($11) OR (file.conversation_id IS NOT NULL AND space.direct))
    ORDER BY rank DESC, file.created_at DESC
    LIMIT $7
"#;

/// Attached links (AWD-339) by title, host and address, on messages the
/// viewer can see, on tasks where they see tasks, and on pages they see.
/// The parameters are as for files.
const LINKS_SQL: &str = r#"
    WITH query AS (
        SELECT search_tsquery('simple', $2) AS q,
               '%' || replace(replace(replace($2, '\', '\\'), '%', '\%'), '_', '\_') || '%'
                   AS pattern
    )
    SELECT 'link' AS kind, link.id, COALESCE(link.title, link.url) AS title,
           NULL::text AS status,
           link.host || ' · ' || CASE
               WHEN subject.kind IS NOT NULL THEN 'In the comments on a ' || subject.kind
               WHEN link.message_id IS NOT NULL THEN
                   'In ' || CASE WHEN conversation.kind = 'dm' THEN 'a DM' ELSE conversation_title(conversation) END
               WHEN link.work_item_id IS NOT NULL THEN
                   'On ' || project.project_key || '-' || item.number::text || ' ' || item.title
               ELSE 'On ' || page.title
           END AS snippet,
           COALESCE(link.space_id, direct_scope_id()) AS project_id,
           COALESCE(project.organization_id, conversation.workspace_id) AS workspace_id,
           COALESCE(project.name, 'Messages') AS project_name,
           conversation.id AS conversation_id, conversation_title(conversation) AS conversation_name,
           adder.display_name AS author, link.created_at::text AS at,
           -- A comment's link opens the thing it discusses.
           CASE WHEN link.work_item_id IS NOT NULL THEN 'task'
                WHEN link.page_id IS NOT NULL THEN 'page'
                WHEN subject.kind IS NOT NULL
                     AND (subject.kind <> 'record' OR subject_record.id IS NOT NULL) THEN subject.kind
                WHEN space.direct THEN 'direct'
                WHEN conversation.kind = 'thread' THEN 'thread' ELSE 'channel' END AS link_kind,
           CASE WHEN link.work_item_id IS NOT NULL THEN link.work_item_id
                WHEN link.page_id IS NOT NULL THEN link.page_id
                WHEN subject_record.id IS NOT NULL THEN subject_record.collection_id
                WHEN subject.kind IS NOT NULL AND subject.kind <> 'record' THEN subject.id
                WHEN space.direct
                THEN COALESCE(conversation.parent_channel_id, conversation.id)
                ELSE conversation.id END AS link_id,
           CASE WHEN subject_record.id IS NOT NULL THEN subject_record.id
                WHEN subject.kind IS NOT NULL AND subject.kind <> 'record' THEN NULL
                ELSE link.message_id END AS link_child,
           (CASE WHEN link.search_vector @@ query.q
                 THEN ts_rank(link.search_vector, query.q, 1) * 1.2 ELSE 0.02 END
               * {fresh:link.created_at})::real AS rank
    FROM query, link_attachments link
    LEFT JOIN projects project ON project.id = link.space_id
    CROSS JOIN LATERAL (SELECT link.space_id IS NULL AS direct) space
    LEFT JOIN conversations conversation ON conversation.id = link.conversation_id
    -- visibility: the comments conversation above a thread the row checks
    LEFT JOIN conversations parent
      ON parent.id = conversation.parent_channel_id AND parent.kind = 'comments'
    CROSS JOIN LATERAL (
        SELECT CASE WHEN conversation.kind = 'comments' THEN conversation.subject_kind
                    ELSE parent.subject_kind END AS kind,
               CASE WHEN conversation.kind = 'comments' THEN conversation.subject_id
                    ELSE parent.subject_id END AS id
    ) subject
    LEFT JOIN collection_records subject_record
      ON subject.kind = 'record' AND subject_record.id = subject.id
    LEFT JOIN messages message ON message.id = link.message_id
    LEFT JOIN task_rows item
      ON item.project_id = link.space_id AND item.id = link.work_item_id
    LEFT JOIN project_pages page ON page.id = link.page_id
    LEFT JOIN LATERAL place_profile(link.space_id, link.added_by_actor_id) adder ON true
    WHERE (link.search_vector @@ query.q OR link.url ILIKE query.pattern
           OR link.title ILIKE query.pattern)
      AND link.removed_at IS NULL
      AND COALESCE(link.space_id, direct_scope_id()) = ANY({projects})
      AND ($12::uuid IS NULL OR link.space_id IS NOT NULL OR conversation.workspace_id IN ($12, direct_scope_id()))
      AND (link.conversation_id IS NULL OR (
          message.removed_at IS NULL
          AND conversation.archived_at IS NULL
          AND conversation_visible_to(conversation.id, $1)
          AND ($14::uuid IS NULL OR conversation_visible_to(conversation.id, $14))
      ))
      -- $8: a task's link only where the viewer still sees tasks.
      AND (link.work_item_id IS NULL OR (item.archived_at IS NULL AND link.space_id = ANY($8)))
      AND (link.page_id IS NULL OR (
          page.archived_at IS NULL
          AND page_visible_to(page.id, $1)
          AND ($14::uuid IS NULL OR page_visible_to(page.id, $14))
          AND module_part_on('page', page.id)
      ))
      -- $9: a message's link only where its conversations show.
      AND (link.conversation_id IS NULL OR COALESCE(link.space_id, direct_scope_id()) = ANY($9))
      AND ($3::uuid[] IS NULL OR conversation.id = ANY($3) OR conversation.parent_channel_id = ANY($3))
      AND ($4::uuid[] IS NULL OR link.added_by_actor_id = ANY($4))
      AND ($5::timestamptz IS NULL OR link.created_at >= $5)
      AND ($6::timestamptz IS NULL OR link.created_at <= $6)
      AND ('is:thread' <> ALL($11) OR conversation.kind = 'thread')
      AND ('is:dm' <> ALL($11) OR (link.conversation_id IS NOT NULL AND space.direct))
    ORDER BY rank DESC, link.created_at DESC
    LIMIT $7
"#;

/// Every Project a person can search from the browser.
/// Of `projects`, those where the viewer's role (and, for an app acting for
/// them, its limit) still lets them see tasks.
pub async fn projects_showing_tasks(
    pool: &PgPool,
    viewer: Uuid,
    projects: &[Uuid],
) -> Result<Vec<Uuid>, AppError> {
    projects_allowing(pool, viewer, projects, crate::policy::Permission::TasksView).await
}

/// Of `projects`, those where the viewer's role (and, for an app acting for
/// them, its limit) keeps `permission`.
pub async fn projects_allowing(
    pool: &PgPool,
    viewer: Uuid,
    projects: &[Uuid],
    permission: crate::policy::Permission,
) -> Result<Vec<Uuid>, AppError> {
    let mut connection = crate::db::scoped_tx(pool).await?;
    let mut allowed = projects_allowing_on(&mut *connection, viewer, projects, permission).await?;
    // An agent held to its requester (K1.25) keeps only the projects where
    // they hold it too.
    if let Some(requester) = crate::replies::asker::read_bound(&mut connection, viewer).await? {
        allowed = projects_allowing_on(&mut *connection, requester, &allowed, permission).await?;
    }
    connection.commit().await?;
    Ok(allowed)
}

/// [`projects_allowing`] on a connection the caller already holds (inside
/// its transaction), so a read never waits on a second one.
pub async fn projects_allowing_on<'e, E>(
    executor: E,
    viewer: Uuid,
    projects: &[Uuid],
    permission: crate::policy::Permission,
) -> Result<Vec<Uuid>, AppError>
where
    E: sqlx::Executor<'e, Database = sqlx::Postgres>,
{
    Ok(sqlx::query_scalar::<_, Uuid>(
        r#"
        SELECT project_id FROM project_memberships
        WHERE actor_id = $1 AND project_id = ANY($2) AND enabled
          AND space_seat_allows($1, project_id, $3)
        "#,
    )
    .bind(viewer)
    .bind(projects)
    .bind(permission.info().key)
    .fetch_all(executor)
    .await?
    .into_iter()
    .filter(|project| !crate::access::limit_hides(viewer, *project, permission))
    .collect())
}

pub async fn browser_projects(pool: &PgPool, actor_id: Uuid) -> Result<Vec<Uuid>, AppError> {
    reachable_projects(pool, actor_id, None).await
}

/// The spaces a caller reaches through the credential it called with: an
/// agent reaches by its connection, so its connection is passed here.
pub async fn reachable_projects(
    pool: &PgPool,
    actor_id: Uuid,
    connection_id: Option<Uuid>,
) -> Result<Vec<Uuid>, AppError> {
    Ok(sqlx::query_scalar::<_, Uuid>(
        r#"
        SELECT project.id
        FROM projects project
        JOIN project_memberships membership
          ON membership.project_id = project.id AND membership.actor_id = $1 AND membership.enabled
        WHERE project.archived_at IS NULL
          AND actor_can_access_project($1, $2, project.id)
        -- DMs and groups live in no space (K4.17): their place.
        UNION ALL
        SELECT direct_scope_id()
        WHERE $2::uuid IS NULL OR agent_connection_can_reach_direct($2)
        "#,
    )
    .bind(actor_id)
    .bind(connection_id)
    .fetch_all(crate::db::scoped(pool))
    .await?)
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct SearchQuery {
    q: String,
    project_id: Option<Uuid>,
    /// Keep the search to one workspace, as the search page does for the
    /// one on screen. Left out, it reaches every workspace.
    workspace_id: Option<Uuid>,
    kinds: Option<String>,
    limit: Option<i64>,
}

#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
struct SearchResponse {
    hits: Vec<SearchHit>,
}

async fn search_http(
    State(state): State<AppState>,
    principal: AuthenticatedActor,
    ApiQuery(query): ApiQuery<SearchQuery>,
) -> Result<Json<SearchResponse>, AppError> {
    let mut projects = browser_projects(&state.pool, principal.actor_id).await?;
    if let Some(project_id) = query.project_id {
        projects.retain(|id| *id == project_id);
    }
    if let Some(workspace) = query.workspace_id {
        let in_workspace = sqlx::query_scalar::<_, Uuid>(
            "SELECT id FROM projects WHERE id = ANY($1) AND organization_id = $2",
        )
        .bind(&projects)
        .bind(workspace)
        .fetch_all(crate::db::scoped(&state.pool))
        .await?;
        projects.retain(|id| *id == crate::spaces::DIRECT || in_workspace.contains(id));
    }
    let kinds = query
        .kinds
        .as_deref()
        .unwrap_or_default()
        .split(',')
        .filter_map(SearchKind::parse)
        .collect::<Vec<_>>();
    if query.q.chars().count() > MAX_QUERY_CHARACTERS {
        return Err(AppError::Validation("q"));
    }
    let parsed = grammar::parse(&query.q);
    if !parsed.errors.is_empty() {
        return Err(AppError::Refused {
            field: "q",
            message: "A filter in the search takes other values. The filters are from:, in:, \
                      during:, on:, before:, after:, has:, is: and kind:.",
        });
    }
    let Some(resolved) = resolve(
        &state.pool,
        principal.actor_id,
        &projects,
        &parsed,
        &kinds,
        SearchFilter {
            // A space picked keeps the workspace's own boards out too.
            confined: query.project_id.is_some(),
            workspace: query.workspace_id,
            ..SearchFilter::default()
        },
    )
    .await?
    else {
        return Ok(Json(SearchResponse { hits: Vec::new() }));
    };
    if resolved.text.is_empty() && !resolved.filter.narrows() {
        return Err(AppError::Refused {
            field: "q",
            message: "Add words to search for, or a filter such as from: or in:.",
        });
    }
    let hits = search(
        &state.pool,
        Addresses::of(&state),
        principal.actor_id,
        &projects,
        &resolved.text,
        &resolved.kinds,
        &resolved.filter,
        query.limit.unwrap_or(30),
    )
    .await?;
    Ok(Json(SearchResponse { hits }))
}

#[cfg(test)]
mod tests {
    use super::{any_of_the_words, looks_like_task_key};

    #[test]
    fn any_of_the_words_keeps_every_word_and_its_marks() {
        assert_eq!(
            any_of_the_words("'row' & 'secur' & ( 'agent' <-> 'run' ) & 'proj':*").as_deref(),
            Some("'row' | 'secur' | 'agent' | 'run' | 'proj':*")
        );
        assert_eq!(
            any_of_the_words("'it''s':*AB <2> 'x'").as_deref(),
            Some("'it''s':*AB | 'x'")
        );
        // Only negated words: nothing an index can narrow.
        assert_eq!(any_of_the_words("T"), None);
        assert_eq!(any_of_the_words(""), None);
        assert_eq!(any_of_the_words("'unclosed"), None);
    }

    #[test]
    fn a_task_key_is_told_from_words() {
        assert!(looks_like_task_key("FLT-204"));
        assert!(looks_like_task_key("awd-3"));
        assert!(!looks_like_task_key("row security"));
        assert!(!looks_like_task_key("follow-up"));
        assert!(!looks_like_task_key("the AWD-3"));
        assert!(!looks_like_task_key("-3"));
    }
}
