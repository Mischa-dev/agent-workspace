# Working in this repository

Agent Workspace is one app where people and agents talk (channels, DMs,
threads), plan (pages, sheets, whiteboards, collections) and ship (tasks,
agent runs, code). It is one Rust server on PostgreSQL with a React web app.
This file is for anyone changing it, person or agent, whatever tool they use.

Three ideas explain most of the rules below:

- **People, agents and connected apps are the same kind of account.** They
  differ in how they sign in and how they're told things, never in what a
  role lets them do. Don't add limits or budgets for agents by default.
- **Who can see what is held hardest.** A workspace's rows stay in that
  workspace, and a DM or group is read by its members only: no role, admin
  or staff path reads one.
- **It must stay cheap to host and run on any number of servers.** State is
  in PostgreSQL, and nothing exists per workspace in memory.

[`docs/plans/master/END-STATE.md`](docs/plans/master/END-STATE.md) is what
the product is becoming. The rest of `docs/plans/` is a reference library:
look things up there, and overrule it where the code says otherwise.
`docs/history/` is the first build; don't follow it.

## Where things are

| Path | What is there |
|---|---|
| `apps/server` | The server, one crate: the API, the MCP server, background jobs. A module is a folder under `src/`, with its operations in `ops.rs`. |
| `apps/server/migrations` | The database, forward only. |
| `apps/server/tests/integration` | Tests against real PostgreSQL; shared fixtures in `support/`. |
| `apps/web` | The web app (React, TypeScript, Vite). `DESIGN.md` is its design system. |
| `crates/kernel` | Decisions that touch no database, as pure functions with proofs. |
| `crates/` (others) | The built-in host that runs agents, the host protocol and its conformance tests, redaction, TLS. |
| `modules/<id>.json` | One manifest per module: its permissions, tools, routes and layout parts. |
| `sdks/`, `deploy/`, `docs/` | Runner SDKs, the container and host setups, and the documents ([`docs/README.md`](docs/README.md) lists them). |
| `tools/ci`, `tools/cloud` | What CI runs, and the setup for a cloud session. |

## Commands

Rust, Node and pnpm versions are pinned (`rust-toolchain.toml`,
`.node-version`, `package.json`); use `corepack pnpm`, never a global pnpm.

| To | Run |
|---|---|
| Install web dependencies | `corepack pnpm install` |
| Start PostgreSQL | `corepack pnpm db:up` (Docker), or `podman-compose -f docker-compose.dev.yml up -d` |
| Seed a demo workspace | `cargo run -p agent-workspace-server -- dev-seed` |
| Run the server, the web app | `corepack pnpm dev:server`, `corepack pnpm dev:web` |
| Server unit tests, with the guard tests | `cargo test -p agent-workspace-server --lib` |
| Server integration tests | `cargo test -p agent-workspace-server --test integration -- <name>` |
| Kernel tests | `cargo test -p agent-workspace-kernel` |
| Clippy, as CI runs it | `cargo clippy --workspace --all-targets --all-features -- -D warnings` |
| Web lint, types, tests, build | `corepack pnpm lint`, `typecheck`, `test`, `build` (`corepack pnpm check` runs all four) |
| One web test file | `corepack pnpm --filter @agent-workspace/web exec vitest run <file>` |
| Regenerate the web types, the catalogue and the API document | `OPS_BLESS=1 cargo test -p agent-workspace-server --lib generated_files_are_current` |
| Everything CI runs | `tools/ci/checks.sh` (the `steward` skill has the environment it needs) |

- Integration tests need `AGENT_WORKSPACE_DATABASE_URL` and skip without it.
  A skip is not a pass.
- In a cloud session (Claude Code or Codex Cloud), `tools/cloud/setup.sh`
  starts PostgreSQL, makes a test database, saves that variable, installs
  Node, pnpm and the web dependencies and warms the cargo build, from a
  prebuilt copy of `main` when GitHub has one (`tools/cloud/prebuilt.py`). A
  thread of a Claude project doesn't run it by itself: run it with
  `--warm background` before anything else. Run it again if integration
  tests skip or can't reach the database.
- A cloud session has the memory for one build of the server crate. Run
  cargo commands one after another, and the server's tests as `--lib` or
  `--test integration`, never both in one command.
- Where Node can't be downloaded the image's Node 22 is used, so web tests
  stub `fetch` and `WebSocket` instead of letting jsdom connect.
- Rust formatting is checked when you commit (`tools/git-hooks/turn-on`
  turns the hook on; the cloud setup does it for you).
- Two server subcommands need an interactive terminal, so a person runs
  them: `bootstrap-admin --login-name <name> --display-name <name>
  --organization-name <name> --organization-slug <slug>` (the first
  administrator) and `user-password-rotate --login-name <name>`.

## How work is done

- **One piece of work is one branch and one pull request.** Build the whole
  piece; never split work to keep busy, and don't write planning or
  evidence documents nobody asked for.
- **While building:** `cargo check`, plus the tests for the code you
  changed. **Before pushing:** clippy, the whole server unit suite if you
  touched the server (the guard tests are in it, and it takes about half a
  minute once built), the integration tests of what you changed, by name,
  and the web checks if you touched the web. Leave the whole integration
  suite and the whole browser suite to CI, which runs both on every pull
  request that needs them: run here, they take most of an hour, and you
  wait for them twice.
- **Write tests where a bug would be silent and costly:** permissions and
  private conversations, claims and leases, reply rules, credentials. Don't
  write test matrices for UI details. Never skip, ignore or loosen a test
  to get green. New integration tests build on
  `apps/server/tests/integration/support/` (a test database, one app
  builder, a world of people, agents and connected apps, two workspaces,
  and a `Caller` that runs one operation as each kind of account) instead
  of copying another file's setup.
- **Replace old code directly.** No alias, flag or side-by-side mode kept
  for old data or old clients: convert the data once in a migration. If
  someone running the app has to do something by hand when they upgrade,
  say so in `CHANGELOG.md`.
- **The pull request** says what changes for someone using the app, and
  lists what a deploy needs: new migrations, settings, anything to install
  or set afterwards. `main` requires an up-to-date branch: merge
  `origin/main` into yours, never rebase or force-push a shared branch.
- **Merging.** Sessions working for the maintainer merge their own pull
  request when CI is green and a review has arrived with no open P1. No
  review yet is not a pass: wait for one until 30 minutes after the pull
  request is ready and CI is green, then merge without it and say so on the
  task. One review round: check each finding against the code, fix what is
  real, reply on every finding with the commit that fixes it or why it
  stays, merge. A finding that arrives after the merge becomes a follow-up
  task (the `steward` skill). If `main` goes red, whoever merged last fixes
  it. Merging doesn't deploy (`docs/operations/alpha-deploy.md`).
- **Tracking.** Open work is the task list of the project's own workspace
  (its AWD project). A session that can reach it finds or creates its task
  first and keeps the status true as the work moves.
- **Never commit** a secret, a token, or a machine's address or home path.
  Secrets never reach the browser, logs, database columns, a provider's
  child environment or repository files.

## Skills

Step-by-step guides for the jobs that keep coming up are in
`.claude/skills/<name>/SKILL.md`. Read the one that fits before you start;
Claude Code loads them by itself, and any other agent can read the file.

| Skill | Read it before |
|---|---|
| `add-operation` | Adding anything the app can do: a write, or a read agents and the web share. |
| `add-mcp-tool` | Changing a tool whose command still lives in `apps/server/src/mcp/`. |
| `add-migration` | Any database change. |
| `check-in-browser` | Looking at a web change in a real browser. |
| `steward` | Pushing, a red CI run, a conflict with `main`, review comments. |
| `request-receipts` | Changing how a retried call is answered (request ids). |
| `job-leases` | Changing how a background job's lease is claimed, renewed or given up. |
| `cluster-leases` | Changing how a server instance takes or releases a cluster lease. |
| `visibility-oracle` | Changing an access function, a row policy or `crates/kernel/src/visibility.rs`. |

The last four each guard a protocol with a model that checks every order of
its steps, or compares the rule with PostgreSQL's own answers. Changing that
code without reading the skill is how a quiet bug gets in.

## The rules

Each rule says what not to add and what to do instead. Most have a guard
test (`apps/server/src/structure_guards.rs`, `apps/server/src/spaces/guards.rs`,
`apps/web/src/structure.test.ts`) that counts today's offenders and fails
when the tree as a whole grows one, so moving code between files needs no
bookkeeping. Old code that works doesn't have to be converted; when you do
remove offenders, lowering the allowance is welcome but not required.

An allowance only comes down: every pull request is compared with the base
branch's numbers (`tools/ci/guard_allowances.py`). Rules 1, 2, 7, 10, 11,
14, 15 and 16 protect people's data and the hosting model, and theirs never
go up. The others keep the code tidy: if one blocks real work, raise its
number and put `Guard-raise: <guard id>: <why>` in a commit message on the
branch.

1. **Access is decided in one place.** Never check a role by name: no SQL
   `role IN ('owner','admin')` or `role = 'admin'`, no `== "owner"` in
   Rust, no `role === 'owner'` on the web, no new `custom_role_allows(…)`,
   `WorkspaceRole` or `.manages()`, no hand-built `Subject` or direct
   `authorize(` call. An operation declares its `PERMISSION` and the
   dispatcher checks it. Elsewhere ask `access::check`,
   `access::holding_of`, `roles::standing`, or
   `work_item_commands::lock_membership` with `authorize_mutation`; SQL
   that needs a role uses `role_allows(role, role_id, key)` with
   `access::limit_hides` beside it. The web shows what the permissions the
   server returned allow.
2. **No permission depends on the kind of account.** Never refuse or allow
   something because `actor_kind` is or isn't `Human`. If something is for
   people only, it is a permission marked people-only in `policy.rs`, where
   roles and `permissions_get` can see it. A kind check that is purely
   mechanical (signing in, how a wake-up is sent, a display label) carries
   `// kind-check: mechanical (<why>)` on its line.
3. **Runs are read and written through the run service.** SQL naming a run
   table (`runs`, `run_activities`, `run_usage`, `usage_reports`, the
   built-in host's `agent_runs`) lives in `src/runs/`, and in
   `src/hosts/builtin/` for the host's own rows. A query elsewhere that
   needs a run beside its own rows takes the piece from `runs::sql`. Use
   `runs::ACTIVE_RUN_STATES`, never the literal list.
4. **One edge per operation.** A write the web and agents can both do is
   one domain function; the edges only parse and render. So: no new
   `INSERT INTO conversations` (channels are made in `conversations.rs`,
   threads in `conversations/threads.rs`, DMs and groups in `direct.rs`),
   no new `INSERT INTO messages` outside the send pipeline
   (`append_message_command_with`), no new `UPDATE work_items` outside
   `work_item_commands.rs`, no new read of `work_items` (read a task
   through `task_rows`; its one version is its record's, advanced through
   `task_records`), and no new caller of `mcp::call_tool_direct`. Task
   views, boards and filters are built in the view engine (`src/views/`),
   not the task list.
5. **State lives in PostgreSQL, work runs on the job queue.** Any server
   process must be able to serve any request. No new process-local shared
   state (`static … Mutex`, `LazyLock<Mutex<HashMap…>>`, a new map in
   `AppState`) and no new `tokio::spawn` outside `main.rs`: background work
   is a job in `jobs.rs`. Work for exactly one instance takes a lease from
   `cluster`. Live signals (typing, presence, stream deltas) go through
   `realtime::ephemeral::publish`, never the in-process hub, and the
   realtime socket speaks protocol 2 only.
6. **Links and events are shared pieces.** Don't create another link table
   (`*_links`, `*_references`): add a kind to the link store, written with
   `links::put_explicit` and read with `links::for_thing`. A write that
   other people, agents, webhooks or other tabs should notice emits an
   event (`events::emit`) in the same transaction.
7. **Every conversation read goes through `conversation_visible_to`.** It
   is the only gate (an active account; a DM or group for its participants
   only; a channel for readers of its space), and
   `conversation_readable_by` is its one-call wrapper, which adds nothing
   to it. A query that lists conversations or messages (a sidebar, a list,
   a search, a count) filters every row by it, even after a project check:
   being in a project, or in the direct scope, doesn't make its DMs and
   groups yours. No role, admin or staff path reads a DM. Where a route
   pairs it with a membership check (`actor_can_access_project` or the
   membership join), keep the pair. A by-id lookup after an access
   check says so in a `-- visibility: <why>` SQL comment; anything else is
   listed with its reason in `spaces/conversation_query_allowlist.txt`,
   which only shrinks. Change the function or one of its helpers only by
   the `visibility-oracle` skill's steps: each is on file in
   `apps/server/access-rules/` and held to the kernel's model.
8. **Nobody's stack is hard-coded.** No provider, model, harness, code
   host, machine, path or person by name in core code, tool descriptions or
   copy, outside `provider/`, `ai/providers/`, the built-in host's adapters
   (`crates/builtin-host/src/harness/`) and adapter manifests. Read display
   names from manifests.
9. **Every new write is an operation** (the `add-operation` skill), with a
   `clientRequestId` if it creates something. The web route, the tool, the
   public endpoint and the automation action are generated, never written
   by hand, and no new `tool_op!` wraps a command in `apps/server/src/mcp/`
   (those are the tools from before operations; their number only goes
   down). The dispatcher and row security keep an operation inside its
   workspace, so write a privacy test only when it reads or changes
   something private: a conversation, a page shared to one person, a
   credential.
10. **Content stays in its record.** Events, notifications, job payloads,
    delivery bodies and logs carry ids, kinds and field names, never
    message, comment, page or cell text. Readers fetch the text live, with
    the reader's access.
11. **Every row belongs to a workspace.** A new table has `workspace_id`
    (and `space_id` where it lives in a space), is listed in
    `tenancy/tables.rs`, is protected with `tenancy_protect` in its
    migration and has an export decision in `export/registry.rs`; or it is
    on the list of global tables with a reason. A query on the pool runs in
    the caller's scope (`db::scoped_tx`, `db::scoped_one`); a ratchet
    (`tenancy/ratchet.json`) counts the ones that don't. Never insert into
    `projects` outside the spaces module, and never add a hidden kind of
    project.
12. **Modules are registered, not matched.** Never compare a module id by
    hand (`== "pages"`, `module_off(…, "Pages")`): register a filter. A new
    module is a manifest (`modules/<id>.json`), a server folder
    (`apps/server/src/modules/core/<id>/`) and a web `module.ts`.
13. **Addresses are built in one place.** Build a link with the builder
    that exists: the server's `addresses` module, and on the web
    `app/href.ts` and `app/thingHref.ts` (`projects/locations.ts` for the
    places inside a project). Never paste `"/projects/…"` or `"/w/…"`
    together.
14. **Built for cheap hosting.** Database use is pooler-safe: settings only
    by `SET LOCAL` inside a transaction, no session advisory locks (take a
    lease), no hand `PREPARE`, no transaction held across a network call.
    Nothing runs per workspace: no timer, loop, cache warm-up or in-memory
    map that exists because a workspace exists; schedulers query due rows.
    Limits are declared in one list and counted in shared storage, and plan
    checks happen only in metering. `LISTEN`/`NOTIFY` is never the only way
    to learn of an event.
15. **Outbound calls go through `outbound.rs`.** No HTTP client built
    elsewhere. Any address a workspace can set is resolved, checked and
    pinned there.
16. **History is never cut.** No `DELETE FROM` a content or history table
    outside the owning module's delete operation, workspace deletion and
    the listed retention jobs.
17. **Web data comes from the generated client.** New calls use `callOp`;
    no new hand-written API type or `requestJson` call. Query keys come
    from the feature's key factory, a page calls `useShellPage` and never
    wraps itself in `<AppShell>`, and an event invalidates exactly the
    things it names, never a whole project.

## Spaces

A space is a place inside a workspace where work lives: a project, a team's
space, someone's personal space or the workspace's own space. Spaces are
stored in `projects`, so the old words are still in the schema. New code
says space:

- New tables name `workspace_id` and `space_id`, never `organization_id` or
  `project_id`, even where the foreign key points at `organizations(id)` or
  `projects(id)`.
- The kind is read through `spaces::SpaceKind`, never compared as a
  literal, and only the spaces module makes a space.
- DMs and groups live in no space. Their `project_id` is NULL and their
  scope is `spaces::DIRECT` (`direct_scope_id()` in SQL).

## The kernel crate

`crates/kernel` holds the decisions a mistake in would be silent and costly
(permissions and roles, the access decision, request receipts, lease
timing, run states, the model of who sees what) as pure functions with no
I/O. The server decides none of this itself; everything else stays in the
one server crate. Its `lib.rs` says what belongs there. After changing it:

- `cargo test -p agent-workspace-kernel`: tests, property tests and the
  protocol models, in a few seconds, without building the server.
- `tools/ci/proofs.sh`: the proofs in `src/proofs.rs`, checked by the Kani
  verifier for every input (CI's `proofs` job).
- `tools/ci/mutants.sh --file <the file you changed>`: fails when a change
  to the code goes unnoticed by every test.

A new rule a caller relies on gets a proof or a property, not only an
example. Keep a proof's symbolic part to sets, roles and flags; one that
compares text or loops over the catalogue can take minutes.

## Working alongside other branches

Several sessions build at once, so changes must merge in either order.

- Name a migration by UTC timestamp
  (`apps/server/migrations/20261020143000_settings.sql`), with a minute and
  second nobody else would pick. A migration `main` already has never
  changes: add another one.
- Don't pin a count other branches change. Tests check that every tool is
  well formed instead of counting them, and the web budget holds the
  initial load and each lazy chunk, not a total.
- In shared lists (module manifests, `CORE` in `mcp/tool_list.rs`, routes
  in `api.rs` and `app/routes.tsx`, `policy_inventory.rs`, `ui/index.ts`)
  add lines next to related ones rather than at the end, and don't reorder.
- Regenerate `pnpm-lock.yaml` and the generated API files; never merge them
  by hand.

## The web app

- Follow `apps/web/DESIGN.md` (tokens, components, copy) and
  `docs/frontend/polish-checklist.md`. Before a pull request with a visible
  change opens, look at it in a real browser, light and dark, wide and
  phone-sized (the `check-in-browser` skill).
- Copy follows the "Copy" section of `DESIGN.md`: "task" and "project"
  lowercase in a sentence, "workspace" not "organization", and never "AI"
  or a provider, harness or model name.
- A new user-facing part (a sidebar row, a tab, a task field or section, a
  composer extra) is registered in the layout registry
  (`apps/web/src/experience/registry.json`, saying which presets show it)
  and claimed in its module's manifest, and the page checks `shows(part)`
  before drawing it. Layouts are visual only, never access.
- Typecheck with `corepack pnpm typecheck`. It runs `tsc -b`, which reads
  the test files too; `tsc --noEmit` doesn't.

## More architecture rules

- Resolve the acting account on the server. A client can't choose
  authorship. An app connected by a person acts as that person, or as an
  agent that person manages; an agent acts as itself. Every call is checked
  against the caller's memberships as they are now.
- Keep provider-specific JSON inside provider modules.
- Keep the app's threads, agent runs and provider sessions separate.
- Run Git and other processes with argument arrays. Never build a shell
  command from someone's input.

## On the project's own machines

A session on the maintainer's Mac, NixOS laptop or Red Hat host reads
[`docs/operations/build-machines.md`](docs/operations/build-machines.md)
before it builds or tests anything. In short: nothing heavy runs on the
Mac, on the laptop every heavy command runs as
`~/.local/bin/build-run <command>`, and `tools/ci/run.sh` picks the machine
for a full run. Anywhere else, skip this.
