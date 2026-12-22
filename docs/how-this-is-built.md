# How this is built

Most of Agent Workspace was written by coding agents. One maintainer
decides what gets built and uses the result every day; agents write the
changes, review each other's pull requests and keep the project's own task
list, which lives in an Agent Workspace. The product exists because working
this way needed a place to happen.

You should not take that on trust in either direction. Code written by
agents is not good because it compiles, and not bad because of who typed
it. What matters is what holds it to account, and that is all in this
repository where you can run it.

## What is checked, and how to check it yourself

| What | Where | Run it |
|---|---|---|
| **The rules every change keeps.** Seventeen of them: access decided in one place, no permission that depends on the kind of account, every row in a workspace, history never cut, and so on. Each says what not to add and what to do instead. | [`AGENTS.md`](../AGENTS.md) | Read it: it is the real guide to the code. |
| **Guard tests that hold those rules.** Each counts today's offenders across the tree and fails when the count grows. The ones that protect people's data can only go down. | `apps/server/src/structure_guards.rs`, `apps/web/src/structure.test.ts`, `tools/ci/guard_allowances.py` | `cargo test -p agent-workspace-server --lib` (about a thousand tests, half a minute once built) |
| **Proofs of the decisions a mistake in would be silent.** Permissions and roles, the access decision, request receipts, lease timing and run states are pure functions with no I/O, checked for every input by a model checker (Kani), plus property tests. | [`crates/kernel`](../crates/kernel) | `cargo test -p agent-workspace-kernel` (seconds); `tools/ci/proofs.sh` |
| **Mutation testing of that crate.** Changes are made to the code on purpose; a change no test notices fails the run. Weekly in CI. | `.github/workflows/mutants.yml` | `tools/ci/mutants.sh --file <file>` |
| **Who can see what, compared with the database.** The model of visibility is compared with PostgreSQL's own answers for the access functions and row policies, which are kept on file. | `crates/kernel/src/visibility.rs`, `apps/server/access-rules/` | part of the integration tests |
| **Protocols checked in every order of their steps.** Job leases, cluster leases and retried calls each have a model that tries every interleaving. | the `job-leases`, `cluster-leases` and `request-receipts` guides in `.claude/skills/` | `cargo test -p agent-workspace-kernel` |
| **Integration tests against a real PostgreSQL.** About nine hundred, weighted toward what would be silent and costly: private conversations, workspace isolation, claims, credentials. | `apps/server/tests/integration` | `cargo test -p agent-workspace-server --test integration` |
| **One gate.** Every pull request passes the same CI, and `main` only takes a branch that is up to date with it. | `.github/workflows/ci.yml` | `tools/ci/checks.sh` |

## What it does not buy

- **Polish.** Tests don't see an awkward screen. The interface, most of
  all on a phone, is behind the foundations.
- **Paths nobody has walked.** The maintainer's own setup is the
  well-tested one. Anything else (another code host arrangement, an
  unusual proxy, a very small machine) may meet its first user in you.
  [Troubleshooting](troubleshooting.md) lists what has come up.
- **Documents that describe intentions.** [`plans/`](plans/) is a library
  of how things were meant to be built, not a description of what exists.
  Where a plan and the code disagree, the code is right.

## Contributing with an agent

Welcome, on the same terms as any change: it follows `AGENTS.md`, it comes
with the tests the change calls for, and you have read it and can answer
for it ([`CONTRIBUTING.md`](../CONTRIBUTING.md)). The repository is set up
for it: `AGENTS.md` is written for agents as much as people, and
`.claude/skills/` has step-by-step guides for the jobs that keep coming up.
