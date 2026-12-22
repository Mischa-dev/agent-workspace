//! `GET /api/v1/start?path=<page>`: everything a page's first screen reads,
//! in one answer (AWD-348).
//!
//! A page used to read what it needs in a chain: who is signed in, then the
//! workspace's layout, then the space, then its workflow, then its board,
//! each one waiting a round trip for the one before. The address alone says
//! what most of that will be, so the web app asks for it once, before its
//! own code has loaded, and hands each answer to whichever part of the page
//! asks for it (`apps/web/public/start.js`).
//!
//! It adds no way to read anything: each read is one of the app's own, run
//! by the same route or operation, as the same person, with the same checks,
//! and answers in the same bytes. [`screens`] lists what each page reads. A
//! read missing there costs a request, never a wrong page, and one a page
//! doesn't use is dropped.
//!
//! The answer is lines, sent as they are ready (`application/x-ndjson`):
//!
//! ```text
//! {"reads":[["GET","/api/v1/auth/session"],["POST","/api/v2/ops/doc_list",{...},"<workspace on screen>"],...]}
//! {"read":0,"status":200}
//! <the body of read 0, on one line>
//! {"read":4,"status":200}
//! <the body of read 4>
//! ```
//!
//! The first line promises what will come, so the app knows at once what to
//! wait for and what to ask for itself. A promise the answer ends without
//! keeping (a read that failed on the server) is asked for again.

mod screens;

use std::convert::Infallible;

use axum::{
    Router,
    body::{Body, Bytes, to_bytes},
    extract::{Request, State},
    http::{HeaderMap, HeaderValue, StatusCode, header},
    response::Response,
    routing::get,
};
use futures_util::{StreamExt as _, stream};
use serde::Deserialize;
use serde_json::{Value, json};
use tower::ServiceExt as _;
use uuid::Uuid;

use self::screens::{Known, Page, Read};
use crate::{
    AppState,
    auth::{self, AuthenticatedActor},
    error::{ApiQuery, AppError},
    ops::{Caller, DispatchRequest, Edge, Unkeyed, dispatch::dispatch},
    tenancy::{self, Tenancy},
};

/// How many reads of one page run at once. More would take the whole
/// connection pool from everyone else for one page.
const AT_ONCE: usize = 5;

/// The longest page address read.
const MAX_PATH: usize = 2048;

/// The largest answer passed on; the app asks for a larger one itself.
const MAX_ANSWER_BYTES: usize = 8 * 1024 * 1024;

const SESSION: &str = "/api/v1/auth/session";

/// The route, given the app's own routes to read through.
pub fn router(reads: Router) -> Router<AppState> {
    Router::new().route(
        "/api/v1/start",
        get(
            move |State(state): State<AppState>,
                  headers: HeaderMap,
                  query: ApiQuery<StartQuery>| {
                start(state, reads.clone(), headers, query.0)
            },
        ),
    )
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
struct StartQuery {
    /// The page being opened: its address, query included.
    path: String,
    /// The page it is opened from inside the app, whose reads the app
    /// already has: they are left out.
    from: Option<String>,
    /// The slug of the workspace last used in this browser, for an address
    /// that names none.
    last: Option<String>,
}

/// One read's answer: its place in the list, its status and its body.
type Answered = (usize, StatusCode, Bytes);

async fn start(
    state: AppState,
    app: Router,
    headers: HeaderMap,
    query: StartQuery,
) -> Result<Response, AppError> {
    if query.path.len() > MAX_PATH
        || query
            .from
            .as_ref()
            .is_some_and(|from| from.len() > MAX_PATH)
    {
        return Err(AppError::Validation("path"));
    }
    let Some(principal) = auth::load_authenticated_actor(&state, &headers).await? else {
        // Signed out: only that. The app goes to its sign-in page.
        let body = get_through(app, &headers, SESSION).await;
        return Ok(answer(
            &[Read::get(SESSION)],
            None,
            stream::iter(body.map(|(status, body)| (0, status, body))),
        ));
    };
    let reader = Reader {
        state,
        app,
        headers,
        principal,
    };
    // Who they are comes before anything else is read: the app starts
    // listening for changes from where this answer says the log stood.
    let session = reader.run(&Read::get(SESSION)).await;
    let person = session
        .as_ref()
        .and_then(|(_, body)| serde_json::from_slice::<Person>(body).ok())
        .unwrap_or_default();
    let page = Page::of(&query.path);
    let workspace = person.workspace(page.workspace(), query.last.as_deref());
    let mut known = Known {
        account: reader.principal.actor_id,
        workspace: workspace.map(|workspace| workspace.id),
        ..Known::default()
    };
    if let Some(space) = page.space() {
        known.tasks_collection = reader.tasks_collection(space).await?;
        if page.shows_tasks() && page.plain() {
            known.remembered = reader.remembered(space).await;
        }
    } else if let Some(workspace) = known.workspace {
        known.unfolded = reader.unfolded(workspace).await?;
        if let Some(project) = known.unfolded {
            known.tasks_collection = reader.tasks_collection(project).await?;
        }
        if page.shows_agents() {
            known.own_space = reader.own_space(workspace).await?;
        }
    }
    // Named as the address names it, which is how the app will ask.
    let on_screen = workspace.map(|workspace| {
        page.workspace()
            .map_or_else(|| workspace.slug.clone(), str::to_owned)
    });
    let mut reads = page.reads(&known);
    match query.from.as_deref() {
        Some(from) => {
            let have = Page::of(from).reads(&known);
            reads.retain(|read| !have.contains(read));
        }
        None => reads.insert(0, Read::get(SESSION)),
    }
    let first = match query.from {
        Some(_) => None,
        None => session.map(|(status, body)| (0, status, body)),
    };
    let rest: Vec<(usize, Read)> = reads
        .iter()
        .cloned()
        .enumerate()
        .skip(usize::from(first.is_some()))
        .collect();
    let named = on_screen.clone();
    let answers = stream::iter(first).chain(
        stream::iter(rest)
            .map(move |(index, read)| {
                let reader = reader.clone();
                let on_screen = on_screen.clone();
                async move {
                    let (status, body) = reader.run_on(&read, on_screen).await?;
                    Some((index, status, body))
                }
            })
            .buffer_unordered(AT_ONCE)
            .filter_map(std::future::ready),
    );
    Ok(answer(&reads, named.as_deref(), answers))
}

/// The lines: the promise, then each answer as it comes.
fn answer(
    reads: &[Read],
    on_screen: Option<&str>,
    answers: impl futures_util::Stream<Item = Answered> + Send + 'static,
) -> Response {
    let promise =
        json!({ "reads": reads.iter().map(|read| read.wire(on_screen)).collect::<Vec<_>>() });
    let lines = stream::iter([Bytes::from(format!("{promise}\n"))]).chain(answers.map(
        |(index, status, body)| {
            let head = json!({ "read": index, "status": status.as_u16() }).to_string();
            let mut line = Vec::with_capacity(head.len() + body.len() + 2);
            line.extend_from_slice(head.as_bytes());
            line.push(b'\n');
            line.extend_from_slice(&body);
            line.push(b'\n');
            Bytes::from(line)
        },
    ));
    let mut response = Response::new(Body::from_stream(lines.map(Ok::<_, Infallible>)));
    let headers = response.headers_mut();
    headers.insert(
        header::CONTENT_TYPE,
        HeaderValue::from_static("application/x-ndjson"),
    );
    headers.insert(header::CACHE_CONTROL, HeaderValue::from_static("no-store"));
    // A proxy that gathers an answer before passing it on would undo this.
    headers.insert("x-accel-buffering", HeaderValue::from_static("no"));
    response
}

/// Runs a page's reads as the person who asked for it.
#[derive(Clone)]
struct Reader {
    state: AppState,
    app: Router,
    headers: HeaderMap,
    principal: AuthenticatedActor,
}

impl Reader {
    async fn run(&self, read: &Read) -> Option<(StatusCode, Bytes)> {
        self.run_on(read, None).await
    }

    /// One read, signed in once for all of them and in a tenancy scope of
    /// its own, since the lines are written after the request's own scope
    /// has ended. `None` when there is nothing worth passing on.
    async fn run_on(&self, read: &Read, on_screen: Option<String>) -> Option<(StatusCode, Bytes)> {
        let scope = Tenancy::Member {
            account: self.principal.actor_id,
            workspaces: None,
        };
        let running = async {
            match read {
                Read::Get(path) => get_through(self.app.clone(), &self.headers, path).await,
                Read::Op {
                    workspace,
                    name,
                    input,
                } => self.operation(*workspace, on_screen, name, input).await,
            }
        };
        tenancy::scoped(
            scope,
            auth::signed_in_as(self.principal.clone(), Box::pin(running)),
        )
        .await
    }

    async fn operation(
        &self,
        workspace: Option<Uuid>,
        on_screen: Option<String>,
        name: &str,
        input: &Value,
    ) -> Option<(StatusCode, Bytes)> {
        let kind = crate::ops::context::actor_kind_of(&self.principal.actor_kind)?;
        let request = DispatchRequest {
            caller: Caller::person(self.principal.actor_id, kind),
            edge: Edge::Web {
                session_id: self.principal.session_id,
            },
            trace_id: self
                .headers
                .get(crate::REQUEST_ID_HEADER.as_str())
                .and_then(|value| value.to_str().ok())
                .map(str::to_owned),
            workspace,
            on_screen,
            request_id: None,
            unkeyed: Unkeyed::Refuse("Idempotency-Key"),
            preview: false,
            defer_long: false,
        };
        let answer = Box::pin(dispatch(&self.state, request, name, input.clone())).await;
        // Pictures travel beside the value, in a shape only the operation's
        // own route writes.
        if answer.status.is_server_error() || !answer.pictures.is_empty() {
            return None;
        }
        Some((answer.status, Bytes::from(answer.body.to_string())))
    }

    /// The space's Tasks collection, which its saved views hang on.
    async fn tasks_collection(&self, space: Uuid) -> Result<Option<Uuid>, AppError> {
        crate::db::scoped_one(&self.state.pool, async |connection| {
            crate::collections::task_query::tasks_collection(connection, space).await
        })
        .await
    }

    /// The project the sidebar has unfolded on a page that is in none.
    async fn unfolded(&self, workspace: Uuid) -> Result<Option<Uuid>, AppError> {
        let account = self.principal.actor_id;
        crate::db::scoped_one(&self.state.pool, async |connection| {
            crate::projects::last_opened(connection, account, workspace).await
        })
        .await
    }

    async fn own_space(&self, workspace: Uuid) -> Result<Option<Uuid>, AppError> {
        crate::db::scoped_one(&self.state.pool, async |connection| {
            crate::spaces::workspace::find(connection, workspace).await
        })
        .await
    }

    /// How the person last left the space's tasks (view, filters), which an
    /// address without a query opens again.
    async fn remembered(&self, space: Uuid) -> Vec<(String, String)> {
        let path = format!("/api/v1/projects/{space}/navigation");
        let Some((StatusCode::OK, body)) = self.run(&Read::get(path)).await else {
            return Vec::new();
        };
        let navigation = serde_json::from_slice::<Value>(&body).unwrap_or_default();
        navigation["filters"]
            .as_object()
            .into_iter()
            .flatten()
            .filter_map(|(key, value)| match value {
                Value::String(text) => Some((key.clone(), text.clone())),
                Value::Bool(true) => Some((key.clone(), "true".to_owned())),
                _ => None,
            })
            .collect()
    }
}

/// `GET path` through the app's own routes, with the person's cookies.
async fn get_through(app: Router, headers: &HeaderMap, path: &str) -> Option<(StatusCode, Bytes)> {
    let mut request = Request::builder().uri(path);
    for name in [header::COOKIE, crate::REQUEST_ID_HEADER.clone()] {
        for value in headers.get_all(&name) {
            request = request.header(&name, value);
        }
    }
    let request = request.body(Body::empty()).ok()?;
    let Ok(response) = app.oneshot(request).await;
    let status = response.status();
    let json = response
        .headers()
        .get(header::CONTENT_TYPE)
        .is_some_and(|kind| kind.as_bytes().starts_with(b"application/json"));
    if status.is_server_error() || !json {
        return None;
    }
    let body = to_bytes(response.into_body(), MAX_ANSWER_BYTES)
        .await
        .ok()?;
    // Each body is one line of the answer.
    (!body.contains(&b'\n')).then_some((status, body))
}

/// What the session answer says about the person, as far as an address needs.
#[derive(Debug, Default, Deserialize)]
#[serde(rename_all = "camelCase", default)]
struct Person {
    user: Option<PersonUser>,
    organizations: Vec<PersonWorkspace>,
}

#[derive(Debug, Default, Deserialize)]
#[serde(rename_all = "camelCase", default)]
struct PersonUser {
    default_organization_id: Option<Uuid>,
}

#[derive(Clone, Debug, Deserialize)]
struct PersonWorkspace {
    id: Uuid,
    slug: String,
}

impl Person {
    /// The workspace a page opens in, worked out as the web app does
    /// (`resolveWorkspace` in `app/workspace.ts`): the one the address
    /// names, else the last one used in the browser, else their default,
    /// else their first. One they aren't in is none.
    fn workspace(&self, named: Option<&str>, last: Option<&str>) -> Option<&PersonWorkspace> {
        let called = |name: &str| {
            self.organizations
                .iter()
                .find(|workspace| workspace.slug == name || workspace.id.to_string() == name)
        };
        if let Some(named) = named {
            return called(named);
        }
        let default = self
            .user
            .as_ref()
            .and_then(|user| user.default_organization_id);
        last.and_then(called)
            .or_else(|| {
                self.organizations
                    .iter()
                    .find(|workspace| Some(workspace.id) == default)
            })
            .or_else(|| self.organizations.first())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_page_opens_in_the_workspace_the_web_app_would_pick() {
        let (first, second) = (Uuid::from_u128(1), Uuid::from_u128(2));
        let mut person = Person {
            user: Some(PersonUser {
                default_organization_id: Some(second),
            }),
            organizations: vec![
                PersonWorkspace {
                    id: first,
                    slug: "acme".into(),
                },
                PersonWorkspace {
                    id: second,
                    slug: "labs".into(),
                },
            ],
        };
        let opens = |person: &Person, named, last| {
            person.workspace(named, last).map(|workspace| workspace.id)
        };
        assert_eq!(opens(&person, Some("acme"), Some("labs")), Some(first));
        let by_id = second.to_string();
        assert_eq!(opens(&person, Some(&by_id), None), Some(second));
        assert_eq!(opens(&person, Some("theirs"), Some("labs")), None);
        assert_eq!(opens(&person, None, Some("acme")), Some(first));
        assert_eq!(opens(&person, None, Some("left")), Some(second));
        person.user = None;
        assert_eq!(opens(&person, None, None), Some(first));
    }
}
