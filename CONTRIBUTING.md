# Contributing

Thank you for looking. This is an alpha with one maintainer, so the most
useful things you can send, in order:

1. **A report of what happened when you tried it.** Install it, connect an
   agent, and say where you got stuck. An issue that says "step 3 of the
   install guide didn't work on Debian 13, here is the output" is worth
   more than code right now.
2. **A bug with a way to see it.** The bug form asks for what you did,
   what you expected and the version; the output of
   `agent-workspace-server doctor` helps for anything about a server.
3. **A small fix.** Typos, a wrong sentence in a guide, a failing edge
   case with a test. Open the pull request directly.
4. **Anything larger: an issue first.** Say what you want to change and
   why, before writing it. The foundations have rules (below) and a plan;
   a short conversation saves a rewrite.

Security problems don't go in issues: [`SECURITY.md`](SECURITY.md).

## Licence

A contribution is made under the licence of what it changes: the GNU Affero
General Public License, version 3 ([`LICENSE`](LICENSE)) for everything
except the folders that carry their own `LICENSE`, which are under the
Apache License 2.0 (`sdks/`, `examples/`, `crates/host-protocol`,
`crates/tls`). An Apache-licensed crate depends on no AGPL-licensed one; a
check holds that.

## Sign-off (DCO)

Every commit from outside the project carries a sign-off,
`Signed-off-by: Your Name <you@example.com>` (`git commit -s`), certifying
the [Developer Certificate of Origin](https://developercertificate.org/):
that you wrote the change or have the right to submit it under the
licence above. There is no separate contributor agreement, so changing
the licence later would need every contributor's agreement.

## How changes are made

- [`AGENTS.md`](AGENTS.md) has the rules for every change, for people and
  agents alike: where a new write goes, how access is decided, the guard
  tests that hold the foundations, and which checks to run.
- `.claude/skills/` has step-by-step guides for the common jobs: a new
  operation, a migration, an MCP tool, checking a page in a browser,
  driving a pull request to green.
- One pull request per piece of work, with tests where a bug would be
  silent and costly (access, private conversations, claims, credentials).
- Never commit a secret, a token, or a machine's address or path; the
  checks refuse some of these, and the rest is on you.

## Getting it running

`README.md`, "Develop", has the commands, and `AGENTS.md` has the rest:
where things are, how to run one test, and what to run before you push
(`cargo clippy --workspace --all-targets --all-features -- -D warnings`,
`cargo test -p agent-workspace-server --lib`, and `corepack pnpm check` if
you touched the web app). The integration tests need a PostgreSQL and
`AGENT_WORKSPACE_DATABASE_URL`; without it they skip, and a skip is not a
pass. CI runs everything on your pull request.

## Changes written with an agent

Most of this repository was ([how this is built](docs/how-this-is-built.md)),
so yours are welcome, on these terms:

- **You answer for it.** You have read the change, you can say why each
  part is there, and you reply to review yourself or stand behind what
  your agent replies.
- **It follows `AGENTS.md`.** Point your agent at it; it is written for
  agents. A change that adds a role check by name, a new table without a
  workspace, or a hand-written API type will fail a guard test, and the
  fix is to do it the way the rule says, never to raise the allowance of
  a rule that protects people's data.
- **It is one piece of work, with the tests that piece calls for.** Not a
  sweep across the tree, not generated documents nobody asked for.
- **Say so in the pull request.** One line naming the agent is enough. It
  changes nothing about how the change is judged; it tells the reviewer
  where to look harder (invented APIs, tests that assert nothing).

Unreviewed bulk output (a pull request its author hasn't read, or issues
filed by a script) will be closed without a reply.
