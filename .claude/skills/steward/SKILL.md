---
name: steward
description: Use when driving an Agent Workspace pull request to green, such as before pushing, when CI fails, when the branch conflicts with main, or when answering review comments.
---

# Drive a pull request to green

## Before every push

Run what your change can break, on the working tree as it is, and leave the
whole suites to CI:

| You changed | Run |
|---|---|
| Rust | `cargo fmt --check`, clippy as CI runs it, the server's unit suite if you touched the server, and the integration tests of what you changed: `cargo test -p agent-workspace-server --test integration -- <name>` |
| The web app | `corepack pnpm check`, and the browser specs that open the screen you changed: `corepack pnpm test:e2e <spec>` |
| `tools/`, `deploy/` or a workflow | `python3 -m unittest discover -s tools/ci -p 'test_*.py'` |

When CI finds something, run that test alone while you fix it.

On the maintainer's machines `tools/ci/run.sh` still runs everything at once
on the idle laptop or the Red Hat host (`--areas rust` or `--areas web` for
one side). To run one CI part in a cloud session, such as one that failed
there, after `tools/cloud/setup.sh`:

```bash
CI_PART=<part> CI_SHARD=<k/n> CI_RUN_ID=local \
CI_DATABASE_BASE=postgres://agent_workspace:agent_workspace@127.0.0.1:5432 \
PLAYWRIGHT_CHROMIUM_EXECUTABLE=/opt/pw-browsers/chromium tools/ci/checks.sh
```

The script tests need `rsync`; install it if it's missing.

## Conflicts and a moving main

- The repository requires branches to be up to date with `main`. Merge
  `origin/main` into your branch (no rebase, no force-push on a shared
  branch), resolve, run the checks, push.
- GitHub runs no CI on a pull request that conflicts with `main`, so a PR
  with no checks running usually needs a merge.
- Where both sides add to a shared list (the ones `AGENTS.md` names under
  "Working alongside other branches", and `MCP_CASE_TOOLS`, `WRITE_ROUTES`
  and `MCP_WRITE_TOOLS` in the isolation tests), keep both sides' lines.
- Two migrations with the same timestamp, or a numbered one: rename yours to
  the current UTC time (the `add-migration` skill).
- Regenerate `pnpm-lock.yaml` with `corepack pnpm install`, never by hand.

## When CI is red

- CI runs in parallel jobs on GitHub-hosted runners, never on our own
  machines; the comment at the top of `.github/workflows/ci.yml` draws them.
  A failing job's part of `tools/ci/checks.sh` reruns locally with the
  `CI_PART` command above; the `proofs` job is `tools/ci/proofs.sh`.
- Jobs queue when several branches push at once; a queued job is not a
  failure. When one slice or shard runs much longer than the others, refresh
  `tools/ci/rust-test-times.tsv` or `tools/ci/e2e-test-times.tsv` from a
  run's artifacts (each file's first lines say how).
- Start from the failing step's log. Reproduce the failure first when the log
  doesn't make the cause plain, and see the check that failed pass on your
  fix before you push it.

## Review comments

Fix small, local asks and push. Answer design questions on the thread with
a proposal. Every change still passes the checks above before it's pushed.

- **Reply on every finding, on its own thread.** A fix says which commit
  fixes it; a finding you don't act on says why. A finding without a reply
  counts as nobody having looked at it, so a fix that only shows in the diff
  leaves it open.
- **No review yet is not a review without findings.** How long to wait for
  one, and when to merge, is in `AGENTS.md` ("Merging").
- **A real finding that arrives after the merge** becomes a task on the
  board, with its link, and gets a reply naming that task. A P1 is fixed
  right away. Look for late ones when you next work in that area.
