//! The tool list a connection is sent (AWD-227).
//!
//! There are several hundred tools, and a client that puts its whole list
//! in front of a model can't hold them: some refuse a list that long, and
//! the rest lose most of their room to it. So `tools/list` sends the tools
//! most work needs ([`CORE`]) and two more: `tool_search` finds any other
//! tool the caller can use, with its arguments, and `tool_run` runs it.
//! Nothing is taken away: every tool is still called by its own name by a
//! client that can, and a connection that wants the whole list asks for it
//! by adding `?tools=all` to the server's address. One that knows exactly
//! which tools it works with names them, `?tools=task_list,page_get`, and
//! is sent those alone.
//!
//! Both tools belong to the list, not to the app: `tool_search` reads only
//! the caller's own tool list, and `tool_run` is rewritten into the call it
//! names before anything else looks at it ([`unwrap_run`]), so that call is
//! scoped, checked, counted and answered exactly as if made directly.

use rmcp::model::{CallToolResult, JsonObject, Tool, ToolAnnotations};
use serde::Deserialize;
use serde_json::{Value, json};

/// The tools every connection is sent unless it asks for all of them:
/// finding out what needs you, tasks, conversations, answering people,
/// pages, and the few things around them. A name here is still sent only
/// to a caller whose roles and modules allow it.
pub(super) const CORE: &[&str] = &[
    // What needs you, and where you are.
    "briefing_get",
    "inbox_list",
    "notification_list",
    "notification_update",
    "event_list",
    "space_list",
    "space_overview_get",
    "permissions_get",
    "skill_get",
    "people_search",
    "agent_list",
    "workspace_search",
    "thing_get",
    // Tasks.
    "task_list",
    "task_ready_list",
    "task_get",
    "task_create",
    "task_update",
    "task_claim",
    "task_claim_next",
    "task_release",
    "task_finish",
    "task_comment_create",
    "task_criteria_update",
    // Conversations.
    "conversation_list",
    "conversation_get",
    "conversation_start",
    "conversation_mark_read",
    "message_list",
    "message_send",
    "message_update",
    "message_react",
    "thread_start",
    "thread_update",
    // Answering people, and asking them.
    "reply_claim",
    "reply_send",
    "reply_progress_report",
    "reply_pass",
    "reply_release",
    "request_create",
    // Pages, decisions and files.
    "doc_list",
    "page_list",
    "page_get",
    "page_create",
    "page_update",
    "page_blocks_get",
    "page_update_blocks",
    "page_comment_list",
    "page_comment_create",
    "decision_record",
    "memory_page_get",
    "memory_page_set",
    "file_upload",
    "file_get",
    // Something to look at or use, not only read.
    "artifact_create",
];

/// Arguments of a core tool whose shape is long and seldom needed: the
/// tool, the argument, and the line the short list says instead.
/// `tool_search` still shows the whole of it.
const BRIEF: &[(&str, &str, &str)] = &[
    (
        "artifact_create",
        "manifest",
        "Only for a page that reads sheet ranges, holds polls, collects responses or keeps \
         viewers' state: what it declares. tool_search with names: [\"artifact_create\"] shows \
         its shape.",
    ),
    (
        "artifact_create",
        "template",
        "Instead of files: {key, inputs}, from artifact_template_list (a poll, a form, \
         comparing options, a what-if over a sheet).",
    ),
    (
        "artifact_create",
        "source",
        "For a preview of code: {repositoryId, commit, label}, the exact commit it shows.",
    ),
];

/// Finds tools that aren't in the list.
pub(super) const FIND: &str = "tool_search";
/// Runs a tool by name.
pub(super) const RUN: &str = "tool_run";

/// How many matches a search answers with unless asked, and at most.
const DEFAULT_MATCHES: usize = 8;
const MOST_MATCHES: usize = 25;
/// How many of the best matches come with their whole argument schemas.
const FULL_MATCHES: usize = 3;
/// How many names one search describes.
const MOST_NAMES: usize = 25;

/// Which tools a connection's address asks to be sent.
#[derive(Debug, Eq, PartialEq)]
pub(super) enum Asked {
    /// Nothing said: the core list and the two tools that reach the rest.
    Core,
    /// `tools=all`: every tool.
    All,
    /// `tools=task_list,page_get`: these, and only these. For a client
    /// that knows its working set (the built-in assistant), so it isn't
    /// sent several hundred descriptions to pick a dozen from.
    Named(Vec<String>),
}

/// Reads `tools` from the query of the address a connection calls.
/// Anything that isn't `all` or a list of tool names is the core list.
pub(super) fn asked(query: Option<&str>) -> Asked {
    let Some(value) = query.and_then(|query| {
        url::form_urlencoded::parse(query.as_bytes())
            .find(|(name, _)| name == "tools")
            .map(|(_, value)| value.into_owned())
    }) else {
        return Asked::Core;
    };
    if value.eq_ignore_ascii_case("all") {
        return Asked::All;
    }
    let names: Vec<String> = value
        .split(',')
        .map(str::trim)
        .filter(|name| !name.is_empty())
        .map(str::to_owned)
        .collect();
    let named = !names.is_empty()
        && names.iter().all(|name| {
            name.contains('_')
                && name
                    .bytes()
                    .all(|byte| byte.is_ascii_lowercase() || byte.is_ascii_digit() || byte == b'_')
        });
    if named {
        Asked::Named(names)
    } else {
        Asked::Core
    }
}

/// The list a connection is sent, out of every tool its caller can use.
/// Asking for tools by name gives no more than the caller could use
/// anyway: a name they can't use is simply not there.
pub(super) fn list_for(tools: Vec<Tool>, asked: &Asked) -> Vec<Tool> {
    match asked {
        Asked::Core => core(tools),
        Asked::All => tools,
        Asked::Named(names) => tools
            .into_iter()
            .filter(|tool| names.iter().any(|name| name == tool.name.as_ref()))
            .collect(),
    }
}

/// The list a connection is sent by default, out of every tool its caller
/// can use: the core ones, without their result schemas (a client checks a
/// result against one only when it is sent, and they are half the list's
/// size) and with `context` in a line, then the two that reach the rest.
fn core(tools: Vec<Tool>) -> Vec<Tool> {
    tools
        .into_iter()
        .filter(|tool| CORE.contains(&tool.name.as_ref()))
        .map(|mut tool| {
            tool.output_schema = None;
            // `context` is on every tool; here it is said once, briefly.
            if let Some(context) = std::sync::Arc::make_mut(&mut tool.input_schema)
                .get_mut("properties")
                .and_then(|properties| properties.get_mut("context"))
            {
                *context = json!({
                    "type": "object",
                    "description": "When you act because someone asked: {replyRequestId}, {runId} or {eventId}, one of them.",
                });
            }
            for (_, argument, said) in BRIEF.iter().filter(|(name, ..)| *name == tool.name) {
                shorten(
                    std::sync::Arc::make_mut(&mut tool.input_schema),
                    argument,
                    said,
                );
            }
            tool
        })
        .chain([find_tool(), run_tool()])
        .collect()
}

/// Says one argument of a tool in a line instead of its whole shape, and
/// drops the definitions nothing else in the schema uses.
fn shorten(schema: &mut JsonObject, argument: &str, said: &str) {
    if let Some(shape) = schema
        .get_mut("properties")
        .and_then(|properties| properties.get_mut(argument))
    {
        *shape = json!({ "type": ["object", "null"], "description": said });
    }
    loop {
        let whole = Value::Object(schema.clone()).to_string();
        let Some(Value::Object(definitions)) = schema.get_mut("$defs") else {
            return;
        };
        let before = definitions.len();
        definitions.retain(|name, _| whole.contains(&format!("\"#/$defs/{name}\"")));
        if definitions.len() == before {
            return;
        }
    }
}

fn object(value: Value) -> JsonObject {
    match value {
        Value::Object(object) => object,
        _ => JsonObject::new(),
    }
}

fn find_tool() -> Tool {
    Tool::new(
        FIND,
        "Find a tool that isn't in your list. Your list holds the tools most work needs; \
         there are several hundred more (artifacts, sheets, collections, automations, roles, \
         runs, whiteboards, settings and so on). query finds them by words: the best three come with \
         their arguments, the rest with their argument names (`*` required); names describes \
         the ones you name in full; group lists a group's tools, \
         a line each; with no arguments it lists the groups. Run what you find with tool_run.",
        object(json!({
            "type": "object",
            "properties": {
                "query": {
                    "type": "string",
                    "description": "Words for what you want to do, such as \"sheet rows\" or \"invite someone\".",
                },
                "names": {
                    "type": "array",
                    "items": { "type": "string" },
                    "description": "Tool names to describe, each with its arguments (up to 25).",
                },
                "group": {
                    "type": "string",
                    "description": "Only this group, by the name the group list gives.",
                },
                "limit": {
                    "type": "integer",
                    "minimum": 1,
                    "description": "How many matches for query (default 8, at most 25).",
                },
                "cursor": {
                    "type": "string",
                    "description": "The nextCursor of an earlier answer, for the matches after it.",
                },
            },
            "additionalProperties": false,
        })),
    )
    .with_title("Find a tool")
    .with_annotations(
        ToolAnnotations::with_title("Find a tool")
            .read_only(true)
            .destructive(false)
            .idempotent(true)
            .open_world(false),
    )
}

fn run_tool() -> Tool {
    Tool::new(
        RUN,
        "Run any tool by its name: the same call, checks and answer as calling it directly. \
         Use it for a tool that isn't in your list, with the arguments tool_search showed.",
        object(json!({
            "type": "object",
            "properties": {
                "name": {
                    "type": "string",
                    "description": "The tool's name, such as sheet_get.",
                },
                "arguments": {
                    "type": "object",
                    "description": "The tool's own arguments.",
                    "additionalProperties": true,
                },
            },
            "required": ["name"],
            "additionalProperties": false,
        })),
    )
    .with_title("Run a tool")
    .with_annotations(
        // It can run a tool that changes or deletes things.
        ToolAnnotations::with_title("Run a tool")
            .read_only(false)
            .destructive(true)
            .idempotent(false)
            .open_world(false),
    )
}

/// A `tools/call` of `tool_run`, rewritten in place into the call it names.
/// Says whether it rewrote one. A `tool_run` that doesn't name a tool (or
/// names itself) is left as it is, for [`run_refused`] to answer.
pub(super) fn unwrap_run(body: &mut Value) -> bool {
    if body.get("method").and_then(Value::as_str) != Some("tools/call")
        || body.pointer("/params/name").and_then(Value::as_str) != Some(RUN)
    {
        return false;
    }
    let Some(name) = body
        .pointer("/params/arguments/name")
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|name| !name.is_empty() && *name != RUN)
        .map(str::to_owned)
    else {
        return false;
    };
    // Anything beside `name` and `arguments` (a `preview` or a
    // `clientRequestId` put on the wrapper) would be dropped and the tool
    // run without it, a preview as the real write: left for `run_refused`.
    if misplaced(body.pointer("/params/arguments").and_then(Value::as_object)).is_some() {
        return false;
    }
    let arguments = match body
        .pointer_mut("/params/arguments/arguments")
        .map(Value::take)
    {
        None | Some(Value::Null) => Value::Object(JsonObject::new()),
        Some(arguments @ Value::Object(_)) => arguments,
        // Not an object: left for `run_refused`.
        Some(other) => {
            body["params"]["arguments"]["arguments"] = other;
            return false;
        }
    };
    body["params"]["name"] = name.into();
    body["params"]["arguments"] = arguments;
    true
}

/// After [`unwrap_run`], the `Mcp-Name` header a client sends on the
/// stateless revision names the tool the body now calls, as the transport
/// checks it against the body. A request without the header (the older
/// revisions) is left without it.
pub(super) fn rename_header(headers: &mut http::HeaderMap, body: &Value) {
    const MCP_NAME: &str = "mcp-name";
    if !headers.contains_key(MCP_NAME) {
        return;
    }
    let Some(name) = body.pointer("/params/name").and_then(Value::as_str) else {
        return;
    };
    // Tool names are plain tokens; anything else isn't one of ours and is
    // answered as an unknown tool once the header matches.
    match http::HeaderValue::from_str(name) {
        Ok(value) => {
            headers.insert(MCP_NAME, value);
        }
        Err(_) => {
            headers.remove(MCP_NAME);
        }
    }
}

/// The first field of a `tool_run` call that is neither of its own two.
fn misplaced(wrapper: Option<&JsonObject>) -> Option<&str> {
    wrapper?
        .keys()
        .map(String::as_str)
        .find(|key| !matches!(*key, "name" | "arguments"))
}

/// What a `tool_run` that couldn't be rewritten is told.
pub(super) fn run_refused(arguments: Option<&JsonObject>) -> CallToolResult {
    let named = arguments
        .and_then(|arguments| arguments.get("name"))
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|name| !name.is_empty());
    let (field, message) = match named {
        None => (
            "name",
            "`name` is required: the name of the tool to run, such as sheet_get.".to_owned(),
        ),
        Some(RUN) => (
            "name",
            "tool_run runs another tool: name the tool itself.".to_owned(),
        ),
        Some(_) => match misplaced(arguments) {
            Some(field) => (
                field,
                format!("`{field}` is the tool's own: put it inside `arguments`."),
            ),
            None => (
                "arguments",
                "`arguments` should be an object holding the tool's own arguments.".to_owned(),
            ),
        },
    };
    CallToolResult::structured(json!({
        "outcome": "invalid_request",
        "field": field,
        "message": message,
        "retryCategory": "fix_input",
    }))
}

#[derive(Debug, Default, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct FindArguments {
    query: Option<String>,
    names: Option<Vec<String>>,
    group: Option<String>,
    limit: Option<usize>,
    cursor: Option<String>,
}

fn invalid(field: &str, message: impl Into<String>) -> CallToolResult {
    CallToolResult::structured(json!({
        "outcome": "invalid_request",
        "field": field,
        "message": message.into(),
        "retryCategory": "fix_input",
    }))
}

fn title_of(tool: &Tool) -> &str {
    tool.title
        .as_deref()
        .or_else(|| {
            tool.annotations
                .as_ref()
                .and_then(|annotations| annotations.title.as_deref())
        })
        .unwrap_or_default()
}

/// The two arguments every tool takes, left out of a signature.
const EVERY_TOOL_TAKES: [&str; 2] = ["context", "workspace"];

/// A tool's arguments in a line: their names, the required ones marked
/// with `*`. The two every tool takes are left out.
fn signature(tool: &Tool) -> String {
    let required = tool
        .input_schema
        .get("required")
        .and_then(Value::as_array)
        .map(|names| names.iter().filter_map(Value::as_str).collect::<Vec<_>>())
        .unwrap_or_default();
    tool.input_schema
        .get("properties")
        .and_then(Value::as_object)
        .map(|properties| {
            properties
                .keys()
                .filter(|name| !EVERY_TOOL_TAKES.contains(&name.as_str()))
                .map(|name| {
                    if required.contains(&name.as_str()) {
                        format!("{name}*")
                    } else {
                        name.clone()
                    }
                })
                .collect::<Vec<_>>()
                .join(", ")
        })
        .unwrap_or_default()
}

/// One tool in an answer: a line about it, and with `arguments` its input
/// schema, so it can be run from the answer alone.
fn found(tool: &Tool, arguments: bool) -> Value {
    let mut entry = json!({
        "name": tool.name,
        "title": title_of(tool),
        "group": crate::public_api::tag_for(&tool.name),
        "description": tool.description.as_deref().unwrap_or_default(),
        // Whether it is in the short list too, and so callable by name.
        "inList": CORE.contains(&tool.name.as_ref()),
    });
    if arguments {
        entry["arguments"] = Value::Object((*tool.input_schema).clone());
    }
    entry
}

/// Answers `tool_search` over `tools`, every tool the caller can use.
pub(super) fn search(tools: &[Tool], arguments: Option<JsonObject>) -> CallToolResult {
    let arguments = match serde_path_to_error::deserialize::<_, FindArguments>(Value::Object(
        arguments.unwrap_or_default(),
    )) {
        Ok(arguments) => arguments,
        Err(error) => {
            let path = error.path().to_string();
            let (field, message) =
                crate::ops::decode_words::plain(&error.inner().to_string(), Some(&path));
            return invalid(field.as_deref().unwrap_or("input"), message);
        }
    };
    let group = arguments
        .group
        .as_deref()
        .map(str::trim)
        .filter(|group| !group.is_empty());
    let in_group = |tool: &&Tool| {
        group.is_none_or(|group| crate::public_api::tag_for(&tool.name).eq_ignore_ascii_case(group))
    };
    if let Some(group) = group
        && !tools.iter().any(|tool| in_group(&tool))
    {
        return invalid(
            "group",
            format!(
                "There's no group called \"{group}\". The groups are: {}.",
                groups(tools)
                    .iter()
                    .filter_map(|group| group["group"].as_str())
                    .collect::<Vec<_>>()
                    .join(", ")
            ),
        );
    }

    // The ones named, each with its arguments.
    if let Some(names) = &arguments.names {
        if names.len() > MOST_NAMES {
            return invalid("names", format!("Name up to {MOST_NAMES} tools at a time."));
        }
        let mut described = Vec::new();
        let mut missing = Vec::new();
        for name in names {
            match tools.iter().find(|tool| tool.name == name.trim()) {
                Some(tool) => described.push(found(tool, true)),
                None => missing.push(json!({
                    "name": name,
                    "message": not_found(name.trim()),
                })),
            }
        }
        let mut value = json!({ "tools": described });
        if !missing.is_empty() {
            value["notFound"] = missing.into();
        }
        return CallToolResult::structured(json!({ "outcome": "ok", "value": value }));
    }

    let words = arguments
        .query
        .as_deref()
        .unwrap_or_default()
        .to_lowercase()
        .split(|letter: char| !letter.is_alphanumeric())
        .filter(|word| !word.is_empty())
        .map(str::to_owned)
        .collect::<Vec<_>>();
    if words.is_empty() {
        return CallToolResult::structured(json!({
            "outcome": "ok",
            "value": match group {
                // A group's tools, a line each.
                Some(_) => json!({
                    "tools": tools.iter().filter(in_group).map(|tool| found(tool, false)).collect::<Vec<_>>(),
                }),
                None => json!({ "groups": groups(tools) }),
            },
        }));
    }

    let limit = match arguments.limit {
        None => DEFAULT_MATCHES,
        Some(limit @ 1..=MOST_MATCHES) => limit,
        Some(_) => return invalid("limit", format!("Use a limit from 1 to {MOST_MATCHES}.")),
    };
    let offset = match arguments.cursor.as_deref().map(str::parse::<usize>) {
        None => 0,
        Some(Ok(offset)) => offset,
        Some(Err(_)) => return invalid("cursor", "Pass the nextCursor you were given."),
    };
    let mut matches = tools
        .iter()
        .filter(in_group)
        .filter_map(|tool| {
            let fit = score(tool, &words);
            (fit.words > 0).then_some((std::cmp::Reverse(fit), tool.name.as_ref(), tool))
        })
        .collect::<Vec<_>>();
    matches.sort_by(|one, other| (one.0, one.1).cmp(&(other.0, other.1)));
    // Tools that fit every word are the answer. When none does ("artifact
    // html page publish share"), the ones that fit the most words are, so a
    // search with a word too many still finds something.
    if matches
        .first()
        .is_some_and(|(fit, _, _)| fit.0.words == words.len())
    {
        matches.retain(|(fit, _, _)| fit.0.words == words.len());
    }
    let total = matches.len();
    // The best few with their whole argument schemas, the rest with their
    // argument names (AWD-234): `names` describes any of them in full.
    let page = matches
        .into_iter()
        .skip(offset)
        .take(limit)
        .enumerate()
        .map(|(rank, (_, _, tool))| {
            if offset + rank < FULL_MATCHES {
                found(tool, true)
            } else {
                let mut entry = found(tool, false);
                entry["takes"] = signature(tool).into();
                entry
            }
        })
        .collect::<Vec<_>>();
    let mut value = json!({ "tools": page });
    if offset + limit < total {
        value["nextCursor"] = (offset + limit).to_string().into();
    }
    if total == 0 {
        value["message"] =
            "Nothing matched. Try other words, or call tool_search with no arguments for the groups."
                .into();
    }
    CallToolResult::structured(json!({ "outcome": "ok", "value": value }))
}

/// Why a named tool isn't among the caller's: there is one and they may
/// not use it, or there is none (and the nearest names are given).
fn not_found(name: &str) -> String {
    if crate::ops::mcp::is_operation(name) {
        format!(
            "`{name}` isn't yours to use: your roles don't allow it where you work, or its \
             module is off. permissions_get says what you may do."
        )
    } else {
        super::no_such_tool(name)
    }
}

/// How well a tool fits a search: how many of its words it has, then how
/// prominently.
#[derive(Clone, Copy, Debug, Default, Eq, Ord, PartialEq, PartialOrd)]
struct Fit {
    words: usize,
    points: usize,
}

/// How well a tool fits the words asked for: a word in its name counts
/// most, then its title, then its description.
fn score(tool: &Tool, words: &[String]) -> Fit {
    let name = tool.name.to_lowercase();
    let name_words = name.split('_').collect::<Vec<_>>();
    let title = title_of(tool).to_lowercase();
    let description = tool
        .description
        .as_deref()
        .unwrap_or_default()
        .to_lowercase();
    let mut fit = Fit::default();
    for word in words {
        // "rows" finds "row", "tasks" finds "task".
        let stem = word.strip_suffix('s').filter(|stem| stem.len() > 2);
        let has = |text: &str| {
            text.contains(word.as_str()) || stem.is_some_and(|stem| text.contains(stem))
        };
        let in_name = name_words
            .iter()
            .any(|part| part == word || stem.is_some_and(|stem| *part == stem));
        let points = if in_name {
            8
        } else if has(&name) {
            5
        } else if has(&title) {
            3
        } else if has(&description) {
            1
        } else {
            continue;
        };
        fit.words += 1;
        fit.points += points;
    }
    fit
}

/// The groups among `tools`, with how many tools each holds.
fn groups(tools: &[Tool]) -> Vec<Value> {
    let mut counts = std::collections::BTreeMap::<&str, usize>::new();
    for tool in tools {
        *counts
            .entry(crate::public_api::tag_for(&tool.name))
            .or_default() += 1;
    }
    counts
        .into_iter()
        .map(|(group, tools)| json!({ "group": group, "tools": tools }))
        .collect()
}

#[cfg(test)]
mod tests {
    use serde_json::{Value, json};

    use super::*;

    fn listed() -> Vec<Tool> {
        crate::mcp::tool_catalog()
            .into_iter()
            .map(crate::mcp::slim_for_listing)
            .collect()
    }

    fn answer(arguments: Value) -> Value {
        let result = search(&listed(), arguments.as_object().cloned());
        result.structured_content.expect("structured")
    }

    #[test]
    fn every_core_tool_exists_once() {
        let names = crate::mcp::tool_catalog()
            .into_iter()
            .map(|tool| tool.name.to_string())
            .collect::<std::collections::BTreeSet<_>>();
        let mut seen = std::collections::BTreeSet::new();
        for name in CORE {
            assert!(
                names.contains(*name),
                "{name} is in the core list and isn't a tool"
            );
            assert!(seen.insert(name), "{name} is in the core list twice");
        }
        for name in [FIND, RUN] {
            assert!(
                !names.contains(name),
                "{name} is the list's own and can't be a tool's name"
            );
        }
    }

    /// The point of the short list is that it fits: in a client that refuses
    /// long lists, and in a model's context. Adding a tool to the core list,
    /// or arguments to one in it, spends this budget; raise it knowingly.
    #[test]
    fn the_core_list_stays_small() {
        let core = core(listed());
        assert!(core.len() <= 64, "{} tools", core.len());
        let bytes = serde_json::to_string(&core).expect("JSON").len();
        // `cargo test the_core_list_stays_small -- --nocapture` says what it is.
        println!("the core list: {} tools, {bytes} bytes", core.len());
        let mut sizes = core
            .iter()
            .map(|tool| (serde_json::to_string(tool).expect("JSON").len(), &tool.name))
            .collect::<Vec<_>>();
        sizes.sort_by(|one, other| other.cmp(one));
        println!("the largest: {:?}", &sizes[..sizes.len().min(8)]);
        assert!(bytes <= 132_000, "the core list is {bytes} bytes");
        assert!(core.iter().all(|tool| tool.output_schema.is_none()));
        // What is said briefly is an argument there is, and leaves no
        // definition behind that nothing uses.
        for (name, argument, _) in BRIEF {
            let whole = listed()
                .into_iter()
                .find(|tool| tool.name == *name)
                .expect("a tool");
            assert!(
                whole.input_schema["properties"].get(*argument).is_some(),
                "{name} takes no {argument}"
            );
        }
        let artifact = core
            .iter()
            .find(|tool| tool.name == "artifact_create")
            .expect("artifact_create");
        let text = serde_json::to_string(&artifact.input_schema).expect("JSON");
        assert!(!text.contains("ArtifactManifest"), "{text}");
        assert!(text.contains("ArtifactFileInput"), "{text}");
        let names = core
            .iter()
            .map(|tool| tool.name.as_ref())
            .collect::<Vec<_>>();
        assert!(names.contains(&FIND) && names.contains(&RUN), "{names:?}");
    }

    #[test]
    fn a_connection_asks_for_every_tool_in_its_address() {
        assert_eq!(asked(Some("tools=all")), Asked::All);
        assert_eq!(asked(Some("x=1&tools=ALL")), Asked::All);
        assert_eq!(asked(Some("tools=core")), Asked::Core);
        assert_eq!(asked(Some("tools=")), Asked::Core);
        assert_eq!(asked(Some("")), Asked::Core);
        assert_eq!(asked(None), Asked::Core);
    }

    #[test]
    fn a_connection_asks_for_tools_by_name_and_is_sent_only_those() {
        let by_name = asked(Some("tools=task_get,%20page_list,no_such_tool"));
        assert_eq!(
            by_name,
            Asked::Named(vec![
                "task_get".to_owned(),
                "page_list".to_owned(),
                "no_such_tool".to_owned()
            ])
        );
        let sent = list_for(listed(), &by_name);
        let mut names: Vec<&str> = sent.iter().map(|tool| tool.name.as_ref()).collect();
        names.sort_unstable();
        assert_eq!(
            names,
            ["page_list", "task_get"],
            "neither more nor the two helpers"
        );
        // Whole, as the full list shows them.
        let whole = listed();
        for tool in &sent {
            let same = whole.iter().find(|other| other.name == tool.name);
            assert_eq!(
                same.map(|other| &other.input_schema),
                Some(&tool.input_schema)
            );
        }
        // Something that isn't a list of tool names is the default list.
        assert_eq!(asked(Some("tools=Task%20Get")), Asked::Core);
        assert_eq!(asked(Some("tools=../all")), Asked::Core);
    }

    #[test]
    fn a_search_finds_tools_by_words_with_their_arguments() {
        let found = answer(json!({"query": "sheet rows"}));
        assert_eq!(found["outcome"], "ok", "{found}");
        let tools = found["value"]["tools"].as_array().expect("tools");
        assert!(
            !tools.is_empty() && tools.len() <= DEFAULT_MATCHES,
            "{found}"
        );
        assert_eq!(tools[0]["name"], "sheet_row_add", "{found}");
        assert_eq!(tools[0]["inList"], false);
        assert!(tools[0]["arguments"]["properties"].is_object(), "{found}");

        // Every word has to fit, and the rest of a long answer follows.
        let first = answer(json!({"query": "task", "limit": 3}));
        let cursor = first["value"]["nextCursor"].as_str().expect("more");
        let next = answer(json!({"query": "task", "limit": 3, "cursor": cursor}));
        assert_ne!(
            first["value"]["tools"][0]["name"],
            next["value"]["tools"][0]["name"]
        );
        // A word no tool has doesn't hide the ones the others fit.
        for query in [
            "artifact html page publish share",
            "make interactive html demo zzzz",
        ] {
            let found = answer(json!({ "query": query }));
            assert_eq!(
                found["value"]["tools"][0]["name"], "artifact_create",
                "{query}: {found}"
            );
        }
        let none = answer(json!({"query": "zzzz qqqq"}));
        assert_eq!(none["value"]["tools"], json!([]));
        assert!(none["value"]["message"].is_string());
    }

    #[test]
    fn a_search_lists_groups_a_group_and_named_tools() {
        let groups = answer(json!({}));
        let all = groups["value"]["groups"].as_array().expect("groups");
        assert!(
            all.iter().any(|group| group["group"] == "Tasks"),
            "{groups}"
        );

        let tasks = answer(json!({"group": "tasks"}));
        let tools = tasks["value"]["tools"].as_array().expect("tools");
        assert!(tools.iter().any(|tool| tool["name"] == "task_create_many"));
        // A group is a line each: no arguments.
        assert!(tools.iter().all(|tool| tool.get("arguments").is_none()));

        let named = answer(json!({"names": ["label_create", "labels_create"]}));
        assert_eq!(named["value"]["tools"][0]["name"], "label_create");
        assert!(named["value"]["tools"][0]["arguments"].is_object());
        assert_eq!(named["value"]["notFound"][0]["name"], "labels_create");
        assert!(
            named["value"]["notFound"][0]["message"]
                .as_str()
                .is_some_and(|message| message.contains("label_create")),
            "{named}"
        );
        // A tool there is, and the caller may not use.
        let few = listed()
            .into_iter()
            .filter(|tool| tool.name != "label_create")
            .collect::<Vec<_>>();
        let kept = search(
            &few,
            json!({"names": ["label_create"]}).as_object().cloned(),
        )
        .structured_content
        .expect("structured");
        assert!(
            kept["value"]["notFound"][0]["message"]
                .as_str()
                .is_some_and(|message| message.contains("roles")),
            "{kept}"
        );

        let wrong = answer(json!({"group": "Nope"}));
        assert_eq!(wrong["outcome"], "invalid_request");
        assert_eq!(wrong["field"], "group");
        let wrong = answer(json!({"limit": "many", "query": "task"}));
        assert_eq!(wrong["field"], "limit", "{wrong}");
    }

    #[test]
    fn the_name_header_follows_the_rewritten_call() {
        let mut body = json!({"method": "tools/call", "params": {
            "name": "tool_run", "arguments": {"name": "whiteboard_read", "arguments": {}}}});
        assert!(unwrap_run(&mut body));
        // The stateless revision names the tool in a header too.
        let mut headers = http::HeaderMap::new();
        headers.insert("mcp-name", http::HeaderValue::from_static("tool_run"));
        rename_header(&mut headers, &body);
        assert_eq!(headers["mcp-name"], "whiteboard_read");
        // Older revisions send none, and get none.
        let mut headers = http::HeaderMap::new();
        rename_header(&mut headers, &body);
        assert!(!headers.contains_key("mcp-name"));
    }

    #[test]
    fn a_run_is_rewritten_into_the_call_it_names() {
        let mut body = json!({
            "jsonrpc": "2.0", "id": 4, "method": "tools/call",
            "params": {
                "name": "tool_run",
                "arguments": {"name": "sheet_get", "arguments": {"sheetId": "abc"}},
                "_meta": {"progressToken": 1},
            },
        });
        assert!(unwrap_run(&mut body));
        assert_eq!(body["params"]["name"], "sheet_get");
        assert_eq!(body["params"]["arguments"], json!({"sheetId": "abc"}));
        assert_eq!(body["params"]["_meta"]["progressToken"], 1);
        assert_eq!(body["id"], 4);

        // No arguments is an empty object.
        let mut body = json!({"method": "tools/call", "params": {
            "name": "tool_run", "arguments": {"name": "briefing_get"}}});
        assert!(unwrap_run(&mut body));
        assert_eq!(body["params"]["arguments"], json!({}));

        // Any other call is left alone, and so is one that names nothing,
        // itself, or arguments that aren't an object.
        for mut body in [
            json!({"method": "tools/call", "params": {"name": "task_get", "arguments": {"name": "x"}}}),
            json!({"method": "tools/list"}),
            json!({"method": "tools/call", "params": {"name": "tool_run", "arguments": {}}}),
            json!({"method": "tools/call", "params": {"name": "tool_run", "arguments": {"name": "tool_run"}}}),
            json!({"method": "tools/call", "params": {"name": "tool_run", "arguments": {"name": "task_get", "arguments": "AWD-1"}}}),
        ] {
            let before = body.clone();
            assert!(!unwrap_run(&mut body));
            assert_eq!(body, before);
        }
        let refused = run_refused(json!({"name": "task_get", "arguments": "AWD-1"}).as_object());
        assert_eq!(
            refused.structured_content.expect("structured")["field"],
            "arguments"
        );
    }

    /// A `preview` beside the tool's arguments used to be dropped, and the
    /// write ran for real.
    #[test]
    fn a_run_with_the_tool_s_own_argument_on_the_wrapper_is_refused() {
        let wrapper = json!({
            "name": "task_create_many",
            "arguments": {"spaceId": "AWD", "tasks": [{"title": "One"}]},
            "preview": true,
        });
        let mut body = json!({"method": "tools/call", "params": {
            "name": "tool_run", "arguments": wrapper.clone()}});
        let before = body.clone();
        assert!(!unwrap_run(&mut body));
        assert_eq!(body, before);
        let refused = run_refused(wrapper.as_object())
            .structured_content
            .expect("structured");
        assert_eq!(refused["outcome"], "invalid_request");
        assert_eq!(refused["field"], "preview");
    }
}
