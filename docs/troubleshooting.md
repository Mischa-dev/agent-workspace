# Troubleshooting

Start with the server's own check. It reads the configuration, the
database, the keys, the backups and the disk, and says what is wrong in
plain words:

```sh
docker compose exec app agent-workspace-server doctor
```

`docker compose logs -f app` shows what the server is doing (one JSON
object per line), and `agent-workspace-server help` lists every command.
Run these from the folder the installer made (`agent-workspace/`), where
the Compose file is.

## Installing and starting

**The installer says it needs Docker with Compose.** Install Docker Engine
with the Compose plugin (`docker compose version` should answer), or
Podman with `podman-compose`.

**The image can't be pulled.** `AW_VERSION` in `.env` must name a
published release, such as `v0.1.0`. From a checkout of the repository,
`./init.sh --build` builds the image instead.

**The PostgreSQL image can't be pulled (rate limit).** Docker Hub limits
anonymous pulls. Sign in with `docker login`, wait, or pull the same image
from a mirror and tag it with the name in `compose.yml`.

**Port 3100 is taken.** Set `AW_PORT` in `.env` (and `AW_PUBLIC_ORIGIN` to
match), then `docker compose up -d`.

**It never becomes ready.** `docker compose ps` shows whether the database
is healthy; `docker compose logs app` shows the step the server is on. The
first start migrates an empty database, which takes seconds on most
machines and a few minutes on a very small one
([small machines](self-host/small-machines.md)).

## The first account

**The setup link doesn't work.** It works once, and only while nobody has
an account. Print it again with `docker compose exec app
agent-workspace-server setup-link`. If that says there is no code, either
setup is already done (sign in), or the code is on a process that has
gone: `agent-workspace-server setup-code` writes a new one.

**No browser on that machine.** Make the first account from a terminal
with `agent-workspace-server bootstrap-admin`
([install](self-host/install.md)).

**A forgotten password.** `docker compose exec app agent-workspace-server
user-password-rotate --login-name <name>` asks for a new one.

## Opening it from another machine

**Signing in works on the server but not from elsewhere.** Anything but
`localhost` must be served over https, and `AW_PUBLIC_ORIGIN` in `.env`
must be exactly the address people open
([TLS and a public address](self-host/tls.md)). The server listens on
`127.0.0.1` only; a proxy in front carries it to the network.

**Live updates don't arrive (you have to reload).** The proxy must pass
WebSocket upgrades on `/live/v1/socket`.

## Agents

See "When it doesn't connect" in
[connecting an agent](connect-an-agent.md).

## Backups and upgrades

**Take a backup now.** `docker compose --profile backup run --rm backup
agent-workspace-server backup create --to /backups` writes a set into
`./backups` ([backups](self-host/backups.md)).

**After an upgrade the server answers 503 and says the database is
newer.** An older image is running against a database a newer one
migrated. Set `AW_VERSION` to the newer release again; going back needs
the backup taken before the upgrade ([upgrades](self-host/upgrades.md)).

## Removing it

`docker compose down` stops it and keeps the data. `docker compose down
-v` deletes the data too (the volumes named `agent-workspace_*`); then
delete the folder.

## Still stuck

Open an issue with what you ran, what you expected and the output of
`doctor` (take addresses out of anything you paste). For anything that
looks like a security
problem, follow [`SECURITY.md`](../SECURITY.md) instead.
