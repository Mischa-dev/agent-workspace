@AGENTS.md

## Skills

`.claude/skills/` has step-by-step guides for the jobs that keep coming up
in this repository. Claude Code loads them by their descriptions; other
agents can read them directly.

- `add-operation`: anything new the app can do (an operation gives the web
  route, the MCP tool, the v2 API and the automation action at once).
- `add-mcp-tool`: changing a tool whose command lives in `apps/server/src/mcp/`.
- `add-migration`: any database change.
- `check-in-browser`: looking at a web change in a real browser.
- `steward`: the checks to run before pushing, and driving a pull request
  to green.
- `request-receipts`: changing how a retried call is answered (request
  ids); it has a model that checks every order of steps.
- `job-leases`: changing how a background job's lease is claimed, renewed
  or given up; it has a model too.
- `cluster-leases`: changing how a server instance takes, renews, gives up
  or releases a cluster lease (or the startup lease); it has a model too.
- `visibility-oracle`: changing who can see what in the database (an
  access function, a row policy, the kernel's model of them), or reading
  a failure of the oracle that compares the two.
