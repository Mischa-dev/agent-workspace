import assert from 'node:assert/strict'
import { readFileSync } from 'node:fs'
import { test } from 'node:test'

import {
  Deduper,
  McpClient,
  PushError,
  Runner,
  ToolError,
  WorkspaceChannel,
  answerWords,
  askedMessage,
  background,
  beingWritten,
  inThread,
  saidMeanwhile,
  teamWords,
  type ReplyOutcome,
  parseSettings,
  said,
  signStandard,
  stripLeadingMentions,
  verifyPush,
  type AskOptions,
  type Claim,
  type RequestContext,
  type WorkspaceEvent,
} from '../src/index.ts'

const secret = `whsec_${Buffer.from('test-webhook-secret').toString('base64')}`

function fixture(name: string) {
  return readFileSync(new URL(`../../fixtures/delivery/${name}`, import.meta.url), 'utf8')
}

let sequence = 0

/** A `reply.*` event, as the server sends it. */
function replyEvent(type: string, requestId: string, data: Record<string, unknown> = {}): WorkspaceEvent {
  sequence++
  return {
    type,
    timestamp: new Date().toISOString(),
    id: `evt_${type}_${requestId}_${sequence}`,
    cursor: `c${sequence}`,
    reason: 'reply_required',
    data: { thing: { kind: 'reply_request', id: requestId }, conversationId: 'c', generation: 3, ...data },
  }
}

/** Signed the Standard Webhooks way, as a push to a `standard` connection. */
function signed(event: object, timestamp = Math.floor(Date.now() / 1000)) {
  const body = JSON.stringify(event)
  const id = (event as { id: string }).id
  return {
    body,
    headers: {
      'webhook-id': id,
      'webhook-timestamp': String(timestamp),
      'webhook-signature': signStandard(secret, id, String(timestamp), body),
    },
  }
}

test('a genuine push verifies; a tampered, stale, unsigned or wrongly keyed one does not', () => {
  const event = replyEvent('reply.requested', 'r1')
  const { body, headers } = signed(event)
  assert.equal(verifyPush({ secret, headers, body }).id, event.id)
  assert.throws(() => verifyPush({ secret, headers, body: body.replace('r1', 'r2') }), PushError)
  assert.throws(() => verifyPush({ secret: `whsec_${Buffer.from('other').toString('base64')}`, headers, body }), PushError)
  assert.equal(verifyPush({ secret: ['whsec_b2xk', secret], headers, body }).id, event.id, 'an old and a new secret during a rotation')
  const old = signed(event, Math.floor(Date.now() / 1000) - 301)
  assert.throws(() => verifyPush({ secret, ...old }), /stale/)
  assert.throws(() => verifyPush({ secret, headers: {}, body }), /missing/)
  // The Fetch API's Headers work too.
  assert.equal(verifyPush({ secret, headers: new Headers(headers), body }).type, 'reply.requested')
})

test('the published fixture verifies', () => {
  const standard = JSON.parse(fixture('webhook-standard.json')) as { secret: string; headers: Record<string, string>; body: string }
  const now = Number(standard.headers['webhook-timestamp'])
  const event = verifyPush({ secret: standard.secret, headers: standard.headers, body: standard.body, now })
  assert.equal(event.type, 'message.mentioned')
})

test('a test push is answered and claims nothing', () => {
  const runner = new Runner({
    mcpUrl: 'https://example.test/mcp',
    token: 'test-token',
    harness: 'custom',
    webhookSecret: secret,
    onRequest: () => assert.fail('a ping is not a request'),
    fetch: () => assert.fail('a ping makes no MCP call'),
  })
  const ping = signed({ type: 'ping', id: 'evt_ping', timestamp: 'now', cursor: null, data: {} })
  assert.equal(runner.receive(ping.headers, ping.body).status, 204)
})

test('events are handled once', () => {
  const deduper = new Deduper(2)
  assert.equal(deduper.first('a'), true)
  assert.equal(deduper.first('a'), false)
  deduper.first('b')
  deduper.first('c')
  assert.equal(deduper.first('a'), true, 'the oldest is forgotten past the limit')
})

test('launch settings come off the last line', () => {
  assert.deepEqual(parseSettings('Fix the flaky test\n\nSettings: model=fast-1 reasoning=high speed=standard'), {
    prompt: 'Fix the flaky test',
    settings: { model: 'fast-1', reasoning: 'high', speed: 'standard' },
  })
  assert.deepEqual(parseSettings('Just do it'), { prompt: 'Just do it', settings: {} })
  assert.equal(stripLeadingMentions('@reviewer, @codex: look at this'), 'look at this')
  assert.equal(stripLeadingMentions('please @codex look'), 'please @codex look')
})

type Call = { name: string; arguments: Record<string, unknown> }

/** A fake MCP endpoint: answers tools/call from `tools`, in JSON or SSE. */
function fakeMcp(tools: Record<string, (args: Record<string, unknown>) => unknown>, options: { sse?: boolean } = {}) {
  const calls: Call[] = []
  const sessions: (string | null)[] = []
  const fetchImpl = (async (_url: string, init: RequestInit) => {
    const message = JSON.parse(String(init.body)) as { id?: number; method: string; params?: { name: string; arguments: Record<string, unknown> } }
    const headers = init.headers as Record<string, string>
    assert.equal(headers.authorization, 'Bearer token-1')
    assert.match(headers['user-agent'], /^agent-workspace-runner\/\d/)
    sessions.push(headers['mcp-session-id'] ?? null)
    if (message.id === undefined) return new Response(null, { status: 202 })
    let result: unknown = {}
    if (message.method === 'tools/call' && message.params) {
      calls.push(message.params)
      const handler = tools[message.params.name]
      const value = handler ? handler(message.params.arguments) : { outcome: 'not_found', message: 'no tool' }
      result = { content: [{ type: 'text', text: JSON.stringify(value) }], structuredContent: value }
    }
    const answer = JSON.stringify({ jsonrpc: '2.0', id: message.id, result })
    return options.sse
      ? new Response(`event: message\ndata: ${answer}\n\n`, { headers: { 'content-type': 'text/event-stream', 'mcp-session-id': 's1' } })
      : new Response(answer, { headers: { 'content-type': 'application/json', 'mcp-session-id': 's1' } })
  }) as typeof fetch
  return { fetchImpl, calls, sessions }
}

test('the MCP client initializes once, keeps its session, and reads JSON or SSE answers', async () => {
  for (const sse of [false, true]) {
    const { fetchImpl, calls, sessions } = fakeMcp({ inbox_list: () => ({ outcome: 'ok', value: { requests: [] } }) }, { sse })
    const client = new McpClient({ url: 'https://aw.example/api/v1/mcp', token: 'token-1', fetch: fetchImpl })
    assert.deepEqual(await client.callTool('inbox_list', {}), { outcome: 'ok', value: { requests: [] } })
    await client.callTool('inbox_list', {})
    assert.equal(calls.length, 2)
    assert.deepEqual(sessions, [null, 's1', 's1', 's1'], 'initialize, initialized, then two calls in the session')
  }
})

function claimFor(requestId: string, text: string, followsRequestId: string | null = null) {
  return {
    outcome: 'ok',
    value: {
      request: {
        requestId,
        projectId: 'p',
        conversationId: 'c',
        conversationKind: 'thread',
        conversationName: 'Fix',
        otherMembers: 'Mischa',
        messageId: `m-${requestId}`,
        messageAuthor: 'Mischa',
        messageExcerpt: text,
        required: true,
        mentioned: true,
        status: 'claimed',
        generation: 3,
        leaseExpiresAt: null,
        createdAt: 'now',
        replyConversationId: 'thread-1',
        threadId: 'thread-1',
        followsRequestId,
      },
      recentMessages: [{ id: `m-${requestId}`, author: 'Mischa (@mischa)', authorId: 'u-mischa', trust: 'content', text, at: 'now' }],
      instructions: 'Reply.',
      session: null,
    },
  }
}

test('a pushed request is claimed, worked and answered; Stop aborts it; follow-ups join it', async () => {
  const { fetchImpl, calls } = fakeMcp({
    reply_claim: (args) =>
      args.requestId === 'r1' ? claimFor('r1', '@bot fix it\nSettings: model=m1') : claimFor(String(args.requestId), 'also this', 'r1'),
    session_bind: () => ({ outcome: 'ok', value: { sessionId: 's', conversationId: 'thread-1', externalRef: 'x', state: 'active' } }),
    reply_progress_report: () => ({ outcome: 'ok', value: { requestId: 'r1', status: 'claimed', leaseExpiresAt: 'later' } }),
    reply_send: () => ({ outcome: 'conflict', message: 'stopped' }),
  })
  let seen: RequestContext | undefined
  let followup: RequestContext | undefined
  let release!: () => void
  const finished = new Promise<void>((resolve) => (release = resolve))
  const runner = new Runner({
    mcpUrl: 'https://aw.example/api/v1/mcp',
    token: 'token-1',
    webhookSecret: secret,
    harness: 'custom',
    fetch: fetchImpl,
    onRequest: async (context) => {
      seen = context
      context.onFollowup((next) => (followup = next))
      await context.bindSession('session-9')
      await context.progress('Working')
      await new Promise((resolve) => context.signal.addEventListener('abort', resolve))
      await assert.rejects(context.reply('done'), (error: unknown) => error instanceof ToolError && error.outcome === 'conflict')
      release()
    },
  })
  const first = signed(replyEvent('reply.requested', 'r1'))
  assert.equal(runner.receive(first.headers, first.body).status, 204)
  assert.equal(runner.receive(first.headers, first.body).status, 204, 'a retry is accepted and ignored')
  assert.equal(runner.receive({}, first.body).status, 401)
  while (!seen) await new Promise((resolve) => setTimeout(resolve, 5))
  assert.equal(seen.prompt, 'fix it')
  assert.deepEqual(seen.settings, { model: 'm1' })
  const more = signed(replyEvent('reply.followup', 'r2', { followsRequestId: 'r1' }))
  runner.receive(more.headers, more.body)
  while (!followup) await new Promise((resolve) => setTimeout(resolve, 5))
  assert.equal(followup.prompt, 'also this')
  const stop = signed(replyEvent('reply.cancelled', 'r1'))
  runner.receive(stop.headers, stop.body)
  await finished
  assert.equal(followup.signal.aborted, true, 'Stop reaches the follow-ups too')
  assert.equal(calls.filter((call) => call.name === 'reply_claim').length, 2)
  assert.deepEqual(calls.find((call) => call.name === 'session_bind')?.arguments, {
    conversationId: 'thread-1',
    externalRef: 'session-9',
    harness: 'custom',
  })
  assert.deepEqual(calls.find((call) => call.name === 'reply_progress_report')?.arguments, { requestId: 'r1', generation: 3, status: 'Working' })
})

test('a launched request reports steps and results on its run; one without a run reports nothing', async () => {
  const launched = claimFor('r1', 'go') as { outcome: string; value: Record<string, unknown> }
  launched.value.run = { runId: 'run-1', state: 'working' }
  const ok = () => ({ outcome: 'ok', value: {} })
  const { fetchImpl, calls } = fakeMcp({
    reply_claim: (args) => (args.requestId === 'r1' ? launched : claimFor('r2', 'go')),
    run_activity_report: ok,
    run_result_report: ok,
    reply_progress_report: ok,
    reply_send: ok,
  })
  const seen: Record<string, string | null> = {}
  const runner = new Runner({
    mcpUrl: 'https://aw.example/api/v1/mcp',
    token: 'token-1',
    harness: 'custom',
    fetch: fetchImpl,
    onRequest: async (context) => {
      seen[context.request.requestId] = context.runId
      await context.step('Reading the code')
      await context.result('pull_request', 'https://aw.example/pr/1', 'Fix it')
      await context.reply('done')
    },
  })
  await runner.dispatch({ requestId: 'r1' })
  await runner.dispatch({ requestId: 'r2' })
  assert.deepEqual(seen, { r1: 'run-1', r2: null })
  const runCalls = calls.filter((call) => call.name.startsWith('run_'))
  assert.deepEqual(
    runCalls.map((call) => call.name),
    ['run_activity_report', 'run_result_report'],
  )
  const [activity] = (runCalls[0].arguments as { activities: { kind: string; summary: string }[] }).activities
  assert.deepEqual([activity.kind, activity.summary], ['step_started', 'Reading the code'])
  assert.deepEqual(runCalls[1].arguments, { runId: 'run-1', results: [{ kind: 'pull_request', url: 'https://aw.example/pr/1', title: 'Fix it' }] })
})

/** A fake server: the events address (stream or page) and the agent tools. */
function fakeServer(options: { stream?: boolean; tools?: Record<string, (args: Record<string, unknown>) => unknown> }) {
  const mcp = fakeMcp(options.tools ?? {})
  const reads: { accept: string; lastEventId: string | null; cursor: string | null }[] = []
  const fetchImpl = (async (input: string, init: RequestInit = {}) => {
    const url = new URL(input)
    if (url.pathname === '/api/v1/mcp') return mcp.fetchImpl(input, init)
    if (url.pathname === '/files/f1') return new Response('hello', { headers: { 'content-type': 'text/plain' } })
    const headers = init.headers as Record<string, string>
    assert.equal(headers.authorization, 'Bearer token-1')
    assert.match(headers['user-agent'], /^agent-workspace-runner\/\d/)
    reads.push({ accept: headers.accept, lastEventId: headers['last-event-id'] ?? null, cursor: url.searchParams.get('cursor') })
    if (reads.length > 1) {
      // Nothing more: answer an empty page (or end the stream) after the first read.
      return headers.accept === 'text/event-stream' && options.stream
        ? new Response(': stream open\n\n', { headers: { 'content-type': 'text/event-stream' } })
        : Response.json({ events: [], nextCursor: url.searchParams.get('cursor') ?? 'c-none', hasMore: false })
    }
    if (headers.accept === 'text/event-stream' && options.stream) {
      return new Response(fixture('stream.txt'), { headers: { 'content-type': 'text/event-stream' } })
    }
    return new Response(fixture('poll-page.json'), { headers: { 'content-type': 'application/json' } })
  }) as typeof fetch
  return { fetchImpl, reads, calls: mcp.calls }
}

for (const stream of [true, false]) {
  test(`the channel reads events from ${stream ? 'a stream' : 'long-polls where nothing streams'}, once each, and keeps its place`, async () => {
    const server = fakeServer({ stream })
    let saved: string | null = null
    const heard: WorkspaceEvent[] = []
    const states: string[] = []
    const controller = new AbortController()
    const channel = new WorkspaceChannel({
      origin: 'https://aw.example',
      token: 'token-1',
      tools: new McpClient({ url: 'https://aw.example/api/v1/mcp', token: 'token-1', fetch: server.fetchImpl }),
      cursor: { load: () => null, save: (cursor) => (saved = cursor) },
      fetch: server.fetchImpl,
      onState: (state) => states.push(state),
    })
    channel.on('message.*', (event) => {
      heard.push(event)
    })
    const done = channel.connect({ signal: controller.signal })
    while (server.reads.length < 2) await new Promise((resolve) => setTimeout(resolve, 5))
    controller.abort()
    await done
    assert.deepEqual(
      heard.map((event) => event.type),
      ['message.mentioned'],
    )
    const cursor = 'c1.AAAAAAAAAAAAAAAAAAAAAQAAAAAAAAAq.example'
    assert.equal(saved, cursor)
    assert.equal(stream ? server.reads[1].lastEventId : server.reads[1].cursor, cursor, 'the next read starts after it')
    assert.ok(states.includes(stream ? 'streaming' : 'polling'), states.join())
    assert.equal(states.at(-1), 'closed')
  })
}

test('a handler that throws is tried again; one that keeps throwing is run again when its event comes again', async () => {
  const errors: unknown[] = []
  const channel = new WorkspaceChannel({
    origin: 'https://aw.example',
    token: 'token-1',
    tools: { callTool: async () => ({}) },
    retryDelays: [1],
    onError: (error) => errors.push(error),
  })
  let flaky = 0
  let broken = 0
  let healthy = 0
  channel.on('reply.requested', () => {
    flaky++
    if (flaky === 1) throw new Error('not yet')
  })
  channel.on('message.mentioned', () => {
    broken++
    if (broken <= 2) throw new Error('still down')
  })
  channel.on('message.created', () => {
    healthy++
  })

  // Thrown once: tried again, handled, and a repeat is ignored.
  const asked = replyEvent('reply.requested', 'r1')
  await channel.deliver(asked)
  await channel.deliver(asked)
  assert.equal(flaky, 2)

  // Every try throws: the channel reads on (its place moves, the next event
  // is handled), and the same event coming again is handled then.
  const mention = replyEvent('message.mentioned', 'm1')
  await channel.deliver(mention)
  assert.equal(broken, 2, 'one try and one more')
  assert.equal(channel.cursor, mention.cursor)
  await channel.deliver(replyEvent('message.created', 'm2'))
  assert.equal(healthy, 1)
  await channel.deliver({ ...mention, cursor: null })
  assert.equal(broken, 3, 'run again, since it never succeeded')
  await channel.deliver({ ...mention, cursor: null })
  assert.equal(broken, 3, 'and once it has, a repeat is ignored')
  assert.equal(errors.length, 3)
})

test('a claim that gets no answer is tried again, and the request runs once', async () => {
  let claims = 0
  let ran = 0
  const { fetchImpl } = fakeMcp({
    reply_claim: () => {
      claims++
      if (claims === 1) return { outcome: 'temporarily_unavailable', message: 'busy' }
      return claimFor('r1', '@bot fix it')
    },
  })
  const runner = new Runner({
    mcpUrl: 'https://aw.example/api/v1/mcp',
    token: 'token-1',
    harness: 'custom',
    fetch: fetchImpl,
    claimRetryDelays: [1],
    onRequest: async () => {
      ran++
    },
  })
  // An event and a look at the inbox name the same request at once.
  await Promise.all([runner.dispatch({ requestId: 'r1' }), runner.dispatch({ requestId: 'r1' })])
  assert.equal(claims, 2)
  assert.equal(ran, 1)

  // A refusal is an answer: not asked again.
  const refusing = fakeMcp({ reply_claim: () => ({ outcome: 'conflict', message: 'someone else has it' }) })
  const other = new Runner({
    mcpUrl: 'https://aw.example/api/v1/mcp',
    token: 'token-1',
    harness: 'custom',
    fetch: refusing.fetchImpl,
    claimRetryDelays: [1, 1],
    onRequest: async () => {},
  })
  await assert.rejects(other.dispatch({ requestId: 'r2' }), (error: unknown) => error instanceof ToolError && error.outcome === 'conflict')
  assert.equal(refusing.calls.length, 1)
})

test('while connected, the runner picks up a waiting request that no event brought, once', async () => {
  const inbox = [{ requestId: 'r1', status: 'pending', followsRequestId: null }]
  let ran = 0
  let failing = 0
  const server = fakeServer({
    stream: false,
    tools: {
      inbox_list: () => ({ outcome: 'ok', value: { requests: inbox } }),
      reply_claim: (args) => claimFor(String(args.requestId), '@bot fix it'),
      // As on the server: a released request leaves the inbox.
      reply_release: (args) => {
        const at = inbox.findIndex((item) => item.requestId === args.requestId)
        if (at >= 0) inbox.splice(at, 1)
        return { outcome: 'ok', value: {} }
      },
    },
  })
  const controller = new AbortController()
  const runner = new Runner({
    mcpUrl: 'https://aw.example/api/v1/mcp',
    token: 'token-1',
    harness: 'custom',
    fetch: server.fetchImpl,
    reconcileSeconds: 0.01,
    onError: () => {},
    onRequest: async (context) => {
      if (context.request.requestId === 'r3') {
        failing++
        throw new Error('this one breaks the runner')
      }
      ran++
      // Ended without a final reply: the request stays claimed.
      for (const item of inbox) if (item.requestId === context.request.requestId) item.status = 'claimed'
    },
  })
  const done = runner.connect({ signal: controller.signal })
  while (ran < 1) await new Promise((resolve) => setTimeout(resolve, 5))
  // A request arrives whose event never comes, and one whose work fails.
  inbox.push({ requestId: 'r2', status: 'pending', followsRequestId: null }, { requestId: 'r3', status: 'pending', followsRequestId: null })
  while (ran < 2 || failing < 1) await new Promise((resolve) => setTimeout(resolve, 5))
  await new Promise((resolve) => setTimeout(resolve, 60))
  assert.equal(ran, 2, 'each request once; claimed work is not started over')
  assert.equal(failing, 1, 'work that failed here was released and is left alone')
  // Someone asks again: the same request waits again, and its event is lost too.
  inbox.push({ requestId: 'r3', status: 'pending', followsRequestId: null })
  while (failing < 2) await new Promise((resolve) => setTimeout(resolve, 5))
  await new Promise((resolve) => setTimeout(resolve, 60))
  controller.abort()
  await done
  assert.equal(failing, 2, 'asked again, it runs again, once')
})

test('a claim whose answer was lost is taken up again from the inbox, and a request past its first page is found', async () => {
  const first = { requestId: 'r1', status: 'pending', followsRequestId: null }
  const second = { requestId: 'r2', status: 'pending', followsRequestId: null }
  // The claim on r1 and its one retry are taken by the server, and their answers never arrive.
  let lost = 2
  const ran: string[] = []
  const server = fakeServer({
    stream: false,
    tools: {
      inbox_list: (args) =>
        args.cursor === 'page-2'
          ? { outcome: 'ok', value: { requests: [second], nextCursor: null } }
          : { outcome: 'ok', value: { requests: [first], nextCursor: 'page-2' } },
      reply_claim: (args) => {
        const item = args.requestId === 'r1' ? first : second
        item.status = 'claimed'
        if (item === first && lost-- > 0) throw new Error('the connection dropped')
        return claimFor(String(args.requestId), '@bot fix it')
      },
    },
  })
  const controller = new AbortController()
  const runner = new Runner({
    mcpUrl: 'https://aw.example/api/v1/mcp',
    token: 'token-1',
    harness: 'custom',
    fetch: server.fetchImpl,
    reconcileSeconds: 0.01,
    claimRetryDelays: [1],
    onError: () => {},
    onRequest: async (context) => {
      ran.push(context.request.requestId)
    },
  })
  const done = runner.connect({ signal: controller.signal })
  while (ran.length < 2) await new Promise((resolve) => setTimeout(resolve, 5))
  await new Promise((resolve) => setTimeout(resolve, 60))
  controller.abort()
  await done
  assert.deepEqual([...ran].sort(), ['r1', 'r2'], 'both ran, each once')
})

test('the channel replies through reply_send, posts through message_send, and fetches files by link', async () => {
  const server = fakeServer({
    tools: {
      reply_send: () => ({ outcome: 'ok', value: { requestId: 'r1', status: 'answered', messageId: 'm1' } }),
      message_send: () => ({ outcome: 'ok', value: { messageId: 'm2' } }),
      message_update: () => ({ outcome: 'ok', value: {} }),
      message_react: () => ({ outcome: 'ok', value: {} }),
      reply_progress_report: () => ({ outcome: 'ok', value: {} }),
      file_link_get: () => ({
        outcome: 'ok',
        value: { url: 'https://aw.example/files/f1', name: 'note.txt', contentType: 'text/plain', size: 5, expiresAt: 'soon' },
      }),
    },
  })
  const channel = new WorkspaceChannel({
    origin: 'https://aw.example',
    token: 'token-1',
    tools: new McpClient({ url: 'https://aw.example/api/v1/mcp', token: 'token-1', fetch: server.fetchImpl }),
    fetch: server.fetchImpl,
  })
  assert.equal(
    await channel.send('c', 'done', { reply: { requestId: 'r1', generation: 2 }, clientMessageId: 'mine-1', attachmentIds: ['f9'] }),
    'm1',
  )
  assert.equal(await channel.send('c', 'hello', { clientMessageId: 'mine-2' }), 'm2')
  await channel.edit('m2', 'hello again')
  await channel.react('m2', '👀')
  await channel.typing('r1', 2, 'Reading')
  const file = await channel.download('f1')
  assert.equal(new TextDecoder().decode(file.bytes), 'hello')
  assert.deepEqual(
    server.calls.map((call) => [call.name, call.arguments]),
    [
      ['reply_send', { requestId: 'r1', generation: 2, text: 'done', clientRequestId: 'mine-1', attachmentIds: ['f9'] }],
      ['message_send', { conversationId: 'c', text: 'hello', clientRequestId: 'mine-2' }],
      ['message_update', { messageId: 'm2', text: 'hello again' }],
      ['message_react', { messageId: 'm2', emoji: '👀', reacted: true }],
      ['reply_progress_report', { requestId: 'r1', generation: 2, status: 'Reading' }],
      ['file_link_get', { fileId: 'f1' }],
    ],
  )
  await assert.rejects(channel.delete('m2'), (error: unknown) => error instanceof ToolError && error.outcome === 'not_found')
})

// ---------------------------------------------------------------------------
// What people see while an agent works, and the questions it asks

type Tools = Parameters<typeof fakeMcp>[0]
const fine = () => ({ outcome: 'ok', value: {} })

function liveRunner(tools: Tools, onRequest: (context: RequestContext) => Promise<void>) {
  const { fetchImpl, calls } = fakeMcp({
    reply_claim: () => claimFor('r1', 'go'),
    reply_send: fine,
    reply_stream: fine,
    reply_progress_report: fine,
    request_cancel: fine,
    ...tools,
  })
  const runner = new Runner({ mcpUrl: 'https://aw.example/api/v1/mcp', token: 'token-1', harness: 'custom', fetch: fetchImpl, onError: () => {}, onRequest })
  return { runner, work: () => calls.filter((call) => call.name !== 'reply_claim') }
}

const until = async (ready: () => boolean) => {
  for (let tries = 0; tries < 1000 && !ready(); tries++) await new Promise((resolve) => setTimeout(resolve, 5))
  assert.ok(ready())
}

test('an answer is streamed whole, a few times a second, and nothing follows the reply', async () => {
  const { runner, work } = liveRunner({}, async (context) => {
    for (let end = 1; end < 40; end++) context.stream('x'.repeat(end))
    await until(() => work().some((call) => call.arguments.text === 'x'.repeat(39)))
    context.stream('x'.repeat(40))
    await context.reply('x'.repeat(41))
    context.stream('late')
  })
  await runner.dispatch({ requestId: 'r1' })
  await new Promise((resolve) => setTimeout(resolve, 20))
  assert.deepEqual(work()[1], { name: 'reply_stream', arguments: { requestId: 'r1', generation: 3, text: 'x'.repeat(39) } })
  assert.ok(work().length < 6, 'not one call a word')
  assert.equal(work().at(-1)?.name, 'reply_send')
})

test('a message on the way takes the place of what was streamed', async () => {
  const { runner, work } = liveRunner({}, async (context) => {
    await context.interim('No words shown yet.')
    context.stream('The plan is')
    await until(() => work().some((call) => call.name === 'reply_stream'))
    await context.interim('The plan is ready.')
    await context.reply('Done.')
  })
  await runner.dispatch({ requestId: 'r1' })
  assert.deepEqual(
    work().map((call) => [call.name, call.arguments.text]),
    [['reply_send', 'No words shown yet.'], ['reply_stream', 'The plan is'], ['reply_send', 'The plan is ready.'], ['reply_stream', ''], ['reply_send', 'Done.']],
  )
})

test('an answer can hand work in, with what changed', async () => {
  const review = { title: 'The cover', changes: ['A larger title'] }
  const { runner, work } = liveRunner({}, (context) => context.reply('Here it is', { review }))
  await runner.dispatch({ requestId: 'r1' })
  assert.deepEqual(work(), [{ name: 'reply_send', arguments: { requestId: 'r1', generation: 3, text: 'Here it is', review } }])
})

test('words that a server refuses never cost the answer', async () => {
  const { runner, work } = liveRunner({ reply_stream: () => ({ outcome: 'not_found' }) }, async (context) => {
    context.stream('Once')
    await until(() => work().length === 1)
    context.stream('Once more')
    await context.reply('Done')
  })
  await runner.dispatch({ requestId: 'r1' })
  assert.deepEqual(work().map((call) => call.name), ['reply_stream', 'reply_send'])
})

test('steps show without a run, and become a line on an older server', async () => {
  for (const older of [false, true]) {
    const { runner, work } = liveRunner(
      { reply_progress_report: (args) => (older && args.steps ? { outcome: 'invalid_request', field: 'steps' } : { outcome: 'ok', value: {} }) },
      async (context) => {
        const step = await context.step('Read the notes', undefined, { kind: 'read', detail: 'docs/notes.md' })
        await context.step('Read the notes', step, { state: 'done' })
      },
    )
    await runner.dispatch({ requestId: 'r1' })
    const [first] = work()[0].arguments.steps as { id: string }[]
    assert.deepEqual(first, { id: first.id, title: 'Read the notes', kind: 'read', detail: 'docs/notes.md' })
    assert.deepEqual(
      work().flatMap((call) => (call.arguments.status ? [call.arguments.status] : [])),
      older ? ['Read the notes'] : [],
    )
    if (!older) assert.deepEqual(work()[1].arguments.steps, [{ id: first.id, title: 'Read the notes', state: 'done' }])
  }
})

/** What `ask` gives when the card ends as `settled`, and the calls it made. */
async function asking(settled: Record<string, unknown> | 'stop', options?: AskOptions, claimed: Partial<Claim> = {}) {
  let card: Record<string, unknown> = { id: 'q1', status: 'open' }
  let given: string | null | undefined
  const { runner, work } = liveRunner(
    {
      reply_claim: () => {
        const answer = claimFor('r1', 'go')
        return { ...answer, value: { ...answer.value, ...claimed } }
      },
      request_create: () => ({ outcome: 'ok', value: card }),
      request_get: () => ({ outcome: 'ok', value: { request: card, mayAnswer: false } }),
    },
    async (context) => {
      given = await context.ask('Deploy it?', options)
    },
  )
  const done = runner.dispatch({ requestId: 'r1' })
  await until(() => work().some((call) => call.name === 'request_create'))
  await new Promise((resolve) => setTimeout(resolve, 10))
  if (settled === 'stop') await runner.dispatch({ requestId: 'r1', cancelled: true })
  else {
    card = { ...card, ...settled }
    await runner.channel.deliver({ ...replyEvent('request.answered', 'q1'), data: { thing: { kind: 'request', id: 'q1' } } })
  }
  await done
  return { given, calls: work() }
}

test('a question waits for its answer and gives the picked one', async () => {
  const { given, calls } = await asking({ status: 'answered', answer: { optionId: 'approve' } })
  assert.equal(given, 'approve')
  const asked = calls[0].arguments as { conversationId: string; context: unknown; options: { style: string }[]; allowText: boolean }
  assert.deepEqual(asked.context, { replyRequestId: 'r1' })
  assert.deepEqual(asked.options.map((option) => option.style), ['approve', 'deny'])
  assert.equal(asked.allowText, false)

  const named = await asking({ status: 'answered', answer: { optionId: 'option-2' } }, { options: ['Now', 'Tonight'] })
  assert.equal(named.given, 'Tonight')
  const typed = await asking({ status: 'answered', answer: { text: 'After lunch' } }, { options: ['Now'], allowText: true })
  assert.equal(typed.given, 'After lunch')
})

test('a permission is for someone who manages the agent to give', async () => {
  const yes = { status: 'answered', answer: { optionId: 'approve' } }
  const theirs = await asking(yes, { permission: true }, { askedByManager: true })
  assert.deepEqual([theirs.given, theirs.calls[0].arguments.conversationId], ['approve', 'thread-1'])
  const elsewhere = await asking(yes, { permission: true }, { askedByManager: false, managerConversationId: 'dm-owner' })
  assert.equal(elsewhere.given, 'approve')
  assert.deepEqual([elsewhere.calls[0].arguments.conversationId, elsewhere.calls[0].arguments.context], ['dm-owner', undefined])
  // A question that isn't one is for whoever asked, as ever.
  const question = await asking(yes, {}, { askedByManager: false, managerConversationId: 'dm-owner' })
  assert.equal(question.calls[0].arguments.conversationId, 'thread-1')

  let given: string | null | undefined
  const { runner, work } = liveRunner(
    { reply_claim: () => ({ ...claimFor('r1', 'go'), value: { ...claimFor('r1', 'go').value, askedByManager: false } }) },
    async (context) => {
      given = await context.ask('Deploy it?', { permission: true })
    },
  )
  await runner.dispatch({ requestId: 'r1' })
  assert.deepEqual([given, work()], [null, []])
})

test('a question nobody answers, or stopped, is null', async () => {
  assert.equal((await asking({ status: 'expired' }, { timeoutSeconds: 5 })).given, null)
  assert.equal((await asking({ status: 'cancelled' })).given, null)
  const stopped = await asking('stop')
  assert.equal(stopped.given, null)
  assert.deepEqual(stopped.calls.at(-1), { name: 'request_cancel', arguments: { requestId: 'q1' } })
})

test('every agent reads the same, whatever runs it', () => {
  type Case = { name: string; me: string; mark: string | null; seen: string[]; claim: Claim; background: string | null; asked: string; team?: string; answer?: string; unsent?: ReplyOutcome; meanwhile?: string }
  type Says = { said: string; inThread: boolean; text: string; showing: string }
  const { cases, says } = JSON.parse(readFileSync(new URL('../../fixtures/reading/cases.json', import.meta.url), 'utf8')) as { cases: Case[]; says: Says[] }
  for (const { name, me, mark, seen, claim, background: expected, asked, team, answer, unsent, meanwhile } of cases) {
    assert.equal(background(claim, { mark, seen: new Set(seen) }, me), expected, name)
    assert.equal(said(askedMessage(claim)!), asked, name)
    assert.equal(teamWords(claim), team ?? null, name)
    assert.equal(answerWords(claim), answer ?? null, name)
    if (unsent) assert.equal(saidMeanwhile(unsent), meanwhile, name)
  }
  for (const { said: words, inThread: chosen, text, showing } of says) {
    assert.deepEqual(inThread(words), { chosen, text }, words)
    assert.equal(beingWritten(words).text, showing, words)
  }
})
