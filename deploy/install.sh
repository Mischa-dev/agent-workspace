#!/bin/sh
# Installs Agent Workspace on this machine with Docker (or Podman) Compose:
# downloads the four small files a server needs into ./agent-workspace,
# pins the newest release, starts it and prints the link that sets it up.
#
#   curl -fsSL https://raw.githubusercontent.com/mischa-dev/agent-workspace/main/deploy/install.sh | sh
#
# It asks for nothing and needs no root. Set these before it to change what
# it does:
#   AW_DIR            where the files go (default ./agent-workspace)
#   AW_VERSION        the release to run, such as v0.1.0 (default: the newest)
#   AW_PORT           the port on this machine (default 3100)
#   AW_PUBLIC_ORIGIN  the address people will open (default http://localhost:<port>)
#
# Everything it writes is in AW_DIR; the data is in Docker volumes named
# agent-workspace_*. To remove it all: docker compose down -v in AW_DIR,
# then delete the folder.
set -eu

# Inside a function, so a download cut off half way runs nothing.
main() {
  source=${AW_SOURCE:-https://raw.githubusercontent.com/mischa-dev/agent-workspace}
  folder=${AW_DIR:-agent-workspace}

  if command -v curl >/dev/null 2>&1; then
    fetch() { curl -fsSL "$1" -o "$2"; }
  elif command -v wget >/dev/null 2>&1; then
    fetch() { wget -q "$1" -O "$2"; }
  else
    echo "install.sh: this needs curl or wget." >&2
    exit 1
  fi
  if ! docker compose version >/dev/null 2>&1 && ! command -v podman-compose >/dev/null 2>&1; then
    echo "install.sh: this needs Docker with Compose (docker compose), or Podman with podman-compose." >&2
    echo "  https://docs.docker.com/engine/install/" >&2
    exit 1
  fi

  version=${AW_VERSION:-}
  if [ -z "$version" ]; then
    feed=$(mktemp)
    fetch "$source/main/docs/release-feed.json" "$feed"
    version=$(sed -n 's/.*"latest"[[:space:]]*:[[:space:]]*"\([0-9][0-9.]*\)".*/\1/p' "$feed")
    rm -f "$feed"
    if [ -z "$version" ]; then
      echo "install.sh: couldn't read the newest release. Name one: AW_VERSION=v0.1.0 sh install.sh" >&2
      exit 1
    fi
  fi
  case "$version" in
    v*) ;;
    *) version="v$version" ;;
  esac

  if [ -e "$folder/.env" ]; then
    echo "install.sh: $folder already holds a server (it has an .env). Nothing was changed." >&2
    echo "  To upgrade it, see docs/self-host/upgrades.md." >&2
    exit 1
  fi

  echo "Agent Workspace $version into $folder/"
  mkdir -p "$folder/initdb"
  for file in compose.yml init.sh initdb/10-app-role.sql initdb/11-app-password.sh; do
    if ! fetch "$source/$version/deploy/container/$file" "$folder/$file"; then
      echo "install.sh: couldn't download $file for $version. Is that a published release?" >&2
      exit 1
    fi
  done
  chmod +x "$folder/init.sh" "$folder/initdb/11-app-password.sh"
  printf '%s\n' "$version" > "$folder/VERSION"
  AW_VERSION=$version "$folder/init.sh"
}

main "$@"
