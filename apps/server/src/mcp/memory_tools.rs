//! Memory and search tools: find anything by text, and read or write the
//! project's pages and decisions. Pages keep every version, so edits can be
//! undone; decisions from private conversations stay private.

use rmcp::schemars;
use serde::{Deserialize, Serialize};
use uuid::Uuid;

use super::{
    McpPrincipal,
    common::{
        ToolResult, insert_audit, link_url, parse_id, parse_time, project_is_chosen, public_url,
        scope_projects, string_or_number, truncate_text,
    },
    writes::{CreateRetry, REQUEST_ID_MESSAGE, complete_create, parse_request_id, reserve_create},
};
use crate::{
    AppState, access,
    error::AppError,
    memory::{self, PageInput, Writer},
    page_docs::{
        edits::{self, Edit, EditError, EditOp, Target},
        store, suggestions,
        tree::{Block, Node, plain_text},
        ydoc,
    },
    policy::Action,
    search::{self, SearchFilter, SearchKind},
};

const PAGE_BODY_CHARACTERS: usize = 60_000;

/// How the caller may write to a page in `project_id` (K1.12, from
/// `access::write_mode`): `Some(Direct)` with `pages.edit`, or
/// `pages.edit_own` on their own page (`own`); `Some(Propose)` with only
/// `pages.suggest`; `None` when they may do neither. Never the account's
/// kind.
pub(super) async fn page_write_mode(
    state: &AppState,
    principal: &McpPrincipal,
    connection: &mut sqlx::PgConnection,
    project_id: Uuid,
    own: bool,
) -> Result<Option<access::WriteMode>, AppError> {
    if !principal.can_write() {
        return Ok(None);
    }
    let (_, limits) = super::caller_reach(state, principal).await?;
    let caller = access::Caller::of_principal(principal, limits);
    Ok(
        access::write_mode(connection, &caller, "page", project_id, own, Some("pages"))
            .await?
            .ok()
            .map(|grant| grant.mode),
    )
}

pub(crate) fn writer(principal: &McpPrincipal) -> Writer {
    Writer {
        actor_id: principal.actor_id,
        actor_kind: principal.actor_kind,
        via_grant_id: principal.via_grant_id(),
        confined_project: super::common::confined_project(principal),
    }
}

// ---------------------------------------------------------------------------
// search

#[derive(Clone, Debug, Deserialize, Serialize, schemars::JsonSchema)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub(crate) struct SearchArguments {
    /// What to look for. Quotes match a phrase; -word excludes a word.
    /// Filters narrow it: from:@handle (or from:me), in:#channel,
    /// in:@person (your DM with them), during:2026-10, on:2026-10-05,
    /// before:/after: a day, has:file|link|reaction|pin|task,
    /// is:thread|dm|unread|saved|mine, kind:message|task|page|... . A query
    /// of filters alone lists matching messages, threads and files.
    pub query: String,
    /// Any of: messages, threads, tasks, pages, decisions, records, files, links, whiteboards, sheets, artifacts. Default: all.
    pub kinds: Option<Vec<String>>,
    // Read by the MCP middleware, which scopes the call to this project.
    #[allow(dead_code)]
    /// Only this project.
    pub project_id: Option<String>,
    /// Only this conversation (and its threads).
    pub conversation_id: Option<String>,
    /// Only things written by this person: actor ID or @handle.
    pub from: Option<String>,
    /// Only after this date (YYYY-MM-DD or a timestamp).
    pub since: Option<String>,
    /// Only before this date (YYYY-MM-DD or a timestamp).
    pub until: Option<String>,
    /// How many results (default 20, at most 100).
    pub limit: Option<u16>,
}

#[derive(Clone, Debug, Serialize, schemars::JsonSchema)]
#[serde(rename_all = "camelCase")]
pub(crate) struct SearchResult {
    pub kind: String,
    pub id: String,
    pub title: String,
    pub snippet: String,
    /// The project's name, or "Workspace" for a workspace's own board.
    pub project: String,
    /// None for a workspace's own board, which is in no project.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub project_id: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub conversation_id: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub conversation: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub author: Option<String>,
    pub at: String,
    pub url: String,
}

#[derive(Clone, Debug, Serialize, schemars::JsonSchema)]
#[serde(rename_all = "camelCase")]
pub(crate) struct SearchValue {
    pub results: Vec<SearchResult>,
    pub hint: &'static str,
}

const SEARCH_HINT: &str = "Open a message's conversation around it with conversation_get (aroundMessageId). Decisions and pages are the settled version; prefer them over old messages.";

pub(crate) async fn search_tool(
    state: &AppState,
    principal: &McpPrincipal,
    arguments: SearchArguments,
) -> ToolResult<SearchValue> {
    if !principal.can_read() {
        return ToolResult::denied("This connection can't read.");
    }
    let query = arguments.query.trim().to_owned();
    if query.is_empty() || query.chars().count() > search::MAX_QUERY_CHARACTERS {
        return ToolResult::invalid("query", "Search for 1 to 200 characters.");
    }
    let mut kinds = Vec::new();
    for kind in arguments.kinds.unwrap_or_default() {
        match SearchKind::parse(&kind) {
            Some(kind) => kinds.push(kind),
            None => {
                return ToolResult::invalid(
                    "kinds",
                    "Use messages, threads, tasks, pages, decisions, records, files, links, whiteboards, sheets, or artifacts.",
                );
            }
        }
    }
    let since = match arguments
        .since
        .as_deref()
        .map(|value| parse_time(value, false))
    {
        Some(None) => return ToolResult::invalid("since", "Use YYYY-MM-DD."),
        Some(Some(time)) => Some(time),
        None => None,
    };
    let until = match arguments
        .until
        .as_deref()
        .map(|value| parse_time(value, true))
    {
        Some(None) => return ToolResult::invalid("until", "Use YYYY-MM-DD."),
        Some(Some(time)) => Some(time),
        None => None,
    };
    let conversation_id = match arguments.conversation_id.as_deref() {
        Some(value) => match parse_id(value) {
            Some(id) => Some(id),
            None => return ToolResult::invalid("conversationId", "Pass a conversation ID."),
        },
        None => None,
    };
    let limit = i64::from(arguments.limit.unwrap_or(20));
    if !(1..=100).contains(&limit) {
        return ToolResult::invalid("limit", "Use a limit from 1 to 100.");
    }
    let parsed = search::grammar::parse(&query);
    if !parsed.errors.is_empty() {
        return ToolResult::invalid(
            "query",
            format!(
                "{} takes other values. Filters: from:@handle, in:#channel or in:@person, during:/on:/before:/after: YYYY-MM-DD, has:file|link|reaction|pin|task, is:thread|dm|unread|saved|mine, kind:<kind>.",
                parsed.errors.join(", ")
            ),
        );
    }
    let result = async {
        let projects = scope_projects(state, principal).await?;
        let author_id = match arguments.from.as_deref().map(str::trim) {
            Some(person) => match person.parse::<Uuid>() {
                Ok(id) => Some(id),
                Err(_) => match sqlx::query_scalar::<_, Uuid>(
                    "SELECT actor_id FROM project_memberships WHERE project_id = ANY($1) AND lower(handle) = lower($2) LIMIT 1",
                )
                .bind(&projects)
                .bind(person.trim_start_matches('@'))
                .fetch_optional(crate::db::scoped(&state.pool))
                .await?
                {
                    Some(id) => Some(id),
                    None => {
                        return Ok(ToolResult::invalid(
                            "from",
                            format!("No one called {person} was found."),
                        ));
                    }
                },
            },
            None => None,
        };
        let Some(resolved) = search::resolve(
            &state.pool,
            principal.actor_id,
            &projects,
            &parsed,
            &kinds,
            SearchFilter {
                conversation_ids: conversation_id.map(|id| vec![id]),
                author_ids: author_id.map(|id| vec![id]),
                since,
                until,
                flags: Vec::new(),
                confined: super::common::confined_project(principal).is_some(),
                workspace: None,
                limit_each_kind: false,
            },
        )
        .await?
        else {
            return Ok(ToolResult::ok(SearchValue {
                results: Vec::new(),
                hint: SEARCH_HINT,
            }));
        };
        if resolved.text.is_empty() && !resolved.filter.narrows() {
            return Ok(ToolResult::invalid(
                "query",
                "Add words to search for, or a filter such as from: or in:.",
            ));
        }
        let hits = search::search(
            &state.pool,
            crate::addresses::Addresses::of(state),
            principal.actor_id,
            &projects,
            &resolved.text,
            &resolved.kinds,
            &resolved.filter,
            limit,
        )
        .await?;
        Ok::<_, AppError>(ToolResult::ok(SearchValue {
            results: hits
                .into_iter()
                .map(|hit| SearchResult {
                    kind: hit.kind,
                    id: hit.id.to_string(),
                    // Agents read the status in the title, as "Name (status)".
                    title: match hit.status {
                        Some(status) => format!("{} ({status})", hit.title),
                        None => hit.title,
                    },
                    snippet: hit.snippet,
                    project: hit.project_name,
                    project_id: hit.project_id.map(|id| id.to_string()),
                    conversation_id: hit.conversation_id.map(|id| id.to_string()),
                    conversation: hit.conversation_name,
                    author: hit.author,
                    at: hit.at,
                    url: public_url(state, &hit.path),
                })
                .collect(),
            hint: SEARCH_HINT,
        }))
    }
    .await;
    result.unwrap_or_else(|error| ToolResult::from_error(error, "search"))
}

// ---------------------------------------------------------------------------
// Pages

#[derive(Clone, Debug, Deserialize, Serialize, schemars::JsonSchema)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub(crate) struct PageListArguments {
    /// The project, or "workspace" for the workspace's own pages.
    pub project_id: String,
    /// Include archived pages.
    pub include_archived: Option<bool>,
}

#[derive(Clone, Debug, Serialize, schemars::JsonSchema)]
#[serde(rename_all = "camelCase")]
pub(crate) struct PageLineValue {
    pub id: String,
    pub title: String,
    pub is_guide: bool,
    /// A template: page_create fromTemplateId starts a page from it.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub is_template: bool,
    /// Set when the page is a skill: when to use it. skill_get loads it.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub skill_description: Option<String>,
    pub version: i64,
    pub updated_at: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub updated_by: Option<String>,
    /// Not touched in months: check it's still right before relying on it.
    pub stale: bool,
    pub excerpt: String,
}

#[derive(Clone, Debug, Serialize, schemars::JsonSchema)]
#[serde(rename_all = "camelCase")]
pub(crate) struct PageListValue {
    pub pages: Vec<PageLineValue>,
}

pub(crate) async fn page_list(
    state: &AppState,
    principal: &McpPrincipal,
    arguments: PageListArguments,
) -> ToolResult<PageListValue> {
    if !principal.can_read() {
        return ToolResult::denied("This connection can't read.");
    }
    if parse_id(&arguments.project_id) != Some(principal.project_id) {
        return ToolResult::not_found("That project");
    }
    let result = async {
        memory::project_access(
            &state.pool,
            principal.actor_id,
            principal.project_id,
            Action::McpRead,
        )
        .await?;
        let mut pages = memory::list_pages(
            &state.pool,
            principal.project_id,
            arguments.include_archived.unwrap_or(false),
        )
        .await?;
        // An agent held to its requester (K1.25) lists only the pages they
        // could open too.
        let mut connection = crate::db::scoped_tx(&state.pool).await?;
        if let Some(requester) =
            crate::replies::asker::read_bound(&mut connection, principal.actor_id).await?
        {
            let ids = pages.iter().map(|page| page.id).collect::<Vec<_>>();
            let theirs = sqlx::query_scalar::<_, Uuid>(
                "SELECT id FROM unnest($1::uuid[]) AS id WHERE page_visible_to(id, $2)",
            )
            .bind(&ids)
            .bind(requester)
            .fetch_all(&mut *connection)
            .await?;
            pages.retain(|page| theirs.contains(&page.id));
        }
        connection.commit().await?;
        Ok::<_, AppError>(ToolResult::ok(PageListValue {
            pages: pages
                .into_iter()
                .map(|page| PageLineValue {
                    id: page.id.to_string(),
                    title: page.title,
                    is_guide: page.is_guide,
                    is_template: page.is_template,
                    skill_description: page.skill_description,
                    version: page.version,
                    updated_at: page.updated_at,
                    updated_by: page.updated_by,
                    stale: page.stale,
                    excerpt: page.excerpt,
                })
                .collect(),
        }))
    }
    .await;
    result.unwrap_or_else(|error| ToolResult::from_error(error, "page_list"))
}

#[derive(Clone, Debug, Deserialize, Serialize, schemars::JsonSchema)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub(crate) struct PageGetArguments {
    pub page_id: String,
    /// Read an earlier version instead of the current one.
    pub version: Option<i64>,
}

#[derive(Clone, Debug, Serialize, schemars::JsonSchema)]
#[serde(rename_all = "camelCase")]
pub(crate) struct PageValue {
    pub id: String,
    pub project_id: String,
    pub title: String,
    pub body: String,
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub truncated: bool,
    pub is_guide: bool,
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub is_template: bool,
    /// Set when the page is a skill: the line that says when to use it.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub skill_description: Option<String>,
    /// Pass this as expectedVersion when you save.
    pub version: i64,
    pub updated_at: String,
    pub stale: bool,
    /// Why it may be out of date, and what to read instead. Check before you
    /// rely on it, then fix it or say it is still right (doc_upkeep_set).
    #[serde(flatten)]
    pub upkeep: crate::docs::upkeep::Upkeep,
    /// The folder of the Docs tree it is in.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub folder: Option<String>,
    pub archived: bool,
    /// Recent versions, newest first. Restore one with page_update.
    pub history: Vec<RevisionLine>,
    pub url: String,
    /// Open comment threads on the page (page_comment_list reads them).
    #[serde(default, skip_serializing_if = "is_zero")]
    pub open_comments: i64,
    /// Suggested edits waiting on someone (page_suggestion_list reads them).
    #[serde(default, skip_serializing_if = "is_zero")]
    pub pending_suggestions: i64,
    /// Set when your change to the text was kept as a suggestion instead
    /// (the page is someone else's); the page above doesn't have it yet.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub suggestion: Option<SuggestionMade>,
    /// True when this answers a retry: the page the first call created.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub idempotent_replay: bool,
    /// The pages it sits inside, outermost first.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub inside: Vec<PageCrumbLine>,
    /// The pages inside it, in order.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub pages_inside: Vec<PageCrumbLine>,
}

/// What page_create and page_update answer (AWD-228 3.6): the page as
/// saved, without echoing its text back. page_get reads the text.
#[derive(Clone, Debug, Serialize, schemars::JsonSchema)]
#[serde(rename_all = "camelCase")]
pub(crate) struct PageSaved {
    pub id: String,
    pub project_id: String,
    pub title: String,
    /// Pass this as expectedVersion on your next change.
    pub version: i64,
    pub url: String,
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub archived: bool,
    /// The folder of the Docs tree it is in.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub folder: Option<String>,
    /// Suggested edits waiting on someone (page_suggestion_list reads them).
    #[serde(default, skip_serializing_if = "is_zero")]
    pub pending_suggestions: i64,
    /// Set when your change to the text was kept as a suggestion instead
    /// (the page is someone else's); the page doesn't have it yet.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub suggestion: Option<SuggestionMade>,
    /// True when this answers a retry: the page the first call created.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub idempotent_replay: bool,
}

impl From<PageValue> for PageSaved {
    fn from(page: PageValue) -> Self {
        Self {
            id: page.id,
            project_id: page.project_id,
            title: page.title,
            version: page.version,
            url: page.url,
            archived: page.archived,
            folder: page.folder,
            pending_suggestions: page.pending_suggestions,
            suggestion: page.suggestion,
            idempotent_replay: page.idempotent_replay,
        }
    }
}

/// A page named by id and title.
#[derive(Clone, Debug, Serialize, schemars::JsonSchema)]
#[serde(rename_all = "camelCase")]
pub(crate) struct PageCrumbLine {
    pub id: String,
    pub title: String,
}

impl From<memory::PageCrumb> for PageCrumbLine {
    fn from(crumb: memory::PageCrumb) -> Self {
        Self {
            id: crumb.id.to_string(),
            title: crumb.title,
        }
    }
}

fn is_zero(value: &i64) -> bool {
    *value == 0
}

#[derive(Clone, Debug, Serialize, schemars::JsonSchema)]
#[serde(rename_all = "camelCase")]
pub(crate) struct RevisionLine {
    pub version: i64,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub author: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub via: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub note: Option<String>,
    pub at: String,
}

/// What is known about a page beside its text, and the folder it is in,
/// as `viewer` may see them.
async fn page_upkeep(
    connection: &mut sqlx::PgConnection,
    page_id: Uuid,
    viewer: Uuid,
) -> Result<(crate::docs::upkeep::Upkeep, Option<String>), AppError> {
    let Some((changed_at, folder)) =
        sqlx::query_as::<_, (chrono::DateTime<chrono::Utc>, Option<String>)>(
            "SELECT page.updated_at, folder.title FROM project_pages page \
             LEFT JOIN doc_places place ON place.thing_id = page.id \
             LEFT JOIN doc_folders folder \
               ON folder.id = place.parent_id AND doc_open_to(folder.id, $2) \
             WHERE page.id = $1",
        )
        .bind(page_id)
        .bind(viewer)
        .fetch_optional(&mut *connection)
        .await?
    else {
        return Ok((crate::docs::upkeep::Upkeep::default(), None));
    };
    let upkeep = crate::docs::upkeep::of(connection, page_id, changed_at, viewer).await?;
    Ok((upkeep, folder))
}

pub(crate) async fn page_get(
    state: &AppState,
    principal: &McpPrincipal,
    arguments: PageGetArguments,
) -> ToolResult<PageValue> {
    if !principal.can_read() {
        return ToolResult::denied("This connection can't read.");
    }
    let Some(page_id) = parse_id(&arguments.page_id) else {
        return ToolResult::invalid("pageId", "Pass a page ID or link.");
    };
    let result = async {
        let Some(page) = readable_page(state, principal, page_id).await? else {
            return Ok(ToolResult::not_found("That page"));
        };
        let (title, body) = match arguments.version {
            // A page shared on its own shows as it is now: its history
            // stays with its space.
            Some(version) if version != page.version && page.shared_level.is_some() => {
                return Ok(ToolResult::not_found("That version"));
            }
            Some(version) if version != page.version => {
                match memory::get_revision(&state.pool, page_id, version, principal.actor_id)
                    .await?
                {
                    Some(revision) => (revision.title, revision.body),
                    None => return Ok(ToolResult::not_found("That version")),
                }
            }
            _ => (page.title.clone(), page.body.clone()),
        };
        let (body, truncated) = truncate_text(&body, PAGE_BODY_CHARACTERS);
        let (open_comments, pending_suggestions) = sqlx::query_as::<_, (i64, i64)>(
            r#"
            SELECT
                -- visibility: a count of the page's open threads, for a reader of the page
                (SELECT count(*) FROM conversations comments
                 JOIN conversations thread
                   ON thread.parent_channel_id = comments.id AND thread.kind = 'thread'
                 WHERE comments.kind = 'comments' AND comments.subject_kind = 'page'
                   AND comments.subject_id = $1
                   AND lower(COALESCE(thread.thread_status, '')) <> 'resolved'
                   AND EXISTS (SELECT 1 FROM messages reply
                               WHERE reply.conversation_id = thread.id
                                 AND reply.removed_at IS NULL)),
                (SELECT count(*) FROM proposals
                 WHERE thing_kind = 'page' AND thing_id = $1 AND status = 'pending')
            "#,
        )
        .bind(page_id)
        .fetch_one(crate::db::scoped(&state.pool))
        .await?;
        let (upkeep, folder) = {
            let mut connection = crate::db::scoped_tx(&state.pool).await?;
            page_upkeep(&mut connection, page_id, principal.actor_id).await?
        };
        Ok::<_, AppError>(ToolResult::ok(PageValue {
            open_comments,
            pending_suggestions,
            suggestion: None,
            idempotent_replay: false,
            url: link_url(
                state,
                None,
                &crate::addresses::Target::page(page.project_id, page.id),
            ),
            id: page.id.to_string(),
            project_id: page.project_id.to_string(),
            title,
            body,
            truncated,
            is_guide: page.is_guide,
            is_template: page.is_template,
            skill_description: page.skill_description,
            version: page.version,
            updated_at: page.updated_at,
            stale: page.stale,
            upkeep,
            folder,
            archived: page.archived,
            inside: page
                .ancestors
                .into_iter()
                .map(PageCrumbLine::from)
                .collect(),
            pages_inside: page.children.into_iter().map(PageCrumbLine::from).collect(),
            history: page
                .revisions
                .into_iter()
                .take(20)
                .map(|revision| RevisionLine {
                    version: revision.version,
                    author: revision.author,
                    via: revision.via,
                    note: revision.note,
                    at: revision.created_at,
                })
                .collect(),
        }))
    }
    .await;
    result.unwrap_or_else(|error| ToolResult::from_error(error, "page_get"))
}

#[derive(Clone, Debug, Deserialize, Serialize, schemars::JsonSchema)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub(crate) struct PageWriteArguments {
    /// The page to change. Leave it out to create a page (then projectId and
    /// title are needed).
    pub page_id: Option<String>,
    // Read by the MCP middleware, which scopes the call to this project.
    #[allow(dead_code)]
    /// The project, or "workspace" for a page the whole workspace shares.
    pub project_id: Option<String>,
    pub title: Option<String>,
    /// The whole page, in Markdown. It replaces the current text.
    pub body: Option<String>,
    /// Make this the project's guide page, the one everyone reads first.
    pub is_guide: Option<bool>,
    /// Make the page a template (true), offered when anyone starts a page
    /// from a template, or an ordinary page again (false).
    pub is_template: Option<bool>,
    /// Start the new page from a template: a template page's ID, or a
    /// built-in one (meeting-notes, decision, retrospective, project-brief).
    /// Its title and text are copied with {{date}}, {{author}} and
    /// {{project}} filled in; leave body out, and title too to keep the
    /// template's.
    pub from_template_id: Option<String>,
    /// Make the page a skill: one line saying when an agent should use it
    /// ("Use when deploying the web app"). An empty string makes it a plain
    /// page again.
    pub skill_description: Option<String>,
    /// The version you last read. The save is refused if someone changed the
    /// page since.
    pub expected_version: Option<i64>,
    /// Put back an earlier version.
    pub restore_version: Option<i64>,
    /// Archive (true) or bring back (false).
    pub archived: Option<bool>,
    /// A short note on what changed.
    pub note: Option<String>,
    /// Put the page inside another page of its project (its id), or back
    /// at the top (null). Left out, it stays where it is.
    #[serde(default, deserialize_with = "crate::memory::present")]
    #[schemars(with = "Option<String>")]
    pub parent_page_id: Option<Option<String>>,
    /// Make it in this folder of the space's Docs tree (its id). Left out,
    /// at the top. doc_move moves a page that exists.
    #[serde(default)]
    pub folder_id: Option<String>,
    /// What a new page is about, in a word or two ("Research", "Billing"):
    /// it is filed in the Docs folder of that name, made if there is none.
    /// Use a folder doc_list shows when one fits.
    #[serde(default)]
    pub topic: Option<String>,
    /// A new page written once, about a moment (findings, a summary, an
    /// audit), rather than kept true. Without a topic it goes to the folder
    /// its title names, and it is archived by itself when nobody touches it
    /// for a while.
    #[serde(default)]
    pub report: Option<bool>,
    /// Also pin the page to this conversation.
    pub pin_to_conversation_id: Option<String>,
    /// The page's comment thread that asked for this change, if one did:
    /// the change is linked there (with Undo). Reply in that thread too.
    pub thread_id: Option<String>,
    /// Makes creating a page safe to retry: send the same one again and you
    /// get the page the first call made, not a second one. Used only when
    /// creating.
    pub client_request_id: Option<String>,
}

pub(crate) async fn page_write(
    state: &AppState,
    principal: &McpPrincipal,
    arguments: PageWriteArguments,
) -> ToolResult<PageValue> {
    if !principal.can_write() {
        return ToolResult::read_only();
    }
    let page_id = match arguments.page_id.as_deref() {
        Some(value) => match parse_id(value) {
            Some(id) => Some(id),
            None => return ToolResult::invalid("pageId", "Pass a page ID or link."),
        },
        None => None,
    };
    if page_id.is_none() && !project_is_chosen(principal) {
        return ToolResult::invalid(
            "projectId",
            "Say which project the new page belongs to (projectId).",
        );
    }
    let pin_to = match arguments.pin_to_conversation_id.as_deref() {
        Some(value) => match parse_id(value) {
            Some(id) => Some(id),
            None => return ToolResult::invalid("pinToConversationId", "Pass a conversation ID."),
        },
        None => None,
    };
    let thread_id = match (arguments.thread_id.as_deref().map(parse_id), page_id) {
        (None, _) => None,
        (Some(Some(id)), Some(_)) => Some(id),
        (Some(Some(_)), None) => {
            return ToolResult::invalid(
                "threadId",
                "A thread asks for changes to its own page: pass pageId with it.",
            );
        }
        (Some(None), _) => return ToolResult::invalid("threadId", "Pass the comment thread's ID."),
    };
    let retry_key = match arguments.client_request_id.as_deref() {
        Some(value) if page_id.is_none() => match parse_request_id(value) {
            Some(key) => Some(key),
            None => return ToolResult::invalid("clientRequestId", REQUEST_ID_MESSAGE),
        },
        _ => None,
    };
    let parent_page_id = match arguments.parent_page_id.as_ref() {
        None => None,
        Some(None) => Some(None),
        Some(Some(value)) => match parse_id(value) {
            Some(id) => Some(Some(id)),
            None => return ToolResult::invalid("parentPageId", "Pass a page ID or link."),
        },
    };
    let folder_id = match arguments.folder_id.as_deref() {
        None => None,
        Some(_) if page_id.is_some() => {
            return ToolResult::invalid("folderId", "Move a page that exists with doc_move.");
        }
        Some(value) => match parse_id(value) {
            Some(id) => Some(id),
            None => return ToolResult::invalid("folderId", "Pass a folder's ID or link."),
        },
    };
    if folder_id.is_some() && parent_page_id.is_some() {
        return ToolResult::invalid(
            "folderId",
            "A page inside another page sits where that page does: pass one of folderId and \
             parentPageId.",
        );
    }
    let topic = match arguments.topic.as_deref().map(str::trim) {
        None | Some("") => None,
        Some(_) if page_id.is_some() => {
            return ToolResult::invalid("topic", "Move a page that exists with doc_move.");
        }
        Some(_) if folder_id.is_some() || parent_page_id.is_some() => {
            return ToolResult::invalid("topic", "Pass one of topic, folderId and parentPageId.");
        }
        Some(topic)
            if topic.chars().count() > 60
                || topic.chars().any(char::is_control)
                || !topic.chars().any(char::is_alphanumeric) =>
        {
            return ToolResult::invalid("topic", "A topic is a word or two, up to 60 characters.");
        }
        Some(topic) => Some(topic.to_owned()),
    };
    let report = arguments.report == Some(true);
    if report && page_id.is_some() {
        return ToolResult::invalid("report", "Mark a page that exists with doc_upkeep_set.");
    }
    let retried = arguments.clone();
    let mut input = PageInput {
        title: arguments.title,
        body: arguments.body,
        is_guide: arguments.is_guide,
        is_template: arguments.is_template,
        from_template_id: arguments.from_template_id,
        skill_description: arguments.skill_description,
        expected_version: arguments.expected_version,
        restore_version: arguments.restore_version,
        archived: arguments.archived,
        note: arguments.note,
        parent_page_id,
    };
    let result = async {
        let project_id = principal.project_id;
        if let (Some(page_id), Some(version)) = (page_id, input.restore_version) {
            crate::history::cold::warm_page(state, page_id, version).await?;
        }
        let mut transaction = crate::db::scoped_tx(&state.pool).await?;
        // Making a page needs edit or edit-own (it will be theirs); changing
        // one is decided below, once its maker is known.
        let Some(own_mode) =
            page_write_mode(state, principal, &mut transaction, project_id, true).await?
        else {
            return Ok(ToolResult::denied("You can't edit pages in that project."));
        };
        let direct = memory::project_access(
            &mut *transaction,
            principal.actor_id,
            project_id,
            Action::ProjectView,
        )
        .await?;
        if direct {
            // A page named by id that would act here is one the caller
            // can't see (a page of another workspace names no project).
            if page_id.is_some() {
                return Ok(ToolResult::not_found("That page"));
            }
            return Ok(ToolResult::invalid(
                "projectId",
                "Pages live in projects, not in Messages. Pick a project.",
            ));
        }
        let reservation = if page_id.is_none() {
            match reserve_create(
                &mut transaction,
                principal,
                "pages",
                retry_key.as_ref(),
                &retried,
            )
            .await?
            {
                CreateRetry::Fresh(reservation) => reservation,
                CreateRetry::Replay(page_id, _) => {
                    transaction.commit().await?;
                    let mut value = page_get(
                        state,
                        principal,
                        PageGetArguments {
                            page_id: page_id.to_string(),
                            version: None,
                        },
                    )
                    .await;
                    if let ToolResult::Ok { value: page } = &mut value {
                        page.idempotent_replay = true;
                    }
                    return Ok(value);
                }
            }
        } else {
            None
        };
        let mut suggestion = None;
        let page_id = match page_id {
            Some(page_id) => {
                let owner = sqlx::query_scalar::<_, Uuid>(
                    "SELECT project_id FROM project_pages WHERE id = $1",
                )
                .bind(page_id)
                .fetch_optional(&mut *transaction)
                .await?;
                if owner != Some(project_id) {
                    return Ok(ToolResult::not_found("That page"));
                }
                if let Some(thread_id) = thread_id
                    && !crate::change_sets::is_page_thread(
                        &mut transaction,
                        page_id,
                        thread_id,
                        principal.actor_id,
                    )
                    .await?
                {
                    return Ok(ToolResult::not_found("That comment thread on this page"));
                }
                // Someone who only suggests here (K1.12) has new text kept
                // as a suggestion; the rest of the page needs edit access.
                let creator = suggestions::page_creator(&mut transaction, page_id).await?;
                let mode = page_write_mode(
                    state,
                    principal,
                    &mut transaction,
                    project_id,
                    creator == Some(principal.actor_id),
                )
                .await?;
                if mode == Some(access::WriteMode::Propose) {
                    // The web's editor sends every field: only one that
                    // changes needs edit access.
                    let (title, is_guide, skill, archived, is_template, parent) = sqlx::query_as::<
                        _,
                        (String, bool, Option<String>, bool, bool, Option<Uuid>),
                    >(
                        "SELECT title, is_guide, skill_description, archived_at IS NOT NULL, \
                                    is_template, parent_page_id \
                             FROM project_pages WHERE id = $1",
                    )
                    .bind(page_id)
                    .fetch_one(&mut *transaction)
                    .await?;
                    if input
                        .title
                        .as_deref()
                        .is_some_and(|value| value.trim() == title)
                    {
                        input.title = None;
                    }
                    if input.is_guide == Some(is_guide) {
                        input.is_guide = None;
                    }
                    if input.is_template == Some(is_template) {
                        input.is_template = None;
                    }
                    if input.archived == Some(archived) {
                        input.archived = None;
                    }
                    if input
                        .skill_description
                        .as_deref()
                        .is_some_and(|value| value.trim() == skill.as_deref().unwrap_or(""))
                    {
                        input.skill_description = None;
                    }
                    if input.parent_page_id == Some(parent) {
                        input.parent_page_id = None;
                    }
                }
                let changes_text = input.body.is_some() || input.restore_version.is_some();
                let changes_more = input.title.is_some()
                    || input.is_template.is_some()
                    || input.is_guide.is_some()
                    || input.skill_description.is_some()
                    || input.archived.is_some()
                    || input.parent_page_id.is_some();
                if mode == Some(access::WriteMode::Propose) && changes_more {
                    return Ok(ToolResult::denied(
                        "You can suggest changes to this page's text, but not change its title, \
                         place, guide, skill or archive state. Ask someone who edits it.",
                    ));
                }
                if changes_text && mode == Some(access::WriteMode::Propose) {
                    match suggest_text(&mut transaction, principal, project_id, page_id, &input)
                        .await?
                    {
                        Ok(made) => suggestion = made,
                        Err(refused) => return Ok(refused),
                    }
                    input.body = None;
                    input.restore_version = None;
                }
                let more = input.title.is_some()
                    || input.is_guide.is_some()
                    || input.is_template.is_some()
                    || input.from_template_id.is_some()
                    || input.skill_description.is_some()
                    || input.archived.is_some()
                    || input.body.is_some()
                    || input.restore_version.is_some()
                    || input.parent_page_id.is_some();
                if more {
                    memory::update_page(
                        &mut transaction,
                        writer(principal),
                        project_id,
                        page_id,
                        &input,
                    )
                    .await?;
                }
                page_id
            }
            None => {
                if own_mode == access::WriteMode::Propose {
                    return Ok(ToolResult::denied(
                        "You can suggest changes to pages here, but not make new ones.",
                    ));
                }
                let created =
                    memory::create_page(&mut transaction, writer(principal), project_id, &input)
                        .await?;
                if let Some(folder_id) = folder_id
                    && let Err(refused) = make_in_folder(
                        &mut transaction,
                        principal,
                        project_id,
                        created,
                        folder_id,
                        input.is_guide == Some(true),
                    )
                    .await?
                {
                    return Ok(refused);
                }
                if folder_id.is_none()
                    && input.parent_page_id.is_none()
                    && input.is_guide != Some(true)
                    && (topic.is_some() || report)
                {
                    file_by_topic(
                        &mut transaction,
                        principal,
                        project_id,
                        created,
                        topic.as_deref(),
                    )
                    .await?;
                }
                if report
                    && let Some(page) =
                        crate::docs::find(&mut transaction, created, principal.actor_id).await?
                {
                    crate::docs::upkeep::mark(
                        &mut transaction,
                        &page,
                        principal.actor_id,
                        crate::docs::upkeep::Mark::Report,
                        None,
                    )
                    .await?;
                }
                complete_create(&mut transaction, reservation.as_ref(), created).await?;
                created
            }
        };
        if let Some(conversation_id) = pin_to {
            memory::set_pin(
                &mut transaction,
                writer(principal),
                conversation_id,
                "page",
                page_id,
                true,
            )
            .await?;
        }
        insert_audit(
            &mut transaction,
            principal,
            project_id,
            "page.mcp_written",
            "page",
            page_id,
            serde_json::json!({}),
        )
        .await?;
        if let Some(thread_id) = thread_id {
            crate::change_sets::answer_thread(
                &mut transaction,
                "page",
                page_id,
                principal.actor_id,
                thread_id,
            )
            .await?;
        }
        transaction.commit().await?;
        let mut value = page_get(
            state,
            principal,
            PageGetArguments {
                page_id: page_id.to_string(),
                version: None,
            },
        )
        .await;
        if let (Some(made), ToolResult::Ok { value: page }) = (suggestion, &mut value) {
            page.suggestion = Some(made);
        }
        Ok::<_, AppError>(value)
    }
    .await;
    result.unwrap_or_else(|error| ToolResult::from_error(error, "page_write"))
}

/// Puts a page just made into a folder of its space's Docs tree, in the
/// transaction that made it (AWD-228 3.10), so it is never seen anywhere
/// else first.
async fn make_in_folder(
    transaction: &mut sqlx::Transaction<'_, sqlx::Postgres>,
    principal: &McpPrincipal,
    project_id: Uuid,
    page_id: Uuid,
    folder_id: Uuid,
    guide: bool,
) -> Result<Result<(), ToolResult<PageValue>>, AppError> {
    use crate::docs::DocKind;
    crate::docs::lock_tree(transaction, project_id).await?;
    let folder = crate::docs::find(transaction, folder_id, principal.actor_id).await?;
    if !folder.is_some_and(|folder| folder.kind == DocKind::Folder && folder.space_id == project_id)
    {
        return Ok(Err(ToolResult::invalid(
            "folderId",
            "That isn't a folder of this space you can see.",
        )));
    }
    // Everyone in the space reads its guide: not into a restricted folder.
    if guide
        && !sqlx::query_scalar::<_, bool>("SELECT doc_open_to($1, $2)")
            .bind(folder_id)
            .bind(Uuid::nil())
            .fetch_one(&mut **transaction)
            .await?
    {
        return Ok(Err(ToolResult::invalid(
            "folderId",
            "Everyone here reads the guide, and that folder is restricted. Make it somewhere \
             open.",
        )));
    }
    let Some(page) = crate::docs::find(transaction, page_id, principal.actor_id).await? else {
        return Err(AppError::NotFound("page"));
    };
    crate::docs::place(transaction, &page, Some(folder_id)).await?;
    crate::events::emit(
        transaction,
        crate::events::NewEvent::thing(
            &crate::events::catalog::DOC_TREE_CHANGED,
            project_id,
            DocKind::Page.key(),
            page_id,
        )
        .workspace(page.workspace_id)
        .actor(principal.actor_id),
    )
    .await?;
    Ok(Ok(()))
}

/// Files a page just made in the folder its topic names (made when there is
/// none), or, without one, in the folder its title names if there is one.
async fn file_by_topic(
    transaction: &mut sqlx::Transaction<'_, sqlx::Postgres>,
    principal: &McpPrincipal,
    project_id: Uuid,
    page_id: Uuid,
    topic: Option<&str>,
) -> Result<(), AppError> {
    crate::docs::lock_tree(transaction, project_id).await?;
    let Some(page) = crate::docs::find(transaction, page_id, principal.actor_id).await? else {
        // A template isn't in the tree.
        return Ok(());
    };
    let Some(folder) = crate::docs::upkeep::folder_for(
        transaction,
        (page.workspace_id, project_id),
        principal.actor_id,
        topic,
        &page.title,
    )
    .await?
    else {
        return Ok(());
    };
    crate::docs::place(transaction, &page, Some(folder.id)).await?;
    crate::events::emit(
        transaction,
        crate::events::NewEvent::thing(
            &crate::events::catalog::DOC_TREE_CHANGED,
            project_id,
            crate::docs::DocKind::Page.key(),
            page_id,
        )
        .workspace(page.workspace_id)
        .actor(principal.actor_id),
    )
    .await
    .map(|_| ())
}

/// Keeps an agent's new text for someone else's page as a suggestion: the
/// block edits that turn the page into it. `None` when the text is what the
/// page already says.
async fn suggest_text(
    transaction: &mut sqlx::Transaction<'_, sqlx::Postgres>,
    principal: &McpPrincipal,
    in_space: Uuid,
    page_id: Uuid,
    input: &PageInput,
) -> Result<Result<Option<SuggestionMade>, ToolResult<PageValue>>, AppError> {
    let markdown = match (input.restore_version, input.body.as_deref()) {
        (_, Some(body)) => memory::normalize_body(body, memory::MAX_PAGE_BODY)?,
        (Some(restore), None) => sqlx::query_scalar::<_, String>(
            "-- not null: body: history::cold::warm_page put an old version's body back before this read\n \
            SELECT body FROM project_page_revisions WHERE page_id = $1 AND version = $2",
        )
        .bind(page_id)
        .bind(restore)
        .fetch_optional(&mut **transaction)
        .await?
        .ok_or(AppError::NotFound("page version"))?,
        (None, None) => return Ok(Ok(None)),
    };
    let note = memory::normalize_note(input.note.as_deref())?.or_else(|| {
        input
            .restore_version
            .map(|restore| format!("Restore version {restore}"))
    });
    let (id, edits_count, from_version) = match suggestions::suggest_text(
        transaction,
        writer(principal),
        in_space,
        page_id,
        &markdown,
        input.expected_version,
        note.as_deref(),
    )
    .await
    {
        Ok(suggestions::Suggested::Made {
            id,
            edits,
            from_version,
        }) => (id, edits, from_version),
        Ok(suggestions::Suggested::Unchanged) => return Ok(Ok(None)),
        Ok(suggestions::Suggested::Archived) => {
            return Ok(Err(ToolResult::invalid(
                "pageId",
                "That page is archived. Bring it back with page_update (archived: false) to edit it.",
            )));
        }
        Ok(suggestions::Suggested::TooBig) => {
            return Ok(Err(ToolResult::invalid(
                "body",
                format!(
                    "That changes more than {} blocks of someone else's page at once. Suggest it in parts with page_update_blocks.",
                    edits::MAX_EDITS
                ),
            )));
        }
        Ok(suggestions::Suggested::Invalid(message)) => {
            return Ok(Err(ToolResult::invalid("body", message)));
        }
        Err(AppError::NotFound(_)) => return Ok(Err(ToolResult::not_found("That page"))),
        Err(error) => return Err(error),
    };
    let project_id =
        sqlx::query_scalar::<_, Uuid>("SELECT project_id FROM project_pages WHERE id = $1")
            .bind(page_id)
            .fetch_one(&mut **transaction)
            .await?;
    insert_audit(
        transaction,
        principal,
        project_id,
        "page.suggestion_created",
        "page",
        page_id,
        serde_json::json!({ "edits": edits_count, "fromVersion": from_version, "suggestionId": id }),
    )
    .await?;
    Ok(Ok(Some(SuggestionMade::pending(id))))
}

// ---------------------------------------------------------------------------
// Pages as blocks (AWD-53): read a page's outline and blocks, and change it
// block by block instead of rewriting the whole page. Every block has a
// lasting id, kept in the page's stored document, so an edit that names
// blocks by id needs no version: it lands even while people are typing
// elsewhere on the page, and a block's hash stops it undoing a change to
// that block the agent hasn't seen.

/// How much of a block page_blocks_get shows without includeMarkdown.
const BLOCK_PREVIEW_CHARACTERS: usize = 120;

#[derive(Clone, Debug, Deserialize, Serialize, schemars::JsonSchema)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub(crate) struct PageBlocksArguments {
    pub page_id: String,
    /// The version positions came from: needed when section, from or to is
    /// a position, and the read is then refused if the page has changed
    /// since. Not needed with block ids.
    pub version: Option<i64>,
    /// Read the section under a heading: its id (or position). That's the
    /// heading and every block up to the next heading at its level or above.
    #[serde(default, deserialize_with = "string_or_number")]
    #[schemars(with = "Option<String>")]
    pub section: Option<String>,
    /// Read the blocks from this one (an id, or a position)…
    #[serde(default, deserialize_with = "string_or_number")]
    #[schemars(with = "Option<String>")]
    pub from: Option<String>,
    /// …to this one, both included (defaults to from).
    #[serde(default, deserialize_with = "string_or_number")]
    #[schemars(with = "Option<String>")]
    pub to: Option<String>,
    /// With no section or range: give each block's whole Markdown instead
    /// of a short preview.
    pub include_markdown: Option<bool>,
}

#[derive(Clone, Debug, Serialize, schemars::JsonSchema)]
#[serde(rename_all = "camelCase")]
pub(crate) struct PageBlocksValue {
    pub page_id: String,
    pub project_id: String,
    pub title: String,
    /// The page's version. Block ids last across versions; positions hold
    /// only within this one.
    pub version: i64,
    /// The headings, each with the last block of its section.
    pub outline: Vec<OutlineLine>,
    /// Every block, or the ones you selected.
    pub blocks: Vec<BlockLine>,
    /// Exactly the page's Markdown for a section or range you asked for.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub markdown: Option<String>,
    /// Some Markdown was left out to keep the answer small; read a range.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub truncated: bool,
    pub url: String,
    /// Set when your edits were kept as a suggestion instead of changing
    /// the page (it's someone else's): the page above is unchanged.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub suggestion: Option<SuggestionMade>,
}

/// Edits kept as a suggestion for the page's owner to accept or reject.
#[derive(Clone, Debug, Serialize, schemars::JsonSchema)]
#[serde(rename_all = "camelCase")]
pub(crate) struct SuggestionMade {
    pub suggestion_id: String,
    /// pending until someone decides; see page_suggestion_list.
    pub status: String,
    pub message: String,
}

impl SuggestionMade {
    pub(crate) fn pending(id: Uuid) -> Self {
        Self {
            suggestion_id: id.to_string(),
            status: "pending".to_owned(),
            message: "This page is someone else's, so your edits were kept as a suggestion for them to accept or reject. The page hasn't changed yet; page_suggestion_list shows what happens to it. Withdraw it with page_suggestion_decide.".to_owned(),
        }
    }
}

#[derive(Clone, Debug, Serialize, schemars::JsonSchema)]
#[serde(rename_all = "camelCase")]
pub(crate) struct OutlineLine {
    pub id: String,
    pub position: usize,
    pub level: u8,
    pub text: String,
    pub hash: String,
    /// The position of the last block in the heading's section.
    pub section_end: usize,
}

#[derive(Clone, Debug, Serialize, schemars::JsonSchema)]
#[serde(rename_all = "camelCase")]
pub(crate) struct BlockLine {
    /// The block's lasting id: it stays the same while the block is edited
    /// or moved. Pass it to page_update_blocks as blockId.
    pub id: String,
    /// Where the block is in this version.
    pub position: usize,
    /// heading, paragraph, code, quote, list, hr, table, or embed (a line
    /// `[label](/path "embed")` that shows something of the app live: a
    /// collection's view, a task, page, whiteboard or thread at its address,
    /// or a project's tasks at `/projects/{projectId}/work-items` with the
    /// task list's filters, `layout=board` for a board).
    #[serde(rename = "type")]
    pub kind: String,
    /// A heading's level.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub level: Option<u8>,
    /// A digest of the block's contents. Pass it to page_update_blocks to replace or
    /// delete the block; it proves you read the block as it is.
    pub hash: String,
    /// The block's start, when its whole Markdown isn't given.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub preview: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub markdown: Option<String>,
}

/// The page, with access checked the way page_get checks it.
async fn readable_page(
    state: &AppState,
    principal: &McpPrincipal,
    page_id: Uuid,
) -> Result<Option<memory::PageView>, AppError> {
    let Some(mut page) = memory::get_page(&state.pool, page_id, principal.actor_id).await? else {
        return Ok(None);
    };
    if page.project_id != principal.project_id {
        return Ok(None);
    }
    if memory::project_access(
        &state.pool,
        principal.actor_id,
        page.project_id,
        Action::McpRead,
    )
    .await
    .is_err()
    {
        // Shared on its own (K1.32): the page and nothing from around it.
        let Some(level) =
            crate::access::sharing::page_level(&state.pool, principal.actor_id, page_id).await?
        else {
            return Ok(None);
        };
        if !super::common::share_reaches(state, principal, page_id).await? {
            return Ok(None);
        }
        page.revisions.clear();
        page.ancestors.clear();
        page.children.clear();
        page.updated_by = None;
        page.shared_level = Some(level);
    }
    // An agent held to its requester (K1.25) shows only the pages around
    // this one that they could open too.
    let mut connection = crate::db::scoped_tx(&state.pool).await?;
    if let Some(requester) =
        crate::replies::asker::read_bound(&mut connection, principal.actor_id).await?
    {
        let ids = std::iter::once(page.id)
            .chain(page.ancestors.iter().map(|crumb| crumb.id))
            .chain(page.children.iter().map(|crumb| crumb.id))
            .collect::<Vec<_>>();
        let theirs = sqlx::query_scalar::<_, Uuid>(
            "SELECT id FROM unnest($1::uuid[]) AS id WHERE page_visible_to(id, $2)",
        )
        .bind(&ids)
        .bind(requester)
        .fetch_all(&mut *connection)
        .await?;
        // Only pages they reach through the space: a page shared with them
        // on its own stays closed through it, since what else it would open
        // (its discussion, counts) is read with the assistant's own access.
        if !theirs.contains(&page.id) {
            return Ok(None);
        }
        page.ancestors.retain(|crumb| theirs.contains(&crumb.id));
        page.children.retain(|crumb| theirs.contains(&crumb.id));
    }
    connection.commit().await?;
    Ok(Some(page))
}

/// One version of a page as blocks: its document's blocks and the page's
/// Markdown for each.
struct PageAsBlocks {
    page_id: Uuid,
    project_id: Uuid,
    title: String,
    version: i64,
    blocks: Vec<Block>,
    derived: store::Derived,
}

impl PageAsBlocks {
    fn heading_level(&self, position: usize) -> Option<u8> {
        match &self.blocks[position].node {
            Node::Heading { level, .. } => Some(*level),
            _ => None,
        }
    }

    /// The last block in the section under the heading at `position`.
    fn section_end(&self, position: usize, level: u8) -> usize {
        (position + 1..self.blocks.len())
            .find(|&next| self.heading_level(next).is_some_and(|other| other <= level))
            .map_or(self.blocks.len() - 1, |next| next - 1)
    }

    /// The page's Markdown for blocks `from` to `to`.
    fn markdown_of(&self, from: usize, to: usize) -> &str {
        let ranges = &self.derived.ranges[from..=to];
        match (
            ranges.iter().flatten().next(),
            ranges.iter().flatten().next_back(),
        ) {
            (Some(first), Some(last)) => &self.derived.markdown[first.start..last.end],
            _ => "",
        }
    }

    fn markdown_of_block(&self, position: usize) -> &str {
        self.derived.ranges[position]
            .clone()
            .map_or("", |range| &self.derived.markdown[range])
    }

    fn id(&self, position: usize) -> String {
        self.blocks[position].id.clone().unwrap_or_default()
    }

    /// A block named by id, or by position (digits) in this version.
    fn find(&self, reference: &str, field: &str) -> Result<(usize, bool), String> {
        if !reference.is_empty() && reference.bytes().all(|byte| byte.is_ascii_digit()) {
            let position = reference
                .parse::<usize>()
                .ok()
                .filter(|&position| position < self.blocks.len())
                .ok_or_else(|| {
                    format!(
                        "{field}: there's no block {reference}; the page has {}",
                        self.blocks.len()
                    )
                })?;
            return Ok((position, true));
        }
        self.blocks
            .iter()
            .position(|block| block.id.as_deref() == Some(reference))
            .map(|position| (position, false))
            .ok_or_else(|| format!("{field}: there's no block {reference} on the page now"))
    }
}

fn block_type(node: &Node) -> &'static str {
    match node {
        Node::Paragraph(_) => "paragraph",
        Node::Heading { .. } => "heading",
        Node::CodeBlock { .. } => "code",
        Node::Blockquote(_) => "quote",
        Node::BulletList(_) | Node::OrderedList { .. } => "list",
        Node::HorizontalRule => "hr",
        Node::Table(_) => "table",
        Node::Embed { .. } => "embed",
    }
}

async fn page_as_blocks(
    state: &AppState,
    principal: &McpPrincipal,
    page_id: Uuid,
) -> Result<Option<PageAsBlocks>, AppError> {
    let Some(page) = readable_page(state, principal, page_id).await? else {
        return Ok(None);
    };
    let snapshot = store::open(&state.pool, page_id).await?;
    let blocks = store::read_blocks(&snapshot.state)?;
    let derived = store::derive_markdown(&snapshot.body, &blocks);
    Ok(Some(PageAsBlocks {
        page_id,
        project_id: page.project_id,
        title: page.title,
        version: snapshot.version,
        blocks,
        derived,
    }))
}

fn blocks_value(
    state: &AppState,
    page: &PageAsBlocks,
    selection: Option<(usize, usize)>,
    include_markdown: bool,
) -> PageBlocksValue {
    let mut budget = PAGE_BODY_CHARACTERS;
    let mut truncated = false;
    let (first, last) = selection.unwrap_or((0, page.blocks.len().saturating_sub(1)));
    let whole = selection.is_some() || include_markdown;
    let lines = page
        .blocks
        .iter()
        .enumerate()
        .filter(|(position, _)| *position >= first && *position <= last)
        .map(|(position, block)| {
            let text = page.markdown_of_block(position);
            let (preview, markdown) = if whole {
                let length = text.chars().count();
                if length <= budget {
                    budget -= length;
                    (None, Some(text.to_owned()))
                } else {
                    truncated = true;
                    let (preview, _) = truncate_text(text, BLOCK_PREVIEW_CHARACTERS);
                    (Some(preview), None)
                }
            } else {
                let first_line = text.lines().next().unwrap_or_default();
                let (preview, _) = truncate_text(first_line, BLOCK_PREVIEW_CHARACTERS);
                (Some(preview), None)
            };
            BlockLine {
                id: page.id(position),
                position,
                kind: block_type(&block.node).to_owned(),
                level: page.heading_level(position),
                hash: edits::content_hash(block),
                preview,
                markdown,
            }
        })
        .collect();
    let markdown = selection.map(|(from, to)| {
        let (text, cut) = truncate_text(page.markdown_of(from, to), PAGE_BODY_CHARACTERS);
        truncated |= cut;
        text
    });
    let outline = page
        .blocks
        .iter()
        .enumerate()
        .filter_map(|(position, block)| match &block.node {
            Node::Heading { level, content } => Some(OutlineLine {
                id: page.id(position),
                position,
                level: *level,
                text: plain_text(content),
                hash: edits::content_hash(block),
                section_end: page.section_end(position, *level),
            }),
            _ => None,
        })
        .collect();
    PageBlocksValue {
        url: link_url(
            state,
            None,
            &crate::addresses::Target::page(page.project_id, page.page_id),
        ),
        page_id: page.page_id.to_string(),
        project_id: page.project_id.to_string(),
        title: page.title.clone(),
        version: page.version,
        outline,
        blocks: lines,
        markdown,
        truncated,
        suggestion: None,
    }
}

pub(crate) async fn page_blocks(
    state: &AppState,
    principal: &McpPrincipal,
    arguments: PageBlocksArguments,
) -> ToolResult<PageBlocksValue> {
    if !principal.can_read() {
        return ToolResult::denied("This connection can't read.");
    }
    let Some(page_id) = parse_id(&arguments.page_id) else {
        return ToolResult::invalid("pageId", "Pass a page ID or link.");
    };
    if arguments.section.is_some() && (arguments.from.is_some() || arguments.to.is_some()) {
        return ToolResult::invalid("section", "Pass a section or a range, not both.");
    }
    if arguments.to.is_some() && arguments.from.is_none() {
        return ToolResult::invalid("from", "Pass from with to.");
    }
    let result = async {
        let Some(page) = page_as_blocks(state, principal, page_id).await? else {
            return Ok(ToolResult::not_found("That page"));
        };
        let mut by_position = false;
        let mut find = |reference: &str, field: &str| {
            page.find(reference, field).map(|(position, positional)| {
                by_position |= positional;
                position
            })
        };
        let selection = match (&arguments.section, &arguments.from, &arguments.to) {
            (Some(section), _, _) => match find(section, "section") {
                Ok(position) => match page.heading_level(position) {
                    Some(level) => Some((position, page.section_end(position, level))),
                    None => {
                        return Ok(ToolResult::invalid(
                            "section",
                            format!("block {section} isn't a heading"),
                        ));
                    }
                },
                Err(message) => return Ok(missing_block(message, section)),
            },
            (None, Some(from), to) => {
                let from_position = match find(from, "from") {
                    Ok(position) => position,
                    Err(message) => return Ok(missing_block(message, from)),
                };
                let to_position = match to.as_deref().map(|to| (to, find(to, "to"))) {
                    None => from_position,
                    Some((_, Ok(position))) => position,
                    Some((to, Err(message))) => return Ok(missing_block(message, to)),
                };
                if to_position < from_position {
                    return Ok(ToolResult::invalid(
                        "from",
                        format!("block {from} comes after block {}", to.as_deref().unwrap_or(from)),
                    ));
                }
                Some((from_position, to_position))
            }
            _ => None,
        };
        if by_position {
            match arguments.version {
                None => {
                    return Ok(ToolResult::invalid(
                        "version",
                        "Pass the version your positions came from (page_blocks_get returns it), or use block ids.",
                    ));
                }
                Some(version) if version != page.version => {
                    return Ok(ToolResult::conflict(format!(
                        "block positions are from version {version}, but the page is at version {}; read it again, or use block ids",
                        page.version
                    )));
                }
                Some(_) => {}
            }
        }
        Ok::<_, AppError>(ToolResult::ok(blocks_value(
            state,
            &page,
            selection,
            arguments.include_markdown.unwrap_or(false),
        )))
    }
    .await;
    result.unwrap_or_else(|error| ToolResult::from_error(error, "page_blocks"))
}

/// A block that isn't there: gone since it was read (an id), or never there.
fn missing_block<T>(message: String, reference: &str) -> ToolResult<T> {
    if reference.bytes().all(|byte| byte.is_ascii_digit()) {
        ToolResult::invalid("from", message)
    } else {
        ToolResult::conflict(format!("{message}; read the page again"))
    }
}

#[derive(Clone, Debug, Deserialize, Serialize, schemars::JsonSchema)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub(crate) struct PageEditArguments {
    pub page_id: String,
    /// The version you read. Needed when an edit names a block by position,
    /// and then the edit is refused if the page has changed since; with
    /// block ids it's optional.
    pub expected_version: Option<i64>,
    /// Up to 100 edits, applied together or not at all. Each names a block
    /// as the page is now, never as an earlier edit in the same call left it.
    pub edits: Vec<PageEditInput>,
    /// A short note on what changed, kept with the version.
    pub note: Option<String>,
    /// Keep the edits as a suggestion for someone to accept, even on a page
    /// you may change directly. On a page someone else made, an agent's
    /// edits are always suggestions.
    pub suggest: Option<bool>,
    /// The page's comment thread that asked for these edits, if one did:
    /// the change (or suggestion) is linked there, with Undo. Reply in that
    /// thread too.
    pub thread_id: Option<String>,
}

#[derive(Clone, Debug, Deserialize, Serialize, schemars::JsonSchema)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub(crate) struct PageEditInput {
    /// replace, insertBefore, insertAfter, delete, or append (to the end of
    /// the page; names no block).
    pub op: String,
    /// The block's id, from page_blocks_get.
    pub block_id: Option<String>,
    /// Or the block's position in expectedVersion.
    pub position: Option<usize>,
    /// The block's hash, from page_blocks_get: needed to replace or delete, and
    /// the edit is refused if the block has changed since you read it.
    pub hash: Option<String>,
    /// The new Markdown, one or more blocks (not for delete). A replaced
    /// block keeps its id as the first block of its replacement.
    pub markdown: Option<String>,
}

pub(crate) async fn page_edit(
    state: &AppState,
    principal: &McpPrincipal,
    arguments: PageEditArguments,
) -> ToolResult<PageBlocksValue> {
    if !principal.can_write() {
        return ToolResult::read_only();
    }
    let Some(page_id) = parse_id(&arguments.page_id) else {
        return ToolResult::invalid("pageId", "Pass a page ID or link.");
    };
    let thread_id = match arguments.thread_id.as_deref().map(parse_id) {
        None => None,
        Some(Some(id)) => Some(id),
        Some(None) => return ToolResult::invalid("threadId", "Pass the comment thread's ID."),
    };
    let note = match memory::normalize_note(arguments.note.as_deref()) {
        Ok(note) => note,
        Err(_) => return ToolResult::invalid("note", "Keep the note under 500 characters."),
    };
    let mut edits = Vec::with_capacity(arguments.edits.len());
    let mut by_position = false;
    for (index, edit) in arguments.edits.into_iter().enumerate() {
        let op = match edit.op.as_str() {
            "replace" => EditOp::Replace,
            "insertBefore" => EditOp::InsertBefore,
            "insertAfter" => EditOp::InsertAfter,
            "delete" => EditOp::Delete,
            "append" => EditOp::Append,
            _ => {
                return ToolResult::invalid(
                    "edits",
                    format!(
                        "edit {index}: op is replace, insertBefore, insertAfter, delete or append"
                    ),
                );
            }
        };
        let target = match (edit.block_id, edit.position) {
            (Some(_), Some(_)) => {
                return ToolResult::invalid(
                    "edits",
                    format!("edit {index}: pass blockId or position, not both"),
                );
            }
            (Some(id), None) => Some(Target::Id(id)),
            (None, Some(position)) => {
                by_position = true;
                Some(Target::Position(position))
            }
            (None, None) => None,
        };
        edits.push(Edit {
            op,
            target,
            hash: edit.hash,
            markdown: edit.markdown,
        });
    }
    if by_position && arguments.expected_version.is_none() {
        return ToolResult::invalid(
            "expectedVersion",
            "Pass the version your positions came from (page_blocks_get returns it), or name blocks by blockId.",
        );
    }
    let result = async {
        let project_id = principal.project_id;
        let mut transaction = crate::db::scoped_tx(&state.pool).await?;
        // Shared on its own to edit (K1.32): this page's words, directly.
        let shared_edit = principal.can_write()
            && crate::access::sharing::level_for(
                &mut transaction,
                principal.actor_id,
                "page",
                page_id,
            )
            .await?
                == Some(crate::access::sharing::ShareLevel::Edit)
            && super::common::share_reaches(state, principal, page_id).await?;
        if !shared_edit
            && page_write_mode(state, principal, &mut transaction, project_id, true)
                .await?
                .is_none()
        {
            return Ok(ToolResult::denied("You can't edit pages in that project."));
        }
        let Some(page) = store::lock_page_for(&mut transaction, page_id, principal.actor_id).await? else {
            return Ok(ToolResult::not_found("That page"));
        };
        if page.project_id != project_id {
            return Ok(ToolResult::not_found("That page"));
        }
        if let Some(thread_id) = thread_id
            && !crate::change_sets::is_page_thread(
                &mut transaction,
                page_id,
                thread_id,
                principal.actor_id,
            )
            .await?
        {
            return Ok(ToolResult::not_found("That comment thread on this page"));
        }
        if page.archived {
            return Ok(ToolResult::invalid(
                "pageId",
                "That page is archived. Bring it back with page_update (archived: false) to edit it.",
            ));
        }
        if let Some(expected) = arguments.expected_version
            && expected != page.version
        {
            return Ok(ToolResult::conflict(format!(
                "the edits are for version {expected}, but the page is at version {}; read it again{}",
                page.version,
                if by_position { "" } else { ", or leave out expectedVersion to edit by block id" }
            )));
        }
        let stored = store::document(&mut transaction, page_id, &page).await?;
        let current = store::read_blocks(&stored.state)?;
        let blocks = match edits::apply(&current, &edits) {
            Ok(blocks) => blocks,
            Err(
                error @ (EditError::HashMismatch { .. }
                | EditError::NoSuchBlock {
                    target: Target::Id(_),
                    ..
                }),
            ) => return Ok(ToolResult::conflict(error.to_string())),
            Err(error) => return Ok(ToolResult::invalid("edits", error.to_string())),
        };
        let writer = writer(principal);
        let creator = suggestions::page_creator(&mut transaction, page_id).await?;
        let mode = if shared_edit {
            Some(access::WriteMode::Direct)
        } else {
            page_write_mode(
                state,
                principal,
                &mut transaction,
                project_id,
                creator == Some(principal.actor_id),
            )
            .await?
        };
        if arguments.suggest == Some(true) || mode == Some(access::WriteMode::Propose) {
            let stored_edits = match suggestions::resolve(&current, &edits) {
                Ok(stored) => stored,
                Err(error) => return Ok(ToolResult::invalid("edits", error.to_string())),
            };
            let id = suggestions::create(
                &mut transaction,
                writer,
                page_id,
                &page,
                &stored_edits,
                note.as_deref(),
            )
            .await?;
            insert_audit(
                &mut transaction,
                principal,
                project_id,
                "page.suggestion_created",
                "page",
                page_id,
                serde_json::json!({ "edits": edits.len(), "fromVersion": page.version, "suggestionId": id }),
            )
            .await?;
            if let Some(thread_id) = thread_id {
                crate::change_sets::answer_thread(
                    &mut transaction,
                    "page",
                    page_id,
                    principal.actor_id,
                    thread_id,
                )
                .await?;
            }
            transaction.commit().await?;
            let derived = store::derive_markdown(&page.body, &current);
            let now = PageAsBlocks {
                page_id,
                project_id,
                title: page.title,
                version: page.version,
                blocks: current,
                derived,
            };
            let mut value = blocks_value(state, &now, None, false);
            value.suggestion = Some(SuggestionMade::pending(id));
            return Ok(ToolResult::ok(value));
        }
        // Keep the words of the Markdown sent, for the blocks it says.
        let sent: Vec<&str> = edits
            .iter()
            .filter_map(|edit| edit.markdown.as_deref())
            .collect();
        let change = store::change(&stored.state, &page.body, &sent, |doc, _| {
            ydoc::replace(doc, &blocks);
            Ok(())
        })?;
        let (version, _) = store::save(
            &mut transaction,
            writer,
            page_id,
            &page,
            &change,
            note.as_deref(),
            store::History::Version,
        )
        .await?;
        insert_audit(
            &mut transaction,
            principal,
            project_id,
            "page.mcp_block_edited",
            "page",
            page_id,
            serde_json::json!({ "edits": edits.len(), "fromVersion": page.version }),
        )
        .await?;
        if let Some(thread_id) = thread_id {
            crate::change_sets::answer_thread(
                &mut transaction,
                "page",
                page_id,
                principal.actor_id,
                thread_id,
            )
            .await?;
        }
        transaction.commit().await?;
        let after = PageAsBlocks {
            page_id,
            project_id,
            title: page.title,
            version,
            blocks: change.blocks,
            derived: change.derived,
        };
        Ok::<_, AppError>(ToolResult::ok(blocks_value(state, &after, None, false)))
    }
    .await;
    result.unwrap_or_else(|error| ToolResult::from_error(error, "page_edit"))
}

// ---------------------------------------------------------------------------
// Skills
//
// A skill is a page with a one-line description of when to use it. Agents
// read the list (cheap: names and descriptions) and load a skill's page only
// when its description fits the work, as Claude Code and Codex do with skill
// folders. skill_get also returns the skill as a SKILL.md, so an agent can
// keep a copy where its own harness looks for skills.

#[derive(Clone, Debug, Deserialize, Serialize, schemars::JsonSchema)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub(crate) struct SkillListArguments {
    pub project_id: String,
}

#[derive(Clone, Debug, Serialize, schemars::JsonSchema)]
#[serde(rename_all = "camelCase")]
pub(crate) struct SkillLine {
    /// Pass this to skill_get.
    pub name: String,
    /// When to use it.
    pub description: String,
    /// The page it is written on. Missing for one that comes with the app.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub page_id: Option<String>,
    pub title: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub version: Option<i64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub updated_at: Option<String>,
    /// Not touched in months: check it's still right before relying on it.
    pub stale: bool,
}

#[derive(Clone, Debug, Serialize, schemars::JsonSchema)]
#[serde(rename_all = "camelCase")]
pub(crate) struct SkillListValue {
    pub skills: Vec<SkillLine>,
}

pub(crate) fn skill_lines(pages: Vec<memory::PageSummary>) -> Vec<SkillLine> {
    pages
        .into_iter()
        .filter_map(|page| {
            Some(SkillLine {
                name: memory::skill_name(&page.title),
                description: page.skill_description?,
                page_id: Some(page.id.to_string()),
                title: page.title,
                version: Some(page.version),
                updated_at: Some(page.updated_at),
                stale: page.stale,
            })
        })
        .collect()
}

/// The skills that come with the app (`packages/agent-plugin/skills`), for
/// an agent that didn't install the plugin. A space's own skill of the same
/// name comes before one.
fn skills_of_the_app(own: &[SkillLine]) -> Vec<SkillLine> {
    crate::agent_plugin::skills()
        .filter(|(name, _)| own.iter().all(|line| line.name != *name))
        .filter_map(|(name, text)| {
            let (description, _) = crate::agent_plugin::skill_parts(text)?;
            Some(SkillLine {
                name: name.to_owned(),
                description: description.to_owned(),
                page_id: None,
                title: name.to_owned(),
                version: None,
                updated_at: None,
                stale: false,
            })
        })
        .collect()
}

/// A skill that comes with the app, by name.
pub(crate) fn skill_of_the_app(name: &str) -> Option<SkillValue> {
    let wanted = memory::skill_name(name);
    let (name, text) = crate::agent_plugin::skills().find(|(name, _)| *name == wanted)?;
    let (description, body) = crate::agent_plugin::skill_parts(text)?;
    Some(SkillValue {
        name: name.to_owned(),
        description: description.to_owned(),
        body: body.to_owned(),
        truncated: false,
        page_id: None,
        project_id: None,
        version: None,
        updated_at: None,
        stale: false,
        skill_md: text.to_owned(),
        url: None,
    })
}

pub(crate) async fn skill_list(
    state: &AppState,
    principal: &McpPrincipal,
    arguments: SkillListArguments,
) -> ToolResult<SkillListValue> {
    if !principal.can_read() {
        return ToolResult::denied("This connection can't read.");
    }
    if parse_id(&arguments.project_id) != Some(principal.project_id) {
        return ToolResult::not_found("That project");
    }
    let result = async {
        memory::project_access(
            &state.pool,
            principal.actor_id,
            principal.project_id,
            Action::McpRead,
        )
        .await?;
        let skills = memory::list_skills(&state.pool, principal.project_id).await?;
        Ok::<_, AppError>(ToolResult::ok(SkillListValue {
            skills: {
                let mut lines = skill_lines(skills);
                let of_the_app = skills_of_the_app(&lines);
                lines.extend(of_the_app);
                lines
            },
        }))
    }
    .await;
    result.unwrap_or_else(|error| ToolResult::from_error(error, "skill_list"))
}

#[derive(Clone, Debug, Deserialize, Serialize, schemars::JsonSchema)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub(crate) struct SkillGetArguments {
    // Read by the MCP middleware, which scopes the call to this project.
    #[allow(dead_code)]
    /// The project, for one of its own skills by name. Not needed with
    /// pageId, or for a skill that comes with the app.
    pub project_id: Option<String>,
    /// The skill's name, as skill_list shows it.
    pub name: Option<String>,
    /// Or the skill's page.
    pub page_id: Option<String>,
}

#[derive(Clone, Debug, Serialize, schemars::JsonSchema)]
#[serde(rename_all = "camelCase")]
pub(crate) struct SkillValue {
    pub name: String,
    pub description: String,
    /// The instructions, in Markdown.
    pub body: String,
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub truncated: bool,
    /// The page it is written on. This and the four like it are missing for
    /// a skill that comes with the app.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub page_id: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub project_id: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub version: Option<i64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub updated_at: Option<String>,
    pub stale: bool,
    /// The same skill as a SKILL.md file, to save as
    /// `<skills folder>/<name>/SKILL.md` for a harness that loads skills from
    /// disk.
    pub skill_md: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub url: Option<String>,
}

/// A skill in the SKILL.md format: YAML front matter with the name and
/// description, then the instructions.
pub(crate) fn skill_md(name: &str, description: &str, body: &str) -> String {
    let quoted = serde_json::to_string(description).unwrap_or_default();
    format!(
        "---\nname: {name}\ndescription: {quoted}\n---\n\n{}\n",
        body.trim_end()
    )
}

pub(crate) async fn skill_get(
    state: &AppState,
    principal: &McpPrincipal,
    arguments: SkillGetArguments,
) -> ToolResult<SkillValue> {
    if !principal.can_read() {
        return ToolResult::denied("This connection can't read.");
    }
    let page_id = match (arguments.page_id.as_deref(), arguments.name.as_deref()) {
        (Some(value), None) => match parse_id(value) {
            Some(id) => Some(id),
            None => return ToolResult::invalid("pageId", "Pass a page ID or link."),
        },
        (None, Some(_)) => {
            if !project_is_chosen(principal) {
                return ToolResult::invalid(
                    "projectId",
                    "Say which project the skill is in (projectId).",
                );
            }
            None
        }
        _ => return ToolResult::invalid("name", "Pass name or pageId, one of them."),
    };
    let result = async {
        memory::project_access(
            &state.pool,
            principal.actor_id,
            principal.project_id,
            Action::McpRead,
        )
        .await?;
        let page_id = match (page_id, arguments.name.as_deref()) {
            (Some(page_id), _) => Some(page_id),
            (None, Some(name)) => {
                let wanted = memory::skill_name(name);
                memory::list_skills(&state.pool, principal.project_id)
                    .await?
                    .into_iter()
                    .find(|page| memory::skill_name(&page.title) == wanted)
                    .map(|page| page.id)
            }
            (None, None) => None,
        };
        let page = match page_id {
            Some(page_id) => memory::get_page(&state.pool, page_id, principal.actor_id).await?,
            None => None,
        };
        let Some(page) = page.filter(|page| {
            page.project_id == principal.project_id
                && !page.archived
                && page.skill_description.is_some()
        }) else {
            return Ok(match arguments.name.as_deref().and_then(skill_of_the_app) {
                Some(skill) => ToolResult::ok(skill),
                None => ToolResult::not_found("That skill"),
            });
        };
        let name = memory::skill_name(&page.title);
        let description = page.skill_description.clone().unwrap_or_default();
        let (body, truncated) = truncate_text(&page.body, PAGE_BODY_CHARACTERS);
        Ok::<_, AppError>(ToolResult::ok(SkillValue {
            skill_md: skill_md(&name, &description, &body),
            url: Some(link_url(
                state,
                None,
                &crate::addresses::Target::page(page.project_id, page.id),
            )),
            name,
            description,
            body,
            truncated,
            page_id: Some(page.id.to_string()),
            project_id: Some(page.project_id.to_string()),
            version: Some(page.version),
            updated_at: Some(page.updated_at),
            stale: page.stale,
        }))
    }
    .await;
    result.unwrap_or_else(|error| ToolResult::from_error(error, "skill_get"))
}
