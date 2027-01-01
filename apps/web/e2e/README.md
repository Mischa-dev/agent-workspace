# Browser smoke tests

A few Playwright flows in a real Chromium, against the real server and a
throwaway PostgreSQL database. They're here to catch what parallel PRs break
between them (sign-in, the task board, a page that no longer renders), not to
be a test matrix. Unit and component tests stay in `src/` with Vitest.

## What's covered

- `smoke.spec.ts`
  - signing in with a password lands on Home with the seeded Project in the rail
  - a wrong password shows an error and stays on the sign-in page
  - creating a task from the Tasks page (it opens in the task panel),
    then moving it on the board: Backlog → Ready with the keyboard (Space,
    an arrow, Space), Ready → In Progress by dragging, and checking it's still
    there after a reload
- `single-sign-on.spec.ts`: the whole WorkOS round trip against a local
  stand-in (`workos-stand-in.ts`, on `localhost` so the browser treats it as
  another site): linking single sign-on from a password session, signing in
  with it, staying signed in past the server's periodic check with WorkOS,
  signing out, and the message for a WorkOS account that isn't linked
- `static-host.spec.ts`: the built app served as plain files from its own
  origin (with only a `client-config` file pointing at the API) signs in and
  works against the server on another origin. CI passes its web build as
  `E2E_STATIC_DIST`; run alone, the spec builds one into `e2e-output/`
- `whiteboards.spec.ts`: creating a whiteboard, drawing a rectangle on it,
  seeing a second tab on the same board pull the change from the live stream,
  and finding it still there after a reload
- `fields.spec.ts`: custom fields (AWD-89) at 1440 and 390 px in light and
  dark: Settings › Fields, a task with every kind of value and its choice
  editor, the list with field columns, and board cards. Each page must render
  without sideways scrolling; the PNGs land beside the other screenshots.
- `screenshots.spec.ts`: Home, Whiteboards, a project channel, the task list and
  board, Appearance, Webhooks, API reference, Automation rules and both Runs and models
  settings pages, each in light and dark ("Match system" with
  the browser's color scheme). Each page must render without uncaught errors
  and resolve to the expected theme. The PNGs land in
  `e2e-output/screenshots/` as artifacts; they're never compared against
  committed images.
- `automations.spec.ts`: an automation rule built from the pickers and an
  operation's own form, then tried, which shows what it would do and writes
  nothing (W1.42)
- `offline.spec.ts`: with "Read offline" on, a page and a channel opened
  earlier still read after the connection goes and the app opens again;
  turning it off forgets what the device kept (W1.31)
- `perf.spec.ts`: speed on an emulated mid-range phone, release host only
  (see below)
- `tour/`: the UI tour (AWD-84), with its own config and seed and not part
  of CI. `tools/ui-tour/run.sh` makes 15 key screens at 1440 and 390 px in
  light and dark against a busy seeded workspace; see
  `docs/plans/ui-hill-climb/round-0.md`.
- `acceptance/`: seven long walks of the integrated workspace (AWD-340),
  one per scenario, each through several features at once with a second
  person, agents with full and read-only connections, and a signed-out
  visitor: design alternatives tied to a pull request; a budget chart shown
  in a page, on a board and in a what-if, with a teammate removed and
  Sheets switched off and on; a draft from My space to a project to a
  template; a suggestion, a large paste and a board edited from two
  browsers with one of them offline; one of each kind published and
  revoked; a listening page with one vote each; and a rule that makes one
  task from an approved response despite retries, with a file store that
  goes away, modules off and a read-only agent. Helpers in
  `support/acceptance.ts` (`agentIn`, `teammate`, `sql`). What a scenario
  asks for and the app doesn't do is recorded with `notBuilt(...)`, an
  annotation in the run's report, never skipped silently.
- `done/`: the test for "done" (END-STATE section 1), one spec per item,
  run by the `desktop` (1440×900) and `phone` (Pixel 7) projects. Items whose
  parts don't exist yet are `test.fixme` with an `owner` annotation naming
  the workstreams that build them; `support/owners-reporter.ts` lists them
  after each run. Helpers in `support/done.ts`: `setModules` (switch modules,
  then `restore()`), `look` (four screenshots: 1440 and 390 px, light and
  dark), `asAgent` (call a v2 operation with an agent's token) and `writer`
  (the signed-in context's write headers). The workstream that builds an
  item replaces its fixme in `done/items.spec.ts` with `done/NN-<name>.spec.ts`.

## Running locally

You need the server binary, a PostgreSQL you can create databases on, and a
Chromium Playwright can launch.

```bash
cargo build -p agent-workspace-server
export E2E_DATABASE_BASE=postgres://user:password@127.0.0.1:5432   # no database name
corepack pnpm test:e2e                                               # from the repo root
```

If Playwright's own Chromium isn't installed, either install it
(`corepack pnpm --filter @agent-workspace/web exec playwright install chromium`)
or point at one you have: `PLAYWRIGHT_CHROMIUM_EXECUTABLE=/path/to/chrome`.

Other knobs: `E2E_SERVER_BINARY` (default `target/debug/agent-workspace-server`),
`E2E_DATABASE_NAME` (default `aw_e2e`; must start with `aw_e2e`),
`E2E_SERVER_PORT` (default 3190; the webhook listener takes the next port and
the WorkOS stand-in the one after) and
`E2E_WEB_PORT` (default 5190). The defaults stay clear of the usual dev ports,
so a running `pnpm dev` is left alone. To run two at once, give each its own
ports, database name and `E2E_RUN` (a folder name under `e2e-output/`).

Results, traces of failed tests, the HTML report and `server.log` go to
`apps/web/e2e-output/` (gitignored). `npx playwright show-report e2e-output/report`
from `apps/web` opens the report.

### Review the conversation and the work it links to

These commands are for an isolated test host with a disposable PostgreSQL
instance. On project machines, follow
[the build controls](../../../docs/operations/build-machines.md) first.
Use the pinned tools, Python 3, `createdb`, `dropdb` and an installed Chromium
as above. In a shell at the repository root set `E2E_DATABASE_BASE` to the
test instance's connection URL without a database name. **Every Playwright
invocation force-drops and recreates the named database.** Run one at a time.

```bash
set -eu
: "${E2E_DATABASE_BASE:?Set the disposable test database base URL}"
export E2E_DATABASE_NAME="aw_e2e_review_$$"
export CI=1 CARGO_BUILD_JOBS=2 RUST_TEST_THREADS=2 CARGO_INCREMENTAL=0
export CARGO_PROFILE_DEV_DEBUG=0 CARGO_PROFILE_TEST_DEBUG=0
export NODE_OPTIONS=--max-old-space-size=2048 AW_WEB_SINGLE_WORKER=1
corepack pnpm install --frozen-lockfile
corepack pnpm check
corepack pnpm check:assets
cargo build -p agent-workspace-server

corepack pnpm --filter @agent-workspace/web exec playwright test \
  --project=chromium --workers=1 --global-timeout=1200000 \
  e2e/conversation-review.spec.ts e2e/reading.spec.ts e2e/board-movement.spec.ts \
  e2e/gallery.spec.ts e2e/offline.spec.ts e2e/phone.spec.ts \
  e2e/phone-conversation.spec.ts e2e/working-notes.spec.ts e2e/keyboard.spec.ts \
  e2e/fields.spec.ts e2e/files.spec.ts e2e/pieces.spec.ts e2e/smoke.spec.ts
corepack pnpm --filter @agent-workspace/web exec playwright test \
  --project=desktop --project=phone --workers=1 --global-timeout=600000 \
  e2e/done/07-agents-at-a-glance.spec.ts e2e/done/08-modules.spec.ts
corepack pnpm --filter @agent-workspace/web exec playwright test \
  --project=chromium --workers=1 --global-timeout=1200000 e2e/accessibility.spec.ts
corepack pnpm --filter @agent-workspace/web exec playwright test \
  --config=playwright.tour.config.ts --workers=1 --global-timeout=1800000
```

The browser projects use separate contexts and one worker. The keyboard,
pointer and rejected board moves each start in a fresh space. Check the
runner's skip count separately from passes. Each invocation replaces its
test report, so inspect a failure before running the next command.

Compare these artifacts under `apps/web/e2e-output/` between revisions,
keeping each revision's PNGs separate. Leave session state and traces local.

| Folder | What to inspect |
| --- | --- |
| `screenshots/review/` | Follow the ledger message, read the evidence and proposed change, comment, then return to the same line and send the draft. Check attachments while typing, inbox and run requests, offline retry, thread widths, list and board. |
| `screenshots/gallery/` | Check the same decision, tool output, labels and controls in every preset at compact density with large text. Compare the custom theme's light and dark token and CSS overrides before and after a preview. |
| `tour/index.html` | Compare the busy workspace at 390×844 and 1440×900 in light and dark, including channels, pages, navigation, search and settings. |

For the original conversation alone, on a prepared baseline revision with
the synthetic fixture run
`corepack pnpm --filter @agent-workspace/web exec playwright test --project=chromium --workers=1 --global-timeout=600000 e2e/conversation-review.spec.ts`.
The tour command works on either revision. The phone tests emulate Chromium
viewports. A shorter content viewport checks the space left for typing.
Check the installed app, native keyboard, safe areas, focus, scrolling and
system Back on real devices as well.

### Speed (release host only)

`perf.spec.ts` (W1.33) times the built app on an emulated mid-range phone (4x
slower CPU, a mobile connection) against a 10,000-row collection and a busy
channel, from the app's own `aw:route-ready` marks. It skips itself unless
`E2E_PERF=1`, because timings need steady hardware, so it runs on the release
host with a release server build:

```bash
cargo build --release -p agent-workspace-server
E2E_PERF=1 E2E_SERVER_BINARY=target/release/agent-workspace-server \
  corepack pnpm --filter @agent-workspace/web exec playwright test e2e/perf.spec.ts --project chromium
```

It always writes `e2e-output/perf/report.json` and prints each time against
its target (the web plan's 3.9) and the stored baseline (`e2e/perf-baseline.json`).
It fails only when a time is more than 25% over its target.
`E2E_PERF_BASELINE=write` stores the run as the new baseline.

## How it's set up

`global-setup.ts`:

1. drops and recreates the `aw_e2e` database;
2. creates the first User with the real `bootstrap-admin` command.
   It only takes its password from a terminal, so `bootstrap-admin.py` answers
   the prompts on a pseudo-terminal; the password is random per run and only
   ever passes through stdin;
3. starts the server from an empty temp directory (so no `.env` leaks in) in
   `development` mode on its own ports, with only the variables it needs;
4. through the public API, signs in, creates a Project with a `#general`
   channel, a message and a task, and saves the signed-in session for
   the screenshot spec.

Playwright starts Vite's dev server itself, with
`AGENT_WORKSPACE_API_PROXY_TARGET` pointing its `/api` proxy at that server.
With `E2E_STATIC_DIST=dist` it serves that build of the app instead (make it
first with `corepack pnpm exec vite build`), which is what CI does: pages load
faster, and it is what people use.
On teardown the server stops and the database is dropped.

In CI, `tools/ci/checks.sh` runs this as the last web step ("web browser
smoke"). It builds the server from the tree first, and skips with a note when
PostgreSQL or a Chromium for Playwright isn't available on the machine. GitHub
splits the tests over several jobs, and each job runs two lanes side by side,
each with its own server, database, ports and `e2e-output/lane-<i>` folder.
`tools/ci/e2e_shard.py` deals the tests out by the times in
`tools/ci/e2e-test-times.tsv`.

## TODO

Flows from the roadmap item that wait for other work to land:

- [ ] Start a run on the demo adapter from a task and watch it finish
      (needs the demo adapter; the server must then run with
      `AGENT_WORKSPACE_DEMO_EXECUTOR=true`, which is development-only, as here).

### Workspace responsiveness (AWD-348)

Run `responsiveness.spec.ts` on its own on an idle test host, against the same-origin production web build. As above, use a **disposable local PostgreSQL** instance. Playwright drops and recreates the named database. The fixture inserts synthetic records in bulk after the normal task create, so don't run other scenarios against it.

```bash
cargo build -p agent-workspace-server --locked
corepack pnpm build
export E2E_DATABASE_NAME=aw_e2e_responsiveness
export E2E_STATIC_DIST="$PWD/apps/web/dist"
E2E_RESPONSIVENESS=1 corepack pnpm --filter @agent-workspace/web exec playwright test \
  --project=chromium e2e/responsiveness.spec.ts
```

The fixture has 10,000 tasks across seven statuses and five priorities, assignees, due dates, a label on every second task, 20 unused labels, 30 pages, a channel and a DM with a second test account. The status board starts in a fresh context at each size. Other pages have a warm browser asset cache but a new document and query client. The final Home visit uses the actual sidebar or phone tab with stale data, holds the refresh, then returns a 503. Browser service workers are disabled in this measurement to keep the request log complete.

The Playwright report's **first screens** attachment records the time from navigation to visible content, first contentful paint, long tasks, DOM size, task bundle timing, completed start response sizes and an API waterfall through the first matching frame. A start stream still arriving when the page renders may have no size yet. The waterfall includes background traffic such as live updates. The test checks required page reads separately from speculative requests, presence, and writes. It also exercises card selection and keyboard navigation past the currently mounted task rows. An opening message or page title alone does not count as a board or DM. It measures a cold board link separately from switching an open List to Board through the toolbar or the phone’s View options. The target for each is under 1,000 ms on a stable host. Run the same test against both revisions with the same build profile. Use several runs to compare timings.

For SQL counts, set `E2E_STATEMENTS=1` only if the disposable server preloads `pg_stat_statements` and its template database includes that extension. The report gives per-database statement deltas (including transaction control, background jobs and the sampler) and the number of view-engine page queries. The sampler fails the run if counters were evicted or reset during a measurement. A fresh PostgreSQL 17 cluster with `pg_stat_statements.max=50000` has room for repeated runs. It never resets server statistics. The ordinary `start.spec.ts` checks the request contracts without wall-clock thresholds or an extension.
