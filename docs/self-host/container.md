# Running the container image

`deploy/container/` holds everything to run Agent Workspace on one machine
with Docker Compose or Podman Compose: the image (`Containerfile`), the
Compose file, a first-start script and the database's first-run setup.

## First start

```sh
cd deploy/container
./init.sh            # pulls the release .env pins
./init.sh --build    # or builds the image from this checkout
```

`init.sh` writes `.env` and three secret files under `secrets/` with random
values (it never replaces ones that exist), runs `docker compose up -d` (or
`podman-compose up -d`), waits until the server is ready and prints the
link that makes the first account ([install](install.md)). With `--build`
it also puts `compose.build.yml` in `.env`'s `COMPOSE_FILE`, so later
`docker compose` commands keep using the image built here; Podman Compose
doesn't read that line, so pass `-f compose.yml -f compose.build.yml` to it.

To serve anything but localhost, put a TLS proxy in front and set
`AW_PUBLIC_ORIGIN` to its `https://` address in `.env`. Every other setting is
an `AGENT_WORKSPACE_*` variable (`docs/self-host/configuration.md`); add them to
the `x-app-environment` block of `compose.yml`.

## What runs

- `db`: PostgreSQL 18. On its first start, `initdb/` makes the role the
  server uses, `aw_app`, which owns the schema but is not a superuser, so
  row security applies to it.
- `app`: the server. With no arguments it migrates and serves. While it
  migrates, `/health/ready` answers 503 with the step it's on; it also answers
  503 if the database holds a migration newer than the image (an older image
  started against a newer database). The container's health check is
  `agent-workspace-server health`.
- `backup` (profile `backup`): a backup set every day (`docs/self-host/backups.md`).

Until the host program is its own image, agent runs use the built-in host
inside the server.

## Building the image

```sh
docker build -f deploy/container/Containerfile -t agent-workspace .
```

from the repository root. The image carries the server, the built web app,
its licence (`/app/LICENSE`), `/app/NOTICE`, `/app/THIRD-PARTY-NOTICES`
(Rust crates) and `/app/THIRD-PARTY-NOTICES-WEB` (web packages), each with
its licence. Its labels name the repository and commit it was built from,
when the build passes them (`AGENT_WORKSPACE_SOURCE_URL`,
`AGENT_WORKSPACE_BUILD_COMMIT`); if you publish an image of a changed copy,
pass your own repository, so the people you give it to can find your source. The `Image` workflow builds it
for amd64 and arm64 on a release tag (and on demand), starts it with this
Compose file to check it gets ready, and on a tag publishes it.
