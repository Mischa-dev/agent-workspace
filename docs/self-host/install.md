# Install

## What you need

- A Linux machine (amd64 or arm64) with Docker and Compose, or Podman and
  `podman-compose`. 2 GB of memory and 10 GB of disk is enough to start;
  see [small machines](small-machines.md) for less.
- Nothing else: no account anywhere, no key, no outside service. Two
  containers run, the server and PostgreSQL.

## Start it

```sh
curl -fsSL https://raw.githubusercontent.com/mischa-dev/agent-workspace/main/deploy/install.sh | sh
```

No release is published yet. Until the first one, there is no image for
this command to pull: build it from a checkout, below.

It makes a folder `agent-workspace/` here with four small files (the
Compose file, a first-start script and the database's first-run setup),
pins the newest release in its `.env`, starts the server and PostgreSQL,
waits until the server is ready and prints a link:

```text
Agent Workspace is running. Open this link to make the first account:

  http://localhost:3100/setup#code=…
```

It needs no root and asks nothing. To change what it does, set any of
these before it: `AW_DIR` (the folder), `AW_VERSION` (a release such as
`v0.1.0`), `AW_PORT`, `AW_PUBLIC_ORIGIN`.

**Rather read it first?** It is sixty lines:
[`deploy/install.sh`](../../deploy/install.sh). Or do what it does by hand:
copy [`deploy/container/`](../../deploy/container) from the release you
want (`compose.yml`, `init.sh` and `initdb/`), then

```sh
AW_VERSION=v0.1.0 ./init.sh
```

**From a checkout of the repository**, to run the code you have rather than
a release:

```sh
cd deploy/container
./init.sh --build
```

This builds the image first. The server is one Rust program, so allow 4 GB
of memory and 15 to 30 minutes the first time.

`init.sh` writes `.env` and the database's secret files with random values
and never replaces ones that exist, so running it again is safe. The
server migrates the database as it starts, then serves on
`http://localhost:3100`. `docker compose ps` shows the app healthy once it
is ready.

## First run in the browser

Open the link `init.sh` printed. It carries a one-time setup code, so the
page only asks who you are, and setup is three steps:

1. **Your name**, with the sign-in name and password you'll use and a name
   for the workspace. **More choices** has what the workspace is for (a
   small team, a personal space and the like), and uploading an archive
   exported from another server instead
   ([moving a workspace](moving-a-workspace.md)).
2. **Your first agent.** Pick a ready-made one or name your own, and paste
   the one message you get into the app it runs in
   ([connect an agent](../connect-an-agent.md)). Later is fine too.
3. **Say hi**, and read its answer.

Everything else (projects, people, a code host, what's turned on) waits in
the app until you want it.

About the link:

- To print it again: `docker compose exec app agent-workspace-server
  setup-link`.
- It works once, and only while nobody has an account. Only someone who
  can read the server's data folder can get it. The code is in the part of
  the address after `#`, which a browser never sends to a server, so it
  isn't in a proxy's or the server's logs.
- If you would rather type it, the code alone is in
  `/var/lib/agent-workspace/setup-code` inside the container, and the
  setup page at `/setup` has a box for it.
- If the server was restarted with more than one process and the code is
  on one that has gone, `docker compose exec app agent-workspace-server
  setup-code` makes a new one.

On a machine without a browser to hand, the first account can still be
made from a terminal:

```sh
docker compose exec app agent-workspace-server bootstrap-admin \
  --login-name <login> --display-name "<your name>" \
  --organization-name "<workspace name>" --organization-slug <address>
```

Its workspace starts the way the setup page's "Team" does: chat, tasks,
pages, artifacts and agents. Settings › Features turns on the rest.

## Check it

```sh
docker compose exec app agent-workspace-server doctor
```

`doctor` reads the configuration, the database, the keys, the backups and
the disk, and says what is wrong in plain words. `agent-workspace-server
help` lists everything else the server can do from a terminal.

## Next

- Serve it beyond localhost: [TLS and a public address](tls.md).
- Turn on daily backups: `docker compose --profile backup up -d`
  ([backups](backups.md)).
- Upgrade later: change `AW_VERSION` in `.env`, then `docker compose pull
  && docker compose up -d` ([upgrades](upgrades.md)).
- Remove it: `docker compose down -v` deletes the containers and the data;
  then delete the folder.
