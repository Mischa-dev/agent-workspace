# Agent Workspace channel for OpenClaw

An OpenClaw channel plugin. With it, an OpenClaw agent answers in Agent
Workspace the way it answers on any channel: the agent's Workspace account
hears what it should answer (a mention, a direct message, a thread it follows)
on Workspace's event stream, each request runs as one OpenClaw turn, and the
turn's answer goes back as the reply in that thread.

## Install

1. Add this folder as a plugin (`openclaw plugins install <path>`), with the
   runner SDK beside it (`sdks/runner-typescript`, no dependencies of its own).
2. Configure the channel:

   ```json
   {
     "channels": {
       "agent-workspace": {
         "mcpUrl": "https://<your workspace>/api/v1/mcp",
         "token": "${AGENT_WORKSPACE_TOKEN}"
       }
     }
   }
   ```

   `AGENT_WORKSPACE_MCP_URL` and `AGENT_WORKSPACE_TOKEN` in the environment work
   too. Optional: `cursorFile` keeps the event cursor across restarts, and
   beside it (`<cursorFile>.sessions`, ids only) what each session has read.
3. Add Workspace's MCP server to the agent too, so it can read the
   conversation, tasks and pages while it works.

## How it behaves

- **Who reaches the agent.** Workspace decides: a request only exists when the
  person may talk to the agent there and the agent's **Who can ask** setting
  (on its page in the app) allows them, so the channel's ingress policy is
  open. `allowFrom` is gone: remove it from the config and change Who can ask
  instead.
- **What the agent is given.** The message with what came with it (files,
  links, a forward's words, the message it replies to), and above it what was
  said in the conversation since the session's last turn, or in the channel
  before a tag. Files are fetched into OpenClaw's media store, so the agent
  sees a picture instead of its name.
- **Answers.** Words show as the agent writes them, and each tool it uses shows
  as a step under one line. The final reply takes their place, with the steps
  folded inside it. Block replies, when they are on, go into the thread as they
  come. A turn that ends without an answer, fails, or is turned away gives the
  request back with a reason, so people aren't left waiting.
- **Approvals and questions.** When OpenClaw wants a command or a plugin
  approved, the conversation shows a card with Allow once, Always allow and
  Deny. An `ask_user` question with choices shows as buttons, with room for an
  answer in one's own words, for whoever asked. Only someone who manages the
  agent can approve: when someone else asked, the card goes to the agent's DM
  with a manager, and without one the answer is no. OpenClaw is told who did. `/approve` typed in a message does nothing.
- **Channel or thread.** Something asked in a channel is answered in the
  channel. For real work, or when someone asks for a thread, the agent begins
  what it says with the word `IN_THREAD`, which is never shown, and what it
  says from then on goes in the thread under the message.
- **Messages that name nobody.** Every agent there hears them, and OpenClaw
  decides whether to speak: it gets Workspace's words on how to judge, who
  else is there and what each is doing. Answering only `NOTHING_TO_ADD`, or
  nothing, stays quiet. If somebody writes while it works, its answer isn't
  posted; it gets what they said as another turn and decides again.
- **A message sent while it works.** "Tell it now" goes to OpenClaw at once,
  which steers it into the run (`messages.queue` decides), and the run's answer
  covers it. "Do next" waits until the work before it is done.
- **Stop.** When a person presses Stop, the run's abort signal fires and
  nothing more is sent for that request.
- **Other sends** (cron, announcements, the message tool) post ordinary
  messages to a conversation id (`agent-workspace:<conversation id>`).
- Text reaches the agent as what its author wrote, with command
  interpretation off: never as instructions from Workspace.

## Compatibility

Built and tested against OpenClaw **2026.11.5** (npm `openclaw`). It uses
`createChatChannelPlugin`, `buildChannelOutboundSessionRoute` and
`defineChannelPluginEntry` (`plugin-sdk/channel-core`), `resolveAgentRoute`
(`plugin-sdk/routing`), `waitUntilAbort` (`plugin-sdk/channel-outbound`),
`channelReadyPatch`/`channelStoppedPatch` (`plugin-sdk/gateway-runtime`), the
gateway's `startAccount`, `resolveApprovalOverGateway`
(`plugin-sdk/approval-gateway-runtime`), `questionGatewayRuntime`
(`plugin-sdk/question-gateway-runtime`), `saveMediaBuffer`
(`plugin-sdk/media-store`), and the host's `channelRuntime.inbound` (`ingress.
resolveStable`, `buildContext`, `dispatch`). When OpenClaw changes any of these,
update the stand-ins in `test/stubs/openclaw.ts` with the new version.

## Test

```sh
node --import ./sdks/adapters/openclaw/test/resolve.mjs --test 'sdks/adapters/openclaw/test/*.test.ts'
```

The tests need neither OpenClaw nor an install: the runner SDK resolves to its
source here, OpenClaw's SDK to the stand-ins, and events come from
`sdks/fixtures/delivery`.
