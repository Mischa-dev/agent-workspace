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
