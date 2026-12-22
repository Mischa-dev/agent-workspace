import { spawnSync } from 'node:child_process'
import { randomUUID } from 'node:crypto'
import { mkdirSync, writeFileSync } from 'node:fs'
import path from 'node:path'

import { request, type APIRequestContext } from '@playwright/test'

import {
  agentChats,
  agents,
  channels,
  designCritChannel,
  dmLines,
  featuredTask,
  incidentsChannel,
  labels,
  type Line,
  milestones,
  otherPages,
  otherProjects,
  people,
  plan,
  releasesChannel,
  releasesThread,
  tourProject,
  tourTasks,
} from './content'
import { tourStatePath, type TourState } from './state'

// Fills the throwaway server with a busy workspace for the UI tour, through
// the same HTTP API the app uses: people who joined by invitation and post
// as themselves, agents with their own tokens, ~200 tasks, busy channels with
// threads and reactions, a DM, pages and a whiteboard. Two things the API
// can't make go straight into the throwaway database: agent runs (they need a
// repository prepared from GitHub) and spread-out timestamps (everything
// would say "just now"). If the schema has moved on, those steps say so and
// the tour carries on without them.

type Json = Record<string, unknown> & { id?: string }

/** One signed-in person: a cookie session that sends the CSRF token on writes. */
class Session {
  constructor(
    readonly api: APIRequestContext,
    readonly origin: string,
    public actorId = '',
  ) {}

  async get(url: string): Promise<Json> {
    return this.send('GET', url)
  }

  async write(method: 'POST' | 'PATCH' | 'PUT', url: string, data?: unknown): Promise<Json> {
    return this.send(method, url, data)
  }

  /** An operation: its answer's value (`/api/v2/ops/{name}`). */
  async op(name: string, input: unknown): Promise<Json> {
    const answer = await this.send('POST', `/api/v2/ops/${name}`, input)
    if (answer.outcome !== 'ok') throw new Error(`${name}: ${JSON.stringify(answer)}`)
    return answer.value as Json
  }

  private async send(method: string, url: string, data?: unknown): Promise<Json> {
    for (let attempt = 0; ; attempt += 1) {
      const state = await this.api.storageState()
      const csrf = state.cookies.find((cookie) => cookie.name.endsWith('agent_workspace_csrf'))?.value ?? ''
      const response = await this.api.fetch(url, {
        method,
        data,
        headers: { origin: this.origin, 'x-csrf-token': csrf, 'idempotency-key': randomUUID() },
      })
      // 240 writes a minute per session: wait out the limit rather than fail.
      if (response.status() === 429 && attempt < 8) {
        await new Promise((resolve) => setTimeout(resolve, 8_000))
        continue
      }
      if (!response.ok()) throw new Error(`${method} ${url}: HTTP ${response.status()} ${await response.text()}`)
      const text = await response.text()
      return (text ? JSON.parse(text) : {}) as Json
    }
  }
}

/** An agent acting as itself through the public API with its own token. */
class AgentClient {
  constructor(
    readonly api: APIRequestContext,
    readonly token: string,
    readonly actorId: string,
    readonly handle: string,
  ) {}

  async call(tool: string, args: Record<string, unknown>): Promise<Json> {
    const response = await this.api.post(`/api/public/v1/${tool}`, {
      data: args,
      headers: { authorization: `Bearer ${this.token}` },
    })
    if (!response.ok()) throw new Error(`${tool} as ${this.handle}: HTTP ${response.status()} ${await response.text()}`)
    return (await response.json()) as Json
  }
}

type SeedContext = {
  admin: APIRequestContext
  organizationId: string
  serverOrigin: string
  webOrigin: string
  databaseUrl: string
}

const handleOf = (loginName: string) => loginName.replace(/[^a-z0-9_-]/g, '')
const agentHandle = (name: string) => name.toLowerCase().replace(/[^a-z0-9]+/g, '-')

export async function seedTour(context: SeedContext): Promise<TourState> {
  const { serverOrigin, webOrigin } = context
  // What the seed couldn't do but went on without. The CI tour fails on any
  // (tools/ci/check_ui_tour.py); run by hand, they're printed.
  const warnings: string[] = []
  const warn = (what: string, error: unknown) => {
    const message = `${what} (${error instanceof Error ? error.message : String(error)})`
    warnings.push(message)
    console.warn(`tour: ${message}`)
  }
  const me = new Session(context.admin, webOrigin)
  const session = (await me.get('/api/v1/auth/session')) as { user?: { actorId?: string } }
  me.actorId = session.user?.actorId ?? ''
  // Joins the direct messages space, so others can DM them.
  await me.get('/api/v1/direct')
  await me.write('PATCH', '/api/v1/account/profile', { displayName: 'Robin Achterberg' })
  const workspace = (await me.get(`/api/v1/organizations/${context.organizationId}`)) as { version?: number; workspace?: { version?: number } }
  await me.write('POST', `/api/v2/w/${context.organizationId}/ops/workspace_update`, {
    projectId: 'workspace',
    name: 'Atlas Robotics',
    expectedVersion: Number(workspace.version ?? workspace.workspace?.version ?? 1),
  })

  // Projects: the busy one, and a few others for the rail and Home.
  const makeSpace = `/api/v2/w/${context.organizationId}/ops/space_create`
  const project = (await me.write('POST', makeSpace, { key: tourProject.key, name: tourProject.name, icon: 'rocket:teal', shape: {} })).value as Json
  const projectId = String(project.id)
  const others: string[] = []
  for (const other of otherProjects) {
    const created = (await me.write('POST', makeSpace, other)).value as Json
    others.push(String(created.id))
  }

  // People join by invitation and sign in as themselves.
  const team: Session[] = []
  for (const person of people) {
    const invitation = await me.op('invitation_create', { projectId, role: 'member', expiresInHours: 24 })
    const token = String(invitation.joinUrl ?? '').split('#token=')[1]
    if (!token) throw new Error('The invitation came back without a token')
    const api = await request.newContext({ baseURL: serverOrigin, extraHTTPHeaders: { origin: webOrigin } })
    const response = await api.post('/api/v1/project-invitations/accept-new', {
      data: {
        token,
        loginName: person.loginName,
        displayName: person.displayName,
        handle: handleOf(person.loginName),
        password: `tour-${randomUUID()}`,
      },
    })
    if (!response.ok()) throw new Error(`accept-new for ${person.loginName}: ${response.status()} ${await response.text()}`)
    const accepted = (await response.json()) as { user?: { actorId?: string } }
    const member = new Session(api, webOrigin, accepted.user?.actorId ?? '')
    // Joins the direct messages space, so DMs can reach them.
    await member.get('/api/v1/direct')
    team.push(member)
  }
  for (const [index, other] of others.entries()) {
    for (const member of team.filter((_, i) => (i + index) % 2 === 0)) {
      await me.op('space_member_add', { spaceId: other, account: member.actorId, role: 'member' })
    }
  }

  // Agents with their own tokens.
  const bots = new Map<string, AgentClient>()
  for (const agent of agents) {
    const handle = agentHandle(agent.name)
    const created = (await me.write('POST', `/api/v1/projects/${projectId}/external-agents`, {
      connectionName: `${agent.name} runner`,
      displayName: agent.name,
      handle,
      role: 'member',
      scopes: ['read', 'write'],
    })) as { connection?: { actorId?: string }; oneTimeCredential?: { token?: string } }
    const api = await request.newContext({ baseURL: serverOrigin })
    bots.set(agent.name, new AgentClient(api, created.oneTimeCredential?.token ?? '', created.connection?.actorId ?? '', handle))
  }

  const author = (who: Line[0]): Session | AgentClient => {
    if (who === 'me') return me
    if (typeof who === 'number') return team[who]
    const bot = bots.get(who)
    if (!bot) throw new Error(`No agent called ${who}`)
    return bot
  }
  const actorIdOf = (login: string) => {
    if (login === 'me') return me.actorId
    const index = people.findIndex((person) => person.loginName === login)
    return index >= 0 ? team[index].actorId : null
  }

  // Labels, milestones and the workflow's statuses.
  const labelIds = new Map<string, string>()
  const palette: Record<string, string> = { rose: 'red', teal: 'teal', blue: 'blue', indigo: 'purple', green: 'green', rust: 'orange', slate: 'gray', orchid: 'pink' }
  for (const label of labels) {
    const created = await me.write('POST', '/api/v2/ops/label_create', { projectId, name: label.name, color: palette[label.color] })
    labelIds.set(label.name, String((created.value as { label: { id: string } }).label.id))
  }
  const milestoneIds = new Map<string, string>()
  for (const [index, name] of milestones.entries()) {
    const created = await me.write('POST', '/api/v2/ops/milestone_create', {
      projectId,
      name,
      targetDate: `2026-${String(11 + Math.min(index, 1)).padStart(2, '0')}-${index === 2 ? '20' : '07'}`,
    })
    milestoneIds.set(name, String((created.value as { id: string }).id))
  }
  const workflow = (await me.get(`/api/v1/projects/${projectId}/work-item-workflow`)) as {
    statuses?: Array<{ id: string; name: string }>
    types?: Array<{ id: string; name: string }>
  }
  const statusId = (name: string) => workflow.statuses?.find((status) => status.name === name)?.id
  const typeId = (name: string) => workflow.types?.find((type) => type.name === name)?.id

  // About 200 tasks, made by the people who'd make them. Every seventh is
  // assigned to the signed-in person by someone else, so the inbox fills.
  const taskIds: string[] = []
  for (const [index, task] of tourTasks().entries()) {
    const creator = team[index % team.length]
    const assignee = index % 7 === 3 ? me.actorId : task.assignee === null ? undefined : team[task.assignee].actorId
    const labels = task.labels.map((name) => labelIds.get(name)).filter(Boolean)
    const created = await creator.op('task_create', {
      projectId,
      title: task.title,
      description: index % 5 === 0 ? `Raised in #releases. ${task.title}.` : undefined,
      type: typeId(task.labels.includes('bug') ? 'Bug' : index % 9 === 0 ? 'Feature' : 'Task'),
      status: statusId(task.status),
      priority: task.priority,
      assignee,
      milestone: task.milestone ? milestoneIds.get(task.milestone) : undefined,
      labels: labels.length ? labels : undefined,
      estimate: index % 4 === 0 ? (index % 8) + 1 : undefined,
      dueDate: index % 11 === 0 ? `2026-11-${String((index % 27) + 1).padStart(2, '0')}` : undefined,
    })
    taskIds.push(String(created.workItemId))
  }
  const featured = await team[3].op('task_create', {
    projectId,
    title: featuredTask.title,
    description: featuredTask.description,
    type: typeId('Feature'),
    status: statusId('In Progress'),
    priority: 'high',
    assignee: team[3].actorId,
    milestone: milestoneIds.get(milestones[0]),
    labels: [labelIds.get('dashboard'), labelIds.get('customer-reported')],
    estimate: 5,
    dueDate: '2026-11-07',
    acceptanceCriteria: featuredTask.criteria.map((criterion) => criterion.text),
  })
  const featuredId = String(featured.workItemId)
  const opened = (await me.get(`/api/v1/projects/${projectId}/work-items/${featuredId}`)) as {
    version?: number
    workItem?: { version?: number }
    acceptanceCriteria?: Array<{ id: string; text: string }>
  }
  let version = Number(opened.version ?? opened.workItem?.version ?? 1)
  for (const criterion of opened.acceptanceCriteria ?? []) {
    if (!featuredTask.criteria.find((c) => c.text === criterion.text)?.done) continue
    const changed = await team[3].write('POST', '/api/v2/ops/task_criteria_update', {
      taskId: featuredId,
      expectedVersion: version,
      operations: [{ op: 'check', criterion: criterion.id }],
    })
    version = Number((changed.value as { version?: number }).version ?? version + 1)
  }
  for (const [index, text] of featuredTask.comments.entries()) {
    await team[[2, 0, 3][index]].write('POST', '/api/v2/ops/task_comment_create', {
      taskId: featuredId,
      content: { version: 1, nodes: [{ type: 'text', text }] },
    })
  }
  await bots.get('Scout')!.call('task_comment_create', {
    taskId: featuredId,
    text: 'Two older tasks asked for the same panel; I linked them here. Support has 14 open conversations that mention cell imbalance this month.',
    clientRequestId: randomUUID(),
  })

  // Text with @login (a mention) and {task} (a link to the featured task) as nodes.
  const nodes = (text: string) => {
    const result: Array<Record<string, string>> = []
    for (const part of text.split(/(@[a-z]+|\{task\})/)) {
      if (!part) continue
      const mentioned = part.startsWith('@') ? actorIdOf(part.slice(1)) : null
      if (mentioned) result.push({ type: 'mention', actorId: mentioned })
      else if (part === '{task}') result.push({ type: 'work_item_ref', workItemId: featuredId })
      else result.push({ type: 'text', text: part })
    }
    return { version: 1, nodes: result }
  }
  const agentText = (text: string) =>
    text.replace(/@([a-z]+)/g, (_, login: string) => `@${login === 'me' ? meHandle : handleOf(login)}`).replace('{task}', featuredTitleRef)
  const members = (await me.get(`/api/v1/projects/${projectId}/members`)) as { members?: Array<{ actorId?: string; handle?: string }> }
  const meHandle = members.members?.find((member) => member.actorId === me.actorId)?.handle ?? 'smoke'
  const featuredTitleRef = `"${featuredTask.title.split(':')[0]}"`

  /** Posts the lines in order; returns each message's id. */
  const post = async (conversationId: string, lines: Line[]) => {
    const ids: string[] = []
    for (const [who, text] of lines) {
      const client = author(who)
      if (client instanceof AgentClient) {
        const sent = (await client.call('message_send', { conversationId, text: agentText(text), clientRequestId: randomUUID() })) as {
          value?: { messageId?: string; message?: { id?: string } }
        }
        ids.push(String(sent.value?.messageId ?? sent.value?.message?.id ?? ''))
      } else {
        const sent = (await client.op('message_send', { conversationId, content: nodes(text) })) as { messageId?: string }
        ids.push(String(sent.messageId ?? ''))
      }
    }
    return ids
  }

  // Channels.
  const channelIds = new Map<string, string>()
  for (const name of ['general', ...channels]) {
    const created = (await me.op('channel_create', { projectId, name })) as { id?: string }
    channelIds.set(name, String(created.id))
  }
  const releases = channelIds.get('releases')!
  // A few mentions of the signed-in person and a task link, for the inbox.
  const releasesLines: Line[] = releasesChannel.map(([who, text], index) =>
    index === 3 ? [who, `${text} @me the alert threshold is the riskiest of the three.`] :
    index === 5 ? [who, `${text} See {task}.`] :
    index === 12 ? [who, `${text} @me can you confirm the priority?`] : [who, text],
  )
  const releaseIds = await post(releases, releasesLines)
  await post(channelIds.get('design-crit')!, designCritChannel)
  await post(channelIds.get('incidents')!, incidentsChannel)
  await post(channelIds.get('general')!, [
    [0, 'Welcome to the Atlas platform project, Kenji and Léa! 👋'],
    [5, 'Thanks! Glad to be here.'],
    [6, 'Hi all. Where do I find the on-call runbook?'],
    [2, 'Pages → "On-call runbook: telemetry ingest". @lea ping me if anything is unclear.'],
  ])

  // Reactions from several people on the busiest messages.
  const reactions: Array<[number, string, number[]]> = [
    [2, 'tada', [0, 1, 3, 4, 5]],
    [5, 'thumbsup', [1, 2, 4]],
    [14, 'eyes', [0, 2]],
    [17, 'check', [0, 2, 3, 6]],
    [23, 'rocket', [0, 1, 4, 5, 7]],
    [24, 'heart', [1, 2, 3]],
  ]
  for (const [index, name, who] of reactions) {
    for (const person of who) {
      await team[person].op('message_react', { messageId: releaseIds[index], emoji: name, reacted: true })
    }
  }
  await me.op('message_react', { messageId: releaseIds[2], emoji: 'tada', reacted: true })

  // A thread off the exports timeout message.
  const rootAuthor = author(releasesChannel[releasesThread.root][0]) as Session
  const thread = (await rootAuthor.op('thread_start', {
    conversationId: releases,
    name: 'Exports timeout: missing index on the October partition',
    fromMessageId: releaseIds[releasesThread.root],
  })) as { id?: string }
  const threadId = String(thread.id)
  await post(threadId, releasesThread.replies)
  await me.write('POST', '/api/v2/ops/thread_update', { threadId, status: 'Done', outcome: 'Index added; CI now checks every partition has its parent\'s indexes.' })
    .catch((error: unknown) => warn('thread status not set', error))

  // A DM with Amara (every message reaches the inbox), and a group DM.
  const dm = (await team[0].write('POST', '/api/v1/direct/dms', { actorId: me.actorId })) as { conversation?: { id?: string } }
  const dmId = String(dm.conversation?.id)
  await me.write('PUT', `/api/v1/conversations/${dmId}/notification-level`, { level: 'all' })
  await post(dmId, dmLines)
  const group = (await team[2].write('POST', '/api/v1/direct/groups', {
    name: 'Ingest perf crew',
    memberIds: [me.actorId, team[5].actorId, team[7].actorId],
  })) as { conversation?: { id?: string } }
  const groupId = String(group.conversation?.id)
  await post(groupId, [
    [2, 'p95 is 160 ms on staging now. Want to try the bigger batch size next week?'],
    [7, 'Yes, but after the release. I don\'t want two changes in the soak.'],
  ])
  for (const [index, member] of team.entries()) {
    if (index === 0 || index % 2) continue
    const other = (await member.write('POST', '/api/v1/direct/dms', { actorId: me.actorId })) as { conversation?: { id?: string } }
    await member.op('message_send', { conversationId: String(other.conversation?.id), content: nodes(index === 4 ? "I'm out Thursday and Friday, back Monday." : 'Got a minute later today?') })
  }

  // Chats with the agents, two of them waiting on an answer.
  for (const chat of agentChats) {
    const bot = bots.get(chat.agent)!
    const opened = (await me.write('POST', '/api/v1/direct/dms', { actorId: bot.actorId })) as { conversation?: { id?: string } }
    const conversationId = String(opened.conversation?.id)
    try {
      for (const [who, text] of chat.lines) {
        if (who === 'me') await me.op('message_send', { conversationId, content: nodes(text) })
        else await bot.call('message_send', { conversationId, text, clientRequestId: randomUUID() })
      }
      if (chat.ask) await bot.call('request_create', { spaceId: projectId, audience: { accounts: [me.actorId] }, clientRequestId: randomUUID(), ...chat.ask })
    } catch (error) {
      warn(`the chat with ${chat.agent} is short`, error)
    }
  }

  // Pages and a decision.
  const planPage = await team[0].op('page_create', { projectId, title: plan.title, body: plan.body })
  for (const [index, page] of otherPages.entries()) {
    const writer = index === 0 ? null : team[[4, 5, 7, 2][index]]
    if (writer) await writer.op('page_create', { projectId, ...page })
    else await bots.get('Muse')!.call('page_create', { spaceId: projectId, title: page.title, body: page.body })
  }
  await team[0].write('POST', '/api/v2/ops/decision_record', {
    spaceId: projectId,
    title: 'Ship 2026.11 without battery alerts',
    detail: 'The panel answers what support keeps asking; alerts follow in 2026.12.',
    sourceMessageId: releaseIds[5],
    sourceConversationId: releases,
  }).catch((error: unknown) => warn('no decision recorded', error))

  // A whiteboard: the ingest pipeline.
  const board = (await team[7].write('POST', '/api/v2/ops/whiteboard_create', {
    title: 'Telemetry ingest: how a battery sample reaches the dashboard',
    projectId,
  })) as { value?: { whiteboard?: { id?: string } } }
  const whiteboardId = String(board.value?.whiteboard?.id)
  const boxes = [
    ['robot', 'rectangle', 0, 0, 'Robot\nfirmware 4.12'],
    ['dock', 'rectangle', 0, 200, 'Charging dock'],
    ['gateway', 'diamond', 280, 90, 'Gateway'],
    ['stream', 'rectangle', 540, 90, 'Partitioned stream\n(one per region)'],
    ['ingest', 'rectangle', 820, 0, 'Ingest workers'],
    ['store', 'ellipse', 820, 200, 'telemetry_daily'],
    ['dash', 'rectangle', 1100, 90, 'Battery health\ndashboard'],
    ['note', 'text', 540, 300, 'p95 160 ms on staging (was 410)'],
  ] as const
  await team[7].write('POST', `/api/v1/whiteboards/${whiteboardId}/operations`, {
    operations: [
      ...boxes.map(([id, type, x, y, text]) => ({ op: 'add', id, type, x, y, width: type === 'text' ? undefined : 200, height: type === 'text' ? undefined : 90, text })),
      ...[['robot', 'gateway'], ['dock', 'gateway'], ['gateway', 'stream'], ['stream', 'ingest'], ['ingest', 'store'], ['store', 'dash']].map(
        ([from, to], index) => ({ op: 'connect', id: `link-${index}`, from, to }),
      ),
    ],
  })

  const runId = await seedRuns(context, me, projectId, channelIds.get('agents-at-work')!, new Map([...bots].map(([name, bot]) => [name, bot.actorId]))).catch((error: unknown) => {
    warn('no runs seeded', error)
    return null
  })
  try {
    spreadTimestamps(context.databaseUrl, projectId)
  } catch (error) {
    warn('timestamps left as they are', error)
  }

  const state: TourState = {
    projectId,
    channelId: releases,
    channelLastMessage: releasesChannel.at(-1)![1],
    dmId,
    dmLastMessage: dmLines.at(-1)![1],
    threadId,
    threadLastMessage: releasesThread.replies.at(-1)![1],
    taskId: featuredId,
    taskTitle: featuredTask.title,
    runId,
    pageId: String(planPage.id),
    pageTitle: plan.title,
    whiteboardId,
    warnings,
  }
  mkdirSync(path.dirname(tourStatePath), { recursive: true })
  writeFileSync(tourStatePath, JSON.stringify(state, null, 2))
  for (const member of team) await member.api.dispose()
  for (const bot of bots.values()) await bot.api.dispose()
  return state
}

/** Runs psql with values passed as variables (:'name'), never spliced into the SQL. */
function sql(databaseUrl: string, statement: string, variables: Record<string, string> = {}): string {
  const args = [databaseUrl, '-X', '-q', '-t', '-A', '-v', 'ON_ERROR_STOP=1']
  for (const [name, value] of Object.entries(variables)) args.push('-v', `${name}=${value}`)
  const result = spawnSync('psql', args, { input: statement, encoding: 'utf8' })
  if (result.status !== 0) throw new Error(result.stderr || result.error?.message || 'psql failed')
  return result.stdout.trim()
}

const runPlans = [
  { state: 'working', agent: 'Release Steward', name: 'Soak test: 2026.11 on the staging fleet', prompt: 'Run the 48-hour soak for 2026.11 on the staging fleet and report errors, memory and ingest lag every 6 hours.', events: [['run_state_changed', 'Started'], ['command_completed', 'Deployed 2026.11-rc.2 to 64 staging robots'], ['test_result', 'Hour 2: 0 new errors, ingest lag 4 s'], ['command_started', 'Collecting hour 4 metrics']] },
  { state: 'blocked', agent: 'Muse', name: 'Release notes for 2026.11', prompt: 'Draft the 2026.11 release notes from the merged pull requests and the milestone.', events: [['run_state_changed', 'Started'], ['file_change', 'Edited docs/releases/2026.11.md'], ['approval_requested', 'Wants to publish the page "Release notes: 2026.11"']] },
  { state: 'working', agent: 'Scout', name: 'Triage: customer exports timeouts', prompt: 'Find every task about the exports timeout, link duplicates and say which one to keep.', events: [['run_state_changed', 'Started'], ['tool_used', 'Searched tasks for "exports timeout"'], ['agent_note', 'Found 3 likely duplicates']] },
  { state: 'completed', agent: 'Release Steward', name: 'Add a CI check for partition indexes', prompt: 'Add a test that fails if any telemetry partition is missing an index its parent has, and add the missing index.', events: [['run_state_changed', 'Started'], ['file_change', 'Added migrations/20261104_partition_index.sql'], ['test_result', '412 tests passed'], ['run_completed', 'Opened a pull request: Add the missing partition index and a CI check']] },
  { state: 'failed', agent: 'Telemetry Analyst', name: 'Weekly fleet report', prompt: 'Make the weekly fleet health report for the Nov 3 review.', events: [['run_state_changed', 'Started'], ['command_completed', 'Queried 1,388 robots'], ['run_failed', 'The dashboard API timed out after 3 tries']] },
] as const

/**
 * Agent runs need a repository prepared from GitHub, which the API can't do
 * here (and the profile endpoint wants a signed-in harness), so they go
 * straight into the database: a harness connection, account, profile and
 * worker, a repository, then a thread per run with the run and a few steps. Returns the working run the tour opens.
 */
async function seedRuns(context: SeedContext, me: Session, projectId: string, channelId: string, agentIds: ReadonlyMap<string, string>): Promise<string | null> {
  const db = context.databaseUrl
  const organizationId = context.organizationId
  const [connectionId, accountId, profileId, workerActorId, workerId, repositoryId] = Array.from({ length: 6 }, () => randomUUID())
  sql(db, `
    BEGIN;
    INSERT INTO provider_connections (id, project_id, kind, host, capabilities)
    VALUES (:'connection', :'project', 'demo', 'local_project_host', '{}'::jsonb);
    INSERT INTO provider_accounts (id, organization_id, owner_actor_id, adapter_kind, name, home_path, status, account_state)
    VALUES (:'account', :'organization', :'me', 'demo', 'Tour account', :'home', 'available', 'authenticated');
    INSERT INTO execution_profiles (id, project_id, provider_connection_id, owner_actor_id, name, provider_account_id, status, account_state, preferred)
    VALUES (:'profile', :'project', :'connection', :'me', 'Tour profile', :'account', 'available', 'authenticated', true);
    INSERT INTO actors (id, kind, owner_workspace_id) VALUES (:'workerActor', 'execution_worker', :'organization');
    INSERT INTO project_memberships (id, project_id, actor_id, role, display_name, handle)
    VALUES (gen_random_uuid(), :'project', :'workerActor', 'worker', 'Fleet runner', 'fleet-runner');
    INSERT INTO execution_workers (id, project_id, actor_id, provider_connection_id, execution_profile_id, enabled)
    VALUES (:'worker', :'project', :'workerActor', :'connection', :'profile', true);
    INSERT INTO repositories (id, project_id, github_repository_id, owner, name, clone_url, default_branch, mirror_path, trusted, preparation_state, prepared_at)
    VALUES (:'repo', :'project', 4242, 'atlas-robotics', 'fleet-platform', 'https://github.com/atlas-robotics/fleet-platform.git', 'main', :'mirror', true, 'ready', now());
    COMMIT;`,
  {
    connection: connectionId, project: projectId, account: accountId, organization: organizationId, me: me.actorId,
    home: `/tmp/aw-tour-home-${accountId}`, profile: profileId, workerActor: workerActorId, worker: workerId,
    repo: repositoryId, mirror: `/tmp/aw-tour-mirror-${repositoryId}.git`,
  })

  let first: string | null = null
  for (const [index, plan] of runPlans.entries()) {
    // A personal profile only runs for its owner, so the signed-in person asks for every run.
    const requester = me
    const thread = (await requester.op('thread_start', { conversationId: channelId, name: plan.name })) as { id?: string }
    const threadId = String(thread.id)
    await requester.op('message_send', { conversationId: threadId, content: { version: 1, nodes: [{ type: 'text', text: plan.prompt }] } })
    const runId = randomUUID()
    const finished = ['completed', 'failed'].includes(plan.state)
    sql(db, `
      BEGIN;
      UPDATE conversations SET repository_id = :'repo' WHERE id = :'thread';
      -- A built-in run's record first (its detail row references it).
      INSERT INTO runs (id, workspace_id, space_id, account_id, title, cause_kind, conversation_id, requested_by_account_id, state,
                        failure_reason, host_id, created_at, started_at, finished_at, last_report_at)
      VALUES (:'run', :'organization', :'project', :'workerActor', :'title', 'thread', :'thread', :'requester',
              CASE :'state' WHEN 'blocked' THEN 'waiting' WHEN 'completed' THEN 'done' ELSE :'state' END,
              CASE WHEN :'state' = 'failed' THEN 'The dashboard API timed out after 3 tries.' END,
              (SELECT id FROM hosts WHERE owner_workspace_id = :'organization' AND builtin LIMIT 1),
              now() - make_interval(mins => :'age'::int), now() - make_interval(mins => :'age'::int),
              CASE WHEN :'finished' = 'yes' THEN now() - make_interval(mins => :'age'::int / 2) END, now());
      INSERT INTO agent_runs (id, project_id, conversation_id, execution_worker_id, requesting_actor_id, execution_profile_id, repository_id, state, prompt, authorization_snapshot, failure_reason, started_at, finished_at, created_at)
      VALUES (:'run', :'project', :'thread', :'worker', :'requester', :'profile', :'repo', :'state', :'prompt', '{}'::jsonb,
              CASE WHEN :'state' = 'failed' THEN 'The dashboard API timed out after 3 tries.' END,
              now() - make_interval(mins => :'age'::int), CASE WHEN :'finished' = 'yes' THEN now() - make_interval(mins => :'age'::int / 2) END,
              now() - make_interval(mins => :'age'::int));
      COMMIT;`,
    { repo: repositoryId, thread: threadId, run: runId, project: projectId, worker: workerId, requester: requester.actorId, profile: profileId, state: plan.state, prompt: plan.prompt, age: String(20 + index * 35), finished: finished ? 'yes' : 'no', organization: organizationId, workerActor: agentIds.get(plan.agent) ?? workerActorId, title: plan.name })
    for (const [step, [kind, summary]] of plan.events.entries()) {
      // A run's steps are its activities; the old step kind rides in the payload, as the server keeps it.
      sql(db, `
        WITH counted AS (
          UPDATE runs SET activity_seq = activity_seq + 1 WHERE id = :'run' RETURNING activity_seq, workspace_id, account_id
        ), activity AS (
          INSERT INTO run_activities (id, run_id, workspace_id, seq, client_id, kind, summary, payload, occurred_at, reported_by_account_id, in_thread)
          SELECT gen_random_uuid(), :'run', counted.workspace_id, counted.activity_seq, :'key',
                 CASE
                   WHEN :'kind' = 'run_state_changed' THEN 'run_started'
                   WHEN :'kind' IN ('command_started', 'command_completed', 'file_change', 'tool_used', 'test_result') THEN 'tool_call'
                   WHEN :'kind' = 'approval_requested' THEN 'interrupt'
                   WHEN :'kind' IN ('run_completed', 'run_failed') THEN 'run_finished'
                   WHEN :'kind' = 'agent_note' THEN 'text_message'
                   ELSE 'custom'
                 END,
                 :'summary', jsonb_build_object('step', :'kind'), now() - make_interval(mins => :'age'::int), counted.account_id, true
            FROM counted
          RETURNING id
        ), sequence AS (
          UPDATE conversations SET next_entry_sequence = next_entry_sequence + 1 WHERE id = :'thread' RETURNING next_entry_sequence - 1 AS value
        )
        INSERT INTO conversation_entries (id, conversation_id, sequence, kind, run_activity_id)
        SELECT gen_random_uuid(), :'thread', sequence.value, 'worker_event', activity.id FROM activity, sequence;`,
      { run: runId, thread: threadId, key: `tour:${step}`, kind, summary, age: String(20 + index * 35 - step * 4) })
    }
    if (plan.state === 'working' && !first) first = runId
  }
  return first
}

/**
 * Everything was just made, so every message says the same minute. Spread
 * each conversation's messages over the last hours, oldest first, so the
 * timeline groups and dates read like a real day; tasks get older too.
 */
function spreadTimestamps(databaseUrl: string, projectId: string) {
  // Sent messages are guarded against changes; this throwaway database lifts
  // the guard for one transaction to backdate them.
  sql(databaseUrl, `
    BEGIN;
    ALTER TABLE messages DISABLE TRIGGER messages_guard_mutation;
    WITH ordered AS (
      SELECT m.id, row_number() OVER (PARTITION BY m.conversation_id ORDER BY e.sequence DESC) AS back
      FROM messages m JOIN conversation_entries e ON e.message_id = m.id
      WHERE m.project_id = :'project' OR m.conversation_id IN (SELECT id FROM conversations WHERE kind IN ('dm', 'group'))
    )
, chats AS (
      SELECT id, 38 * (row_number() OVER (ORDER BY created_at DESC) - 1) AS age FROM conversations WHERE kind IN ('dm', 'group')
    )
    UPDATE messages m SET created_at = now() - make_interval(mins => (ordered.back * 7 + COALESCE(chats.age, 0))::int)
    FROM ordered LEFT JOIN messages own ON own.id = ordered.id LEFT JOIN chats ON chats.id = own.conversation_id WHERE ordered.id = m.id;
    UPDATE conversation_entries e SET created_at = m.created_at FROM messages m WHERE e.message_id = m.id;
    WITH ordered AS (SELECT id, row_number() OVER (ORDER BY number DESC) AS back FROM work_items WHERE project_id = :'project')
    UPDATE work_items w SET created_at = now() - make_interval(hours => (ordered.back * 3)::int), updated_at = now() - make_interval(hours => (ordered.back)::int)
    FROM ordered WHERE ordered.id = w.id;
    ALTER TABLE messages ENABLE TRIGGER messages_guard_mutation;
    COMMIT;`,
  { project: projectId })
}
