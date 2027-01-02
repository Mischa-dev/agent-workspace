//! The pipeline every call goes through, whichever edge it came in by:
//! find, decode, target, locate, module gate, access, transaction (tenancy
//! set), request id reserved, run, audit row, request id completed, commit.
//! An edge builds a `DispatchRequest` and sends the answer back in its own
//! framing; nothing here knows HTTP or JSON-RPC beyond the status.

use std::any::Any;

use axum::http::StatusCode;
use futures_util::future::BoxFuture;
use serde_json::Value;
use sqlx::{Postgres, Transaction};
use uuid::Uuid;

use super::{
    Caller, Edge, Envelope, Idempotency, OpCall, OpContext, OpError, OpKind, Operation, Perm,
    error::DenyReason,
    registry,
    target::{self, Target, Targeted},
};
use crate::{
    AppState,
    error::AppError,
    events::chain::{self, Cause},
    idempotency::{self, IdempotencyKey, IdempotencyOutcome, RequestHash},
};

/// A call as an edge hands it over.
#[derive(Clone, Debug)]
pub struct DispatchRequest {
    pub caller: Caller,
    pub edge: Edge,
    /// `x-request-id`, for logs and the audit row's correlation id.
    pub trace_id: Option<String>,
    /// The workspace the call names (its path, or a `workspace` argument).
    pub workspace: Option<Uuid>,
    /// The workspace the caller has on screen, by id or slug (the web app's
    /// `x-current-workspace`). It names nothing: it only settles where a
    /// call acts when the call names no workspace, its target doesn't say,
    /// and the caller reaches several.
    pub on_screen: Option<String>,
    /// The caller's request id (`Idempotency-Key`, `clientRequestId`).
    pub request_id: Option<String>,
    /// What a write without a request id does (ruling R52).
    pub unkeyed: Unkeyed,
    /// Run and roll back (operations with `PREVIEW`).
    pub preview: bool,
    /// A long call (`Operation::runs_long`) is answered `started` and run by
    /// a job (`long`): the MCP edge, whose clients can follow it.
    pub defer_long: bool,
}

/// What a write that arrives without a request id does (ruling R52). An
/// id is never inferred from equal input or the clock.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Unkeyed {
    /// Refused with a validation error naming the edge's field: the web
    /// app and the v2 route (`Idempotency-Key`), and automations, which
    /// derive theirs from their run and step.
    Refuse(&'static str),
    /// Runs once and is not retry-safe; the answer says `replaySafe: false`
    /// (MCP and the v1 routes, whose callers were never asked for one).
    RunOnce,
}

/// What an edge sends back: the status its outcome maps to and the
/// envelope.
#[derive(Clone, Debug)]
pub struct Answer {
    pub status: StatusCode,
    pub body: Value,
    /// Pictures shown beside the value (`OpCall::show`), for an edge that
    /// can show them.
    pub pictures: Vec<super::context::Picture>,
}

impl Answer {
    pub fn error(error: &OpError) -> Self {
        Self::of(error.status(), error.to_json())
    }

    /// An answer with no pictures.
    pub fn of(status: StatusCode, body: Value) -> Self {
        Self {
            status,
            body,
            pictures: Vec::new(),
        }
    }

    pub fn outcome(&self) -> &str {
        self.body["outcome"].as_str().unwrap_or_default()
    }

    pub fn is_ok(&self) -> bool {
        self.outcome() == "ok"
    }
}

/// Run the operation called `name`.
pub async fn dispatch(
    state: &AppState,
    request: DispatchRequest,
    name: &str,
    input: Value,
) -> Answer {
    let Some((call, writes)) = registry()
        .get(name)
        .map(|entry| (entry.call, entry.meta.kind.writes()))
    else {
        return Answer::error(&OpError::not_found("That operation"));
    };
    // Boxed, as below: an operation's future is already deep (automations
    // call operations from inside operations).
    let (request, input, answering, said) = match Box::pin(asked_for(state, request, input)).await {
        Ok(asked) => asked,
        Err(error) => return Answer::error(&error),
    };
    let cause = Box::pin(cause_of(state, &request, &input, name, writes, said)).await;
    // K1.25: every write the operation makes says which credential it came
    // through, and for a run's token, the run and who asked for it; and the
    // request id, also in a wrapped command's own transaction.
    let acting = crate::access::acting::Acting::of(&request.caller)
        .for_request(request.request_id.as_deref())
        .answering(answering)
        .caused_by(cause);
    crate::access::acting::within(acting, call(state, request, input)).await
}

/// AWD-394: what woke the caller to make this call, so what it writes says
/// so. What it says (`context`) comes first, then the call this one is part
/// of (a rule acting on an event), then its run. An account's own call that
/// says nothing is matched with the wakes it had where it writes; a person
/// at their own screen starts afresh. Nothing is refused for it: what can't
/// be read starts a chain.
async fn cause_of(
    state: &AppState,
    request: &DispatchRequest,
    input: &Value,
    name: &str,
    writes: bool,
    said: Option<Cause>,
) -> Cause {
    if let Some(cause) = said.or_else(|| crate::access::acting::current().cause) {
        return cause;
    }
    // Answering a request says what it acts on itself (`replies::asker`).
    let worked_out =
        writes && request.caller.credential_id.is_some() && !name.starts_with("reply_");
    let run = request.caller.run_id;
    if run.is_none() && !worked_out {
        return Cause::start();
    }
    let found = async {
        let mut connection = crate::db::scoped_tx(&state.pool).await?;
        let mut cause = match run {
            Some(run) => chain::of_run(&mut connection, run).await?,
            None => None,
        };
        if cause.is_none() && worked_out {
            let places = [
                "/conversationId",
                "/threadId",
                "/channelId",
                "/messageId",
                "/replyToMessageId",
                "/taskId",
                "/workItemId",
            ]
            .iter()
            .filter_map(|field| input.pointer(field)?.as_str())
            .filter_map(crate::ops::refs::parse_id)
            .collect::<Vec<_>>();
            // A task is as often named by its key ("AWD-12").
            let key = ["/taskId", "/workItemId"]
                .iter()
                .filter_map(|field| input.pointer(field)?.as_str())
                .find_map(crate::mcp::split_task_key);
            cause = chain::guess(&mut connection, request.caller.account_id, &places, key).await?;
        }
        connection.commit().await?;
        Ok::<_, AppError>(cause)
    }
    .await;
    match found {
        Ok(cause) => cause.unwrap_or_else(Cause::start),
        Err(error) => {
            tracing::warn!(
                error_category = error.log_category(),
                "what woke a caller couldn't be read"
            );
            Cause::start()
        }
    }
}

/// A2.15: any operation may say what it acts on (`context`), and is then
/// made for that one's asker (`replies::asker`). A run's credential already
/// says who asked, which `context` doesn't change.
async fn asked_for(
    state: &AppState,
    mut request: DispatchRequest,
    mut input: Value,
) -> Result<(DispatchRequest, Value, Option<Uuid>, Option<Cause>), OpError> {
    let Some(context) = input
        .as_object_mut()
        .and_then(|fields| fields.remove("context"))
        .filter(|context| !context.is_null())
    else {
        return Ok((request, input, None, None));
    };
    let answering = context["replyRequestId"]
        .as_str()
        .and_then(|id| id.parse::<Uuid>().ok());
    let mut connection = crate::db::scoped_tx(&state.pool)
        .await
        .map_err(|error| OpError::logged("context", &error.into()))?;
    let named =
        crate::replies::asker::resolve(&mut connection, request.caller.account_id, context).await?;
    connection
        .commit()
        .await
        .map_err(|error| OpError::logged("context", &error.into()))?;
    if request.caller.requested_by.is_none() {
        request.caller.requested_by = named.asker;
    }
    Ok((request, input, answering, named.cause))
}

/// A space's key (such as "AWD") in the input's `spaceId`, `space`, `projectId`
/// or `toSpaceId` (or a package's `target.spaceId`), replaced by its id, on every edge (MCP's own key resolution does the
/// same for its tools). A key resolves only among spaces the caller is an
/// enabled member of and can reach, in the named workspace when there is
/// one; an unknown or ambiguous key is left for the input to refuse.
async fn space_keys_to_ids(
    state: &AppState,
    request: &DispatchRequest,
    mut input: Value,
) -> Result<Value, OpError> {
    // AWD-96: "workspace" in `projectId` names the workspace's own space,
    // as MCP's key resolution reads it; the caller joins it (as everyone in
    // the workspace is) only when the call could then write there.
    if input
        .pointer("/projectId")
        .and_then(Value::as_str)
        .is_some_and(|name| name.trim().eq_ignore_ascii_case("workspace"))
        && let (Some(workspace), None) = (request.workspace, request.caller.confined_space)
    {
        let caller = &request.caller;
        let join = !request.preview && caller.can_write && caller.limits.is_none();
        let mut tx = crate::db::scoped_tx(&state.pool)
            .await
            .map_err(|error| OpError::logged("workspace space", &error.into()))?;
        let space = if join {
            crate::spaces::workspace::join(&mut tx, workspace, caller.account_id).await
        } else {
            crate::spaces::workspace::find(&mut tx, workspace).await
        }
        .map_err(|error| OpError::logged("workspace space", &error))?;
        tx.commit()
            .await
            .map_err(|error| OpError::logged("workspace space", &error.into()))?;
        if let (Some(space), Some(slot)) = (space, input.pointer_mut("/projectId")) {
            *slot = Value::String(space.to_string());
        }
    }
    for field in [
        "/spaceId",
        "/space",
        "/projectId",
        "/toSpaceId",
        "/target/spaceId",
    ] {
        // K4.9: "me" is the caller's personal space in the named workspace,
        // made on first use; a credential held to one space never reaches it.
        // Only a caller who could then use it makes it: not a preview, a
        // read-only credential, or a credential held to other spaces (whose
        // limits name no new space), so nothing is written for a call the
        // checks after this would refuse.
        if input.pointer(field).and_then(Value::as_str) == Some("me") {
            if let (Some(workspace), None) = (request.workspace, request.caller.confined_space) {
                let caller = &request.caller;
                let make = !request.preview && caller.can_write && caller.limits.is_none();
                let mut tx = crate::db::scoped_tx(&state.pool)
                    .await
                    .map_err(|error| OpError::logged("personal space", &error.into()))?;
                let space = if make {
                    crate::spaces::personal::personal(&mut tx, workspace, caller.account_id).await
                } else {
                    crate::spaces::personal::existing(&mut tx, workspace, caller.account_id).await
                }
                .map_err(|error| OpError::logged("personal space", &error))?;
                tx.commit()
                    .await
                    .map_err(|error| OpError::logged("personal space", &error.into()))?;
                if let (Some(space), Some(slot)) = (space, input.pointer_mut(field)) {
                    *slot = Value::String(space.to_string());
                }
            }
            continue;
        }
        let Some(key) = input
            .pointer(field)
            .and_then(Value::as_str)
            .map(str::trim)
            .filter(|key| {
                (2..=12).contains(&key.len())
                    && key.starts_with(|c: char| c.is_ascii_alphabetic())
                    && key.chars().all(|c| c.is_ascii_alphanumeric())
            })
            .map(str::to_owned)
        else {
            continue;
        };
        let found = sqlx::query_scalar::<_, Uuid>(
            r#"
            SELECT project.id
            FROM projects project
            JOIN project_memberships membership
              ON membership.project_id = project.id
             AND membership.actor_id = $1
             AND membership.enabled
            WHERE upper(project.project_key) = upper($3)
              AND project.archived_at IS NULL
              AND actor_can_access_project($1, $2, project.id)
              AND ($4::uuid IS NULL OR project.id = $4)
              AND ($5::uuid IS NULL OR project.organization_id = $5)
            LIMIT 2
            "#,
        )
        .bind(request.caller.account_id)
        .bind(request.caller.connection_id)
        .bind(&key)
        .bind(request.caller.confined_space)
        .bind(request.workspace)
        .fetch_all(crate::db::scoped(&state.pool))
        .await
        .map_err(|error| OpError::logged("space key", &error.into()))?;
        if let ([id], Some(slot)) = (found.as_slice(), input.pointer_mut(field)) {
            *slot = Value::String(id.to_string());
        }
    }
    task_keys_to_ids(state, request, input).await
}

/// A task's key (such as "AWD-12") in a field that names a task, replaced
/// by the task's id (K2.13), the way MCP's own key resolution does for its
/// tools: the task that has the key now, or the one a moved task went to,
/// among spaces the caller is an enabled member of and can reach. A key two
/// of the caller's workspaces share is never guessed; it stays for the
/// input to refuse.
async fn task_keys_to_ids(
    state: &AppState,
    request: &DispatchRequest,
    mut input: Value,
) -> Result<Value, OpError> {
    // Single task fields, then each task of a list (K2.14: a bulk change's
    // first task says where it acts) and a link's task.
    let mut places = [
        "/taskId",
        "/workItemId",
        "/parentId",
        "/parentWorkItemId",
        "/duplicateOf",
        "/links/0/taskId",
        // task_get's older name for taskId; other operations' `identifier`
        // (a pull request's id or link) never has a task key's shape.
        "/identifier",
    ]
    .iter()
    .map(|field| (*field).to_owned())
    .collect::<Vec<String>>();
    if let Some(list) = input.get("taskIds").and_then(Value::as_array) {
        places.extend((0..list.len().min(100)).map(|index| format!("/taskIds/{index}")));
    }
    for field in places {
        let Some((space_key, number)) = input
            .pointer(&field)
            .and_then(Value::as_str)
            .and_then(crate::mcp::split_task_key)
            .map(|(key, number)| (key.to_owned(), number))
        else {
            continue;
        };
        let caller = &request.caller;
        let workspace = request.workspace;
        let found = crate::db::scoped_one(&state.pool, async |connection| {
            sqlx::query_as::<_, (Uuid, i32)>(
                r#"
            SELECT found.id, min(found.preference) FROM (
                -- The task with the key now or by an older key, alike (two
                -- of them is ambiguous); a moved original only for someone
                -- who can't reach where it went (it is archived, and says
                -- so).
                SELECT item.id,
                       CASE WHEN EXISTS (
                           SELECT 1 FROM work_item_key_aliases moved
                           WHERE moved.source_work_item_id = item.id
                       ) THEN 2 ELSE 0 END AS preference,
                       item.project_id
                FROM task_rows item
                JOIN projects project ON project.id = item.project_id
                WHERE upper(project.project_key) = upper($3) AND item.number = $4
                  AND project.archived_at IS NULL
                UNION ALL
                SELECT alias.work_item_id, 0, item.project_id
                FROM work_item_key_aliases alias
                JOIN task_rows item ON item.id = alias.work_item_id
                WHERE upper(alias.project_key) = upper($3) AND alias.number = $4
            ) found
            JOIN projects project ON project.id = found.project_id
            JOIN project_memberships membership
              ON membership.project_id = found.project_id
             AND membership.actor_id = $1
             AND membership.enabled
            WHERE actor_can_access_project($1, $2, found.project_id)
              AND ($5::uuid IS NULL OR found.project_id = $5)
              AND ($6::uuid IS NULL OR project.organization_id = $6)
            GROUP BY found.id
            ORDER BY min(found.preference)
            LIMIT 3
            "#,
            )
            .bind(caller.account_id)
            .bind(caller.connection_id)
            .bind(&space_key)
            .bind(number)
            .bind(caller.confined_space)
            .bind(workspace)
            .fetch_all(connection)
            .await
        })
        .await
        .map_err(|error: sqlx::Error| OpError::logged("task key", &error.into()))?;
        // The best match only: two tasks tie only across workspaces.
        let best = found.first().map(|(_, preference)| *preference);
        let found = found
            .into_iter()
            .filter(|(_, preference)| Some(*preference) == best)
            .map(|(id, _)| id)
            .collect::<Vec<_>>();
        // A list's later tasks are the command's to report one by one: a
        // key this caller can't resolve stays as it was.
        let later_in_list = field.starts_with("/taskIds/") && field != "/taskIds/0";
        match found.as_slice() {
            [id] => {
                if let Some(slot) = input.pointer_mut(&field) {
                    *slot = Value::String(id.to_string());
                }
            }
            _ if later_in_list => {}
            [] => return Err(OpError::not_found("That task")),
            _ => {
                return Err(OpError::invalid(
                    "taskId",
                    "That key names tasks in more than one of your workspaces. Use the task's \
                     id or link.",
                ));
            }
        }
    }
    Ok(input)
}

/// What the pipeline knows about one operation: its constants, and the four
/// steps that need its types (resolve references, decode, whether this call
/// runs long, run), each behind a plain function. The pipeline itself is
/// compiled once and reads a `Shape`; only these four are compiled for each
/// operation. With hundreds of operations that is most of what the server
/// crate asked the compiler to generate.
pub(super) struct Shape {
    name: &'static str,
    title: &'static str,
    kind: OpKind,
    module: &'static str,
    permission: Option<Perm>,
    idempotency: Idempotency,
    shown_once: &'static [&'static str],
    long: bool,
    preview: bool,
    held_space_by_default: bool,
    spans_workspaces: bool,
    home_workspace_by_default: bool,
    across_workspaces: bool,
    own_transaction: bool,
    removes_target: bool,
    guard_kind: Option<&'static str>,
    left_out: &'static [&'static str],
    resolve_refs: ResolveRefs,
    decode: fn(Value) -> Result<Decoded, OpError>,
    runs_long: fn(&AnyInput) -> bool,
    run: Run,
}

/// An operation's decoded input, its type known only to that operation's
/// own steps.
type AnyInput = dyn Any + Send;

type ResolveRefs = for<'a> fn(
    &'a AppState,
    &'a Caller,
    Option<Uuid>,
    &'a mut Value,
) -> BoxFuture<'a, Result<(), OpError>>;

/// Runs the operation and answers with its output as JSON.
type Run =
    for<'a, 'b> fn(&'a mut OpCall<'b>, Box<AnyInput>) -> BoxFuture<'a, Result<Value, OpError>>;

/// A call's input once its operation has read it.
struct Decoded {
    input: Box<AnyInput>,
    /// The input as the operation reads it: what the request id is held to.
    canonical: Value,
    target: Target,
}

impl Shape {
    pub(super) const fn of<O: Operation>() -> Self {
        Self {
            name: O::NAME,
            title: O::TITLE,
            kind: O::KIND,
            module: O::MODULE,
            permission: O::PERMISSION,
            idempotency: O::IDEMPOTENCY,
            shown_once: O::SHOWN_ONCE,
            long: O::LONG,
            preview: O::PREVIEW,
            held_space_by_default: O::HELD_SPACE_BY_DEFAULT,
            spans_workspaces: O::SPANS_WORKSPACES,
            home_workspace_by_default: O::HOME_WORKSPACE_BY_DEFAULT,
            across_workspaces: O::ACROSS_WORKSPACES,
            own_transaction: O::OWN_TRANSACTION,
            removes_target: O::REMOVES_TARGET,
            guard_kind: O::GUARD_KIND,
            left_out: O::LEFT_OUT,
            resolve_refs: resolve_refs_of::<O>,
            decode: decode_of::<O>,
            runs_long: runs_long_of::<O>,
            run: run_of::<O>,
        }
    }
}

/// The one `Shape` of each operation, for the registry's entry to point at.
pub(super) trait Shaped {
    const SHAPE: &'static Shape;
}

impl<O: Operation> Shaped for O {
    const SHAPE: &'static Shape = &Shape::of::<O>();
}

fn resolve_refs_of<'a, O: Operation>(
    state: &'a AppState,
    caller: &'a Caller,
    workspace: Option<Uuid>,
    input: &'a mut Value,
) -> BoxFuture<'a, Result<(), OpError>> {
    Box::pin(O::resolve_refs(state, caller, workspace, input))
}

fn decode_of<O: Operation>(input: Value) -> Result<Decoded, OpError> {
    let decoded = serde_path_to_error::deserialize::<_, O::Input>(input)
        .map_err(|error| decode_error(&error))?;
    let canonical = serde_json::to_value(&decoded).map_err(|_| OpError::Unavailable)?;
    let target = decoded.target();
    Ok(Decoded {
        input: Box::new(decoded),
        canonical,
        target,
    })
}

fn runs_long_of<O: Operation>(input: &AnyInput) -> bool {
    input.downcast_ref::<O::Input>().is_some_and(O::runs_long)
}

fn run_of<'a, O: Operation>(
    call: &'a mut OpCall<'_>,
    input: Box<AnyInput>,
) -> BoxFuture<'a, Result<Value, OpError>> {
    Box::pin(async move {
        // The input is the one `decode_of::<O>` made, so this never misses.
        let input = *input
            .downcast::<O::Input>()
            .map_err(|_| OpError::Unavailable)?;
        let output = O::run(call, input).await?;
        // As the envelope always wrote it: an output that can't be written
        // as JSON answers null.
        Ok(serde_json::to_value(&output).unwrap_or(Value::Null))
    })
}

/// The pipeline for one operation, by its shape.
pub(super) async fn run(
    op: &'static Shape,
    state: &AppState,
    request: DispatchRequest,
    input: Value,
) -> Answer {
    match pipeline(op, state, request, input).await {
        Ok(answer) => answer,
        Err(error) => Answer::error(&error),
    }
}

/// What a request id is kept under: the operation and the thing or place
/// it acts on (`Target::scope_id`), for the caller.
fn receipt_scope(op: &Shape, id: Uuid) -> String {
    format!("op.{}.{}", op.name, id.simple())
}

/// A kept answer, given again.
fn replay(kept: idempotency::IdempotencyReplay) -> Answer {
    let mut body = kept.response_body().clone();
    body["replayed"] = true.into();
    Answer::of(kept.status(), body)
}

/// The answer this caller's finished call left under the same request id,
/// when the call's target can't be found any more. An operation that
/// removes its own target (`REMOVES_TARGET`: deleting a whiteboard, a saved
/// query) leaves a retry nothing to find, and a caller whose first answer
/// was lost would be told "not found" for a delete that worked.
///
/// "Not found" also covers a thing that is there and hidden from the
/// caller. For an operation that removes its target, its own finished
/// answer settles which: the thing is gone, by this caller's call. No
/// other operation is answered here, so a kept answer never stands in for
/// a look at something that still exists.
///
/// The answer is the caller's own: kept under their account, this
/// operation, this thing, this request id and this input, for a day. The
/// thing can no longer say where it was, so the retry is admitted where
/// the first call acted, kept with its id: through that workspace's route,
/// with the module on, the caller's standing and credential allowing the
/// operation there as they are now, and the workspace open. Anything else
/// stays "not found": an id never used, one still running, failed or of
/// unknown outcome, another input, another thing, another caller, a caller
/// no longer allowed there, a call in a DM or group (no place is kept).
async fn answered_before(
    op: &'static Shape,
    state: &AppState,
    request: &DispatchRequest,
    target: &Target,
    canonical: &Value,
    refused: &OpError,
) -> Option<Answer> {
    if !op.removes_target
        || !matches!(refused, OpError::NotFound { .. })
        || request.preview
        || op.idempotency != Idempotency::Dispatcher
    {
        return None;
    }
    // A workspace's or an account's id is scoped to the workspace, which
    // only a located target names.
    let (Target::Thing { id, .. } | Target::Space(id)) = target else {
        return None;
    };
    let key = request_id_for(op, request).ok()??;
    let hash = RequestHash::for_value(canonical).ok()?;
    let scope = receipt_scope(op, *id);
    let caller = &request.caller;
    let mut connection = crate::db::scoped_tx(&state.pool).await.ok()?;
    let (kept, place) =
        idempotency::finished_at(&mut connection, caller.account_id, &scope, &key, hash)
            .await
            .ok()??;
    if !kept.status().is_success() {
        return None;
    }
    let place = place.filter(|place| {
        request
            .workspace
            .is_none_or(|named| named == place.workspace_id)
    })?;
    let there = target::Located {
        workspace_id: place.workspace_id,
        space_id: place.space_id,
        direct: None,
    };
    let workspace = Some(place.workspace_id);
    // Paused or not: giving an answer again changes nothing.
    admit_there(
        op,
        &mut connection,
        caller,
        workspace,
        target,
        &there,
        false,
    )
    .await
    .ok()?;
    Some(replay(kept))
}

/// The request id a write is held to: the caller's, checked. A write
/// without one is refused or runs once, as its edge says (R52).
fn request_id_for(
    op: &Shape,
    request: &DispatchRequest,
) -> Result<Option<IdempotencyKey>, OpError> {
    if op.idempotency == Idempotency::None || !op.kind.writes() {
        return Ok(None);
    }
    if let Some(given) = request.request_id.as_deref() {
        let parsed = IdempotencyKey::parse(given)
            .ok()
            .filter(|key| key.as_str().len() <= 128);
        return parsed.map(Some).ok_or_else(|| OpError::Invalid {
            field: "requestId".into(),
            message: "A request id is 1 to 128 letters, digits, '-', '_' or '.'.".into(),
        });
    }
    match request.unkeyed {
        Unkeyed::Refuse(field) => Err(OpError::Invalid {
            field: field.into(),
            message: format!(
                "A change through this route carries a request id ({field}): your own id \
                 for this change, kept the same when you retry it."
            )
            .into(),
        }),
        Unkeyed::RunOnce => Ok(None),
    }
}

/// A decode error as a refusal: the argument it is about (`input` when
/// the decoder can't say) and plain words for what was wrong with it.
fn decode_error(error: &serde_path_to_error::Error<serde_json::Error>) -> OpError {
    let path = error.path().to_string();
    let (field, message) =
        super::decode_words::plain(&error.inner().to_string(), Some(path.as_str()));
    OpError::Invalid {
        field: field.unwrap_or_else(|| "input".to_owned()).into(),
        message: message.into(),
    }
}

/// Where a call acts, located, once the module gate and access let the
/// caller run `op` there. A call that can't name its workspace gets the one
/// the caller reaches, when there is one; a spanning read that names none
/// lists across every one (`spans`); any other call from a caller who reaches
/// several acts in the one they have on screen (`on_screen`), when they
/// reach it.
async fn admit(
    op: &'static Shape,
    state: &AppState,
    caller: &Caller,
    workspace: &mut Option<Uuid>,
    on_screen: Option<&str>,
    target: &Target,
) -> Result<Admitted, OpError> {
    let writes = op.kind.writes();
    let mut connection = crate::db::scoped_tx(&state.pool)
        .await
        .map_err(|error| OpError::logged(op.name, &error.into()))?;
    // A call that can't name its workspace needs none named when the
    // caller reaches only one.
    let mut spans = false;
    if workspace.is_none() && matches!(target, Target::Account | Target::Workspace(None)) {
        let reach = crate::access::workspaces(&mut connection, caller)
            .await
            .map_err(|error| OpError::logged(op.name, &error))?;
        match reach.as_slice() {
            [only] => *workspace = Some(*only),
            [] => {}
            _ if op.spans_workspaces && !writes => spans = true,
            several => {
                // A credential's own workspace first: the hint only settles
                // what would otherwise be asked.
                let home = home_workspace(op, &mut connection, caller, several).await?;
                let here = match (home, on_screen) {
                    (Some(home), _) => Some(home),
                    (None, Some(named)) => target::workspace_named(&mut connection, named)
                        .await
                        .ok()
                        .filter(|here| several.contains(here)),
                    (None, None) => None,
                };
                match here {
                    Some(here) => *workspace = Some(here),
                    None => return Err(name_the_workspace(&mut connection, several).await),
                }
            }
        }
    }
    if spans {
        let located = target::Located {
            workspace_id: Uuid::nil(),
            space_id: None,
            direct: None,
        };
        // Across workspaces only the credential is checked here; the read
        // keeps to what the caller may see (and has on) in each one.
        let _grant = crate::access::check(
            &mut connection,
            caller,
            crate::access::Need::SEE,
            crate::access::Target::Account,
        )
        .await
        .map_err(|error| OpError::logged(op.name, &error))?
        .map_err(|denied| refusal(op.title, denied, caller, crate::access::Target::Account))?;
        return Ok(Admitted {
            located,
            paused: false,
            spans,
        });
    }
    // A page shared with someone on its own (K1.32) opens to them for what
    // its share lets them do, though it is in a space they aren't in.
    let (located, shared) =
        match target::locate(&mut connection, target, caller.account_id, *workspace).await {
            Ok(located) => (located, false),
            Err(error) => (
                by_share(op, &mut connection, caller, target, *workspace)
                    .await?
                    .ok_or(error)?,
                true,
            ),
        };
    let paused = admit_there(
        op,
        &mut connection,
        caller,
        *workspace,
        target,
        &located,
        shared,
    )
    .await?;
    drop(connection);
    Ok(Admitted {
        located,
        paused,
        spans,
    })
}

/// The checks a located call passes before it runs: the module is on
/// there, the caller's standing and credential allow `op` there, and the
/// workspace is open. Answers whether the caller is paused there.
async fn admit_there(
    op: &'static Shape,
    connection: &mut sqlx::Transaction<'_, sqlx::Postgres>,
    caller: &Caller,
    workspace: Option<Uuid>,
    target: &Target,
    located: &target::Located,
    shared: bool,
) -> Result<bool, OpError> {
    let writes = op.kind.writes();
    let module = module_here(op, connection, caller, located).await?;
    let need = crate::access::Need::maybe(op.permission)
        .writing(writes)
        .in_module(module);
    let checked = if shared {
        Ok(())
    } else {
        crate::access::check(connection, caller, need, access_target(target, located))
            .await
            .map_err(|error| OpError::logged(op.name, &error))?
            .map(|_| ())
    };
    let checked = match checked {
        Err(_)
            if by_share(op, connection, caller, target, workspace)
                .await?
                .is_some() =>
        {
            Ok(())
        }
        other => other,
    };
    if let Err(denied) = checked {
        // A DM whose two no longer share a workspace (or who blocked one
        // another) is still read, but says why it takes nothing new.
        if let Some(direct) = located.direct.filter(|_| writes)
            && let Some(refused) =
                crate::direct_rules::why_direct_closed(connection, direct, caller.account_id)
                    .await
                    .map_err(|error| OpError::logged(op.name, &error))?
        {
            return Err(refused.into());
        }
        return Err(refusal(
            op.title,
            denied,
            caller,
            access_target(target, located),
        ));
    }
    // H1.24: a suspended workspace, or one being deleted, refuses every
    // call but the ones that still work then (keeping it).
    crate::workspace::lifecycle::ensure_open(connection, located.workspace_id, op.name).await?;
    // A2.10: a paused account's changes do nothing (the caller answers ok,
    // saying so).
    Ok(writes
        && !runs_while_paused(op.name)
        && crate::statuses::is_paused(connection, caller.account_id, located.workspace_id)
            .await
            .map_err(|error| OpError::logged(op.name, &error))?)
}

/// What `admit` found: where the call lands, whether the caller is paused
/// there, and whether a read spans every workspace the caller reaches.
struct Admitted {
    located: target::Located,
    paused: bool,
    spans: bool,
}

/// Whether `caller` may run `op` on `target`, by the checks a call makes,
/// without running it: for a control shown unavailable with the reason.
pub(super) async fn check(
    op: &'static Shape,
    state: &AppState,
    caller: &Caller,
    workspace: Option<Uuid>,
    target: &Target,
) -> Result<(), OpError> {
    let mut workspace = workspace;
    admit(op, state, caller, &mut workspace, None, target)
        .await
        .map(|_| ())
}

/// Whether `caller` may run the operation called `name` on `target`
/// (`check`), such as the ones a button field calls.
pub async fn may_run(
    state: &AppState,
    caller: &Caller,
    workspace: Option<Uuid>,
    name: &str,
    target: &Target,
) -> Result<(), OpError> {
    let Some(check) = registry().get(name).map(|entry| entry.check) else {
        return Err(OpError::not_found("That operation"));
    };
    check(state, caller, workspace, target).await
}

async fn pipeline(
    op: &'static Shape,
    state: &AppState,
    mut request: DispatchRequest,
    input: Value,
) -> Result<Answer, OpError> {
    if request.preview && !op.preview {
        return Err(OpError::Invalid {
            field: "preview".into(),
            message: format!("{} has no preview.", op.name).into(),
        });
    }
    if let Some(sent) = op
        .left_out
        .iter()
        .find(|name| input.get(**name).is_some_and(|value| !value.is_null()))
    {
        return Err(OpError::Invalid {
            field: (*sent).into(),
            message: format!("{} doesn't take `{sent}`.", op.name).into(),
        });
    }
    let mut input = space_keys_to_ids(state, &request, input).await?;
    (op.resolve_refs)(state, &request.caller, request.workspace, &mut input).await?;
    let Decoded {
        input: decoded,
        canonical,
        target,
    } = (op.decode)(input)?;
    let target = match target {
        Target::Workspace(None) if op.held_space_by_default => request
            .caller
            .confined_space
            .map_or(Target::Workspace(None), Target::Space),
        target => target,
    };
    let writes = op.kind.writes();
    let named_workspace = request.workspace;

    let admitted = admit(
        op,
        state,
        &request.caller,
        &mut request.workspace,
        request.on_screen.as_deref(),
        &target,
    )
    .await;
    let Admitted {
        located,
        paused,
        spans,
    } = match admitted {
        Ok(admitted) => admitted,
        Err(error) => {
            return match answered_before(op, state, &request, &target, &canonical, &error).await {
                Some(kept) => Ok(kept),
                None => Err(error),
            };
        }
    };
    // A2.10: a paused account's changes do nothing here; each answers ok,
    // saying so, so a client that retries doesn't loop on a refusal.
    if paused {
        let mut body = Envelope::Ok {
            value: serde_json::json!({ "status": "paused" }),
            request_id: request.request_id,
            replayed: false,
            replay_safe: Some(true),
            preview: request.preview,
        }
        .to_json();
        body["paused"] = true.into();
        return Ok(Answer::of(StatusCode::OK, body));
    }
    // H1.1: an agent's or app's call spends its workspace's shared budget.
    // After the connection goes back: the shared counter takes its own.
    if !spans && matches!(request.edge, Edge::Mcp { .. } | Edge::PublicApi { .. }) {
        state
            .rate_limits
            .check_workspace_call(located.workspace_id)
            .await?;
    }

    let key = request_id_for(op, &request)?;
    // K2.21: checked, then kept and run by a job; the job dispatches it
    // again (checked again) as the same caller.
    if request.defer_long && op.long && !request.preview && !spans && (op.runs_long)(&*decoded) {
        // What the call would be refused for (a thing in another
        // workspace, a bad field) is answered now, not by the job: an
        // operation that previews is previewed first, and only a clean
        // preview is kept to run.
        if op.preview {
            let checked = DispatchRequest {
                preview: true,
                defer_long: false,
                ..request.clone()
            };
            let preview = Box::pin(pipeline(op, state, checked, canonical.clone())).await?;
            if preview.outcome() != "ok" {
                return Ok(preview);
            }
        }
        return super::long::start(
            state,
            &request,
            op.name,
            &located,
            &canonical,
            key.as_ref().map(IdempotencyKey::as_str),
        )
        .await;
    }
    let ctx = OpContext {
        caller: request.caller,
        edge: request.edge,
        trace_id: request.trace_id,
        workspace_id: located.workspace_id,
        space_id: located.space_id,
        direct: located.direct,
        requested_workspace: request.workspace,
        named_workspace,
        target: target.clone(),
        request_id: key
            .as_ref()
            .map(|key| key.as_str().to_owned())
            .or(request.request_id),
        op: op.name,
        across_workspaces: op.across_workspaces,
        preview: request.preview,
    };

    let mut call = OpCall {
        state,
        ctx: &ctx,
        tx: None,
        audit: None,
        replayed: false,
        start_queued_runs: false,
        keyed: false,
        audited: false,
        after_commit: Vec::new(),
        pictures: Vec::new(),
    };
    // A2.14: a call through the API or an agent tool spends its caller's
    // budgets (the app's own pages are bounded by people's hands). Before
    // the call's transaction opens: see `budgets::admit_call`. A read that
    // spans workspaces is in none, so no workspace's budget counts it.
    if matches!(ctx.edge, Edge::Mcp { .. } | Edge::PublicApi { .. })
        && !request.preview
        && !ctx.workspace_id.is_nil()
    {
        // A call on a conversation spends a budget on it too.
        let conversation = match &ctx.target {
            Target::Thing {
                kind: "conversation",
                id,
                ..
            } => Some(*id),
            _ => None,
        };
        Box::pin(crate::budgets::admit_call(
            &state.pool,
            ctx.workspace_id,
            ctx.space_id,
            conversation,
            ctx.caller.account_id,
            writes,
        ))
        .await?;
    }
    let keyed = key
        .as_ref()
        .filter(|_| op.idempotency == Idempotency::Dispatcher)
        .map(|key| {
            let scope = receipt_scope(op, target.scope_id(&located));
            RequestHash::for_value(&canonical)
                .map(|hash| (key, scope, hash))
                .map_err(|_| OpError::Unavailable)
        })
        .transpose()?;

    // A2.27: the workspace's guards see every change before it runs: one
    // may stop it, or hold it for review (answered ok, saying so, with the
    // request that asks the reviewers). A retry of a finished call has its
    // answer first, so a lost answer doesn't ask the reviewers again. The
    // check runs before the call's transaction opens: it takes a connection
    // of its own, and none is held while it waits for one.
    let mut guard_hold = None;
    if writes && !request.preview {
        if let Some((key, scope, hash)) = keyed.as_ref() {
            let finished = crate::db::scoped_one(&state.pool, async |connection| {
                idempotency::finished(connection, ctx.caller.account_id, scope, key, *hash).await
            })
            .await?;
            if let Some(finished) = finished {
                return Ok(replay(finished));
            }
        }
        // Boxed: every operation's dispatch would otherwise carry the
        // check's whole state on its stack.
        match Box::pin(crate::guards::check(
            state,
            &ctx.caller,
            &located,
            op.name,
            {
                let (kind, id) = target.audit(&located);
                (op.guard_kind.unwrap_or(kind), id)
            },
            &canonical,
            ctx.request_id.as_deref(),
        ))
        .await?
        {
            crate::guards::Verdict::Allow { hold } => guard_hold = hold,
            crate::guards::Verdict::Deny { message } => {
                return Err(OpError::Denied {
                    reason: crate::ops::DenyReason::Rule,
                    message: message.into(),
                });
            }
            crate::guards::Verdict::Held { request_id } => {
                let mut body = Envelope::Ok {
                    value: serde_json::json!({
                        "status": "pending_review",
                        "requestId": request_id,
                    }),
                    request_id: ctx.request_id.clone(),
                    replayed: false,
                    replay_safe: Some(true),
                    preview: false,
                }
                .to_json();
                body["pendingReview"] = true.into();
                return Ok(Answer::of(StatusCode::OK, body));
            }
        }
    }

    let mut reservation = None;
    // An operation whose command keeps its own transactions (a wrapped
    // tool) holds none of the call's across it: its request id is reserved,
    // and a reviewer's hold used, in a short transaction of their own, and
    // the answer is kept in another after it. Holding the reservation open
    // would leave the command waiting on a second connection (a pool of
    // one stalls), on rows the reservation references, and across any
    // network call the command makes. A call that stops between the
    // command's commit and its answer leaves the id unanswered: retries wait,
    // then are refused, and never run the command a second time.
    let apart = op.own_transaction && !request.preview;
    // The reviewer's hold a command apart used, to give back if it fails.
    let mut used_hold = None;
    if let Some((key, scope, hash)) = keyed.as_ref() {
        let (key, hash) = (*key, *hash);
        // Where the call acts, kept with its id for `answered_before`. A
        // DM or group is in no space, and a read across workspaces in none.
        let place = (located.direct.is_none()
            && !located.workspace_id.is_nil()
            && located.workspace_id != crate::spaces::DIRECT)
            .then_some(idempotency::Place {
                workspace_id: located.workspace_id,
                space_id: located.space_id,
            });
        if apart {
            let mut tx = begin(state, &ctx).await?;
            match idempotency::reserve_apart(
                &mut tx,
                ctx.caller.account_id,
                scope,
                key,
                hash,
                place,
            )
            .await?
            {
                IdempotencyOutcome::Reserved(reserved) => reservation = Some(reserved),
                IdempotencyOutcome::Replay(replayed) => {
                    tx.commit()
                        .await
                        .map_err(|error| OpError::logged(op.name, &error.into()))?;
                    return Ok(replay(replayed));
                }
            }
            if let Some(hold) = guard_hold.take() {
                crate::guards::use_hold(&mut tx, hold, ctx.request_id.as_deref()).await?;
                used_hold = Some(hold);
            }
            tx.commit()
                .await
                .map_err(|error| OpError::logged(op.name, &error.into()))?;
        } else {
            let tx = call.tx().await?;
            match idempotency::reserve_at(tx, ctx.caller.account_id, scope, key, hash, place)
                .await?
            {
                IdempotencyOutcome::Reserved(reserved) => reservation = Some(reserved),
                IdempotencyOutcome::Replay(replayed) => {
                    if let Some(tx) = call.tx.take() {
                        tx.commit()
                            .await
                            .map_err(|error| OpError::logged(op.name, &error.into()))?;
                    }
                    return Ok(replay(replayed));
                }
            }
        }
    }

    if let Some(hold) = guard_hold {
        if apart {
            let mut tx = begin(state, &ctx).await?;
            crate::guards::use_hold(&mut tx, hold, ctx.request_id.as_deref()).await?;
            used_hold = Some(hold);
            tx.commit()
                .await
                .map_err(|error| OpError::logged(op.name, &error.into()))?;
        } else {
            let tx = call.tx().await?;
            crate::guards::use_hold(tx, hold, ctx.request_id.as_deref()).await?;
        }
    }
    let output = match crate::policy::within_agent_limits(
        ctx.caller.limits.clone(),
        (op.run)(&mut call, decoded),
    )
    .await
    {
        Ok(output) => output,
        Err(error) => {
            if apart && (reservation.is_some() || used_hold.is_some()) {
                drop(call.tx.take());
                let mut tx = begin(state, &ctx).await?;
                if error.is_refusal() {
                    // A command that refused made nothing: its reservation
                    // goes, so a retry runs, and the reviewer's hold it used
                    // is given back, so the retry needs no second review (as
                    // both roll back when they are held in the call's
                    // transaction).
                    if let Some(reservation) = reservation.as_ref() {
                        idempotency::release(&mut tx, reservation).await?;
                    }
                    if let Some(hold) = used_hold {
                        crate::guards::give_back_hold(&mut tx, hold)
                            .await
                            .map_err(|given| OpError::logged(op.name, &given))?;
                    }
                } else if let Some(reservation) = reservation.as_ref() {
                    // A command that failed may have committed first, so its
                    // id and the hold it used stay spent: a retry is told
                    // the outcome isn't known, at once, and never runs it a
                    // second time.
                    let unknown = Answer::error(&OpError::request_outcome_unknown());
                    idempotency::complete(&mut tx, reservation, unknown.status, &unknown.body)
                        .await?;
                }
                tx.commit()
                    .await
                    .map_err(|released| OpError::logged(op.name, &released.into()))?;
            }
            return Err(error);
        }
    };

    let envelope = Envelope::Ok {
        value: output,
        request_id: ctx.request_id.clone(),
        replayed: call.replayed,
        // A write without a request id ran once; a retry would run again.
        // A command that keeps its own idempotency is retry-safe only when
        // it says it deduplicated this call.
        replay_safe: writes.then_some(match op.idempotency {
            Idempotency::Dispatcher => ctx.request_id.is_some(),
            Idempotency::Command | Idempotency::None => call.keyed,
        }),
        preview: request.preview,
    }
    .to_json();
    let answer = Answer {
        status: StatusCode::OK,
        body: envelope,
        pictures: std::mem::take(&mut call.pictures),
    };

    if request.preview {
        // Dropping the transaction rolls it back.
        return Ok(answer);
    }
    if writes {
        let audit = call.audit.take();
        let audited = call.audited;
        let tx = call.tx().await?;
        let (kind, id, metadata) = match audit {
            Some(facts) => (facts.kind, facts.id, facts.metadata),
            None => {
                let (kind, id) = target.audit(&located);
                (kind, id, serde_json::json!({}))
            }
        };
        if !audited {
            audit_row(tx, &ctx, kind, id, metadata).await?;
        }
        if let Some(reservation) = reservation.as_ref() {
            let (stored, unlisted) = kept_for_a_retry(&answer.body, op.shown_once);
            for field in unlisted {
                tracing::error!(
                    operation = op.name,
                    field,
                    "an answer held a field that reads as a secret and SHOWN_ONCE doesn't list; \
                     it was kept out of the stored answer"
                );
            }
            idempotency::complete(tx, reservation, answer.status, &stored).await?;
        }
    }
    if let Some(tx) = call.tx.take() {
        tx.commit()
            .await
            .map_err(|error| OpError::logged(op.name, &error.into()))?;
    }
    if call.start_queued_runs {
        crate::hosts::builtin::admission::kick(state.clone());
    }
    for work in std::mem::take(&mut call.after_commit) {
        work(state.clone()).await;
    }
    Ok(answer)
}

/// An answer as it is kept for a retry to replay: without the secrets it
/// shows once (they would sit in plain text beside the request id). Those
/// are the fields `shown_once` lists and, whether listed or not, any text
/// among the answer's own fields whose name reads as a secret; the second
/// list is the ones nobody listed. Names further in are left alone: they
/// can be a person's own (a record's fields, a thing's), which a retry
/// must hear again as the first try did.
fn kept_for_a_retry(
    body: &serde_json::Value,
    shown_once: &[&str],
) -> (serde_json::Value, Vec<String>) {
    let mut stored = body.clone();
    let mut unlisted = Vec::new();
    if let Some(own) = stored
        .get_mut("value")
        .and_then(|value| value.as_object_mut())
    {
        for (name, field) in own.iter_mut() {
            let listed = shown_once.contains(&name.as_str());
            let named = field.is_string() && super::registry::names_a_secret(name);
            if listed || named {
                *field = serde_json::Value::Null;
            }
            if named && !listed {
                unlisted.push(name.clone());
            }
        }
    }
    (stored, unlisted)
}

/// The changes a paused account still makes (A2.10): its status, lifting a
/// pause, its connections and reporting on runs it already has.
fn runs_while_paused(name: &str) -> bool {
    matches!(
        name,
        "status_set"
            | "status_delete"
            | "agent_resume"
            | "run_activity_report"
            | "run_changes_report"
            | "run_result_report"
            | "run_usage_report"
            | "run_update"
    ) || name.starts_with("connection_")
}

/// The workspace the caller's credential was made in, among `reach`, for
/// an operation that defaults to it.
async fn home_workspace(
    op: &Shape,
    connection: &mut sqlx::PgConnection,
    caller: &Caller,
    reach: &[Uuid],
) -> Result<Option<Uuid>, OpError> {
    let Some(credential) = caller
        .credential_id
        .filter(|_| op.home_workspace_by_default)
    else {
        return Ok(None);
    };
    sqlx::query_scalar::<_, Uuid>(&format!(
        "SELECT space.organization_id FROM projects space \
             WHERE space.id = ({}) AND space.organization_id = ANY($3)",
        super::wrapped::CREDENTIAL_ANCHOR_SQL
    ))
    .bind(credential)
    .bind(caller.account_id)
    .bind(reach)
    .fetch_optional(&mut *connection)
    .await
    .map_err(|error| OpError::logged(op.name, &error.into()))
}

/// A caller reaching several workspaces, calling an operation whose target
/// doesn't say which, must name one; the refusal lists them.
async fn name_the_workspace(connection: &mut sqlx::PgConnection, reach: &[Uuid]) -> OpError {
    let slugs = sqlx::query_scalar::<_, String>(
        "SELECT slug FROM organizations WHERE id = ANY($1) ORDER BY slug LIMIT 20",
    )
    .bind(reach)
    .fetch_all(&mut *connection)
    .await
    .unwrap_or_default();
    OpError::Invalid {
        field: "workspace".into(),
        message: format!(
            "You reach more than one workspace ({}): say which with workspace (its id or slug).",
            slugs.join(", ")
        )
        .into(),
    }
}

/// The module that must be on where an operation acts: its own, except
/// that a conversation's follows the space it is in (registered as
/// conversation filters: Messages in the direct space, Channels in a
/// project), as the older tools decide, and that an operation another
/// module also serves (`ModuleFilter::AlsoServes`, such as forms' links
/// under Collections) is held to that module where its own is off.
async fn module_here(
    op: &Shape,
    connection: &mut sqlx::PgConnection,
    caller: &Caller,
    located: &target::Located,
) -> Result<&'static str, OpError> {
    let registry = crate::modules::registry::Registry::global();
    // In the workspace's own space, an operation it is home to keeps to the
    // home module while its own module is on for the workspace.
    if located.direct.is_none()
        && let Some(space) = located.space_id
        && let Some(home) = registry.home_of(op.name)
        && crate::spaces::workspace::find(connection, located.workspace_id)
            .await
            .map_err(|error| OpError::logged(op.name, &error))?
            == Some(space)
        && crate::modules::state::for_member(connection, located.workspace_id, caller.account_id)
            .await
            .map_err(|error| OpError::logged(op.name, &error))?
            .contains(op.module)
    {
        return Ok(home);
    }
    if located.direct.is_none() && registry.also_serving(op.name).next().is_some() {
        let modules = match located.space_id {
            Some(space) => {
                crate::modules::state::for_project(connection, space, caller.account_id).await
            }
            None => crate::modules::state::for_member(
                connection,
                located.workspace_id,
                caller.account_id,
            )
            .await
            .map(Some),
        }
        .map_err(|error| OpError::logged(op.name, &error))?;
        if let Some(modules) = modules
            && !modules.contains(op.module)
            && let Some(also) = registry
                .also_serving(op.name)
                .find(|also| modules.contains(also))
        {
            return Ok(also);
        }
    }
    if located.space_id.is_none() && located.direct.is_none() {
        return Ok(op.module);
    }
    if !registry.governs_conversations(op.module) {
        return Ok(op.module);
    }
    Ok(registry
        .conversation_module(located.direct.is_some())
        .unwrap_or(op.module))
}

/// What `access` is asked about for a located target.
fn access_target(target: &Target, located: &target::Located) -> crate::access::Target {
    match (target, located.space_id, located.direct) {
        (Target::Account, _, _) => crate::access::Target::Account,
        (_, Some(space), _) => crate::access::Target::Space(space),
        (_, None, Some(conversation)) => crate::access::Target::Conversation(conversation),
        (_, None, None) => crate::access::Target::Workspace(located.workspace_id),
    }
}

/// Where a page shared with the caller on its own is, when its share lets
/// them run `op` and their credential allows it; `None` otherwise.
async fn by_share(
    op: &Shape,
    connection: &mut sqlx::PgConnection,
    caller: &Caller,
    target: &Target,
    named: Option<Uuid>,
) -> Result<Option<target::Located>, OpError> {
    let Target::Thing { kind, id, .. } = target else {
        return Ok(None);
    };
    if *kind != crate::access::sharing::ThingKind::Page.key() {
        return Ok(None);
    }
    let level = crate::access::sharing::level_for(connection, caller.account_id, kind, *id)
        .await
        .map_err(|error| OpError::logged(op.name, &error))?;
    if !level.is_some_and(|level| level.admits(op.name)) {
        return Ok(None);
    }
    // An agent held to its requester (K1.25) opens a shared page for them
    // only when they could run it themselves: shared with them at a level
    // that admits it, or, for a read, a page they can see anyway.
    if let Some(requester) = crate::replies::asker::read_bound(connection, caller.account_id)
        .await
        .map_err(|error| OpError::logged(op.name, &error))?
    {
        let theirs = crate::access::sharing::level_for(connection, requester, kind, *id)
            .await
            .map_err(|error| OpError::logged(op.name, &error))?;
        let sees = sqlx::query_scalar::<_, bool>("SELECT page_visible_to($1, $2)")
            .bind(id)
            .bind(requester)
            .fetch_one(&mut *connection)
            .await
            .map_err(|error| OpError::logged(op.name, &error.into()))?;
        let read_they_could = sees && !op.kind.writes();
        if !read_they_could && !theirs.is_some_and(|level| level.admits(op.name)) {
            return Ok(None);
        }
    }
    // The credential still decides whether it may read or write at all.
    let credential = crate::access::check(
        connection,
        caller,
        crate::access::Need::SEE.writing(op.kind.writes()),
        crate::access::Target::Account,
    )
    .await
    .map_err(|error| OpError::logged(op.name, &error))?;
    if credential.is_err() {
        return Ok(None);
    }
    // And it reaches the page as it would the page's space (a token kept to
    // one space, an app's limits, a run's own space).
    if !crate::access::sharing::credential_reaches(connection, caller, *id)
        .await
        .map_err(|error| OpError::logged(op.name, &error))?
    {
        return Ok(None);
    }
    // A conversation's memory page follows its conversation; no share
    // opens it.
    let place = sqlx::query_as::<_, (Uuid, Uuid)>(
        "SELECT project.organization_id, project.id FROM project_pages page \
         JOIN projects project ON project.id = page.project_id \
         WHERE page.id = $1 AND page.memory_for_kind IS DISTINCT FROM 'conversation'",
    )
    .bind(id)
    .fetch_optional(&mut *connection)
    .await
    .map_err(|error| OpError::logged(op.name, &error.into()))?;
    Ok(place
        .filter(|(workspace, _)| named.is_none_or(|named| named == *workspace))
        .map(|(workspace_id, space_id)| target::Located {
            workspace_id,
            space_id: Some(space_id),
            direct: None,
        }))
}

/// `access`'s refusal in the words the operation layer uses. `doing` names
/// what was refused (an operation's title); a target the caller can't
/// reach is `not_found`, never `permission_denied`, so a refusal reveals
/// nothing.
fn refusal(
    doing: &str,
    denied: crate::access::Denied,
    caller: &Caller,
    at: crate::access::Target,
) -> OpError {
    use crate::access::{Denied, DenyReason as Because, Target as At};
    match denied {
        Denied::NotFound => match at {
            At::Space(_) => OpError::not_found("That space"),
            At::Conversation(_) => OpError::not_found("That conversation"),
            At::Workspace(_) | At::Account => OpError::not_found("That workspace"),
        },
        Denied::ModuleOff { module } => OpError::Denied {
            reason: DenyReason::ModuleOff {
                module: module.to_owned(),
            },
            message: format!(
                "{} is turned off here.",
                crate::modules::manifest::get(module).map_or(module, |manifest| manifest.name.as_str())
            )
            .into(),
        },
        Denied::Permission {
            because: Because::ReadOnlyCredential,
            ..
        } => OpError::Denied {
            reason: DenyReason::ReadOnlyCredential,
            message: "This connection is read-only. Reconnect it with full access to make changes."
                .into(),
        },
        Denied::Permission {
            because: Because::CredentialCannotRead,
            ..
        } => OpError::Denied {
            reason: DenyReason::ReadOnlyCredential,
            message: "This connection can't read.".into(),
        },
        Denied::Permission { permission, .. } => match permission {
            Some(permission) => OpError::Denied {
                reason: DenyReason::Role { permission },
                message: format!(
                    "{doing} needs \"{}\" here, which your role doesn't give you{}. Ask a workspace owner or admin.",
                    permission.info().label,
                    if caller.limits.is_some() {
                        " through this app"
                    } else {
                        ""
                    },
                )
                .into(),
            },
            None => OpError::not_found("That workspace"),
        },
    }
}

/// One more permission a call needs than its operation's own (building a
/// collection while installing, raising a request while reporting on a
/// run): asked of the access core at `at`, and refused in the words the
/// dispatcher uses for the operation's own permission. `doing` names what
/// needs it, as an operation's title does.
pub async fn also_needs(
    connection: &mut sqlx::PgConnection,
    caller: &Caller,
    at: crate::access::Target,
    permission: super::Perm,
    doing: &str,
) -> Result<(), OpError> {
    crate::access::check(
        connection,
        caller,
        crate::access::Need::permission(permission).writes(),
        at,
    )
    .await
    .map_err(|error| OpError::logged("access", &error))?
    .map(|_| ())
    .map_err(|denied| refusal(doing, denied, caller, at))
}

/// Begin a call's transaction narrowed to the call's workspace
/// (`db::scoped_tx` under `Tenancy::Workspace`, H1.20), or for an operation
/// across the caller's workspaces to those, and the connected app it acts
/// through.
pub(super) async fn begin(
    state: &AppState,
    ctx: &OpContext,
) -> Result<Transaction<'static, Postgres>, OpError> {
    let member = || crate::tenancy::Tenancy::Member {
        account: ctx.caller.account_id,
        workspaces: None,
    };
    let scope = if ctx.across_workspaces {
        member()
    } else if ctx.workspace_id == crate::spaces::DIRECT {
        // A DM or group is in no workspace: the call keeps the scope the
        // caller arrived with (a run's credential stays in its run's
        // workspace), so what it keeps from the DM lands in a workspace of
        // theirs, such as a decision in their default workspace.
        match crate::tenancy::current() {
            Some(
                arrived @ (crate::tenancy::Tenancy::Member { .. }
                | crate::tenancy::Tenancy::Workspace { .. }),
            ) => arrived,
            _ => member(),
        }
    } else {
        crate::tenancy::Tenancy::Workspace {
            account: Some(ctx.caller.account_id),
            workspace: ctx.workspace_id,
        }
    };
    let mut tx = crate::tenancy::scoped(scope, crate::db::scoped_tx(&state.pool))
        .await
        .map_err(|error| OpError::logged(ctx.op, &error.into()))?;
    crate::domain::set_via_grant(&mut tx, ctx.caller.via_grant_id)
        .await
        .map_err(|error| OpError::logged(ctx.op, &error))?;
    // Every event the operation emits names who acted, through which app,
    // for whom, in which run, and the request id (K3.2).
    crate::events::set_context(
        &mut tx,
        &crate::events::EventContext {
            actor: Some(ctx.caller.account_id),
            via_credential: ctx.caller.via_grant_id,
            credential: ctx.caller.credential_id,
            requested_by: ctx.caller.requested_by,
            run: ctx.caller.run_id,
            request_id: ctx.request_id.clone(),
        },
    )
    .await
    .map_err(|error| OpError::logged(ctx.op, &error))?;
    Ok(tx)
}

/// The audit row a write leaves: the action is the operation's name, and
/// the edge says how it came.
async fn audit_row(
    tx: &mut Transaction<'static, Postgres>,
    ctx: &OpContext,
    target_kind: &str,
    target_id: Uuid,
    metadata: Value,
) -> Result<(), OpError> {
    audit_row_as(tx, ctx, ctx.op, target_kind, target_id, metadata)
        .await
        .map_err(|error| OpError::logged(ctx.op, &error.into()))
}

/// The audit row of a command that names its own action (such as
/// `role.created`), with the columns of the edge the call came by. The
/// operation then says `audited_by_command`.
pub(crate) async fn audit_row_as(
    connection: &mut sqlx::PgConnection,
    ctx: &OpContext,
    action: &str,
    target_kind: &str,
    target_id: Uuid,
    mut metadata: Value,
) -> Result<(), sqlx::Error> {
    struct Columns<'a> {
        session_id: Option<Uuid>,
        authentication_class: &'a str,
        channel: &'static str,
        client_name: Option<&'a str>,
        credential_id: Option<Uuid>,
        oauth_grant_id: Option<Uuid>,
        connection_id: Option<Uuid>,
    }
    let mut extra = serde_json::Map::new();
    let columns = match &ctx.edge {
        Edge::Web { session_id } => Columns {
            session_id: Some(*session_id),
            authentication_class: "password_session",
            channel: "browser",
            client_name: None,
            credential_id: None,
            oauth_grant_id: None,
            connection_id: None,
        },
        Edge::Mcp {
            credential_id,
            oauth_grant_id,
            connection_id,
            client_name,
            authentication_class,
        }
        | Edge::PublicApi {
            credential_id,
            oauth_grant_id,
            connection_id,
            client_name,
            authentication_class,
        } => Columns {
            session_id: None,
            authentication_class,
            channel: if matches!(ctx.edge, Edge::Mcp { .. }) {
                "mcp"
            } else {
                "api"
            },
            client_name: Some(client_name.as_str()),
            credential_id: *credential_id,
            oauth_grant_id: *oauth_grant_id,
            connection_id: *connection_id,
        },
        Edge::Automation { rule_id, run_id } => {
            extra.insert("automationRuleId".into(), rule_id.to_string().into());
            extra.insert("automationRunId".into(), run_id.to_string().into());
            Columns {
                session_id: None,
                authentication_class: "automation",
                channel: "automation",
                client_name: Some("automation"),
                credential_id: None,
                oauth_grant_id: None,
                connection_id: None,
            }
        }
        Edge::Job { job_id, source } => {
            extra.insert("jobId".into(), job_id.to_string().into());
            Columns {
                session_id: None,
                authentication_class: "background_job",
                channel: "system",
                client_name: Some(source),
                credential_id: None,
                oauth_grant_id: None,
                connection_id: None,
            }
        }
        Edge::Proposal {
            proposal_id,
            accepted_by,
        } => {
            extra.insert("proposalId".into(), proposal_id.to_string().into());
            extra.insert("acceptedBy".into(), accepted_by.to_string().into());
            Columns {
                session_id: None,
                authentication_class: "proposal",
                channel: "system",
                client_name: Some("proposal"),
                credential_id: None,
                oauth_grant_id: None,
                connection_id: None,
            }
        }
    };
    if !metadata.is_object() {
        metadata = serde_json::json!({});
    }
    if let Some(object) = metadata.as_object_mut() {
        object.extend(extra);
    }
    let client_name = columns
        .client_name
        .map(|name| name.chars().take(80).collect::<String>())
        .filter(|name| !name.is_empty());
    sqlx::query(
        r#"
        INSERT INTO audit_events (
            id, actor_id, project_id, organization_id, session_id,
            authentication_class, action, target_kind, target_id, outcome,
            request_id, correlation_id, metadata, channel, client_name,
            mcp_credential_id, mcp_oauth_grant_id, external_agent_connection_id,
            via_credential_id, requested_by_account_id, run_id
        ) VALUES (
            $1, $2, $3, $4, $5, $6, $7, $8, $9, 'succeeded',
            $10, $11, $12, $13, $14, $15, $16, $17, $18, $19, $20
        )
        "#,
    )
    .bind(Uuid::now_v7())
    .bind(ctx.caller.account_id)
    .bind(ctx.space_id)
    .bind(ctx.workspace_id)
    .bind(columns.session_id)
    .bind(columns.authentication_class)
    .bind(action)
    .bind(target_kind)
    .bind(target_id)
    .bind(ctx.request_id.as_deref())
    .bind(
        ctx.trace_id
            .as_deref()
            .map(|trace| trace.chars().take(128).collect::<String>()),
    )
    .bind(metadata)
    .bind(columns.channel)
    .bind(client_name)
    .bind(columns.credential_id)
    .bind(columns.oauth_grant_id)
    .bind(columns.connection_id)
    .bind(ctx.caller.credential_id)
    .bind(ctx.caller.requested_by)
    .bind(ctx.caller.run_id)
    .execute(connection)
    .await?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The mistake a1e5e72b fixed, whoever makes it next: a secret among
    /// an answer's fields is kept out of what a retry replays, listed or
    /// not, and a person's own field names further in are replayed whole.
    #[test]
    fn a_secret_is_never_kept_for_a_retry() {
        let body = serde_json::json!({
            "ok": true,
            "value": {
                "id": "c1",
                "webhookSecret": "whsec_1",
                "joinUrl": "https://example.test/join/abc",
                "hasSecret": true,
                "inputTokens": 12,
                "fields": { "apiKeyStatus": "rotation due", "Password hint": "the usual" },
            }
        });
        let (stored, unlisted) = kept_for_a_retry(&body, &["joinUrl"]);
        assert_eq!(
            stored,
            serde_json::json!({
                "ok": true,
                "value": {
                    "id": "c1",
                    "webhookSecret": null,
                    "joinUrl": null,
                    "hasSecret": true,
                    "inputTokens": 12,
                    "fields": { "apiKeyStatus": "rotation due", "Password hint": "the usual" },
                }
            })
        );
        assert_eq!(unlisted, ["webhookSecret"]);
        let (listed, unlisted) = kept_for_a_retry(&body, &["joinUrl", "webhookSecret"]);
        assert_eq!(listed, stored);
        assert!(unlisted.is_empty(), "{unlisted:?}");
    }

    #[test]
    fn a_decode_error_names_its_field() {
        #[derive(serde::Deserialize, Debug)]
        #[allow(dead_code)]
        struct Input {
            title: String,
            #[serde(default)]
            limit: Option<u16>,
        }
        let decode = |value: serde_json::Value| serde_path_to_error::deserialize::<_, Input>(value);
        let error = decode(serde_json::json!({})).expect_err("missing");
        match decode_error(&error) {
            OpError::Invalid { field, message } => {
                assert_eq!(field, "title");
                assert_eq!(message, "`title` is required.");
            }
            other => panic!("{other:?}"),
        }
        // A wrong type names the argument it sat in, and no Rust type.
        let error = decode(serde_json::json!({"title": "A", "limit": "ten"})).expect_err("type");
        match decode_error(&error) {
            OpError::Invalid { field, message } => {
                assert_eq!(field, "limit");
                assert!(!message.contains("u16"), "{message}");
                assert!(message.contains("whole number"), "{message}");
            }
            other => panic!("{other:?}"),
        }
    }
}
