# Updates you approve in the app

A new version of the app shows up on a card: Settings › Workspace › Server,
"A new version is ready". It says what changes, in plain words and with
pictures where somebody gave them, and what to know before saying yes. One
button approves it. The server does the rest and says how it went.

It is off until the host is set up for it, below. A server without it is
updated as before (`docs/self-hosted-red-hat.md`).

## What happens

1. A change is merged, its checks pass, and the **Host release** workflow
   builds it.
2. The **updater**, a small program on the host outside the app, looks each
   minute. It fetches the build, checks that it is the file the code host
   keeps and was made from the commit it is named after, and unpacks it beside
   the running one.
3. It tries the build on the live settings and data, keeping nothing
   (`preflight`), and counts the database changes it would make.
4. It offers the build to the app. The people who run the server are told once,
   in their inbox and by push, and the card shows it.
5. Somebody approves, or nobody has to (next section).
6. The updater makes a backup and checks that it can be read, tries the build
   again, and asks the app a last time with everything measured anew. If it
   turned out worse than what was approved, nothing changes and the card asks
   again.
7. It switches, waits for the new version to answer, and watches it for a
   minute.
8. If the new version isn't well, the updater goes back to the one before by
   itself and says so.

A step that fails before the switch changes nothing: the card says what was
found, and a yes tries it again. If the host goes down halfway, the updater
picks up where it was.

## Which ones ask

With `UPDATER_SAFE_WITHOUT_ASKING=true`, a build goes live without a tap when
**all** of these hold:

- every check of its commit finished and passed;
- the backup taken just before the switch worked;
- at least 20 GB is free on the server;
- the database doesn't change.

Any other build waits for a yes, and the card says why. With `false`, the
default, every build waits. A build that fails its own checks on the server
can't be approved at all.

This setting is in a file on the host that only root can write, not in the
app: whoever got into the app could otherwise let their own build through.

## What a yes covers

- **One build.** The commit and the digest of its archive, as shown. A newer
  build, or the same commit built again, takes the card's place and needs a yes
  of its own.
- **What was shown.** If the build by then asks for more than the card said,
  the yes is refused.
- **An hour.** If the server didn't start on it by then, the card asks again.
- **Until the server starts.** "Take it back" works up to that moment.

Only the people who run the server can give it: the accounts with the server
role, and the sign-in names in `AGENT_WORKSPACE_OPERATOR_LOGINS`. They have to
be signed in to the app itself. A call through a connected app, an API key or
an automation is refused, for their own account too, because that app or agent
may have written what it would be approving. Each yes is in the audit log.

## Plain words and pictures

The card shows each change under the title it was merged with. Whoever merges
something people would notice can say what it means for them, before or after
it is built:

```
server_change_note_set
  commit    the whole commit it was merged as
  words     what people can do now, or what stopped going wrong
  pictures  up to 4 image files, such as the ones on its task
```

The title stays under the words, so a note can't hide what was merged.

## Going back

The updater goes back by itself when the version before can run on the
database as it is. Once a new version has changed the database it can't:
going back would mean restoring the backup, and losing what people did since.
The card says so before the yes. If such a version isn't well after the
switch, the update ends as "needs you": the new version stays in place, and
somebody looks at the server. The backup is
`/var/backups/agent-workspace/update-<commit>-<time>`.

When the app is down it can't send a push, so have something on another
machine ask for `/health/ready` (`alerts.md`).

## Who is trusted with what

| Part | Runs as | Can | Can't |
|---|---|---|---|
| The updater | root, from a timer | fetch, try, offer, back up, switch, go back | be started or told anything over the network |
| A build being tried | the app's own user | read the live data and settings, as any release does | run as root before it is live |
| The app | the app's own user | show a build, and record a yes | change what a build is, start one, or change which ones ask |
| The rule (`crates/kernel/src/updates.rs`) | inside the app | say go or wait, before the backup and again after it | |

Whoever took over the app could say yes in somebody's name, but only to a
build the updater already holds. So the branch the updater follows is what
matters most: a build is tried on the live data before anybody says yes. Keep
that branch protected, and give nobody push access who you wouldn't give the
server.

## Setting it up on the Red Hat host

Do this once, after a deploy by hand of a release that has the updater. It
backs up with the release's own `agent-workspace-host-maintenance`, which
reads the database's name from `/etc/agent-workspace/maintenance-database`
(root, mode 0600) and wants `/var/backups/agent-workspace` to belong to root
with mode 0700.

1. Let GitHub build each green commit of `main`, without publishing anything:
   set the repository variable `BUILD_HOST_RELEASE` to `true`.
2. Make a fine-grained GitHub token for this one repository with **read**
   access to Actions, Checks, Commit statuses and Contents, and put it in
   `/etc/agent-workspace/updater-token`, owned by root with mode 0600. (GitHub
   gives builds only to someone signed in, for public repositories too.)
3. Copy `deploy/redhat/updater.env.example` to
   `/etc/agent-workspace/updater.env`, root, mode 0600, and fill in the
   repository. Set `UPDATER_SAFE_WITHOUT_ASKING=true` if safe ones may go out
   by themselves.
4. Turn it on:

   ```bash
   sudo install -m 0644 \
     deploy/redhat/agent-workspace-updater.service \
     deploy/redhat/agent-workspace-updater.timer \
     /etc/systemd/system/
   sudo systemctl daemon-reload
   sudo systemctl enable --now agent-workspace-updater.timer
   ```

5. Watch it once: `journalctl -fu agent-workspace-updater`. Then turn on push
   on your phone, in Settings › Notifications from the installed app.

To stop it: `sudo systemctl disable --now agent-workspace-updater.timer`. An
update that is under way finishes first.

It keeps its newest three releases and backups and removes older ones it made
itself, after an update that went well. It never removes one made by hand.
`UPDATER_KEEP` changes the number.

### Without GitHub

With `UPDATER_SOURCE=folder` it takes the newest
`agent-workspace-<commit>-*.tar.gz` from `UPDATER_FOLDER`. Each needs its
`.sha256` beside it, and may have a `.json` with what changes:
`{"changes": [{"commit": "…", "title": "…"}]}`. Nobody vouches for the checks
of these, so they always ask.

Other hosts can set the commands it runs (`UPDATER_RUN`, `UPDATER_RESTART`,
`UPDATER_BACKUP`, `UPDATER_BACKUP_CHECK`; the defaults are at the top of
`deploy/redhat/agent-workspace-updater`). An install from the container image
is updated by pulling a new image (`docs/self-host/upgrades.md`), not by this.

## Testing it

`python3 tools/ci/test_updater.py` runs the updater against a pretend host:
a build that goes live, one that isn't well and goes back, a backup that
fails, a host that goes down halfway, archives that aren't what they say.
