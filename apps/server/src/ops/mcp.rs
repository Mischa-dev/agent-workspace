//! The MCP edge: every operation in the registry is a tool of the same
//! name, and the server has no other tools.
//!
//! A tool's input is the operation's input plus three arguments the edge
//! reads itself: `workspace` (an id or slug, needed by a credential that
//! reaches more than one workspace when the target doesn't say which),
//! `clientRequestId` for a write and `preview` where the operation has one.
//! Its output is the envelope (`ops::envelope`). The alias path
//! `/api/v1/w/{workspace}/mcp` names the workspace too; a call whose
//! argument disagrees with it is refused.

use rmcp::model::{CallToolResult, JsonObject, Tool, ToolAnnotations};
use serde_json::{Value, json};
use uuid::Uuid;

use super::{
    Caller, DispatchRequest, Edge, OpError, OpKind, OpMeta, dispatch::dispatch, registry, target,
};
use crate::{
    AppState,
    mcp::McpPrincipal,
    modules::ModuleSet,
    policy::{AgentLimits, PermissionSet},
};

/// The workspace an MCP request's alias path named, left on the request by
/// `authenticate_mcp`.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct AliasWorkspace(pub Uuid);

/// The caller behind an MCP or public API credential: a person's app is held
/// to their agent limits.
pub async fn caller_of(state: &AppState, principal: &McpPrincipal) -> Result<Caller, OpError> {
    let limits = limits_of(state, principal).await?;
    let acting = crate::mcp::acting_of(state, principal)
        .await
        .map_err(|error| OpError::logged("authenticate", &error))?;
    let mut caller = Caller::of_principal(principal, limits);
    caller.requested_by = acting.requested_by;
    caller.run_id = acting.run;
    Ok(caller)
}

async fn limits_of(
    state: &AppState,
    principal: &McpPrincipal,
) -> Result<Option<AgentLimits>, OpError> {
    crate::mcp::caller_reach(state, principal)
        .await
        .map(|(_, limits)| limits)
        .map_err(|error| OpError::logged("authenticate", &error))
}

/// The end of a write's tool description (R52). The v2 reference leaves it
/// out, since its introduction says it once for every operation.
pub const RETRY_NOTE: &str = " Send a clientRequestId to make a retry safe; without one the \
     change runs once and is not retry-safe (replaySafe: false).";

/// What a tool's description ends with: the permission it needs, and for a
/// write, what makes a retry safe (R52).
fn needs(meta: &OpMeta) -> String {
    let mut text = match meta.permission {
        Some(permission) => format!(
            "{} Needs \"{}\" where it acts.",
            meta.description,
            permission.info().label
        ),
        None => match meta.needs_somewhere {
            Some(permission) => format!(
                "{} Needs \"{}\" somewhere you belong.",
                meta.description,
                permission.info().label
            ),
            None => meta.description.to_owned(),
        },
    };
    if meta.long {
        text.push_str(
            " A big call runs in the background: it answers started with a jobId, and job_get \
             gives the answer once it is done.",
        );
    }
    if meta.kind.writes() && meta.idempotency != super::Idempotency::None {
        text.push_str(RETRY_NOTE);
    }
    text
}

/// The tool for an operation.
pub fn tool_of(meta: &OpMeta) -> Tool {
    let mut input = (meta.input_schema)();
    if let Some(properties) = input.as_object_mut().and_then(|object| {
        object
            .entry("properties")
            .or_insert_with(|| json!({}))
            .as_object_mut()
    }) {
        properties.insert(
            "workspace".into(),
            json!({
                "type": "string",
                "description": "The workspace to act in, by id or slug. Needed only when you reach more than one and the target doesn't say which.",
            }),
        );
        properties.insert("context".into(), crate::replies::asker::schema());
        if meta.kind.writes() {
            properties.insert(
                "clientRequestId".into(),
                json!({
                    "type": "string",
                    "description": "Your id for this change (1 to 128 letters, digits, '-', '_' or '.'), kept the same when you retry it: a retry with the same id is answered once. Without one the change runs once and a retry runs it again.",
                }),
            );
        }
        if meta.preview {
            properties.insert(
                "preview".into(),
                json!({
                    "type": "boolean",
                    "description": "Show what would happen without changing anything.",
                }),
            );
        }
    }
    let input = match input {
        Value::Object(object) => object,
        _ => JsonObject::new(),
    };
    let output = match super::envelope::schema((meta.output_schema)(), meta.long) {
        Value::Object(object) => object,
        _ => JsonObject::new(),
    };
    let reads = matches!(meta.kind, OpKind::Describe | OpKind::Query);
    let annotations = ToolAnnotations::with_title(meta.title)
        .read_only(reads)
        .destructive(meta.destructive)
        .idempotent(reads || meta.idempotency != super::Idempotency::None)
        .open_world(false);
    Tool::new(meta.name, needs(meta), input)
        .with_title(meta.title)
        .with_raw_output_schema(output.into())
        .with_annotations(annotations)
}

/// Every operation's tool.
pub fn tools() -> Vec<Tool> {
    registry()
        .entries()
        .map(|entry| tool_of(&entry.meta))
        .collect()
}

/// Whether an operation shows in a caller's tool list: they could call it
/// somewhere, by their credential, their roles and the modules on for them.
pub fn listed(
    meta: &OpMeta,
    caller: &McpPrincipal,
    reach: PermissionSet,
    modules: ModuleSet,
) -> bool {
    if meta.kind.writes() && !caller.can_write() {
        return false;
    }
    if meta
        .permission
        .or(meta.needs_somewhere)
        .is_some_and(|permission| !reach.contains(permission))
    {
        return false;
    }
    let switchable =
        crate::modules::manifest::get(meta.module).is_some_and(|module| module.switchable);
    // An operation another module also serves (threads in DMs and groups)
    // is listed wherever either is on, as the call is allowed.
    !switchable
        || modules.contains(meta.module)
        || crate::modules::registry::Registry::global()
            .also_serving(meta.name)
            .any(|also| modules.contains(also))
}

/// Whether `name` is an operation's tool, or a retired old name for one
/// (`retired`), which answers what to use instead.
pub fn is_operation(name: &str) -> bool {
    registry().contains(name) || super::retired::find(name).is_some()
}

/// Run an operation's tool for an MCP caller (`Edge::Mcp`), or for a caller
/// of the older direct tool path (the public API's v1 route, automations)
/// with that edge.
pub async fn call(
    state: &AppState,
    principal: &McpPrincipal,
    alias: Option<AliasWorkspace>,
    edge: Edge,
    trace_id: Option<String>,
    name: &str,
    arguments: Option<JsonObject>,
) -> CallToolResult {
    // A retired old name says what to use instead (K2.23).
    if let Some(old) = super::retired::find(name) {
        return CallToolResult::structured(old.refusal());
    }
    let answer = match request(state, principal, alias, edge, trace_id, arguments).await {
        Ok((request, input)) => dispatch(state, request, name, input).await,
        Err(error) => super::dispatch::Answer::error(&error),
    };
    shown(answer)
}

/// An answer as a tool result: the envelope, then any pictures it shows
/// (`OpCall::show`), each as an image an agent can look at.
fn shown(answer: super::dispatch::Answer) -> CallToolResult {
    use base64::Engine as _;
    if answer.pictures.is_empty() {
        return CallToolResult::structured(answer.body);
    }
    let mut content = answer
        .pictures
        .into_iter()
        .map(|picture| {
            rmcp::model::ContentBlock::image(
                base64::engine::general_purpose::STANDARD.encode(picture.bytes),
                picture.content_type,
            )
        })
        .collect::<Vec<_>>();
    // The words come first: they say what the pictures are.
    content.insert(0, rmcp::model::ContentBlock::text(answer.body.to_string()));
    let mut result = CallToolResult::success(content);
    result.structured_content = Some(answer.body);
    result
}

/// The MCP task handle for a long call answered `started` (K2.21): its id
/// is the job id `job_get` and `tasks/get` take.
pub fn task_handle(result: &CallToolResult) -> Option<rmcp::model::CreateTaskResult> {
    let envelope = result.structured_content.as_ref()?;
    if envelope["outcome"] != "started" {
        return None;
    }
    let id = envelope["value"]["jobId"].as_str()?;
    let created = envelope["value"]["createdAt"].as_str()?;
    Some(rmcp::model::CreateTaskResult::new(
        rmcp::model::Task::new(id, rmcp::model::TaskStatus::Working, created, created)
            .with_ttl_ms(super::long::KEEP_MS)
            .with_poll_interval_ms(super::long::POLL_INTERVAL_MS),
    ))
}

async fn request(
    state: &AppState,
    principal: &McpPrincipal,
    alias: Option<AliasWorkspace>,
    edge: Edge,
    trace_id: Option<String>,
    arguments: Option<JsonObject>,
) -> Result<(DispatchRequest, Value), OpError> {
    let mut arguments = arguments.unwrap_or_default();
    let named = match arguments.remove("workspace") {
        None | Some(Value::Null) => None,
        Some(Value::String(text)) => {
            let mut connection = crate::db::scoped_tx(&state.pool)
                .await
                .map_err(|error| OpError::logged("workspace", &error.into()))?;
            Some(target::workspace_named(&mut connection, &text).await?)
        }
        Some(Value::Bool(_)) => {
            return Err(OpError::invalid(
                "workspace",
                "workspace is a workspace's id or slug; for the whole workspace, say \
                 wholeWorkspace: true.",
            ));
        }
        Some(_) => {
            return Err(OpError::invalid(
                "workspace",
                "workspace is a workspace's id or slug.",
            ));
        }
    };
    let workspace = match (alias, named) {
        (Some(AliasWorkspace(path)), Some(named)) if path != named => {
            return Err(OpError::invalid(
                "workspace",
                "The workspace in the address and the workspace argument disagree.",
            ));
        }
        (Some(AliasWorkspace(path)), _) => Some(path),
        (None, named) => named,
    };
    let request_id = match arguments.remove("clientRequestId") {
        None | Some(Value::Null) => None,
        Some(Value::String(text)) => Some(text),
        Some(_) => {
            return Err(OpError::invalid(
                "clientRequestId",
                "clientRequestId is a string.",
            ));
        }
    };
    let preview = matches!(arguments.remove("preview"), Some(Value::Bool(true)));
    let caller = caller_of(state, principal).await?;
    // A host's run credential lives only as long as its run, so a long call
    // through it runs at once rather than as a task that could outlive it.
    let defer_long = matches!(edge, Edge::Mcp { .. }) && !caller.for_run;
    Ok((
        DispatchRequest {
            caller,
            edge,
            trace_id,
            workspace,
            on_screen: None,
            request_id,
            // Agents were never required to send one: without it a write
            // runs once and says it isn't retry-safe (R52).
            unkeyed: super::Unkeyed::RunOnce,
            preview,
            // MCP clients follow a long call (`tasks/get`, `job_get`); the
            // older direct path and automations wait for it.
            defer_long,
        },
        Value::Object(arguments),
    ))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_operations_tool_says_what_it_answers() {
        for entry in registry().entries() {
            let tool = tool_of(&entry.meta);
            assert!(tool.output_schema.is_some(), "{}", entry.meta.name);
        }
    }
}
