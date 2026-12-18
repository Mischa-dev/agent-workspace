# Changelog

Releases are numbered `0.N.0` until the public release. Each section says
what an operator needs to know: what changed, and anything to do by hand
before or after upgrading (a setting renamed, a step before stopping the old
server). Read the section for every release between yours and the new one.

## 0.1.0 (not released yet)

The first numbered release: the rebuilt foundations, and the first under
an open source licence.

- **Licence.** Agent Workspace is under the GNU Affero General Public
  License, version 3; the SDKs, the examples and the host protocol crates
  are under the Apache License 2.0 (`README.md`, "Licence"). The image
  carries `/app/LICENSE`.

- **Install.** One command installs a release with Docker or Podman
  Compose and prints the link that makes the first account
  (`deploy/install.sh`, [install](docs/self-host/install.md)). The Compose
  file now pulls the published image at the version `.env` pins
  (`AW_VERSION`) instead of building one. **If you run the Compose file
  from a checkout with an image you built,** add
  `COMPOSE_FILE=compose.yml:compose.build.yml` to `deploy/container/.env`
  (what `./init.sh --build` writes), or name your image with `AW_IMAGE` and
  `AW_VERSION`.
- **First run.** `agent-workspace-server setup-link` prints a one-time
  link to the setup page with the code filled in. A new workspace starts
  with a project, a channel and a guide page, and setup's third step is
  connecting an agent with one pasted message. Setup shows the steps about
  a code host and accounts for runs only on a server that can start runs.
- **From a terminal.** `agent-workspace-server help` lists every command,
  `--version` prints the version, a mistyped command changes nothing, and
  `doctor` is another name for `preflight`.
- **Backups under Compose.** The backup service can now record that it
  ran, so `doctor` and the Server page stop saying no backup was made.
- **Ready tasks.** In a project with no repository, a task no longer
  counts as unready for agents because it has none. Where a project has
  several and none is picked, it still does.
- The connector reports the server's real version to the clients that
  connect to it (it said `0.7.0` whatever was installed).
- **Sign-in providers are a list** (`docs/self-host/sign-in.md`): any
  number of OpenID Connect issuers and WorkOS, passwords optional, one
  provider automatic, sign-out at the provider and back-channel logout,
  several identities per account, and an operator page (Settings ›
  Workspace › Sign-in). By hand when upgrading:
  - An OpenID Connect issuer's verified email no longer links an existing
    account by itself. Set `AGENT_WORKSPACE_OIDC_TRUST_EMAIL=true` to keep
    that, or have people link it in Account settings.
  - Signing out at an OpenID Connect issuer is on by default: allow
    `<public origin>/sign-in?signedOut=1` as a post-logout redirect there,
    or set `AGENT_WORKSPACE_OIDC_LOGOUT=local`.
  - `POST /api/v1/auth/logout` answers `200` with `{"redirect": …}`
    instead of `204`. `GET /api/v1/auth/workos` and
    `POST /api/v1/auth/oidc/link` are gone: `GET /api/v1/account/sign-in`
    and `POST /api/v1/account/sign-in/link` replace them.
  - One migration moves `oidc_identities` and `workos_identities` into
    `sign_in_identities` and renames the session columns; sign-ins under
    way during the upgrade start again.
- **Search uses its indexes** once the database's administrator runs
  `deploy/redhat/app-role.sql` again (on the Red Hat host,
  `sudo PGDATABASE=agent_workspace deploy/redhat/agent-workspace-app-role`
  without a password file), and again after any restore. It marks the
  full-text match leakproof, which only a superuser can do
  (`docs/operations/database-role.md`, "Search's indexes"). Without it
  search works as before, reading everything; `preflight` warns.
- **Upgrading from a build before 0.1.0** (only the project's own server
  ran one): let the old server drain before stopping it, then start the
  new one, which converts existing rows once as it migrates.
- Several `work` processes may start at once: one takes the
  `server.startup` lease and migrates, the others wait
  (`AGENT_WORKSPACE_STARTUP_WAIT_SECONDS`, default 600) and then start.
- Update check: set `AGENT_WORKSPACE_UPDATE_CHECK_URL` to the release feed
  of the source you install from, and the Server page and `preflight` say
  when a newer release is out. It sends nothing but the running version in
  its user agent; `AGENT_WORKSPACE_UPDATE_CHECK=off` turns it off.
- Files in a DM or group never go to a workspace's own bucket; they stay in
  the server's store.
- Upload by link works on every install: where files are kept on the
  server's disk, `file_upload_start` now answers with a link on the server's
  own address (`PUT /api/v1/file-uploads/{token}`) instead of refusing, so
  an agent can attach a picture without writing its bytes into a tool call.
  A proxy in front of the server must pass a `PUT` body up to the upload
  limit on that path.
- Start calls: a connection can wake an agent that isn't running by
  posting to an address with a kept secret in a header, instead of a signed
  webhook (`docs/public-api.md`, "Start calls"; a project's Agents
  settings). Two migrations, nothing to do by hand.
- Repository watches: an account can ask to be woken, without a mention,
  when the checks of a linked pull request change and when a workflow it
  names finishes (`code_watch_set`; `docs/public-api.md`, "Repository
  watches"). One migration. Check changes need nothing by hand. To hear
  finished workflow runs, give the GitHub App the "Actions: read-only"
  permission and the "Workflow run" event, accept the permission on each
  installation, and link the installation again in the space's GitHub
  settings (`docs/compatibility/github-app.md`, "Webhook boundary").
- Wakes on a task: each assignment or handover keeps a receipt of whether
  the wake was delivered, whether a claim took it, and the result or
  blocker left after it, shown on the task as "Wake-ups"
  (`task_wake_list`). `task_claim` takes the wake's id, and the server allows
  one claim per wake. One migration.
- **Start calls are no longer started by assigned tasks by default**, only
  by mentions and required replies. A project turns assigned tasks on for
  an agent's start call in its Agents settings ("In this project"), or
  with `start_call_assignments_set`. The migration takes assignments out of
  the subscription the server saved for a start call set up without its
  own (no filters, replies, mentions and assignments); one with any other
  subscriptions keeps them as they are. After upgrading, turn assigned
  tasks back on in each project that should have them.
- An agent's per-project setup check (`agent_setup_get`, `agent_setup_set`,
  `agent_setup_report`; the same "In this project" panel) says whether a
  project agent is ready and what is missing
  (`docs/claude-code-projects.md`, "Set up a second project").
- Database connections keep 500 prepared statements each (was 100; a
  request runs more than that, so PostgreSQL planned the same queries again
  on every request). **If you set
  `AGENT_WORKSPACE_DATABASE_STATEMENT_CACHE=0`, remove it:** the server now
  refuses to start with it, because the database driver then leaves every
  statement it prepares on the connection and its PostgreSQL process grows
  without end. Behind a transaction-mode pooler, turn on the pooler's own
  prepared statements instead (PgBouncer 1.21 or later:
  `max_prepared_statements`).
- The usage ledger (one row per counted message and agent call) is trimmed
  to 35 days by the daily retention job; the day and month totals stay.
  Nothing to do by hand.
- A pooled database connection is kept for a day (was 30 minutes).
  PostgreSQL keeps a statement's plan with its connection, so a new
  connection is slow until it has run each statement a few times, and on a
  quiet server that was most of the time. Nothing to do by hand; count on
  the server's connections staying open.
- The server raises its own limit on open files when it starts (to 65,536,
  or as far as the hard limit it was started with allows). A service
  manager starts a process with 1,024, each live connection holds one, and
  at about a thousand of them the server answered nothing more, health
  checks included, without a line in its log. Nothing to do by hand unless
  the hard limit is low too; the server then says so as it starts. An error
  from a library the log filter doesn't name is now written as well.
  An open live connection holds about 27 kB of memory (was 141 kB).
- Post-quantum readiness
  ([cryptography.md](docs/operations/cryptography.md)): every outbound TLS
  connection (model providers, GitHub, email, push, webhooks, the database,
  hosts) offers the hybrid X25519MLKEM768 key exchange first;
  `AGENT_WORKSPACE_TLS_POST_QUANTUM=require` offers nothing else, and
  `agent-workspace-server tls-check HOST` says what a service settles on.
  Live tickets and publishes are signed with Ed25519 and ML-DSA-87 together
  (contract version 2; version 1 tickets are refused, and a ticket lasts
  five minutes, so none outlive the upgrade for long). Push notifications no
  longer carry their words; the phone fetches them from the server. **Before
  upgrading with encrypted backups:** the backup tools now refuse classical
  age keys. Make new keys with `age-keygen -pq` (age 1.3 or later), or set
  `BACKUP_CLASSICAL_RECIPIENTS=allow` / pass `--classical-recipients allow`.
