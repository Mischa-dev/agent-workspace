#!/usr/bin/env bash
# Mutation testing for the kernel crate (.cargo/mutants.toml says what it
# is and what is left out).
#
#   tools/ci/mutants.sh [--file crates/kernel/src/decide.rs]
#
# Installs the pinned cargo-mutants when it isn't there, then tries every
# mutant against the kernel's tests: about 250 of them, half an hour on four
# cores. Extra arguments go to `cargo mutants` (`--file` for one file while
# working on it). It fails when a mutant is missed; `mutants.out/missed.txt`
# lists them. GitHub runs this weekly (.github/workflows/mutants.yml), since
# it is too slow for every pull request.
set -euo pipefail

cd "$(dirname "$0")/../.."

mutants_version="27.1.0"

installed="$(cargo mutants --version 2>/dev/null | awk '{print $2}' || true)"
if [ "${installed}" != "${mutants_version}" ]; then
  echo "mutants: installing cargo-mutants ${mutants_version}"
  cargo install --locked cargo-mutants --version "${mutants_version}"
fi

cores="$(nproc)"
jobs="$(( cores > 1 ? cores - 1 : 1 ))"
exec cargo mutants -p agent-workspace-kernel --no-shuffle -j "${jobs}" "$@"
