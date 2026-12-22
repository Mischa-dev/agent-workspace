#!/bin/sh
# Installs the server image the way a stranger would (deploy/install.sh,
# reading this checkout in place of the published files), waits for it to
# be ready, and asks for the setup link (H1.13).
# Usage: tools/ci/image-smoke.sh <local image:tag>
set -eu
image=${1:?image}
here=$(cd "$(dirname "$0")" && pwd)
repo=$(cd "$here/../.." && pwd)
# Both licence texts ship in the image: the AGPL for the server and the
# Apache-2.0 for the host protocol and TLS crates built into it.
docker run --rm --entrypoint sh "$image" -c \
  'grep -q "GNU AFFERO GENERAL PUBLIC LICENSE" /app/LICENSE &&
   grep -q "Apache License" /app/LICENSE-APACHE-2.0 &&
   grep -q "LICENSE-APACHE-2.0" /app/NOTICE'

# The installer names a release; this one is the checkout, under a tag of
# the local image.
release=v0.0.0-smoke
work=$(mktemp -d)
ln -s "$repo" "$work/$release"
docker tag "$image" "${image%:*}:$release"
status=0
AW_SOURCE="file://$work" AW_VERSION=$release AW_IMAGE="${image%:*}" AW_DIR="$work/install" \
  sh "$repo/deploy/install.sh" || status=1
cd "$work/install"
docker compose exec -T app agent-workspace-server health || status=1
# A new server offers the link that makes its first account.
docker compose exec -T app agent-workspace-server setup-link | grep -q '/setup#code=' || status=1
# Help answers without touching the database, and a typo changes nothing.
docker compose exec -T app agent-workspace-server help | grep -q 'setup-link' || status=1
if docker compose exec -T app agent-workspace-server no-such-command 2>/dev/null; then
  status=1
fi
docker compose logs --no-color app | tail -n 50

# H1.19: the same stack again on a network with no way out. A self-hosted
# server needs no outside service to start and get ready.
if [ "$status" = 0 ]; then
  docker compose down
  offline="$here/offline.compose.yml"
  docker compose -f compose.yml -f "$offline" up -d
  status=1
  for _ in $(seq 1 60); do
    if docker compose -f compose.yml -f "$offline" exec -T app agent-workspace-server health; then
      status=0
      break
    fi
    sleep 5
  done
  docker compose -f compose.yml -f "$offline" logs --no-color app | tail -n 20
  docker compose -f compose.yml -f "$offline" down
fi
docker compose down -v
cd /
rm -rf "$work"
exit "$status"
