---
name: steward
description: Use when driving an Agent Workspace pull request to green, such as before pushing, when CI fails, when the branch conflicts with main, or when answering review comments.
---

# Drive a pull request to green

## Before every push

Run the same checks GitHub runs, on the working tree as it is:

- On the CI machines: `tools/ci/run.sh` (add `--areas rust` or
  `--areas web` for one side). It picks the idle laptop or the Red Hat host.
- In a cloud session, where those hosts aren't reachable, run the checks
  script directly after `tools/cloud/setup.sh`:

  ```bash
  CI_RUN_ID=local CI_DATABASE_BASE=postgres://agent_workspace:agent_workspace@127.0.0.1:5432 \
  PLAYWRIGHT_CHROMIUM_EXECUTABLE=/opt/pw-browsers/chromium tools/ci/checks.sh
  ```

  It needs `rsync` for its own script tests; install it if it's missing.

The checks, in order: CI script tests, `cargo fmt --check`, the self-hosted
guide and fixture checks, web lint and typecheck, clippy with `-D warnings`,
all Rust tests against a throwaway database (`cargo nextest`), doc tests,
`cargo deny`, then web tests, the web build, the asset budgets and the
browser smoke tests. Fix what fails before pushing; one validated push beats
several guesses.

New integration tests build on `apps/server/tests/integration/support/`
(the app, test databases, callers and worlds) rather than a file's private
helpers.

## Conflicts and a moving main

- Several workstreams merge into `main` while you work, and the repository
  requires branches to be up to date. Merge `origin/main` into your branch
  (no rebase, no force-push on a shared branch), resolve, run the checks,
  push.
- GitHub runs no CI on a pull request that conflicts with `main`, so a PR
  with no checks running usually needs a merge.
- Where both sides add to a shared registry (the tool list in `mcp.rs`,
  routes in `api.rs` and `App.tsx`, `policy_inventory.rs`, `ui/index.ts`,
  `MCP_CASE_TOOLS` in the isolation test, `WRITE_ROUTES` and
  `MCP_WRITE_TOOLS` in the write isolation test), keep both sides' lines.
- Two migrations with the same timestamp, or a numbered one: rename yours to
  a new timestamp in your range.
- Regenerate `pnpm-lock.yaml` with `corepack pnpm install`, never by hand.

## When CI is red

- GitHub's CI runs `tools/ci/checks.sh` on GitHub-hosted `ubuntu-latest`
  runners (`.github/workflows/ci.yml`), never on our own machines, split into
  parallel jobs: `lint`, `proofs` (the kernel crate's proofs,
  `tools/ci/proofs.sh`, which is not part of `checks.sh`), `web`,
  `rust-unit`, `rust-build` with eight `rust-tests` slices, and `server-build`
  with three `e2e` shards; `ci` passes when they all do. The slices and shards
  are balanced by recorded times: when one runs much longer than the others,
  refresh `tools/ci/rust-test-times.tsv` or `tools/ci/e2e-test-times.tsv` from
  a run's artifacts (each file's first lines say how). Jobs queue when several
  branches push at once; a queued job is not a failure. A failing job's
  part reruns locally with `CI_PART=<part> CI_SHARD=<k/n>` (see the top of
  `checks.sh`); `tools/ci/run.sh` runs every part on the laptop or the Red Hat
  host.
- Read the failing step's log. Reproduce it locally with the same command
  before changing anything, then show it passing.
- Tests that need PostgreSQL skip without `AGENT_WORKSPACE_DATABASE_URL`;
  locally, a skip is not a pass.
- Never skip, ignore or loosen a test to get green. Never pin a count other
  branches change (tool counts, bundle totals).

## Review comments

Fix small, local asks and push. Answer design questions on the thread with
a proposal. Every change still passes the checks above before it's pushed.

- **Reply on every finding, on its own thread.** A fix says which commit
  fixes it; a finding you don't act on says why. A finding without a reply
  counts as nobody having looked at it, so a fix that only shows in the diff
  leaves it open.
- **No review yet is not a review without findings.** A reviewer usually
  needs a while after the last push. Wait until one has arrived, or until 30
  minutes after the pull request is ready and CI is green, whichever comes
  first. Merging at the limit is fine: say on the task that no review had
  arrived.
- **After the merge**, look at the pull request once more, about half an
  hour later or at the start of the next piece of work in that area:

  ```bash
  gh api "repos/{owner}/{repo}/pulls/<n>/comments?per_page=100" \
    --jq '.[] | select(.in_reply_to_id == null) | "\(.created_at) \(.path) \(.html_url)"'
  ```

  Each finding posted after the merge that is real becomes a task on the
  board (one task for the pull request's findings together is fine), with
  its link, and gets a reply naming that task. A P1 is fixed right away.

## The pull request

- The title is a plain sentence saying what changes, with the task's key
  when it has one (`Keep a restricted thing's live updates to who can open
  it (AWD-259)`). One branch and one PR for a piece of work.
- The description lists deploy requirements: new migrations, environment
  variables, permissions, anything to install or set after deploying. The
  deploy checklist in `docs/operations/alpha-deploy.md` collects them.
