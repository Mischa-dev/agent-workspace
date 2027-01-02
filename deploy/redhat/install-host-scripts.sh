#!/usr/bin/env bash
# Puts the scripts a release carries beside its server into the folder given.
# deploy-release.sh and the Host release workflow both use it, so a release
# holds the same files whichever of them made it.
#
# usage: install-host-scripts.sh <release>/bin
set -euo pipefail

from="$(cd -- "$(dirname -- "${BASH_SOURCE[0]}")" && pwd)"
readonly from
readonly bin="${1:?usage: install-host-scripts.sh <release>/bin}"

scripts=(
  agent-workspace-service-command
  agent-workspace-pg-dump
  agent-workspace-backup
  agent-workspace-backup-key
  agent-workspace-backup-report
  agent-workspace-backup-lib.sh
  agent-workspace-daily-backup
  agent-workspace-restore-drill
  agent-workspace-pg-restore
  agent-workspace-psql
  agent-workspace-app-role
  agent-workspace-updater
  install-file-secret.sh
  measure-service-lifecycle.sh
)
install -m 0755 "${scripts[@]/#/${from}/}" "${bin}/"
install -m 0644 "${from}/app-role.sql" "${bin}/app-role.sql"
