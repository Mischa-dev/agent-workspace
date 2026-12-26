#!/usr/bin/env bash
# Build what a session tests with: the server, its integration tests, its
# unit tests, then the rest of the workspace's.
#
#   tools/cloud/warm-build.sh
#
# tools/cloud/setup.sh runs it on a fresh cloud machine, and GitHub runs it
# to make the prebuilt copy (.github/workflows/prebuilt.yml), so the two
# build the same things.
#
# One after the other: the server's library alone peaks near 12 GB, so two
# of them side by side don't fit a 16 GB machine and one is killed. Each
# command selects the whole workspace, so they agree on features and the
# next one finds the last one's work. There is no plain `cargo build` here:
# the tests turn on a feature of tokio that a plain build doesn't, so it
# would compile the whole server a second time. The server binary the
# browser tests start (target/debug/agent-workspace-server) comes with the
# integration tests.
set -euo pipefail

cd "$(dirname "$0")/../.."
cargo test --workspace --test integration --no-run --locked --quiet
cargo test --workspace --lib --no-run --locked --quiet
cargo test --workspace --no-run --locked --quiet
