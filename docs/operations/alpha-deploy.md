# Deploying main to the private host (alpha)

The live app on the Red Hat host was last deployed by hand, before the roadmap
workstreams (W0 to W17) merged. This is the one list of what a deploy of main
needs on top of the usual steps in `docs/self-hosted-red-hat.md`. Each merged
PR's description has the detail behind its line here.

## Before

Stage Node 24.22.1 with `install-toolchains.sh --node-only` and pass the
checks before cutover (CI fetches the pinned Node itself). Existing hosts also
need the reviewed application service unit installed and systemd reloaded;
`deploy-release.sh` does not replace that unit. Follow "Updating an existing
Node toolchain" in `docs/self-hosted-red-hat.md` for the staging, harness
checks, and unit/toolchain rollback steps. Keep the live release running until
those checks pass.

1. **Back up.** About 40 migrations run in one go, and an application-only
   rollback isn't possible once they have (see "Rollback boundary" in
   `docs/self-hosted-red-hat.md`). Take an ordinary backup with the current
   release's `agent-workspace-host-maintenance backup` and `validate` it, as
   that guide's "Retained upgrade" section says.
2. **Disk and memory.** `deploy-release.sh` builds under a 10 GB memory cap
   with 4 cargo jobs (`AGENT_WORKSPACE_BUILD_MEMORY_MAX`, `CARGO_BUILD_JOBS`).
   Leave 15 GB free on the disk for the build and the new release.
3. **Reverse proxy.** Whiteboard images upload up to 4 MiB each. Raise any
   request body cap below 6 MiB for `/api/v1/whiteboards/` and `/api/v1/mcp`
   (agents send files there, base64, up to 4 MiB). Files on messages and tasks
   (W20) upload as the raw body to `/api/v1/conversations/*/files` and
   `/api/v1/projects/*/work-items/*/files`, up to the workspace's
   `files.max_upload_mb` setting (25 MB by default, 100 MB at most): give
   those paths a cap of 100 MiB, and a body timeout long enough for slow phone
   uploads.

4. **Database role.** The server now refuses to start, and `preflight`
   fails, when its database role is a superuser or has `BYPASSRLS`: row
   security doesn't bind such a role, and the host's first setup connected
   as the container's superuser. Once, before the first deploy that has
   this check, move the server to the plain role `aw_app` with
   `deploy/redhat/agent-workspace-app-role`, following
   `docs/operations/database-role.md` step by step (it switches the current
   release first, so the row rules binding live data is checked apart from
   the new release).

## Deploy

Once the updater is set up (`docs/operations/updates.md`), a new version is
approved in the app instead, and these steps are for when it can't be.

Transfer the exact commit (credential-free, as the guide says), then:

```bash
cd /home/bot/deployments/agent-workspace
./deploy/redhat/deploy-release.sh
```

If the host can't spare the memory for the server's release compile (it
needs more than 8 GB, and the host has about 9 GB free beside its other
services), build on GitHub instead: run the **Host release** workflow on the
exact commit, check the tarball against its `.sha256`, unpack it on the host,
and give the script its folder (the checkout must be at the same commit):

```bash
AGENT_WORKSPACE_PREBUILT=/var/tmp/agent-workspace-<commit>-linux-arm64 \
  ./deploy/redhat/deploy-release.sh
```

The script builds, installs the release and runs the new build's `preflight`
against the live configuration and database before switching. `preflight`
keeps nothing. It reports:

- the keyring
- the codex and claude CLIs
- GitHub App setup
- the number of trusted webhook origins
- free disk
- the migrations it will run
- whether those migrations apply to the live data

For the last one it rehearses them: it applies each migration still to run to
the live database inside one transaction and rolls it back. A migration that
the live rows refuse (a constraint they break, a trigger that stops an
update) is named with the database's reason while the old release is still
serving. While the rehearsal runs, requests that touch a table a migration
changes wait, as they would during the migration itself; it gives up, with a
warning, on a table that stays busy for five seconds. It holds every lock
until the rollback, so with very many migrations to run it stops, with a
warning that says how many it tried, before it holds half the locks
PostgreSQL has (`max_locks_per_transaction` × `max_connections`). Its
transaction can't be committed, so nothing it applies is kept. To deploy
without it,
set `AGENT_WORKSPACE_PREFLIGHT_NO_REHEARSAL=1` for the script (`preflight
--no-rehearsal` by hand).

It stops the deploy when:

- the keyring is configured but can't be read
- the disk is too full
- the database has migrations this build doesn't know
- a migration changed after it ran
- a migration stops on the live data

Missing optional setup only gives a warning. After the switch, the script waits
for `/health/ready`, checks `/health/version` names the new commit, and turns
on the nightly backup timer if `/etc/agent-workspace/backup.env` exists.

Settings › General shows the running commit under "Server version".

## After: server settings (`sudoedit /etc/agent-workspace/agent-workspace.env`)

Restart the service after editing.

- **Secrets keyring (W1).** Live updates in the browser (their tickets are
  signed with it), two-factor, AI provider keys, push and webhook secrets
  all need it, and `preflight` fails without one. Create it with the new
  release, as the service user,
  outside any Git work tree (etckeeper's `/etc` counts):
  `sudo /opt/agent-workspace/current/bin/agent-workspace-service-command secret-key-init --path <path>`,
  then set `AGENT_WORKSPACE_SECRETS_KEY_PATH=<path>`. Back the keyring up
  separately from the database (`docs/operations/secret-rotation.md`).
- **Crew wakeups.** Add `AGENT_WORKSPACE_WEBHOOK_TRUSTED_ORIGINS=<the crew's private origin>`
  so wakeup webhooks to private or Tailscale addresses are allowed. Outgoing
  webhooks (W14) to private targets need their origins listed there too.
- **Push (W9).** Optional `AGENT_WORKSPACE_PUSH_CONTACT=mailto:...`. Push needs
  the keyring, the app served over HTTPS, and outbound HTTPS to the push
  services (FCM, Mozilla, Apple, Windows). VAPID keys are made on first use.
- **Post-quantum TLS (AWD-238).** Optional
  `AGENT_WORKSPACE_TLS_POST_QUANTUM=require` makes every outbound connection
  use the post-quantum key exchange or fail. Run
  `agent-workspace-server tls-check <host>` for each service first; the
  default (`prefer`) needs nothing set
  (`docs/operations/cryptography.md`).
- **Codex Cloud (W7).** A `codex` CLI on the service PATH that supports
  `codex cloud` (0.163 or later), and a Codex provider account signed in with
  ChatGPT. `AGENT_WORKSPACE_CODEX_CLOUD_POLL_MILLISECONDS` is optional.
- **Claude Code (W12).** The `claude` CLI (2.1.0 or later) on the service PATH,
  or `AGENT_WORKSPACE_CLAUDE_BINARY`. Sign each Claude provider account in
  once, with `CLAUDE_CONFIG_DIR=<account home>/.claude claude auth login`, or
  give it an API key. Cloud Claude runs need an Anthropic API key account and
  a Managed Agents environment id in the project's environment settings.
- **Own harnesses (W12).** Optional `AGENT_WORKSPACE_COMMAND_HARNESS_DIRS` for
  command harnesses.
- **GitHub (W8, W11).** Optional GitHub App settings. To import GitHub issues,
  give the App the Issues: read permission.
- **Email (W19).** Nothing goes in this file: an owner sets SMTP in the app
  (below). The SMTP password is kept in the keyring, so the keyring must exist,
  and the host needs outbound access to the mail server's port (587 for
  STARTTLS or 465 for TLS). Links in emails use the public origin, so
  `AGENT_WORKSPACE_PUBLIC_ORIGIN` must be the address people open.
- **Later, reminders and scheduling (W21).** Nothing goes in this file. The
  migration `20261017160000_later_and_scheduling.sql` runs with the rest.
  Reminders and scheduled messages are background jobs, so they fire only
  while the service runs. Their push notifications offer Done and Snooze
  through the updated service worker (`dist/sw.js`, part of the web build); an
  installed home-screen app picks it up the next time it opens, and on Android
  re-adding the app forces it if the old buttons stay.
- **Agent skills and handoffs (W22).** Nothing goes in this file. The
  migration `20261017170000_agent_skills_and_handoffs.sql` runs with the rest.
  If the reverse proxy only forwards some paths to the server, add
  `/llms.txt` and `/mcp-tools.md` next to `/connect.md`.
- **Files and link previews (W20).** Nothing new goes in this file. Uploaded
  files live in `<data root>/files` (`/var/lib/agent-workspace/files`), which
  the server creates; the nightly backup now includes it (installed
  `agent-workspace-backup` and any `BACKUP_DATA_PATHS` in `backup.env` must
  list `files`). Uploads count toward `AGENT_WORKSPACE_DATA_QUOTA_BYTES` and
  the free-disk watermark like other data. Link previews fetch public pages
  from the server, so it needs outbound HTTP and HTTPS; private, loopback and
  Tailscale addresses are always refused. The CSP is unchanged: pictures and
  preview images are served from the app's own origin.
- **Bug sweep (2026-10-18).** Nothing goes in this file. The migrations
  `20261017200000_push_action_approval.sql` and
  `20261017200100_agent_saved_items.sql` run with the rest. Approve, Deny and
  Answer buttons on pushes sent before the deploy stop working (they open the
  app instead of acting); new pushes have working buttons. Drafts and unsent
  messages kept on a device from before the deploy are forgotten once, the
  first time the app opens, because they are now kept per person.
- **Runs and models (2026-10-19).** Nothing goes in this file and there's no
  migration. Run defaults, environments, model lists, suggestions and the
  launch prompt now share one Runs and models page in workspace and in project
  settings; links to the old pages redirect. The environment new runs use is
  now set per project only, so a workspace-wide or personal value for it, if
  one was saved, stops applying: set it on the project's page instead.

- **Reliability and security (2026-10-28).** The migration
  `20261028060000_server_operators.sql` runs with the rest. Two optional
  settings:
  - `AGENT_WORKSPACE_OPERATOR_LOGINS=<login>,<login>`: Settings › Workspace ›
    Server (checks, backups, the job queue) is now only for the server's
    operators, who are whoever ran `bootstrap-admin` plus the logins listed
    here. Before deploying, check that the owner's login has that row:
    `SELECT u.login_name FROM audit_events a JOIN users u ON u.actor_id = a.actor_id WHERE a.action = 'identity.bootstrap_admin' AND a.outcome = 'succeeded';`
    If it's missing, list the owner's login here.
  - `AGENT_WORKSPACE_ALLOW_PRIVATE_ADDRESSES=true`: the model provider address
    (`ai.base_url`) and the SMTP server must now be public addresses, and SMTP
    must use a mail port (25, 465, 587 or 2525). Set this only for a model or
    mail relay on this machine or a private network.

  Password resets keep connected apps unless the person ticks "Also
  disconnect my connected apps". Picture uploads whose location data can't be
  removed are refused instead of stored as they came. Reconnect the
  "workspace" connector once after the deploy if it drops.
- **Keyboard, dragging and the polish leftovers (2026-10-28).** Nothing goes
  in this file. The migration `20261028070000_keyboard_drag_polish.sql` runs
  with the rest. The home-screen shortcuts (New task, Inbox, Messages) have
  their own icons now; an installed app shows them once the browser refreshes
  it, or when it's added to the home screen again.

## After: in the app

1. Sign in, open Settings › General and check "Server version".
2. Settings › Workspace › Runs and models: add the Anthropic key and press Test
   connection. Set a monthly budget if you want one.
3. Settings › Provider accounts: connect the Claude and Codex accounts runs
   should use.
4. Project settings › Repositories: connect the GitHub App for each project.
5. On the phone: open the site, add it to the home screen, then turn on push in
   Settings › Notifications from the installed app.
6. Launch one task from its page and watch it on Runs.
7. Settings › Workspace › Email: enter the SMTP server, sender address and
   password, save, and press Send test email. Then confirm your own address in
   Settings › Profile; password resets and email notifications only go to
   confirmed addresses, and "Forgot your password?" appears on sign-in once
   email works.
8. Settings › Workspace › Server: check that the checks are green and the last
   backup shows up after the first nightly run.
9. In any channel, type `/remind me to check the deploy in 2 minutes`. The
   reminder should reach the inbox and the phone, with Done and Snooze on the
   push. Later (the bookmark in the rail) lists it.
10. For each agent with a webhook (Agents page), press Send a test wakeup and
    check its runner answers.
11. Files (W20): Settings › Workspace has the upload size limit (25 MB), the
    workspace's file storage (10 GB) and link previews (on). Attach a picture
    to a message once to check uploads get through the proxy. On Android,
    remove and re-add the home-screen app so sharing pictures and files to it
    works (its share target changed).

## Nightly backups

Fill in `/etc/agent-workspace/backup.env` from
`deploy/redhat/backup.env.example` (off-host remote, age recipients, keyring
path), as `docs/operations/backups.md` describes. The recipients must be
post-quantum keys from `age-keygen -pq`, which needs age 1.3 or later on the
host. The next deploy enables the
timer; to start it now, run that guide's install step. Then run the restore
drill once.

Each run writes its outcome (start, finish, which steps worked; no paths or
remotes) to `/var/lib/agent-workspace/backup-status.json`, which the Server
page reads. Set `BACKUP_STATUS_FILE` in `backup.env` to put it elsewhere, but
it must stay in the app's data root for the page to see it.

