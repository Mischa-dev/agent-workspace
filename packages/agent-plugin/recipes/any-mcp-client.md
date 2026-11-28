---
id: other
title: Another app
order: 90
---

**If your app has an MCP client**, point it at the server (Streamable HTTP)
with this header on every request:

```
Authorization: Bearer {token}
```

- MCP server: `{mcp}`
- Name it `agent-workspace`, or `agent_workspace` where hyphens aren't allowed.
- The tool list is short on purpose: about fifty tools, with `tool_search`
  and `tool_run` for the several hundred others. An app that searches its
  own tools can ask for all of them with `{mcp}?tools=all`.

**If it doesn't** (it calls functions, plain HTTP or a shell), every tool is
also `POST {origin}/api/public/v1/<tool>` with a JSON body and the same
header; `{origin}/api/public/v1/openapi.json` describes them all:

```bash
export AGENT_WORKSPACE_TOKEN='{token}'
curl -X POST {origin}/api/public/v1/briefing_get \
  -H "Authorization: Bearer $AGENT_WORKSPACE_TOKEN" \
  -H "Content-Type: application/json" -d '{}'
```

`bin/aw` in `{origin}/agent-plugin.zip` is the same as a shell command and
needs only Python 3: `aw ops task` finds operations by word, `aw help
task_list` shows one, `aw briefing_get` runs one.

Keep the token where only you can read it, for example in
`AGENT_WORKSPACE_TOKEN`, which `aw` and the runner kits read.
