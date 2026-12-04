---
name: add-mcp-tool
description: Use when changing a tool on Agent Workspace's own MCP server whose command lives in apps/server/src/mcp/* (its arguments, result, checks and tests). Every tool is an operation; a new one follows add-operation.
---

# Change an MCP tool

The app's MCP server is how agents and connected apps do everything a person
can. Every tool is an operation: the server has no tool router and no
admission of its own. `tools/list` is the operation registry as the caller
may use it, and `tools/call` goes through the dispatcher
(`apps/server/src/ops/dispatch.rs`), which locates the target, checks the
module, the permission, the workspace's state, budgets and guards, and keeps
the request id.

Anything new is an operation written the usual way: follow `add-operation`
(`.claude/skills/add-operation/SKILL.md`). This guide is for the tools whose
work is still a command in `apps/server/src/mcp/` (`tasks.rs`, `talk.rs`,
`memory_tools.rs` and so on), declared as an operation with `tool_op!`
(`apps/server/src/ops/wrapped.rs`) in the owning module's `ops.rs` or
`tool_ops.rs`. Don't add a new command there, or a new `tool_op!` (a guard
counts them, and the count only goes down); when you rewrite one, move its
body into its module as a plain `impl Operation`.

Before you start, read "Rules while the foundations are rebuilt" in
`AGENTS.md`: a tool that creates something takes a `clientRequestId` (rule
9), and its permission comes from the policy, never a role name or the
caller's kind of account (rules 1 and 2).

## 1. The command's types and function

- Arguments: `#[derive(Clone, Debug, Deserialize, Serialize, schemars::JsonSchema)]`,
  `#[serde(rename_all = "camelCase", deny_unknown_fields)]`. The `///` doc
  comment on each field becomes its description in the schema, so write it
  for an agent: what to pass, in which form, and the default.
- Accept what people type: task keys (`AWD-12`), project keys (`AWD`), IDs or
  links. `parse_id` and `resolve_task` in `common.rs` / `tasks.rs` do this.
  Keys are only unique within a workspace, so a new key or name resolver
  fetches `LIMIT 2` and returns nothing on two different matches, as
  `project_by_key` does; never `LIMIT 1` or "the first one".
- Results: `#[derive(Clone, Debug, Serialize, schemars::JsonSchema)]`,
  `#[serde(rename_all = "camelCase")]`. An optional field gets
  `skip_serializing_if`, and a list that may be empty gets
  `#[serde(default, skip_serializing_if = "Vec::is_empty")]`. Clients reject
  a result that doesn't match the declared output schema, and the
  integration tests' `tool()` helper checks every call against it.
- The command returns `ToolResult<T>`: `ok`, `not_found` ("wasn't found, or
  you can't see it", the same for missing and hidden), `invalid(field,
  message)`, `denied`, `conflict`. The operation turns it into the envelope
  with `tool_answer`. Messages say what to do next.

## 2. The operation around it

In the module's `ops.rs` or `tool_ops.rs`, next to related ones:

```rust
tool_op!(ThingList {
    name: "thing_list",
    module: "things",
    kind: Query,
    permission: Some(Perm::ThingsView),
    idempotency: None,
    title: "List things",
    description: "One or two sentences: what it does, when to use it, what to call next.",
    emits: [],
    input: area::ThingListArguments,
    output: area::ThingListValue,
    run: |call, input| { run_tool!(call, area::thing_list, input) }
});
```

- The input type implements `Targeted`: the space, the thing or the
  workspace the call acts on. The dispatcher finds it, refuses what the
  caller can't reach and checks `permission` there. A new kind of id is a
  line in `KINDS` (`apps/server/src/ops/target.rs`).
- `permission: None` with `somewhere:` is for a command that decides where
  it acts and checks there itself; the tool is still left out of the list of
  a caller who holds that permission nowhere.
- A write names its `idempotency` and the events it emits; a command that
  keeps its own request key runs through `keyed!`.
- A picture goes back with `call.show(bytes, content_type)`.
- Conversations go through `conversation_visible_to` in the command.

Register it in the module's `register_ops`, list it in the module's manifest
(`modules/<id>.json`, under `tools`), and regenerate:
`OPS_BLESS=1 cargo test -p agent-workspace-server --lib generated_files_are_current`.

A connection is sent a short list (`CORE` in `mcp/tool_list.rs`) and finds
every other tool with `tool_search`, so a tool needs nothing to be
reachable: its name, title and description are what a search matches. Add
it to `CORE` only when most agents need it in most sessions; a test holds
that list's size. If the tool changes how agents should work, add a clause
to `SERVER_INSTRUCTIONS` in `mcp.rs`.

## 3. Tests

- Agent parity (AWD-91): every web write is listed in
  `apps/server/src/agent_parity.rs` with the tool that does the same thing.
- Write an integration test where a bug would be silent: someone outside the
  space reading or writing, a claim or version conflict, a private
  conversation. Build it on `tests/integration/support/` (the app, test
  databases, a person, an agent and a connected app as `Caller`s,
  `WorldBuilder`).
- A command that reaches past its target (another space's or workspace's ids
  in its input) gets a case in `workspace_isolation.rs` or
  `write_isolation.rs`.
- Don't count tools anywhere; other branches add them too.

## 4. Check

`cargo check -p agent-workspace-server --lib`, then
`cargo test -p agent-workspace-server --lib -- conventions generated_files_are_current`
and `cargo test -p agent-workspace-server --test integration -- <your test>`
(needs `AGENT_WORKSPACE_DATABASE_URL`; in a cloud session run
`tools/cloud/setup.sh` if it's missing). Before pushing, run the checks in
the `steward` skill.
