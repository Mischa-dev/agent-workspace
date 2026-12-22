# Backups

The daily backup makes an encrypted copy of everything that cannot be rebuilt,
copies it off the host, and prunes old copies. A restore drill proves that the
off-host copy can be restored.

This page is the Red Hat host's setup. The server binary has the same
commands built in (`backup create|schedule|key`, `restore`, `restore
drill`), writing the same set format, for any other host: see
`docs/self-host/backups.md`.

## What is backed up

Each run writes one **set**: a directory named by its UTC start time, such as
`20261016T033000Z`.

| File | Contents |
| --- | --- |
| `database.dump.age` | `pg_dump --format=custom` of the live database, encrypted. |
| `data.tar.gz.age` | Data root paths that cannot be rebuilt, encrypted. By default: `attachments`, `artifacts`, `files` (uploaded files) and `codex/profiles` (provider account homes). |
| `backup-info` | Plain text: set time, database name, latest migration version, release. No secrets. |
| `SHA256SUMS` | Checksums of the three files above. |

Left out on purpose: `repositories` and `worktrees` (re-cloned from GitHub),
`logs` and `temporary`.

The dump is streamed straight into `age`, so no plaintext copy is written to
disk. Sets are encrypted to an age **public** key. The host never needs the
private key to make a backup.

The **secrets master key** (`AGENT_WORKSPACE_SECRETS_KEY_PATH`) is backed up
on its own, by `agent-workspace-backup-key`:

- It is encrypted to a **different** age recipient.
- It goes to a **different** off-host place.
- It is uploaded when the file, its recipients or its destination changed
  (the script keeps their hashes in `/var/lib/agent-workspace-backup`), or
  when the last upload no longer reads back intact: each run fetches it and
  checks its checksum. So pointing `BACKUP_KEY_REMOTE` somewhere new, or
  losing or damaging the copy there, gets the key there again on the next
  run.
- Key sets are never pruned. An old dump may need the key that was current
  when it was made.

The scripts refuse to run if the two recipients match, or if one remote path
sits inside the other on the same host. A dump next to its key defeats the
encryption.

## Uploaded files in an object store

When uploads live in an S3-compatible store (`AGENT_WORKSPACE_FILE_STORE=object`),
the data archive no longer holds them. Back them up in the store instead:
turn on bucket versioning with a lifecycle rule that expires old versions
after the backup retention, so a deleted file stays recoverable that long
while the app still deletes at once. Take the database dump first: files are
written once under unique keys, so every row in a dump has its file unless it
was deleted in between.

To move existing files from disk into the store, make it the primary
(`AGENT_WORKSPACE_FILE_STORE=object`), restart, then run
`agent-workspace-server files-move --to object` (add
`--workspace-id <id>` for one workspace). A running server copies 100 files
per job, checks each one's length and SHA-256, and switches it over; a
restart picks up where it stopped, and files are served from wherever they
are meanwhile. The copies on disk stay until
`agent-workspace-server files-prune-source`, so moving back (`--to local`)
needs no restore until then.

## Where it goes

- Local copies: `/var/backups/agent-workspace/encrypted/<set>/`.
- Off-host: `BACKUP_REMOTE` (database sets) and `BACKUP_KEY_REMOTE` (key).

A remote is either `ssh:[user@]host:/path` (rsync over ssh, the default) or
`local:/path` (a directory on this machine; for tests or a removable disk).
Uploads land as `<set>.partial` and are renamed when complete. If an upload
fails, the next run uploads the missed set too. Each run checks every local
set's off-host copy (the remote host re-hashes it against `SHA256SUMS`, so
nothing large is transferred) and replaces any copy that is missing or
doesn't check out. A local set is pruned only when its off-host copy checks
out.

## Retention

Sets older than `BACKUP_LOCAL_KEEP_DAYS` (default 7) are deleted locally, and
sets older than `BACKUP_REMOTE_KEEP_DAYS` (default 30) are deleted off-host.
The newest `BACKUP_KEEP_MIN` sets (default 3) are always kept on both sides.

## Files

All in `deploy/redhat/`:

- `agent-workspace-daily-backup`: what the unit runs. It runs the key backup,
  the daily backup, then the key backup again (so a key rotated during the
  dump is off-host too), attempting each step even when another fails.
- `agent-workspace-backup`: the daily backup. It refuses to run when the
  database and key recipient files share a recipient. It holds the key
  rotation lock while it dumps, so a dump is wholly before or after a
  `secret-key-rotate` and one of the key sets around it opens it.
- `agent-workspace-backup-key`: the secrets key backup.
- `agent-workspace-restore-drill`: the restore drill.
- `agent-workspace-backup-lib.sh`: shared helpers, including the transport.
  All off-host copying goes through its `remote_*` functions.
- `agent-workspace-backup-report`: records how a backup went, for the app to
  read. `agent-workspace-daily-backup` calls it, and so can any other tool.
- `backup.env.example`: every setting, with comments.
- `agent-workspace-daily-backup.service` and `.timer`: run
  `agent-workspace-daily-backup` at 03:30 with low CPU and I/O priority and a
  1 GiB memory cap.
  `pg_dump` itself runs inside the PostgreSQL container, outside those limits.

The scripts read `/etc/agent-workspace/backup.env` (or `--config FILE`). The
file is parsed as plain `KEY=value` lines; it is never sourced. A variable set
in the environment overrides the file.

## Host setup

Do these once on the Red Hat host.

1. **Install age 1.3 or later.** Backups are encrypted only to
   post-quantum keys, which age 1.3 added. It is in EPEL:

   ```bash
   sudo dnf install -y https://dl.fedoraproject.org/pub/epel/epel-release-latest-9.noarch.rpm
   sudo dnf install -y age rsync
   age --version   # 1.3.0 or later
   ```

   On RHEL proper, EPEL may also need
   `sudo subscription-manager repos --enable codeready-builder-for-rhel-9-$(arch)-rpms`.
   If EPEL is not an option, install the release binary from
   `https://github.com/FiloSottile/age/releases` after checking its checksum.

2. **Make two post-quantum key pairs, off the host** (on the Mac:
   `brew install age`):

   ```bash
   age-keygen -pq -o agent-workspace-backup-data.key
   age-keygen -pq -o agent-workspace-backup-secrets-key.key
   ```

   Each command prints its public key (`age1pq1...`, about 2,000
   characters). The key is a hybrid of ML-KEM-768 and X25519: a set someone
   copies today stays closed even after a quantum computer can break
   X25519. The backup tools refuse any other kind of recipient (a classical
   `age1...` key or an SSH key) unless `BACKUP_CLASSICAL_RECIPIENTS=allow`
   is set (`--classical-recipients allow` for the server's own `backup`
   command). Keep both private files in the password manager or offline, in
   different places. Do not copy either private key to the host for daily
   use.

   Moving from classical keys: make the new pairs and swap the recipients
   files. New sets use the new keys. Keep the old identities until every
   set encrypted to them has aged out, since re-encrypting a set doesn't
   protect a copy someone already has.

3. **Write the public keys on the host:**

   ```bash
   echo 'age1pq1...data...' | sudo install -m 0600 /dev/stdin /etc/agent-workspace/backup-recipients.txt
   echo 'age1pq1...key...'  | sudo install -m 0600 /dev/stdin /etc/agent-workspace/backup-key-recipients.txt
   ```

4. **Set up the off-host targets.** Make a backup user on each target machine
   that owns only its backup directory. Use different machines, or at least
   different users and directories, for the data and the key. Then on the
   host:

   ```bash
   sudo install -d -m 0700 /etc/agent-workspace/backup-ssh
   sudo ssh-keygen -t ed25519 -N '' -f /etc/agent-workspace/backup-ssh/id_ed25519
   sudo ssh-keyscan -p 22 TARGET_HOST | sudo tee /etc/agent-workspace/backup-ssh/known_hosts
   ```

   Check the scanned fingerprint against the target, then add
   `id_ed25519.pub` to the backup user's `authorized_keys` on each target. The
   scripts run only `mkdir`, `ls`, `mv` and `rm` there, plus rsync.

5. **Write the config:**

   ```bash
   sudo install -m 0600 deploy/redhat/backup.env.example /etc/agent-workspace/backup.env
   sudoedit /etc/agent-workspace/backup.env
   ```

   Set `BACKUP_REMOTE`, `BACKUP_KEY_REMOTE`, and `BACKUP_SECRETS_KEY_FILE` (the
   same path as `AGENT_WORKSPACE_SECRETS_KEY_PATH`). Leaving
   `BACKUP_SECRETS_KEY_FILE` out is only accepted while the database stores no
   secrets; after that the key backup fails until it is set.

6. **Install the scripts and units.** `deploy-release.sh` copies the
   backup scripts into the release `bin` directory with the other wrappers,
   so deploy a release that has them first. Then:

   ```bash
   sudo install -m 0644 deploy/redhat/agent-workspace-daily-backup.service \
     deploy/redhat/agent-workspace-daily-backup.timer /etc/systemd/system/
   sudo systemctl daemon-reload
   sudo systemctl enable --now agent-workspace-daily-backup.timer
   ```

7. **Run it once and check:**

   ```bash
   sudo systemctl start agent-workspace-daily-backup.service
   journalctl -u agent-workspace-daily-backup.service --since '-15 minutes' --no-pager
   ```

8. **Run the restore drill** (below). When it passes, delete the old
   unencrypted `daily-*.dump` files in `/var/backups/agent-workspace` by hand.

## Backups made by another tool

A host may already have a backup of its own that covers the database and the
data folder, such as restic to another machine. The app can't see it, so it
says none has run. End that job with a call to
`agent-workspace-backup-report`, which names each part and how it went:

```bash
started="$(date -u +%Y-%m-%dT%H:%M:%SZ)"
if dump_the_database; then database=ok; else database=failed; fi
if copy_it_elsewhere; then copy=ok; else copy=failed; fi
/opt/agent-workspace/current/bin/agent-workspace-backup-report \
  --started "${started}" --step "database=${database}" --step "offHost=${copy}"
```

The Server page then shows the last run, and whoever runs the server is told
when a part failed or when the last run is more than a day and a half old
(`alerts.md`). Report the copy off the machine as a part of its own: a backup
that never leaves the host is lost with it. Only times, the names of the parts
and ok or failed are kept, so don't put an address in a name. One job reports
for the whole backup; two jobs that both do overwrite each other.

Back up what "What is backed up" lists, the secrets key with it, and keep the
password that opens the backup somewhere other than the host.

## Restore drill

The drill fetches the newest set from `BACKUP_REMOTE`, checks `SHA256SUMS`,
creates the spare database `BACKUP_DRILL_DATABASE` (default
`agent_workspace_restore_drill`), restores the dump into it, reads the whole
data archive, and prints a report: counts of organizations, projects and
messages, and the latest migration version. It fails if the restored migration
version is older than the one recorded just before the dump (it can be newer
when a migration landed while the dump ran). When the restored database holds
secrets, it fetches the key sets from `BACKUP_KEY_REMOTE`, newest first, and
fails unless one of them opens every restored secret (the keyring goes
straight from `age` into the server's checker and never touches the disk). It
then drops the spare database.

It refuses to restore into the live database, `postgres`, or a template. If
the spare database already exists it stops, unless you pass `--replace`.

The drill needs the private **data** key and, once secrets are stored, the
private **key-backup** key. Bring them to the host only for the drill and
remove them after:

```bash
sudo install -m 0600 /dev/stdin /root/drill-identity.txt       # paste, then Ctrl-D
sudo install -m 0600 /dev/stdin /root/key-drill-identity.txt   # paste, then Ctrl-D
sudo /opt/agent-workspace/current/bin/agent-workspace-restore-drill \
  --identity /root/drill-identity.txt --key-identity /root/key-drill-identity.txt
sudo shred -u /root/drill-identity.txt /root/key-drill-identity.txt
```

Options:

- `--keep` keeps the spare database for a look around.
- `--set 20261016T033000Z` picks a set instead of the newest.
- `--from local` uses the local copies instead of the off-host ones.
- `--database NAME` picks a different spare database name.
- `--skip-secrets` passes without checking the secrets, and says so in the
  report. Use it only when the key-backup key isn't at hand.

Run the drill after the first setup, after changing the backup settings, and
every few months.

## A real restore

The drill only checks a backup. For a real recovery, do the same steps by
hand into a **new** database and an empty data location, then switch over:

```bash
age -d -i data.key database.dump.age \
  | PGDATABASE=NEW_DB agent-workspace-pg-restore --dbname=NEW_DB --no-owner --no-privileges --exit-on-error
age -d -i data.key data.tar.gz.age | tar -xzf - -C /path/to/empty/data-root
(umask 077; age -d -i secrets-key.key -o keyring secrets-key.age)   # then install at AGENT_WORKSPACE_SECRETS_KEY_PATH
```

`--no-owner` leaves the restored tables owned by the administrator: run
`agent-workspace-app-role` against the new database before the server
connects to it (`docs/operations/database-role.md`).

Restored files must be owned by `agent-workspace`. Provider profiles may still
need a fresh login.
