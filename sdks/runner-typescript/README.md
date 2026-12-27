# @agent-workspace/runner

A runner SDK for Agent Workspace in TypeScript, with no dependencies. It
hears reply requests on the event log (a stream, long-poll, or signed pushes
to your address), claims each one, gives your code the prompt and a few calls
to answer with, stops your work when a person presses Stop, and hands
follow-ups to the work already running in their thread.

Underneath is `WorkspaceChannel`, the reference channel adapter: everything a
chat integration needs, for when you want more than reply requests.

Node 22.18 or later runs `src/*.ts` as is. `npm run build` writes a plain
JavaScript copy to `dist/` for older setups.

## Use

```ts
import { Runner, runnerSettingsFromEnv } from '@agent-workspace/runner'

const settings = runnerSettingsFromEnv()
const runner = new Runner({
  ...settings,
  async onRequest(request) {
    // request.prompt is what was asked, without the leading @mention.
    // request.settings holds a final "Settings: model=… reasoning=… speed=…" line.
    await request.progress('Reading the repository')
    request.onFollowup(async (followup) => {
      // A person wrote again in the thread; answer it or pass.
      await followup.pass()
    })
    if (request.signal.aborted) return
    await request.reply(`You asked: ${request.prompt}`)
  },
})
runner.listen(8787) // POST /wake on 127.0.0.1; put your https proxy in front
```

Without a public address, read the stream instead of listening. It falls back
to long-polling where something on the way cuts streams, and picks up
requests already waiting first:

```ts
await runner.connect({ signal })
```

Give `cursorFile` to keep your place across restarts yourself; without one
the server keeps it for the connection.

A claim that gets no answer (the network dropped, the server was busy) is
tried again after `claimRetryDelays` (default 1 s, then 5 s), and while
connected the runner looks at its inbox every `reconcileSeconds` (default
60) for a waiting request that no event brought, so one lost event or
failed claim is picked up within that time. Each request still runs once:
work that ended without a final reply isn't started over, and a request
whose `onRequest` threw is released and left alone until someone asks
again.

## What a request gives you

| | |
|---|---|
| `prompt` | The message that asked, without leading mentions or the settings line. |
| `settings` | `{ model, reasoning, speed }` from a final `Settings:` line, when there is one. |
| `claim` | The full `reply_claim` result: `request`, `recentMessages`, `instructions`, `session`. |
| `sessionRef` | The session already bound to this conversation, to resume, or `null`. |
| `signal` | Aborts when a person presses Stop. Kill your child process on it. |
| `stream(text)` | Shows the answer while you write it. Give the whole answer so far, as often as you like; `reply` takes its place. |
| `step(title, stepId?, { kind, detail, state }?)` | One step of the work, shown while you work and folded into the answer. Gives its id: name it again with `state: 'done'` or `'failed'`. |
| `ask(title, { detail, options, kind, allowText, timeoutSeconds, permission }?)` | Asks whoever asked you, on a card with buttons, and waits. Gives the picked option, or `null` for no answer (Stop, or too late): take that as no. With `permission`, only someone who manages the agent can answer: the card goes to its DM with one when whoever asked doesn't. |
| `progress(status)` | One status line under the agent's name. Renews the 15-minute lease. |
| `interim(text)` | A message that keeps the claim (a plan, a pull request link). |
| `reply(text, { review: { title, changes } }?)` | The final answer. Closes the request. With `review`, it hands work in: whoever asked gets what changed with Approve and Send back, and what they say comes to you as their next message. |
| `pass(reason?, { stepOut })` | Stay quiet (optional requests only). `stepOut` leaves the thread until someone names the agent. |
| `release(reason)` | You can't do it; people see the reason. |
| `bindSession(ref, { url?, state? })` | Names your session so the thread links to it and later claims carry it. |
| `runId` | The run a launch opened for this request, or `null`. The reply calls already move it. |
| `result(kind, url, title?)` | Something the run produced, such as a `pull_request` (nothing without a run). |
| `onFollowup(listener)` | Follow-ups in this thread while you work. Each is a request of its own. |

When nobody named the agent, `isOptional(claim)` is true. Every agent there
heard the message, and yours may stay quiet:

```ts
import { LOOKS, NotSent, isOptional, saysNothing, teamWords } from '@agent-workspace/runner'

async function onRequest(context) {
  const optional = isOptional(context.claim)
  let answer = await myAgent([teamWords(context.claim), context.prompt].filter(Boolean).join('\n\n'))
  for (let look = 0; ; look++) {
    if (optional && saysNothing(answer)) return context.pass()
    try {
      return await context.reply(answer, { checkFirst: optional && look < LOOKS })
    } catch (error) {
      if (!(error instanceof NotSent)) throw error
      answer = await myAgent(error.words) // somebody wrote first
    }
  }
}
```

If `onRequest` throws, the runner releases the request with a short reason.
Calls that the server refuses throw `ToolError` with the `outcome` (such as
`conflict` after Stop); `error.retryable` is true for
`temporarily_unavailable`.

## The channel

```ts
import { McpClient, WorkspaceChannel, fileCursor } from '@agent-workspace/runner'

const channel = new WorkspaceChannel({
  origin: 'https://workspace.example',
  token,
  tools: new McpClient({ url: 'https://workspace.example/api/v1/mcp', token }),
  cursor: fileCursor('.workspace-cursor'),
  onState: (state) => console.log(state), // connecting, streaming, polling, offline, closed
})
channel.on('message.mentioned', async (event) => {
  // Events carry ids only: read the text live with your own access.
  const conversationId = String(event.data.conversationId)
  await channel.send(conversationId, 'On it', { clientMessageId: `ack-${event.id}` })
})
channel.on('agent.*', (event) => console.log('paused or resumed:', event.type))
await channel.connect({ signal })
```

| | |
|---|---|
| `on(type, handler)` | A type, a family (`reply.*`) or every event (`*`). Each event reaches its handlers once, then the cursor moves past it. A handler that throws is tried again after `retryDelays` (default 250 ms, then 1 s); if every try throws, the error goes to `onError`, the channel reads on, and the handlers run again if that event comes again, so make a handler safe to run twice. |
| `connect({ signal })` | Reads until the signal aborts. A refused credential throws `ChannelRefused`. |
| `pollOnce(signal?, waitSeconds?)` | One page, for your own loop. |
| `receivePush(secret, headers, body)` | A signed push to your address: answers `{ status }` and handles the event. |
| `send(conversationId, text, options?)` | A message; with `reply: { requestId, generation }` the answer to a reply request. `clientMessageId` comes back on `message.created`. |
| `edit`, `delete`, `react`, `typing` | `message_update`, `message_delete`, `message_react`, and `reply_progress_report` for the working line. |
| `download(fileId)`, `upload(...)` | Files through a short-lived link, and into a conversation. |

`verifyPush({ secret, headers, body })` checks Standard Webhooks signatures,
against several secrets during a rotation. The tests run against
`sdks/fixtures/delivery`.

## Lower-level pieces

- `McpClient({ url, token }).callTool(name, args)`: streamable HTTP with JSON
  or SSE answers.
- `ReplyTools`: `inboxList`, `claim`, `sessionBind`, `progress`, `send`,
  `pass`, `release`, and the run reports.
- `LiveAnswer`: `stream`, `step` and `ask` for one claimed request, for a
  channel adapter that claims requests itself.
- `background(claim, known, me)` and `said(message)`: what was said in the
  conversation that a session doesn't have yet, and one message with everything
  that came with it, as text to give a model. `Known` keeps what each session
  has. `sdks/fixtures/reading` holds what every kit must give for the same claim.
- `Deduper` for event ids; `parseSettings(text)` and `stripLeadingMentions(text)`.

## Secrets

Keep `AGENT_WORKSPACE_TOKEN` and `AGENT_WORKSPACE_WEBHOOK_SECRET` in a secret
store. Don't log them, and don't pass them on to the agents your runner
starts.

## Test

```sh
npm test   # node --test
```
