//! One vocabulary for agents (AWD-228). The server grew several names for
//! the same thing: a space is `projectId` in most tools and `spaceId` in
//! the newer ones, and a task is sometimes still a `workItemId`. Inside,
//! those names stay where they are (the web reads them, and the tables
//! behind them are renamed by K4.22). An agent sees one name for each,
//! everywhere it looks: in the tool list, `tool_search`, the tool reference,
//! the public API's document, what it sends and what it gets back.
//!
//! So this is the agent edge's dictionary, in one place:
//!
//! - [`tool`] writes a tool's schemas and description in the agents' words;
//! - [`incoming`] turns what an agent sent into the names the tool reads,
//!   and refuses the inside names, which no list shows, with the one to use;
//! - [`outgoing`] writes an answer in the agents' words.
//!
//! Text someone wrote is never touched: values under keys that hold
//! people's data (a record's fields, a message's content, a sheet's cells)
//! keep their keys as they are.

use std::{
    collections::{HashMap, HashSet},
    sync::OnceLock,
};

use rmcp::model::Tool;
use serde_json::{Map, Value};

/// Inside name, and the name agents see.
const RENAMED: &[(&str, &str)] = &[
    ("projectId", "spaceId"),
    ("projectIds", "spaceIds"),
    ("toProjectId", "toSpaceId"),
    ("workItemId", "taskId"),
    ("parentWorkItemId", "parentTaskId"),
];

/// Keys whose values are people's data, not the server's shapes.
const DATA_KEYS: &[&str] = &[
    "fields",
    "values",
    "cells",
    "rows",
    "row",
    "content",
    "nodes",
    "data",
    "elements",
    "scene",
    "input",
    "payload",
    "body",
    "text",
    // Caller-owned JSON kept as given (run settings, saved parameters,
    // packages, view configs, overrides): their names are theirs.
    "settings",
    "parameters",
    "package",
    "config",
    "overrides",
    "runDefaults",
    "metadata",
    "harness",
];

/// What an argument means when its tool says nothing of its own: the
/// names many tools share mean the same everywhere (AWD-228 3.10).
const SHARED_ARGUMENTS: &[(&str, &str)] = &[
    (
        "spaceId",
        "The space: its id, link or key (such as \"AWD\").",
    ),
    ("pageId", "The page's id or link."),
    ("conversationId", "The conversation's id or link."),
    ("threadId", "The thread's id or link."),
    ("runId", "The run's id or link."),
    ("whiteboardId", "The whiteboard's id or link."),
    ("decisionId", "The decision's id."),
    ("suggestionId", "The suggestion's id, from its list."),
    ("ruleId", "The automation rule's id (automation_list)."),
    ("moduleId", "The module's id (module_list)."),
    ("repositoryId", "The repository's id."),
    ("accountId", "The account's id."),
    ("fileId", "The file's id, from file_upload or file_list."),
    (
        "requestId",
        "The reply request's id, from briefing_get or inbox_list.",
    ),
    (
        "generation",
        "The generation reply_claim gave. Left out, your current claim's.",
    ),
    (
        "expectedVersion",
        "The version you last read. The change is refused if it changed since; read it again and retry.",
    ),
    (
        "clientRequestId",
        "Your id for this request, kept the same when you retry it.",
    ),
    (
        "cursor",
        "The nextCursor of the previous page, to read the next.",
    ),
    ("name", "Its name, as people see it."),
    ("title", "Its title."),
    ("description", "What it is for, in a sentence or two."),
    ("note", "A short note on why, kept with the change."),
    ("enabled", "true turns it on, false off."),
    ("icon", "An icon's name."),
    ("handle", "The @handle, without the @."),
];

fn agents_name(inside: &str) -> Option<&'static str> {
    RENAMED
        .iter()
        .find(|(from, _)| *from == inside)
        .map(|(_, to)| *to)
}

fn inside_name(agents: &str) -> Option<&'static str> {
    RENAMED
        .iter()
        .find(|(_, to)| *to == agents)
        .map(|(from, _)| *from)
}

/// Every property name anywhere in each tool's inside input schema.
fn inside_properties() -> &'static HashMap<String, HashSet<String>> {
    static NAMES: OnceLock<HashMap<String, HashSet<String>>> = OnceLock::new();
    NAMES.get_or_init(|| {
        super::McpServer::tools()
            .list_all()
            .into_iter()
            .chain(crate::ops::mcp::tools())
            .map(|tool| {
                let mut names = HashSet::new();
                collect_properties(&Value::Object((*tool.input_schema).clone()), &mut names);
                (tool.name.to_string(), names)
            })
            .collect()
    })
}

fn collect_properties(schema: &Value, names: &mut HashSet<String>) {
    match schema {
        Value::Object(object) => {
            for (key, value) in object {
                if key == "properties"
                    && let Some(properties) = value.as_object()
                {
                    names.extend(properties.keys().cloned());
                }
                if !matches!(key.as_str(), "const" | "default" | "enum" | "examples") {
                    collect_properties(value, names);
                }
            }
        }
        Value::Array(items) => items
            .iter()
            .for_each(|item| collect_properties(item, names)),
        _ => {}
    }
}

/// A tool as agents see it: its argument and result schemas and its
/// description in their words.
pub(crate) fn tool(mut tool: Tool) -> Tool {
    let mut input = Value::Object(std::sync::Arc::unwrap_or_clone(tool.input_schema));
    schema(&mut input);
    if let Some(Value::Object(properties)) = input.get_mut("properties") {
        for (name, property) in properties.iter_mut() {
            if let Value::Object(property) = property
                && !property.contains_key("description")
                && let Some((_, said)) = SHARED_ARGUMENTS.iter().find(|(shared, _)| shared == name)
            {
                property.insert("description".to_owned(), (*said).into());
            }
        }
    }
    tool.input_schema = std::sync::Arc::new(match input {
        Value::Object(input) => input,
        _ => Map::new(),
    });
    if let Some(output) = tool.output_schema.take() {
        let mut output = Value::Object(std::sync::Arc::unwrap_or_clone(output));
        schema(&mut output);
        if let Value::Object(output) = output {
            tool.output_schema = Some(std::sync::Arc::new(output));
        }
    }
    if let Some(description) = tool.description.as_mut()
        && let Some(written) = words(description)
    {
        *description = written.into();
    }
    tool
}

/// A schema in agents' words: property names, required names and
/// descriptions.
pub(crate) fn schema(value: &mut Value) {
    match value {
        Value::Object(object) => {
            if let Some(Value::Object(properties)) = object.get_mut("properties") {
                rename_keys(properties);
            }
            if let Some(Value::Array(required)) = object.get_mut("required") {
                for name in required.iter_mut() {
                    if let Some(to) = name.as_str().and_then(agents_name) {
                        *name = to.into();
                    }
                }
            }
            for (key, value) in object.iter_mut() {
                match value {
                    Value::String(text) if matches!(key.as_str(), "description" | "title") => {
                        if let Some(written) = words(text) {
                            *text = written;
                        }
                    }
                    other if !matches!(key.as_str(), "const" | "default" | "enum" | "examples") => {
                        schema(other)
                    }
                    _ => {}
                }
            }
        }
        Value::Array(items) => items.iter_mut().for_each(schema),
        _ => {}
    }
}

fn rename_keys(object: &mut Map<String, Value>) {
    let renames: Vec<(String, &str)> = object
        .keys()
        .filter_map(|key| agents_name(key).map(|to| (key.clone(), to)))
        .collect();
    for (from, to) in renames {
        if let Some(value) = object.remove(&from) {
            // Both names, saying the same: one is enough.
            match object.get(to) {
                Some(existing) if *existing != value => {
                    object.insert(from, value);
                }
                Some(_) => {}
                None => {
                    object.insert(to.to_owned(), value);
                }
            }
        }
    }
}

/// Inside argument names in a sentence (a description, a refusal's
/// message), in agents' words. `None` when nothing changed.
pub(crate) fn words(text: &str) -> Option<String> {
    if !RENAMED.iter().any(|(from, _)| text.contains(from)) {
        return None;
    }
    let mut out = String::with_capacity(text.len());
    let mut word = String::new();
    let flush = |word: &mut String, out: &mut String| {
        out.push_str(agents_name(word).unwrap_or(word));
        word.clear();
    };
    for character in text.chars() {
        if character.is_ascii_alphanumeric() || character == '_' {
            word.push(character);
        } else {
            flush(&mut word, &mut out);
            out.push(character);
        }
    }
    flush(&mut word, &mut out);
    (out != text).then_some(out)
}

/// An inside name an agent sent where the tool takes the agents' one.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct InsideName {
    pub(crate) say: &'static str,
}

impl InsideName {
    pub(crate) fn message(&self) -> String {
        // Not naming the older name: an answer is written in agents' words,
        // which would turn it into this one.
        format!("Send it as {}; the older name isn't taken.", self.say)
    }
}

/// Arguments an agent sent, in the names `tool` reads. An inside name sent
/// as it stands is refused (no list shows it), with the name to use.
pub(crate) fn incoming(tool: &str, arguments: &mut Value) -> Result<(), InsideName> {
    let Some(reads) = inside_properties().get(tool) else {
        return Ok(());
    };
    rename_incoming(reads, arguments)
}

fn rename_incoming(reads: &HashSet<String>, value: &mut Value) -> Result<(), InsideName> {
    match value {
        Value::Object(object) => {
            for (from, to) in RENAMED {
                // No list shows an inside name, so one sent is refused
                // even where the tool would take it under another name.
                if object.contains_key(*from) {
                    return Err(InsideName { say: to });
                }
                if reads.contains(*from)
                    && !reads.contains(*to)
                    && let Some(given) = object.remove(*to)
                {
                    object.insert((*from).to_owned(), given);
                }
            }
            for (key, value) in object.iter_mut() {
                if !DATA_KEYS.contains(&key.as_str()) {
                    rename_incoming(reads, value)?;
                }
            }
            Ok(())
        }
        Value::Array(items) => items
            .iter_mut()
            .try_for_each(|item| rename_incoming(reads, item)),
        _ => Ok(()),
    }
}

/// An answer in agents' words: keys, and a refusal's `field` and
/// `message`. Says whether anything changed.
pub(crate) fn outgoing(value: &mut Value) -> bool {
    let mut changed = false;
    if let Value::Object(object) = value {
        if let Some(Value::String(field)) = object.get_mut("field")
            && let Some(to) = agents_name(field)
        {
            *field = to.to_owned();
            changed = true;
        }
        if object.get("outcome").and_then(Value::as_str) != Some("ok")
            && let Some(Value::String(message)) = object.get_mut("message")
            && let Some(written) = words(message)
        {
            *message = written;
            changed = true;
        }
    }
    changed | rename_outgoing(value)
}

fn rename_outgoing(value: &mut Value) -> bool {
    match value {
        Value::Object(object) => {
            let before = object.len();
            let renamed = object.keys().any(|key| agents_name(key).is_some());
            if renamed {
                rename_keys(object);
            }
            let mut changed = renamed || object.len() != before;
            for (key, value) in object.iter_mut() {
                if !DATA_KEYS.contains(&key.as_str()) {
                    changed |= rename_outgoing(value);
                }
            }
            changed
        }
        Value::Array(items) => items
            .iter_mut()
            .fold(false, |changed, item| rename_outgoing(item) | changed),
        _ => false,
    }
}

/// The inside name for an agents' name, for code that reads an argument an
/// agent sent before it is renamed.
#[allow(dead_code)]
pub(crate) fn inside(agents: &str) -> &str {
    inside_name(agents).unwrap_or(agents)
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::*;

    #[test]
    fn answers_and_schemas_say_space_and_task() {
        let mut answer = json!({
            "outcome": "ok",
            "value": {
                "projectId": "p", "workItemId": "t",
                "tasks": [{"parentWorkItemId": "q", "fields": {"projectId": "kept"}}],
                "content": {"projectId": "kept"},
            }
        });
        assert!(outgoing(&mut answer));
        assert_eq!(answer["value"]["spaceId"], "p");
        assert_eq!(answer["value"]["taskId"], "t");
        assert_eq!(answer["value"]["tasks"][0]["parentTaskId"], "q");
        assert_eq!(answer["value"]["tasks"][0]["fields"]["projectId"], "kept");
        assert_eq!(answer["value"]["content"]["projectId"], "kept");
        assert!(answer["value"].get("projectId").is_none());

        let mut refusal = json!({"outcome": "invalid_request", "field": "projectId",
            "message": "Pass projectId, or taskId."});
        outgoing(&mut refusal);
        assert_eq!(refusal["field"], "spaceId");
        assert_eq!(refusal["message"], "Pass spaceId, or taskId.");

        let mut schema_value = json!({"type": "object",
            "properties": {"projectId": {"type": "string", "description": "With projectId \"workspace\"."}},
            "required": ["projectId"]});
        schema(&mut schema_value);
        assert!(schema_value["properties"]["spaceId"].is_object());
        assert_eq!(schema_value["required"][0], "spaceId");
        assert_eq!(
            schema_value["properties"]["spaceId"]["description"],
            "With spaceId \"workspace\"."
        );
    }

    #[test]
    fn words_change_whole_names_only() {
        assert_eq!(words("no names here"), None);
        assert_eq!(
            words("projectIds and toProjectId, not myprojectId").as_deref(),
            Some("spaceIds and toSpaceId, not myprojectId")
        );
    }

    #[test]
    fn what_an_agent_sends_reaches_the_tool_in_its_names() {
        let reads: HashSet<String> = ["projectId", "title"].map(str::to_owned).into();
        let mut sent = json!({"spaceId": "p", "title": "t", "content": {"spaceId": "kept"}});
        rename_incoming(&reads, &mut sent).expect("renamed");
        assert_eq!(
            sent,
            json!({"projectId": "p", "title": "t", "content": {"spaceId": "kept"}})
        );
        let mut old = json!({"projectId": "p"});
        let refused = rename_incoming(&reads, &mut old).expect_err("inside name");
        assert_eq!(refused.say, "spaceId");
        // A tool that reads spaceId itself gets it as sent.
        let reads: HashSet<String> = ["spaceId"].map(str::to_owned).into();
        let mut sent = json!({"spaceId": "p"});
        rename_incoming(&reads, &mut sent).expect("as sent");
        assert_eq!(sent, json!({"spaceId": "p"}));
        // and an inside name it would take under an alias is refused too.
        let mut old = json!({"workItemId": "t"});
        let refused = rename_incoming(&reads, &mut old).expect_err("inside name");
        assert_eq!(refused.say, "taskId");
        // A run's own settings keep the caller's names.
        let mut settings = json!({"spaceId": "p", "settings": {"projectId": "theirs"}});
        rename_incoming(&reads, &mut settings).expect("settings kept");
        assert_eq!(settings["settings"]["projectId"], "theirs");
    }
}

#[cfg(test)]
mod described {
    /// Every argument an agent can send says what it is (AWD-228 3.10):
    /// its own description, or the shared one for its name.
    #[test]
    fn every_argument_says_what_it_is() {
        let mut bare = Vec::new();
        for tool in super::super::McpServer::tools()
            .list_all()
            .into_iter()
            .chain(crate::ops::mcp::tools())
            .map(super::tool)
        {
            let Some(properties) = tool
                .input_schema
                .get("properties")
                .and_then(serde_json::Value::as_object)
            else {
                continue;
            };
            for (name, schema) in properties {
                if schema.get("description").is_none() {
                    bare.push(format!("{} {name}", tool.name));
                }
            }
        }
        assert!(
            bare.is_empty(),
            "arguments with no description (write a doc comment on the field, \
             or add a shared one in SHARED_ARGUMENTS): {bare:?}"
        );
    }
}
