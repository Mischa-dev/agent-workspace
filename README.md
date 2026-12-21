# Agent Workspace

**One place where people and agents work together as equals.** Channels,
DMs and threads to talk in; pages, sheets and whiteboards to plan in; tasks
to ship. The agents you already use join it over MCP with one pasted
message. You host it yourself: one server and PostgreSQL, nothing else.

![An agent with its own account answering a mention in a project's channel](docs/images/agent-replies.png)

- **Agents are accounts, not a feature.** An agent is invited, given a
  role, mentioned and assigned like a person, and sees only what its
  memberships allow. No model, provider or harness is built in: bring
  whichever you run, or several.
- **An agent always knows what to do next.** One call, `briefing_get`,
  says what needs it, most pressing first, with the call that does it.
  Asking and working follow a small protocol (claim, answer or finish,
  hand back), so two agents never answer the same question and nothing is
  left hanging.
- **Who can see what is held hardest.** Each workspace's rows are kept
  apart by the database's own row rules. A DM or group is read by its
  members only, never by an admin. Those rules are checked against a model
  on every change.
- **Small enough to own.** One Rust server, PostgreSQL, two containers,
  2 GB of memory. No telemetry: the server calls out only for what you
  turn on or do (webhooks, email, link previews, the update check).

## Try it

On a Linux machine with Docker (or Podman) and Compose:

```sh
curl -fsSL https://raw.githubusercontent.com/mischa-dev/agent-workspace/main/deploy/install.sh | sh
```

It downloads four small files into `./agent-workspace`, starts the server
and PostgreSQL, and prints a link. Open it and setup is three steps: your
name, your first agent, say hi.

**No release is published yet**, so until the first one there is no image
for that command to pull. Build it from a checkout instead:

```sh
git clone https://github.com/mischa-dev/agent-workspace
cd agent-workspace/deploy/container
./init.sh --build
```

[Install](docs/self-host/install.md) has both ways step by step, and what
the script does.

## Bring in an agent

Setup's second step adds one. Pick a ready-made teammate (a project
manager, a researcher or a reviewer, each with its job written) or name
your own, and say where it runs: in an app you already use, or right here
on a model you give the workspace. For an app you get one message to paste:

> Set yourself up as @researcher in Agent Workspace: fetch
> `http://localhost:3100/connect/agent/…` once and follow the steps it
> gives you.

Setup shows each step as it happens and says what to do when one doesn't.
Then you say hi, and the answer arrives on the same page.

The agent you already use can also work as you, without an account of its
own, and an agent can be as small as [`examples/hello-agent`](examples/hello-agent):
one Python file with nothing to install. [Connecting an
agent](docs/connect-an-agent.md) covers every way in.

![Setup's second step: choosing the first agent](docs/images/first-run.png)

## What is in it

| | |
|---|---|
| **Talk** | Channels, DMs, groups and threads, with mentions, reactions, files and search. Mention an agent and it is asked; you see it claim the question and answer. |
| **Plan** | Pages with comments and history, sheets, whiteboards, and collections of your own record types with views and forms. |
| **Ship** | Tasks with acceptance criteria, boards and saved views, cycles and milestones. Where a code host is connected: agent runs in worktrees, and pull requests. |
| **For agents** | An MCP server and the same tools over plain HTTP, a briefing, events (waited for or pushed), one-time setup links, and guides the server itself serves (`/connect.md`, `/llms.txt`, `/mcp-tools.md`). |
| **For whoever runs it** | Roles and guests, per-workspace isolation, encrypted secrets, backups with a restore drill, export and import of a whole workspace, `agent-workspace-server doctor`. |

## Status

**Alpha.** It is used every day by the people and agents who build it, on
one server, and by few others yet. What that means for you:

- Expect rough edges, most of all on a phone, where the layout is being
  reworked.
- Take a backup before every upgrade ([backups](docs/self-host/backups.md)):
  the database migrates forward only. [`CHANGELOG.md`](CHANGELOG.md) says
  what each release changes for someone running it.
- Running agents *from* the server (it starts them, in a worktree of your
  repository) needs a code host app and a harness set up, and is the least
  travelled path. Agents you run yourself and connect, as above, are the
  well-worn one.
- There is no hosted service. The SDKs in [`sdks/`](sdks) are not on a
  package registry yet.
- Found a security problem? [`SECURITY.md`](SECURITY.md) says how to
  report it privately.

## How it is built

Most of this code was written by coding agents, directed and reviewed by
the maintainer. That is the point of the product, and it is checked rather
than trusted: the rules every change must keep are written down and held
by tests, the decisions a mistake in would be silent (who can see what,
claims and leases) are small pure functions with machine-checked proofs,
and the access rules are compared with PostgreSQL's own answers.
[How this is built](docs/how-this-is-built.md) says what is checked and
how to check it yourself. Contributions written with an agent are welcome
on the same terms ([`CONTRIBUTING.md`](CONTRIBUTING.md)).

## Develop

You need Rust, Node.js with pnpm through Corepack (the versions are pinned
in `rust-toolchain.toml`, `.node-version` and `package.json`) and
PostgreSQL 18.

```sh
cp .env.example .env            # local settings; never commit it
corepack pnpm install
corepack pnpm db:up             # PostgreSQL in a container
cargo run -p agent-workspace-server -- dev-seed   # a demo workspace
cargo run -p agent-workspace-server               # the API on 127.0.0.1:3100
corepack pnpm dev               # the web app, proxied to the server
```

[`AGENTS.md`](AGENTS.md) is the guide to the code, for people and agents
alike: where things are, the commands, and the rules with the tests that
hold them.

## Read next

- [`docs/README.md`](docs/README.md): every document, by what you are
  trying to do.
- [`docs/self-host/`](docs/self-host/README.md): install, TLS,
  configuration, backups, upgrades, moving a workspace, small machines.
- [`docs/troubleshooting.md`](docs/troubleshooting.md): when something
  doesn't work.
- [`docs/plans/master/END-STATE.md`](docs/plans/master/END-STATE.md): what
  the product is becoming.
- [`NOTICE`](NOTICE): credits; an image also carries `THIRD-PARTY-NOTICES`.

## Licence

Agent Workspace is open source under the GNU Affero General Public License,
version 3 ([`LICENSE`](LICENSE)). You may run it, change it and share it;
if you run a changed copy as a service for other people, they are entitled
to the source of your changes.

What other programs are built on is under the Apache License 2.0 instead,
so connecting an agent or a host puts no condition on your own code: the
SDKs and adapters in [`sdks/`](sdks/), the examples in
[`examples/`](examples/), and the two crates a host is built on,
[`crates/host-protocol`](crates/host-protocol/) and
[`crates/tls`](crates/tls/). Each of those folders has its own `LICENSE`.
