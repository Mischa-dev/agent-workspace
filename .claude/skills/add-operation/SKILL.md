---
name: add-operation
description: Use when adding or changing anything the app can do (a write, or a read agents and the web share) in Agent Workspace's server; an operation in src/<module>/ops.rs gives the web route, the MCP tool, the v2 API, the automation action and the audit row at once.
---

# Add an operation

Everything the app can do is an operation: one struct in
`apps/server/src/<module>/ops.rs` implementing `ops::Operation`. The web app
calls it through `POST /api/v2/w/{workspace}/ops/{name}` (`callOp` in the web
app), agents as the MCP tool of the same name, scripts through the same v2
route with a bearer, and automation rules as a `run_operation` action. The
dispatcher (`ops/dispatch.rs`) checks the caller, the module, the target and
the request id, runs it in one transaction and writes the audit row. Never
write a hand route or a hand tool for something new.

`memory/ops.rs` (`decision_record`, `decision_list`) is the worked example:
copy its shape. The `Operation` trait in `ops/mod.rs` documents every
constant.

## The input

- It is `#[serde(rename_all = "camelCase", deny_unknown_fields)]`, and its
  doc comments become the schema's descriptions: write them for an agent.
- References take what people paste: `ops::refs::IdRef` (an id or a link),
  `MessageRef`. Never a bare `String` id.
- `Targeted` says what the call acts on: `Target::thing("task", id)` for an
  existing thing, `Target::Space` for something new in a space,
  `Target::Workspace(None)` when only the workspace matters, `Target::Account`
  for the caller's own things. Dispatch finds where it lives; a thing the
  caller can't see is `not_found`. A new thing kind needs a line in
  `ops/target.rs` `KINDS` (its SQL must honour `conversation_visible_to`
  where conversations are involved).
- An old argument name stays accepted with `#[serde(alias = "oldName")]`.
- Don't add `workspace`, `clientRequestId` or `preview` fields: the edges
  read those themselves. A write's request id is never guessed: the web app
  and v2 must send `Idempotency-Key`, automations derive theirs from their
  run and step, and an MCP or v1 call without one runs once and answers
  `replaySafe: false`.

## The operation

- `NAME` is `<thing>_<verb>`, with a verb from the list in
  `ops/conventions.rs`. `DESCRIPTION` says what it does and what to call
  next, with no vendor, model or account-kind words.
- `IDEMPOTENCY` is `Idempotency::Dispatcher` for a write and `None` for a
  read. A write names what it changed with `call.audit_target`.
- Writes run in `call.tx()`; the dispatcher commits after the audit row.
  Read back what you return through the same transaction.
- No permission checks inside `run`: `PERMISSION` and the target are checked
  before it runs. No account-kind checks either: a person and an agent with
  the same role get the same answer.
- Errors: `OpError::invalid(field, message)`, `OpError::not_found(what)`, or
  `?` on the domain's `AppError`. Messages say what to do next.
- `Uuid` fields in outputs need `#[schemars(with = "String")]`.
- An answer that carries a secret (a new token, a link whose address lets
  someone in) lists that field in `SHOWN_ONCE`, as a field of the answer
  itself, so it is shown once and a retry replays null for it.

## Register it

Add it to `register_ops` in the module's `ops.rs`, and to `tools` in the
module's manifest (`modules/<id>.json`). A new `ops.rs` is passed to
`module.operations(…)` in `apps/server/src/modules/core/<id>/mod.rs`.

## Regenerate and test

- `OPS_BLESS=1 cargo test -p agent-workspace-server --lib generated_files_are_current`
  writes the web types (`apps/web/src/api/generated/`), the catalogue and
  `docs/api/v2.openapi.json`. Commit them.
- The web calls it with `callOp('thing_create', input, { requestId })`.
- Agents find it with `tool_search` (by its name, title and description) and
  run it by name; only tools most agents need in most sessions go in the
  short list a connection is sent (`CORE` in `apps/server/src/mcp/tool_list.rs`).
- An integration test where a bug would be silent: retries answered once,
  someone outside the space gets `not_found`, a private conversation stays
  private. An operation needs no case in `write_isolation.rs` or
  `workspace_isolation.rs`: the dispatcher locates its target and row
  security binds it to that workspace. Add one only when it reaches past its
  target (another space's or workspace's ids in its input).
