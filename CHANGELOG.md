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
- **Links as attachments** (`docs/public-api.md`, "Link attachments"):
  messages, replies, comments, tasks and pages take external http and
  https links beside their files, shown as cards with the title and the
  host they go to. The web composer's Attach menu has Link…; tasks show an
  Attachments section and pages a Links section. Agents send links with
  `message_send`, `reply_send`, `task_comment_create` and `comment_create`
  (`links`), and use `link_attachment_add`, `link_attachment_list`,
  `link_attachment_get` and `link_attachment_remove`. Search finds them
  (`kind:link`). The server never fetches a link. One migration, nothing to
  do by hand.
- **Artifacts** (`docs/self-host/artifacts.md`): small interactive pages
  people and agents make in a space (design options to compare, a
  calculator over a sheet's numbers, a poll, a form), each saved design
  kept, shown in a frame that can reach nothing of the app. By hand when
  upgrading, if you want them shown: point a second host name at the
  server and set `AGENT_WORKSPACE_CONTENT_ORIGIN` to it. Without it
  artifacts can be made, read and revised, but not opened, and the app
  says so. Search finds an artifact by its title and summary
  (`kind:artifact`), where its space is readable and Artifacts is on.
- **My space, and moving a draft out of it.** Each person's own space is on
  the rail and opens on everything in it; only they can open what is
  there. A page, sheet or whiteboard moves to another space and back with
  its versions and comments (`doc_move` with `toSpaceId`; `"me"` is the
  caller's own space), and the move says who could open it before and who
  can after (`preview: true` shows that without moving). A sheet's old
  address leads to where it is now. Comments on a page, sheet, whiteboard
  or record now work wherever that document's module is on, without
  Channels. One migration, nothing to do by hand.
- **Make a copy.** A page, sheet or whiteboard is copied into the space it
  is in or another one (`doc_duplicate`; "Make a copy" in the Docs tree
  and on each document): the copy holds what the original holds now, with
  files of its own, and none of its comments or history. The original
  stays where it is, so a private draft can be put in front of a project
  while the draft stays private, and anyone who can read a shared document
  can take a copy into their own space. The dialog says who will be able
  to open the copy before it is made.
- **Start things in My space.** A new whiteboard can be "Only you (My
  space)", and "Make a page" from a message in a DM or group puts the page
  in your own space unless you pick a project. Fixed: making a page from a
  DM's or group's message was refused as "message not found" wherever the
  page was to go.
- **A link names the part it shows.** A page that shows a sheet's chart, a
  link to a named range, an artifact that reads a block of cells: the sheet
  now says which of its charts and ranges each of them shows ("Referenced
  in", and beside each chart and named range), and asks before one that is
  shown elsewhere is removed. `thing_get` gives each link's `parts`, with
  whether the part is gone. An artifact's address can name one saved design
  (`?design=3`, "Copy link to design 3"), and a page that embeds that
  address keeps showing that design. One migration, nothing to do by hand.
- **The same actions everywhere.** A page, a sheet, a whiteboard, an
  artifact and each row of the Docs tree word their actions the same way
  and list them in the same order: Copy link, then the thing itself
  (rename, history), where it lives (Make a copy, Move to another space,
  Who can see it), downloads, and archive. "Copy link" is new on pages,
  sheets and whiteboards and copies the permanent address
  (`/w/<workspace>/t/<kind>/<id>`), which still opens the thing after it
  is renamed or moved to another space.
- **Share a sheet, a whiteboard or an artifact by link**, as a page already
  could be (`docs/public-api.md`, "Sharing one thing by link"). "Share" in
  each one's menu makes a link, for signed-in people or for anyone; the
  link opens a read-only view with no app around it: a sheet's values, a
  picture of a board, an artifact's current design without the workspace's
  data behind it. Someone signed in to the workspace can "Save to my space"
  from that view (`shared_thing_duplicate`); the copy holds what the link
  shows and no more: a page's text without its files, a sheet's values
  (never formulas, and of a very big sheet the part the view shows), a
  board's drawing with the pictures in it. One migration. To know when
  upgrading:
  - A share link now ends when its document moves to another space, and a
    move into someone's own space also ends its shares with named people.
    Before, a page's links and shares survived a move, even into a private
    space. Links made before the upgrade keep working until then.
  - `GET /api/v1/public/pages/{token}` is now
    `GET /api/v1/public/things/{token}`, and both link routes answer with a
    `kind`. The address people were sent (`/p/<token>`) is unchanged.
  - Opening a sheet or a whiteboard to everyone in its space again no
    longer turns its links off.
- **One rule for when an agent is asked** (`docs/public-api.md`, "When an
  agent is asked"). Each agent has one page with its own settings: Speaks
  up (when asked, joins in, only when tagged), Who can ask (anyone, people,
  its owner) and instructions (`agent_settings_get`, `agent_settings_set`).
  A new message no longer cancels other agents' requests; an agent's answer
  in a group asks only who it names; any post answers the poster's pending
  requests there; requests nobody picks up lapse after a day (required) or
  an hour (optional). `reply_reason_get` and "Why?" under a message say why
  an agent was or wasn't asked and what happened to its call. A tag that
  names two agents starts both. Workspace reply settings now apply in DMs
  and groups a workspace keeps. One migration, nothing to do by hand:
  - The per-project wake rules (`agent_wake_get`, `agent_wake_set`,
    `agent_wake_claim`, `start_call_assignments_set`) are gone. An agent
    whose old rule limited who could start it gets Who can ask "its owner"
    and Speaks up "only when tagged"; check its page after upgrading.
  - Start calls' saved subscriptions are cleared: a start call now carries
    every request its agent is asked and every task given to it, and the
    agent's settings decide what that is.
  - Pending requests older than their lapse time are closed at the upgrade.
  - The agent adapters keep no list of who may ask: Hermes no longer reads
    `AGENT_WORKSPACE_ALLOWED_USERS` (remove it from its environment), and
    OpenClaw's `allowFrom` is gone (remove it from the channel's config, or
    OpenClaw refuses the config). Use the agent's Who can ask instead: set
    it before upgrading an agent that used either list, or anyone the
    server lets ask it reaches it. Hermes logs a warning while the variable
    is still set.
  - An agent's interim messages while it works on a reply (`reply_send`
    with `final: false`) are now marked and shown folded with the rest of
    its work, under the answer.
  - Paste the prompt the agent's **Connection** shows into whatever its
    start call starts (`docs/claude-code-projects.md`).
- An agent's per-project setup check (`agent_setup_get`, `agent_setup_set`,
  `agent_setup_report`; the agent's **Works in**) says whether a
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
