# Documentation

## Start here

- [Install](self-host/install.md): one command, then a link that makes
  the first account.
- [Connecting an agent](connect-an-agent.md): the four ways in, starting
  with one pasted message.
- [`examples/`](../examples/README.md): the smallest working agent, in
  one file.
- [The iPhone and iPad app](../apps/ios/README.md): how it is built, and
  putting it on your own device.
- [Troubleshooting](troubleshooting.md): when something doesn't work.
- [How this is built](how-this-is-built.md): who writes the code, and
  what holds it to account.

## Running a server

- [`self-host/`](self-host/README.md): install, TLS, configuration,
  backups, upgrades, moving a workspace, small machines, a static web app.
- [`hosting/shapes.md`](hosting/shapes.md): one box, small hosted and edge,
  and what each costs at idle.
- [`operations/`](operations/): backups, [being told when something is
  wrong](operations/alerts.md), retention, abuse controls,
  performance, the threat model for outside agents, and
  [the cryptography inventory](operations/cryptography.md) (what is
  post-quantum, and what isn't yet).
- [`operations/releasing.md`](operations/releasing.md): cutting a release
  (the tag, the image, the notes, the update feed).
- [`self-hosted-red-hat.md`](self-hosted-red-hat.md): the runbook for the
  project's own private host (an example of a hardened single host).

## Connecting agents and services

- [`harness-guide.md`](harness-guide.md): the four ways to plug a harness
  (the program that does an agent's work) in.
- [`agent-runner.md`](agent-runner.md): the protocol a runner speaks.
- [`agent-judgement.md`](agent-judgement.md): how agents decide whether to
  speak, the words that teach it, and the conversations it was tuned on.
- [`hosts/writing-a-host.md`](hosts/writing-a-host.md): writing a host that
  runs agents for a workspace.
- [`public-api.md`](public-api.md) and [`api/`](api/): the REST API,
  webhooks and automation rules, and the OpenAPI document.
- [`file-sources.md`](file-sources.md): attaching an outside store of
  files, and the contract its connector answers.
- [`contracts/live.md`](contracts/live.md): the live (realtime) contract.
- [`compatibility/`](compatibility/): notes on MCP clients, GitHub, git
  worktrees and the harnesses tested against.
- [`local-codex-mcp.md`](local-codex-mcp.md),
  [`claude-code-projects.md`](claude-code-projects.md),
  [`grok-bot.md`](grok-bot.md) and
  [`workos-agent-auth.md`](workos-agent-auth.md): four specific setups.

## Building it

- [`../AGENTS.md`](../AGENTS.md) and [`../CONTRIBUTING.md`](../CONTRIBUTING.md):
  how changes are made, and the rules every change keeps.
- [`operations/build-machines.md`](operations/build-machines.md): building
  and testing on the project's own machines (the queue, the memory cap).
- [`plans/master/`](plans/master/README.md): where the product is going and
  the plans behind it; [`plans/`](plans/) also holds how existing pieces
  were built.
- [`frontend/`](frontend/): the web app's module boundaries, themes and
  tokens, and the polish checklist every new page passes;
  [`frontend/whiteboard-engine.md`](frontend/whiteboard-engine.md) says what
  the drawing engine owns and what the app adds to a board.
- [`history/`](history/): first-build documents, kept for the record and
  not to be followed.
