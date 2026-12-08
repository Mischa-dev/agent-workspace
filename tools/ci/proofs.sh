#!/usr/bin/env bash
# The kernel crate's proofs (crates/kernel/src/proofs.rs), checked by the
# Kani verifier for every input the types allow.
#
#   tools/ci/proofs.sh [--harness <name>]
#
# Installs the pinned Kani when it isn't there (a few minutes the first
# time: the verifier, its solver and the nightly toolchain it compiles
# with), then runs every proof. Extra arguments go to `cargo kani`. GitHub
# runs this as the `proofs` job; run it yourself after changing anything in
# crates/kernel. It needs no database and builds nothing of the server.
set -euo pipefail

cd "$(dirname "$0")/../.."

# Kani pins its own nightly toolchain, so a new Kani is a deliberate change:
# raise this, run the proofs, and read any that newly fail or slow down.
kani_version="0.68.0"

installed="$(cargo kani --version 2>/dev/null | sed -n 's/^Kani Rust Verifier \([0-9.]*\).*/\1/p' || true)"
if [ "${installed}" != "${kani_version}" ]; then
  echo "proofs: installing Kani ${kani_version}"
  cargo install --locked kani-verifier --version "${kani_version}"
  # The setup downloads Kani's bundle, and now and then that connection is
  # reset. That is worth a second try, not a red check.
  for attempt in 1 2 3; do
    if cargo kani setup; then
      break
    fi
    if [ "${attempt}" -eq 3 ]; then
      echo "proofs: Kani's setup failed three times" >&2
      exit 1
    fi
    echo "proofs: Kani's setup failed (try ${attempt} of 3); trying again in $((attempt * 15))s" >&2
    sleep "$((attempt * 15))"
  done
fi

# One proof per core: each is its own solver run.
exec cargo kani -p agent-workspace-kernel --output-format terse -j "$(nproc)" "$@"
