#!/bin/sh
# First start on a new machine. Writes .env and the database secrets with
# random values (never overwriting ones that exist), starts the server and
# its database, waits until the server is ready and prints the link that
# sets it up. Safe to run again: it changes nothing that exists.
#
#   ./init.sh            pull the published image at the version .env pins
#   ./init.sh --build    build the image from this checkout instead
#   ./init.sh --no-start write the files and stop
set -eu
cd "$(dirname "$0")"
umask 077

build=no
start=yes
for argument in "$@"; do
  case "$argument" in
    --build) build=yes ;;
    --no-start) start=no ;;
    -h | --help)
      sed -n '2,9p' "$0" | sed 's/^# \{0,1\}//'
      exit 0
      ;;
    *)
      echo "init.sh: \"$argument\" isn't an option (see ./init.sh --help)" >&2
      exit 2
      ;;
  esac
done

if docker compose version >/dev/null 2>&1; then
  compose() { docker compose "$@"; }
elif command -v podman-compose >/dev/null 2>&1; then
  compose() { podman-compose "$@"; }
else
  echo "init.sh: this needs Docker with Compose (docker compose), or Podman with podman-compose." >&2
  echo "  https://docs.docker.com/engine/install/" >&2
  exit 1
fi

mkdir -p secrets
random() { od -An -N24 -tx1 /dev/urandom | tr -d ' \n'; }
[ -s secrets/db_admin_password ] || random > secrets/db_admin_password
[ -s secrets/db_app_password ] || random > secrets/db_app_password
if [ ! -s secrets/db_app_url ]; then
  printf 'postgres://aw_app:%s@db:5432/agent_workspace\n' "$(cat secrets/db_app_password)" > secrets/db_app_url
fi

# The version to pin: what the caller set, else the release this folder was
# downloaded for (the VERSION file the installer writes), else the newest.
version=${AW_VERSION:-}
if [ -z "$version" ] && [ -s VERSION ]; then
  version=$(cat VERSION)
fi
if [ ! -f .env ]; then
  {
    echo "# Where people open Agent Workspace. http is fine for localhost; any other"
    echo "# address must be https (put a TLS proxy in front: docs/self-host/tls.md)."
    echo "AW_PUBLIC_ORIGIN=${AW_PUBLIC_ORIGIN:-http://localhost:${AW_PORT:-3100}}"
    echo "AW_PORT=${AW_PORT:-3100}"
    echo "AW_PROFILE=${AW_PROFILE:-standard}"
    if [ "$build" = yes ]; then
      echo "# The image is built from this checkout (compose.build.yml)."
      echo "COMPOSE_FILE=compose.yml:compose.build.yml"
    else
      echo "# The release this server runs. To upgrade, change it and run"
      echo "# 'docker compose pull && docker compose up -d' (docs/self-host/upgrades.md)."
      if [ -n "${AW_IMAGE:-}" ]; then
        echo "AW_IMAGE=$AW_IMAGE"
      fi
      echo "AW_VERSION=${version:-latest}"
    fi
  } > .env
fi
# The containers read the secret files as their own users.
chmod 0644 secrets/*
# Where the backup profile writes its sets. The image's user (10001) must
# list them too, or retention can't find old sets to remove: it owns the
# folder when we may hand it over, otherwise anyone may add and list, and
# only a file's owner may remove it.
mkdir -p backups
if chown 10001:10001 backups 2>/dev/null; then
  chmod 0750 backups
else
  chmod 1777 backups
fi

if [ "$start" = no ]; then
  echo "Wrote .env and secrets/. Start with: docker compose up -d"
  exit 0
fi

# An .env from an earlier --build run keeps building; a new --build on an
# .env that pulls is said plainly instead of silently pulling.
if [ "$build" = yes ] && ! grep -q '^COMPOSE_FILE=.*compose.build.yml' .env; then
  echo "init.sh: .env already exists and pulls a published image. To build from this checkout," >&2
  echo "  add this line to .env and run ./init.sh again: COMPOSE_FILE=compose.yml:compose.build.yml" >&2
  exit 1
fi

if ! compose up -d; then
  echo >&2
  echo "init.sh: the containers didn't start." >&2
  if ! grep -q '^COMPOSE_FILE=' .env; then
    echo "  If the image couldn't be pulled: check AW_VERSION in .env names a published release," >&2
    echo "  or build it from a checkout of the repository with ./init.sh --build." >&2
  fi
  exit 1
fi

origin=$(sed -n 's/^AW_PUBLIC_ORIGIN=//p' .env | tail -n 1)
printf 'Starting'
ready=no
# The first start migrates an empty database: seconds on most machines, a
# few minutes on a very small one.
for _ in $(seq 1 120); do
  if compose exec -T app agent-workspace-server health >/dev/null 2>&1; then
    ready=yes
    break
  fi
  printf '.'
  sleep 2
done
echo
if [ "$ready" = no ]; then
  echo "The server isn't ready yet. See what it is doing with: docker compose logs -f app" >&2
  echo "When 'docker compose ps' shows it healthy, get the setup link with:" >&2
  echo "  docker compose exec app agent-workspace-server setup-link" >&2
  exit 1
fi

if link=$(compose exec -T app agent-workspace-server setup-link 2>/dev/null); then
  echo "Agent Workspace is running. Open this link to make the first account:"
  echo
  echo "  $link"
  echo
  echo "The link works once. To print it again: docker compose exec app agent-workspace-server setup-link"
else
  echo "Agent Workspace is running at ${origin:-http://localhost:3100} (it is already set up: sign in)."
fi
