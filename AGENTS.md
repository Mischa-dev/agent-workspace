# Repository guidance

The plan is one page, "Build plan", in the app's AWD project; that page is the
required reading, together with the code. The plan says what must exist; the
session doing the work decides how. Build a whole chunk in one branch and one
pull request, never split work to keep busy, and merge your own pull request
when CI is green and the review has no open P1 (one review round: fix what
matters, answer the rest, merge).

`docs/plans/master/` (the end state, the rulings, the fourteen detailed plans,
the slice list) is a reference library: look things up there for background,
and overrule it where the code says otherwise. Nobody has to read it first,
keep it current or mirror it. The end state itself,
`docs/plans/master/END-STATE.md`, is still what the product is becoming. Older
plans in `docs/plans/` are references for how existing pieces were built.
First-build documents are in `docs/history/`; don't follow them.

## Skills for working here

Step-by-step guides for the jobs that keep coming up are in
`.claude/skills/<name>/SKILL.md`; read the one that fits before you start:
`add-operation` (anything new the app can do: a write, or a read agents
and the web share), `add-mcp-tool` (changing a tool whose command
lives in `apps/server/src/mcp/`), `add-migration` (any
database change), `check-in-browser` (looking at a web change in a real
browser) and `steward` (the checks before pushing, and driving a pull
request to green). Claude Code loads them by itself.

Some protocols have a model that checks every order of their steps, with a
skill that says what it covers and how to read a failure: `request-receipts`
(how a retried call is answered), `job-leases` (how a background job's
lease is claimed, renewed and given up) and `cluster-leases` (how a server
instance takes, renews, gives up and releases a cluster lease). Read it
before changing that code.

Who can see what has a model as well, and an oracle that compares it with
PostgreSQL's own answers on generated worlds: read `visibility-oracle`
before changing an access function, a row policy or
`crates/kernel/src/visibility.rs`.

## The kernel crate

`crates/kernel` holds the rules a mistake in would be silent and costly, as
pure functions, and checks them four ways. Its `lib.rs` says what belongs
there. After changing anything in it:

- `cargo test -p agent-workspace-kernel`: its tests, the property tests
  (`tests/properties.rs`, each rule against a second way of working it out;
  `tests/visibility.rs` for who sees what) and the protocol models. A few
  seconds; it builds without the server.
- `tools/ci/proofs.sh`: the proofs in `src/proofs.rs`, checked by the Kani
  verifier for every input. CI runs them as the `proofs` job. A new rule a
  caller relies on gets a proof or a property, not only an example.
- `tools/ci/mutants.sh --file <the file you changed>`: mutation testing,
  which fails when a change to the code goes unnoticed by every test. CI
  runs all of it weekly.

A proof that compares text or loops over the catalogue with a symbolic
value can take minutes; keep the symbolic part to sets, roles and flags,
and leave names to the property tests.

## Commands

- Install frontend dependencies: `corepack pnpm install`
- Run frontend: `corepack pnpm dev:web`
- Run backend: `corepack pnpm dev:server`
- Start PostgreSQL with Docker: `corepack pnpm db:up`
- Start PostgreSQL on Red Hat: `podman-compose -f docker-compose.dev.yml up -d`
- Bootstrap the first browser administrator: `cargo run -p agent-workspace-server -- bootstrap-admin --login-name <name> --display-name <name> --organization-name <name> --organization-slug <slug>` (interactive terminal only)
- Rotate one User password and revoke their sessions: `cargo run -p agent-workspace-server -- user-password-rotate --login-name <name>` (interactive terminal only)

In a cloud session (a Claude Code cloud session or a Codex Cloud task),
`tools/cloud/setup.sh` starts PostgreSQL, creates a test database, saves
`AGENT_WORKSPACE_DATABASE_URL` for later commands, installs the Node in
`.node-version` and the pinned pnpm, installs the web dependencies and warms
the cargo build. Use it as the Codex Cloud environment's setup script. Run it
again if integration tests skip or can't reach the database. A cloud session
has the memory for one build of the server crate at a time, so run cargo
commands one after another, and after changing the server run its tests as
`--lib` or `--test integration`, not both in one command. Where Node can't
be downloaded the image's Node 22 is used, so keep the web checks passing on
it (stub `fetch` and `WebSocket` in tests instead of letting jsdom connect).

Builds and tests don't run on the Mac (it's short on disk). `tools/ci/run.sh`
runs the full CI on the best machine that's free: the NixOS laptop when it
is on mains power with its GPU quiet, otherwise the Red Hat host. On the laptop
each step also waits its turn behind agents' builds, then checks CPU and memory
before it starts. It checks the working tree as it is, so run it before
pushing; add `--areas rust` or `--areas web` to run one side. Release builds for
a deploy happen on the Red Hat host, which serves the app, unless it can't
spare the memory: then the on-demand Host release workflow builds the same
commit on an arm64 runner and `deploy-release.sh` installs it
(`AGENT_WORKSPACE_PREBUILT`, see `docs/operations/alpha-deploy.md`). Cap build
memory: a cap limits the job it's on, not the whole machine.

On the NixOS laptop, run finite heavy commands (cargo build, check, clippy
and test; `pnpm test` and `pnpm build`; Playwright runs) as
`~/.local/bin/build-run <command>`. Jobs run one at a time inside T3's capped
agent slice, with one Cargo job unless `CARGO_BUILD_JOBS` is set, and take turns
with laptop CI on `/run/build-admission.lock`, so waiting is expected. Keep them
finite and in the foreground, with no dev server or detached build inside. Run
`tools/ci/run.sh` outside it, since it refuses from inside. If the cap, queue or
lock isn't set up, `build-run` refuses with exit 125: report that rather than
running the build another way, and don't use plain `systemd-run --user
--scope`, which escapes the cap.

## How much to check

- While building: `cargo check`, plus the tests for the code you changed.
- Before pushing: clippy and the tests for what you changed. CI runs
  everything else; `tools/ci/run.sh` runs the same checks on a free machine
  when you want them before pushing. Formatting is checked when you commit
  (`tools/git-hooks/pre-commit`; the cloud setup and the Claude Code session
  hook turn it on, elsewhere `tools/git-hooks/turn-on`, which leaves a
  checkout's own hooks alone).
- Before a deploy: `tools/ci/run.sh`, then try the change once on the live
  server.
- Write tests where a bug would be silent and costly: permissions and private
  conversations, claims and leases, reply rules, credentials. Don't write test
  matrices for UI details, and don't produce acceptance-evidence documents.
- Database changes get a migration; integration tests use real PostgreSQL via
  `AGENT_WORKSPACE_DATABASE_URL`.

## Working alongside other branches

Several agents build at once, so changes must merge in either order.

- Name new migrations by UTC timestamp, such as
  `apps/server/migrations/20261020143000_settings.sql`. The numbered ones stop
  at 0054; a test refuses new numbered ones.
- Don't pin counts other branches change: tests check that every MCP tool is
  well formed instead of counting them, and the web budget holds the initial
  load and each lazy chunk, not a total.
- In shared registries (the tool list in `mcp.rs`, routes in `api.rs` and
  `App.tsx`, `policy_inventory.rs`, `ui/index.ts`) add lines next to related
  ones rather than at the end, and don't reorder.
- New user-facing parts (a sidebar row, a tab, a task field or section, a
  composer extra) register in the layout registry,
  `apps/web/src/experience/registry.json`, and say which presets show them;
  pages check `shows(part)` before rendering them. Layouts are visual only.
  `experience/registry.test.tsx` fails on a sidebar row or tab that isn't
  registered.

## Rules while the foundations are rebuilt

Some patterns grew by copying; don't add to them. Rules 1, 2, 7, 10, 11, 14,
15 and 16 protect people's data and the hosting model: keep to them. The rest
keep the code tidy; follow them in new code, but there is no need to go back
and convert old code that works.

Most rules have a guard test (`apps/server/src/structure_guards.rs`,
`apps/web/src/structure.test.ts`) that counts today's offenders. A guard fails
only when the tree as a whole grows one, so moving code between files needs no
bookkeeping; when you remove offenders, lowering the allowance is welcome but
not required. An allowance only comes down: every pull request is compared
with the base branch's numbers (`tools/ci/guard_allowances.py`). If a tidiness
rule (3, 4, 5, 6, 8, 12, 13, 17) blocks real work, raise its number and say
why in a commit message on the branch, with a line
`Guard-raise: <guard id>: <why>`; the check refuses the raise without it. The
rules that protect data and hosting never go up.

1. **Access is decided in one place.** Don't write a new role check by name:
   no SQL `role IN ('owner','admin')`, `role = 'admin'` or `role <> 'viewer'`,
   no new `custom_role_allows(…)`, no new `WorkspaceRole` or `.manages()`, and
   in the web no `role === 'owner'`. Ask the policy: `policy::authorize`
   through `work_item_commands::lock_membership` and `authorize_mutation`,
   `roles::standing` or `access::holding_of`, and on the web the
   permissions the server returns (the `access` module). No role name
   compared in Rust (`== "owner"`), no hand-built `Subject` or direct
   `authorize(` call, no agent limit applied by hand.
2. **No permission depends on the kind of account.** People, agents and apps
   differ only in how they sign in and how they're told about things. Don't
   refuse or allow anything because `actor_kind` is or isn't `Human`. If
   something is for people only, it is a permission marked people-only in
   `policy.rs`, where roles and `my_permissions` can see it. A kind check that
   is purely mechanical (signing in, how a wake-up is sent, a display label)
   carries `// kind-check: mechanical (<why>)` on its line.
3. **Runs are read and written through the run service.** SQL naming a run
   table (`runs`, `run_activities`, `run_usage`, `usage_reports`, and the
   built-in host's `agent_runs`) lives in `src/runs/`, and in
   `src/hosts/builtin/` for the host's own rows. A query elsewhere that
   needs a run beside its own rows takes the piece from `runs::sql`, or
   calls a function there. Use `runs::ACTIVE_RUN_STATES`, never the literal
   list.
4. **One edge per operation.** A write that both the web and agents can do is
   one domain function, called by the HTTP handler and the MCP tool, which
   only parse and render (`append_message_command_with`,
   `work_item_commands`, `collections::records::write` are the models).
   Specifically: no new `INSERT INTO conversations` (C1 makes one
   thread-creation function; until then add no new path), no new
   `INSERT INTO messages` outside the send pipeline, no new
   `UPDATE work_items` outside `work_item_commands.rs`, no new read of
   `work_items` (a task is read through `task_rows`, which joins its record
   and leaves out a task whose collection was switched off; a task's one
   version is its record's, advanced through `task_records`), and no new
   caller of `mcp::call_tool_direct`. New task view, board and filter
   features are built in the collections view engine, not the task list
   (until T1 merges them).
5. **State lives in PostgreSQL, work runs on the job queue.** No new
   process-local shared state (`static … Mutex`, `LazyLock<Mutex<HashMap…>>`,
   a new map in `AppState`) and no new `tokio::spawn` outside `main.rs`;
   background work is a job in `jobs.rs`. Any server process must be able to
   serve any request. Work for exactly one instance takes a lease from
   `cluster`; live signals (typing, presence, stream deltas) go through
   `realtime::ephemeral::publish`, never the in-process hub; the realtime
   socket speaks protocol 2 only. (K5 moves the existing ones.)
6. **Links and events are shared pieces.** Don't create another link table
   (`*_links`, `*_references`); add a kind to the link store (`links`,
   written through `links::put_explicit` and read with `links::for_thing`).
   A write that other people, agents, webhooks or other tabs should notice
   emits an event (`events::emit`) in the same transaction.
7. **Every conversation read goes through `conversation_visible_to`.** It is
   the only gate (K1 owns its body; K4 and C1 each own one helper inside it;
   never `CREATE OR REPLACE` it or a helper you don't own). Since K4.4 it is
   whole (an active account; DMs and groups for participants only; channels
   for readers of the space). Until K4.6 moves the routes onto it alone, keep
   pairing it with a membership check (`actor_can_access_project` or the
   membership join) where a route already does. A query that lists
   conversations or messages (a sidebar, a list, a search, a count) filters
   every row by the rule, even after a project check: being in a project,
   including the hidden direct project or the direct scope, doesn't make its
   DMs and groups yours. No role, admin or staff path reads a DM. A by-id
   lookup after an access check says so in a `-- visibility: <why>` SQL
   comment. Each function the rule runs through is on file as the
   migrations leave it (`apps/server/access-rules/`), and the visibility
   oracle holds them to the kernel's model: a migration that changes one
   changes its file and the model with it (the `visibility-oracle` skill).
8. **Nobody's stack is hard-coded.** No provider, model, harness, code host,
   machine, path or person by name in core code, tool descriptions or copy,
   outside `provider/`, `ai/providers/`, the built-in host's adapters
   (`crates/builtin-host/src/harness/`) and adapter manifests. Read display
   names from manifests.
9. **Every new write is an operation** with a `clientRequestId` if it
   creates something (the `add-operation` skill): the web route, tool,
   public endpoint and automation action are generated, never hand-written.
   The dispatcher and row security keep an operation inside its workspace, so
   it needs no isolation case of its own; write a privacy test when it reads
   or changes something private (a conversation, a page shared to one
   person, a credential). The old hand-written routes don't have to be moved
   onto operations. An operation is written in its module with
   `impl Operation` and runs in the dispatcher's transaction: no new
   `tool_op!` over a command in `apps/server/src/mcp/` (those are the tools
   that existed before operations, and their number only goes down).
10. **Content stays in its record.** Events, notifications, job payloads,
    delivery bodies and logs carry ids, kinds and field names, never message,
    comment, page or cell text. Readers fetch the text live, with the
    reader's access.
11. **Every row belongs to a workspace.** A new table has `workspace_id` (and
    `space_id` where it lives in a space), named so even while their foreign
    keys still point at `organizations(id)` and `projects(id)` (ruling R1), or
    it is on the published list of global tables with a reason. It has an
    export decision once H1's declarations exist. Never insert into
    `projects` (or `spaces`) outside the spaces module, and never add a hidden
    kind of project.
12. **Modules are registered, not matched.** Never compare a module id by hand
    (`== "pages"`, `module_off(…, "Pages")`); register a filter. Once M1's
    registry lands, a new module is a manifest, a server folder and a web
    `module.ts`. A user-facing part checks `shows(part)`.
13. **Addresses are built in one place.** Build links to things with the
    builder that exists (the server's `addresses` module; on the web
    `projects/locations.ts`, which W1's `app/href.ts` replaces), never by
    pasting `"/projects/…"` or `"/w/…"`.
14. **Built for cheap hosting** (ruling R24). Database use is pooler-safe:
    settings only by `SET LOCAL` inside a transaction, no session advisory
    locks (take a lease), no hand `PREPARE`, no transaction held across a
    network call. Nothing runs per workspace: no timer, loop, cache warm-up or
    in-memory map that exists because a workspace exists; schedulers query due
    rows. Limits are declared in one list and counted in shared storage; plan
    checks happen only in metering. `LISTEN`/`NOTIFY` is never the only way to
    learn of an event.
15. **Outbound calls go through `outbound.rs`.** No new HTTP client built
    elsewhere; any address a workspace can set is resolved, checked and pinned
    there.
16. **History is never cut.** No `DELETE FROM` a content or history table
    outside the owning module's delete operation, workspace deletion and the
    listed retention jobs.
17. **Web data comes from the generated client.** No new hand-written API type
    or `requestJson` call in a module that has moved to `callOp`; invalidate
    exactly the things an event names, never a whole project.

Spaces (K4) are the places inside a workspace where work lives: a
project, a team's space, someone's personal space or the workspace's own
space. They are stored in `projects` until K4.22 renames it, so new code
says space: new tables name `workspace_id` and `space_id`, never
`organization_id` or `project_id` (ruling R1), the kind is read through
`spaces::SpaceKind`, never compared as a literal, and only the spaces
module makes a space. Guards in `apps/server/src/spaces/guards.rs` hold
this: the stored kinds match `SpaceKind`, kind literals only go down, no
new code inserts a space, new tables use the new names, and every SQL
string that reads `conversations` or `messages` carries
`conversation_visible_to` (rule 7) or is listed, with its reason, in
`spaces/conversation_query_allowlist.txt`, which only shrinks.

Shared test fixtures are in `apps/server/tests/integration/support/`: a test
database from the run's template, one app builder, a world with people,
agents and connected apps, two workspaces, and a `Caller` that runs one
operation as each kind of account. Use them instead of copying another file's
setup.

## Architecture rules

- A new write is an operation in `apps/server/src/<module>/ops.rs`; never
  a hand-written route or tool (the `add-operation` skill).
- Decisions that touch no database live in the kernel crate (`crates/kernel`:
  permissions and roles, the access decision, what a holding is narrowed to,
  request receipts, lease timing, run states). It depends on nothing that
  does I/O, and the server decides none of this itself. Everything else
  stays in one server crate until its module boundaries are proven.
- Keep provider-specific JSON inside provider modules.
- Resolve Actor identity server-side; clients cannot choose authorship.
- Conversation access follows rule 7 above: `conversation_visible_to` paired
  with a membership check, or `conversation_readable_by`, its one-call
  wrapper (ruling R32), which adds nothing to it.
- MCP calls are checked against the caller's current memberships every time
  (`actor_can_access_project`, migration 0042). Apps connected by a person act
  as that person; agents act as themselves. See
  `docs/plans/agent-interface.md` for the tools.
- Keep application Threads, Agent Runs, and provider sessions separate.
- Use argument arrays for Git and process execution; never interpolate a shell
  command from user input.
- Never expose secrets to the browser, logs, database records, provider child
  environments, or repository files.
