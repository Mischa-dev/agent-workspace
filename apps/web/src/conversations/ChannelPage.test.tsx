import {
  cleanup,
  fireEvent,
  render,
  screen,
  waitFor,
  within,
} from '@testing-library/react'
import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest'

import { App } from '../app/App'
import { answerLive } from '../realtime/live/liveStub'

const projectId = '019fb600-0000-7000-8000-000000000001'
const channelId = '019fb600-0000-7000-8000-000000000002'
const humanId = '019fb600-0000-7000-8000-000000000003'
const userId = '019fb600-0000-7000-8000-000000000004'
const organizationId = '019fb600-0000-7000-8000-000000000005'
const linkedThreadId = '019fb600-0000-7000-8000-000000000006'
const createdThreadId = '019fb600-0000-7000-8000-000000000007'

class WebSocketStub extends EventTarget {
  static readonly CONNECTING = 0
  static readonly OPEN = 1
  static instances: WebSocketStub[] = []
  readyState = WebSocketStub.CONNECTING
  close = vi.fn()
  send = vi.fn()

  constructor() {
    super()
    WebSocketStub.instances.push(this)
  }

  /** A durable envelope as the server sends it, inside a protocol 2 `event` frame. */
  message(value: { event_cursor: number } & Record<string, unknown>) {
    this.dispatchEvent(
      new MessageEvent('message', { data: JSON.stringify({ type: 'event', position: String(value.event_cursor), event: value }) }),
    )
  }
}

function response(body: unknown, status = 200) {
  return Promise.resolve(
    new Response(JSON.stringify(body), {
      status,
      headers: {
        'content-type': 'application/json',
        'x-request-id': 'channel-test',
      },
    }),
  )
}

function message(sequence: number, text: string) {
  return {
    id: `019fb600-0000-7000-8000-${String(sequence).padStart(12, '0')}`,
    sequence,
    kind: 'message',
    createdAt: '2026-07-31T15:00:00Z',
    message: {
      id: `019fb601-0000-7000-8000-${String(sequence).padStart(12, '0')}`,
      author: {
        id: humanId,
        kind: 'human',
        displayName: 'Mischa <script>',
        handle: 'mischa',
        avatarUrl: null,
      },
      content: {
        version: 1,
        nodes: [
          { type: 'text', text },
          { type: 'mention', actorId: humanId },
        ],
      },
      plainText: `${text}@mischa`,
      mentionedActors: [
        {
          id: humanId,
          kind: 'human',
          displayName: 'Mischa <script>',
          handle: 'mischa',
          avatarUrl: null,
        },
      ],
      createdAt: '2026-07-31T15:00:00Z',
    },
    workerEvent: null,
  }
}

function messageId(sequence: number) {
  return `019fb601-0000-7000-8000-${String(sequence).padStart(12, '0')}`
}

describe('M2 Channel workspace', () => {
  beforeEach(() => {
    WebSocketStub.instances = []
    vi.stubGlobal('WebSocket', WebSocketStub)
    window.history.replaceState(
      {},
      '',
      `/projects/${projectId}/channels/${channelId}`,
    )
    document.cookie = 'agent_workspace_csrf=test-csrf; Path=/; SameSite=Strict'
  })

  afterEach(() => {
    cleanup()
    vi.restoreAllMocks()
    vi.unstubAllGlobals()
  })

  it('paginates safe AST output, marks rendered state seen, and retries one idempotent send', async () => {
    let sendAttempts = 0
    const sentKeys: string[] = []
    const threadCommands: unknown[] = []
    const fetchMock = vi.fn(
      (input: RequestInfo | URL, init?: RequestInit): Promise<Response> => {
        const path = String(input)
        const method = init?.method ?? 'GET'
        if (path.endsWith('/api/v1/auth/session')) {
          return response({
            authenticated: true,
            user: {
              id: userId,
              actorId: humanId,
              actorKind: 'human',
              loginName: 'mischa',
              displayName: 'Mischa',
              capabilities: { createProject: true },
            },
            organizations: [
              {
                id: organizationId,
                name: 'Mischa',
                slug: 'mischa',
                role: 'owner',
              },
            ],
          })
        }
        const project = {
          id: projectId,
          organizationId,
          key: 'AW',
          name: 'Agent Workspace',
          archivedAt: null,
          role: 'owner',
          version: 1,
          attentionCount: 1,
          capabilities: {
            view: true,
            manage: true,
            archive: true,
            navigationWrite: true,
          },
          navigation: {
            location: { kind: 'channel', conversationId: channelId },
            href: `/projects/${projectId}/channels/${channelId}`,
            pinned: false,
            lastOpenedAt: '2026-07-31T15:00:00Z',
            version: 1,
          },
        }
        if (path.startsWith('/api/v1/projects?')) {
          return response({ projects: [project] })
        }
        if (path.endsWith(`/projects/${projectId}`)) return response(project)
        if (path.endsWith(`/projects/${projectId}/navigation`)) {
          return response({
            ...project.navigation,
            version: project.navigation.version + 1,
          })
        }
        if (path.includes('/conversation-sidebar')) {
          return response({
            projectId,
            channels: [
              {
                id: channelId,
                name: 'General',
                archivedAt: null,
                highestSequence: 3,
                highestSeenSequence: 0,
                unread: true,
                threads: [
                  {
                    id: linkedThreadId,
                    parentChannelId: channelId,
                    originMessageId: messageId(2),
                    name: 'Focused reply',
                    archivedAt: null,
                    parentArchivedAt: null,
                    highestSequence: 1,
                    highestSeenSequence: 1,
                    attention: { kind: 'settled', label: 'Seen' },
                  },
                ],
                hasMoreThreads: false,
              },
            ],
            capabilities: { createChannel: true },
          })
        }
        if (path.includes(`/conversations/${channelId}/timeline`)) {
          const older = path.includes('cursor=opaque-older')
          return response({
            conversation: {
              id: channelId,
              projectId,
              kind: 'channel',
              parentChannelId: null,
              originMessageId: null,
              name: 'General',
              archivedAt: null,
              version: 1,
            },
            entries: older
              ? [message(1, 'Older <script>alert(1)</script> ')]
              : [
                  message(2, 'Hello '),
                  message(3, 'Latest '),
                  {
                    id: '019fb600-0000-7000-8000-000000000099',
                    sequence: 4,
                    kind: 'system',
                    createdAt: '2026-07-31T15:01:00Z',
                    message: null,
                    workerEvent: null,
                  },
                ],
            nextCursor: older ? null : 'opaque-older',
            highestSequence: 4,
            readState: { highestSeenSequence: 0, version: 0 },
            capabilities: {
              view: true,
              sendMessage: true,
              archive: true,
              markSeen: true,
            },
          })
        }
        if (path.endsWith('/ops/conversation_mark_read')) {
          return response({ outcome: 'ok', value: { conversationId: channelId, lastReadSequence: 4, unreadCount: 0 } })
        }
        if (path.endsWith('/ops/message_send')) {
          sentKeys.push(new Headers(init?.headers).get('idempotency-key') ?? '')
          sendAttempts += 1
          // callOp retries once by itself, so the first send fails twice.
          return sendAttempts <= 2
            ? response({ outcome: 'temporarily_unavailable', message: 'Try the same message again.' }, 503)
            : response({
                outcome: 'ok',
                value: {
                  conversationId: channelId,
                  messageId: message(4, 'Retry me').message.id,
                  sequence: 4,
                  text: 'Retry me',
                  sentAt: '2026-07-31T15:00:00Z',
                  idempotentReplay: false,
                },
              })
        }
        if (path.endsWith(`/conversations/${channelId}/messages/${message(4, 'Retry me').message.id}`)) {
          return response({ entry: message(4, 'Retry me') })
        }
        if (path.endsWith('/ops/thread_start')) {
          threadCommands.push(JSON.parse(String(init?.body)))
          return response({
            outcome: 'ok',
            value: { id: createdThreadId, name: 'Latest follow-up', parentId: channelId, status: 'Open', url: '' },
          })
        }
        if (path.includes(`/conversations/${createdThreadId}/timeline`)) {
          return response({
            conversation: {
              id: createdThreadId,
              projectId,
              kind: 'thread',
              parentChannelId: channelId,
              originMessageId: messageId(3),
              name: 'Latest follow-up',
              archivedAt: null,
              version: 1,
            },
            entries: [],
            nextCursor: null,
            highestSequence: 0,
            readState: { highestSeenSequence: 0, version: 0 },
            activeRun: null,
            requests: [],
            capabilities: {
              view: true,
              sendMessage: true,
              archive: true,
              markSeen: true,
              workerInvoke: false,
            },
          })
        }
        throw new Error(`Unexpected request: ${method} ${path}`)
      },
    )
    vi.stubGlobal('fetch', fetchMock)
    const { container } = render(<App />)

    expect(await screen.findByRole('heading', { name: 'General' })).toBeVisible()
    expect(screen.getByText('Latest')).toBeVisible()
    expect(screen.getByText('The conversation settings changed.')).toBeVisible()
    expect(screen.getAllByLabelText('Mischa <script>, @mischa')).toHaveLength(2)
    expect(container.querySelector('script')).toBeNull()
    expect(
      screen.getByRole('link', {
        name: /Focused reply.*open thread/,
      }),
    ).toHaveAttribute(
      'href',
      `/w/mischa/s/${projectId}/threads/${linkedThreadId}`,
    )
    await waitFor(() =>
      expect(
        fetchMock.mock.calls.some(([path, init]) =>
          String(path).endsWith('/ops/conversation_mark_read') &&
          init?.method === 'POST',
        ),
      ).toBe(true),
    )

    fireEvent.click(screen.getByRole('button', { name: 'Load earlier messages' }))
    expect(
      await screen.findByText('Older <script>alert(1)</script>'),
    ).toBeVisible()
    expect(container.querySelector('script')).toBeNull()

    fireEvent.change(screen.getByLabelText('Message #General'), {
      target: { value: 'Retry me' },
    })
    fireEvent.click(screen.getByRole('button', { name: 'Send message' }))
    expect(await screen.findByRole('alert')).toHaveTextContent(
      'Try the same message again.',
    )
    expect(screen.getByLabelText('Message #General')).toHaveValue('Retry me')
    fireEvent.click(screen.getByRole('button', { name: 'Send message' }))
    await waitFor(() => expect(sendAttempts).toBe(3))
    expect(sentKeys[0]).toBeTruthy()
    expect(new Set(sentKeys)).toEqual(new Set([sentKeys[0]]))

    const latestMessage = screen.getByText('Latest').closest('article')
    expect(latestMessage).not.toBeNull()
    fireEvent.click(
      within(latestMessage as HTMLElement).getByRole('button', {
        name: 'Start a thread',
      }),
    )
    const linkedThreadForm = await screen.findByRole('dialog', {
      name: 'Start a thread',
    })
    // Unnamed, it goes by the message it starts from until someone names it.
    expect(within(linkedThreadForm).getByLabelText('Thread name')).toHaveValue('')
    expect(within(linkedThreadForm).getByLabelText('Thread name')).toHaveAttribute('placeholder', 'Latest @mischa')
    fireEvent.change(within(linkedThreadForm).getByLabelText('Thread name'), {
      target: { value: 'Latest follow-up' },
    })
    fireEvent.click(
      within(linkedThreadForm).getByRole('button', { name: 'Start thread' }),
    )
    await waitFor(() => expect(threadCommands).toHaveLength(1))
    expect(threadCommands[0]).toEqual({
      conversationId: channelId,
      name: 'Latest follow-up',
      fromMessageId: messageId(3),
    })
    // The new thread opens beside the channel, which stays in place.
    await waitFor(() =>
      expect(new URLSearchParams(window.location.search).get('thread')).toBe(createdThreadId),
    )
    expect(window.location.pathname).toBe(`/w/mischa/s/${projectId}/chat/${channelId}`)
    expect(await screen.findByRole('complementary', { name: 'Thread' })).toBeVisible()
  })

  it('falls back to the Project overview when a durable refetch returns 404', async () => {
    let timelineReads = 0
    const project = {
      id: projectId,
      organizationId,
      key: 'AW',
      name: 'Agent Workspace',
      archivedAt: null,
      role: 'owner',
      version: 1,
      attentionCount: 0,
      capabilities: {
        view: true,
        manage: true,
        archive: true,
        navigationWrite: true,
      },
      navigation: {
        location: { kind: 'channel', conversationId: channelId },
        href: `/projects/${projectId}/channels/${channelId}`,
        pinned: false,
        lastOpenedAt: '2026-07-31T15:00:00Z',
        version: 1,
      },
    }
    vi.stubGlobal(
      'fetch',
      vi.fn((input: RequestInfo | URL, init?: RequestInit) => {
        const path = String(input)
        const live = answerLive(input, init)
        if (live) return live
        if (path.endsWith('/api/v1/auth/session')) {
          return response({
            authenticated: true,
            user: {
              id: userId,
              actorId: humanId,
              actorKind: 'human',
              loginName: 'mischa',
              displayName: 'Mischa',
              capabilities: { createProject: true },
            },
            organizations: [
              {
                id: organizationId,
                name: 'Mischa',
                slug: 'mischa',
                role: 'owner',
              },
            ],
          })
        }
        if (path.startsWith('/api/v1/projects?')) {
          return response({ projects: [project] })
        }
        if (path.endsWith(`/projects/${projectId}`)) return response(project)
        if (path.endsWith(`/projects/${projectId}/navigation`)) {
          return response(project.navigation)
        }
        if (path.includes('/conversation-sidebar')) {
          return response({
            projectId,
            channels: [],
            capabilities: { createChannel: false },
          })
        }
        if (path.includes(`/conversations/${channelId}/timeline`)) {
          timelineReads += 1
          if (timelineReads > 1) {
            return response(
              {
                error: {
                  code: 'not_found',
                  message: 'Conversation not found.',
                },
              },
              404,
            )
          }
          return response({
            conversation: {
              id: channelId,
              projectId,
              kind: 'channel',
              parentChannelId: null,
              originMessageId: null,
              name: 'General',
              archivedAt: null,
              version: 1,
            },
            entries: [message(1, 'Before archive')],
            nextCursor: null,
            highestSequence: 1,
            readState: { highestSeenSequence: 1, version: 1 },
            capabilities: {
              view: true,
              sendMessage: true,
              archive: true,
              markSeen: true,
            },
          })
        }
        throw new Error(`Unexpected request: ${init?.method ?? 'GET'} ${path}`)
      }),
    )
    render(<App />)

    expect(await screen.findByRole('heading', { name: 'General' })).toBeVisible()
    await waitFor(() => expect(WebSocketStub.instances).toHaveLength(1))
    WebSocketStub.instances[0].message({
      event_id: '019fb600-0000-7000-8000-000000000008',
      event_cursor: 8,
      version: 1,
      project_id: projectId,
      type: 'conversation.archived',
      occurred_at: '2026-07-31T15:01:00Z',
      payload: { conversationId: channelId, version: 2 },
    })

    await waitFor(() =>
      expect(window.location.pathname).toBe(`/w/mischa/s/${projectId}`),
    )
    expect(
      await screen.findByRole('heading', { level: 1, name: 'Agent Workspace' }),
    ).toBeVisible()
  })
})
