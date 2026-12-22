# The server's database role

The server connects to PostgreSQL as one role, the one in
`AGENT_WORKSPACE_DATABASE_URL`. That role must be a plain one: not a
superuser, and without `BYPASSRLS`.

## Why

Every table that holds a workspace's rows has row security, forced, so the
database itself keeps a query inside the workspaces its scope names
(`apps/server/src/tenancy/`), and keeps DMs and groups to the people in them.
PostgreSQL applies none of that to a superuser or to a role with `BYPASSRLS`,
whatever the tables say. A server connected as one still works, and every
row rule is decoration: a query that forgets its filter reads every
workspace.

A PostgreSQL container starts with one role, a superuser named after
`POSTGRES_USER`. A server set up by pointing it at that role (which is what
`docker-compose.dev.yml` and the first self-hosted guide did) is in exactly
this position.

## What the server does about it

- With `AGENT_WORKSPACE_ENV=production`, the server refuses to start as such
  a role and says which role it is. `preflight` reports the same thing as a
  failure, so `deploy-release.sh` stops before it switches releases, with
  the old release still serving.
- In development and tests it logs a warning and carries on. The
  integration tests don't rely on the connection's role: they switch to a
  plain role themselves (`tests/integration/support/db.rs`).

Maintenance subcommands (`bootstrap-admin`, `user-password-rotate`, backups)
aren't refused; only serving is.

## Moving a server to a plain role

`deploy/redhat/app-role.sql` makes the role `aw_app` (it may log in, and
nothing else) and gives it everything the app made in the `public` schema:
tables, views, sequences, functions, types and the schema itself. What an
extension made (`pg_trgm`) stays the administrator's. Nothing is copied,
dropped or rewritten, the administrator can still do everything afterwards,
and it is safe to run again.

On the Red Hat host, `deploy/redhat/agent-workspace-app-role` runs it through
`agent-workspace-psql` and sets the role's password from a file. Do it in
this order, so each step can be checked and undone on its own:

1. **Back up**, and validate the backup, as before any deploy.
2. **Make the role**, while the current release keeps serving as the
   administrator:

   ```bash
   sudo install -m 0600 /dev/null /root/aw_app.password
   openssl rand -hex 32 | sudo tee /root/aw_app.password >/dev/null
   sudo PGDATABASE=agent_workspace \
     deploy/redhat/agent-workspace-app-role /root/aw_app.password
   ```

   It prints anything in `public` that still isn't `aw_app`'s. Nothing
   should be listed.
3. **Point the server at it.** With `sudoedit`, change the role and password
   in `AGENT_WORKSPACE_DATABASE_URL` in
   `/etc/agent-workspace/agent-workspace.env` (keep a copy of the old line
   beside it, commented out), then restart the *current* release:

   ```bash
   sudo systemctl restart agent-workspace.service
   ```

   This is the first time the row rules bind the live data. Sign in, open a
   project, a channel and a DM, send a message, let an agent answer, and
   read `journalctl -u agent-workspace` for "row-level security" or
   "permission denied". If something that worked a minute ago doesn't, put
   the old line back and restart: that undoes it, and the ownership change
   can stay.
4. **Deploy as usual.** `preflight` now reports
   `database role "aw_app" is bound by the row rules`, and the migrations run
   as `aw_app`, which owns what they change.
5. Remove `/root/aw_app.password` once the server has been up for a while.

The administrator role stays as it is. Backups, restores and `psql` on the
host keep using it (`agent-workspace-pg-dump` reads under the backup scope
with `--enable-row-security`), and nothing but those scripts should.

## Search's indexes

`app-role.sql` also marks the database's full-text match
(`ts_match_vq`, behind `tsvector @@ tsquery`) `LEAKPROOF`. Without that,
PostgreSQL won't look a search's words up in an index on a table with row
rules, so every search reads every message and task its caller may see:
about 0.7 s at 400,000 messages, growing with the workspace. The match
answers only true or false and raises no error that depends on the row it
reads, so marking it reveals nothing; every row still passes the row rules.
Only a superuser can mark it, it is kept in that database's catalog, and a
dump doesn't carry it: run `agent-workspace-app-role` again after a restore.
`preflight` and Settings > Workspace > Server say whether it is on.

## After a restore

A dump restored with `--no-owner` (the restore drill, and "A real restore"
in `backups.md`) leaves every object owned by whoever restored it. Run
`agent-workspace-app-role` (without a password file, if the role already has
one in that cluster) against the restored database before the server is
pointed at it.

## Any other host

Any role works that owns the app's objects, may log in, and is neither a
superuser nor `BYPASSRLS`. Managed PostgreSQL gives you one by default. With
a plain container, run `app-role.sql` once as the container's superuser
(`psql -v ON_ERROR_STOP=1 -f deploy/redhat/app-role.sql`), set a password
with `\password aw_app`, and use that role in the server's address.
