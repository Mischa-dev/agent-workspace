import { QueryClient, QueryClientProvider } from '@tanstack/react-query'
import { cleanup, fireEvent, render, screen, waitFor } from '@testing-library/react'
import { MemoryRouter } from 'react-router-dom'
import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest'

import { stopReplyRequest } from './api'
import type { ComposerSubmission } from './composerModel'
import type { ConversationActor, ConversationRequest, ConversationTimelineEntry, ReplyRequest } from './types'
import { useAgentTalk } from './useAgentTalk'

vi.mock('./api', () => ({ stopReplyRequest: vi.fn(() => Promise.resolve({})) }))

const rook: ConversationActor = { id: 'a-rook', kind: 'external_agent', displayName: 'Rook', handle: 'rook', avatarUrl: null }

const answering = (extra: Partial<ReplyRequest> = {}) =>
  ({
    id: 'r-1',
    messageId: 'm-1',
    conversationId: 'c-1',
    agent: rook,
    required: true,
    status: 'claimed',
    generation: 1,
    reason: null,
    progress: 'Reading the logs',
    progressAt: null,
    claimedAt: new Date(Date.now() - 125_000).toISOString(),
    updatedAt: new Date().toISOString(),
    agentLastSeenAt: null,
    draft: 'The release went **well**',
    steps: [
      { id: 't1', title: 'Read the notes', kind: 'read', state: 'done' },
      { id: 't2', title: 'Read the logs', kind: 'run', state: 'running' },
    ],
    stepCount: 2,
    ...extra,
  }) as ReplyRequest

const question = (extra: Partial<ConversationRequest> = {}) =>
  ({
    id: 'q-1',
    kind: 'approval',
    title: 'Delete 4 branches?',
    detail: null,
    status: 'open',
    options: [
      { id: 'once', label: 'Allow once', style: 'approve' },
      { id: 'deny', label: 'Deny', style: 'deny' },
    ],
    allowText: false,
    raisedBy: rook.id,
    mayAnswer: true,
    createdAt: new Date().toISOString(),
    ...extra,
  }) as ConversationRequest

const written = { text: 'Use the new API' } as unknown as ComposerSubmission

const NONE: ConversationTimelineEntry[] = []

function Chat({ entries = NONE, replies = [], questions = [], send = vi.fn(), ...parts }: {
  entries?: ConversationTimelineEntry[]
  replies?: ReplyRequest[]
  questions?: ConversationRequest[]
  send?: (submission: ComposerSubmission, source?: 'queue') => Promise<void>
  openThreadId?: string | null
  showsAnswers?: boolean
  showsModes?: boolean
}) {
  const talk = useAgentTalk({
    canPost: true,
    conversationId: 'c-1',
    entries,
    page: { replyRequests: replies, requests: questions, heard: [] },
    refetch: () => Promise.resolve(),
    send,
    showsAnswers: true,
    showsModes: true,
    showsSeen: true,
    ...parts,
  })
  return (
    <>
      {talk.notes.map((note) => (
        <div key={note.id}>{note.node}</div>
      ))}
      {talk.live}
      {talk.toolbar}
      <p>{[...talk.requestsByMessage.keys()].join() || 'no status lines'}</p>
      <button onClick={() => void talk.submit({ ...written, whileWorking: talk.whileWorking }).catch(() => undefined)} type="button">Send it</button>
      <button onClick={() => void talk.submit(written, 'queue')} type="button">Send the waiting one</button>
    </>
  )
}

const show = (ui: React.ReactElement) =>
  render(
    <QueryClientProvider client={new QueryClient()}>
      <MemoryRouter>{ui}</MemoryRouter>
    </QueryClientProvider>,
  )

describe('useAgentTalk', () => {
  beforeEach(() => vi.clearAllMocks())
  afterEach(cleanup)

  it('shows an answer as far as it is, with one line that opens its steps', () => {
    show(<Chat replies={[answering()]} />)
    expect(screen.getByRole('article', { name: 'Rook is answering' })).toHaveTextContent('The release went well')
    expect(screen.getByText('2m · 2 steps')).toBeVisible()
    expect(screen.getByText('no status lines')).toBeVisible()
    expect(screen.queryByText('Read the notes')).not.toBeInTheDocument()
    fireEvent.click(screen.getByRole('button', { name: /Reading the logs/ }))
    expect(screen.getByText('Read the notes')).toBeVisible()
    fireEvent.click(screen.getByRole('button', { name: 'Stop Rook' }))
    expect(stopReplyRequest).toHaveBeenCalledWith('r-1')
  })

  it('leaves the working line to the open thread and keeps other messages’ statuses in the channel', () => {
    const replies = [
      answering({ threadId: 't-1', answersIn: 't-1' }),
      answering({ id: 'r-2', messageId: 'm-2', threadId: 't-2', answersIn: 't-2' }),
    ]
    const { unmount } = show(<Chat replies={replies} openThreadId="t-1" />)
    expect(screen.getByText('m-2')).toBeVisible()
    unmount()
    show(<Chat replies={replies} openThreadId="t-1" showsAnswers={false} />)
    expect(screen.getByText('m-1,m-2')).toBeVisible()
  })

  it('keeps a handback out of the way when the same agent starts the next answer', () => {
    const active = answering({ id: 'r-3', messageId: 'm-3' })
    const other = answering({ id: 'r-2', messageId: 'm-2', status: 'released', agent: { ...rook, id: 'a-fin', displayName: 'Fin' } })
    const first = answering({ status: 'released' })
    show(<Chat replies={[active, other, first]} />)
    expect(screen.getByRole('article', { name: 'Rook is answering' })).toBeVisible()
    expect(screen.getByText('m-2')).toBeVisible()
  })

  it('writes an answer where it will be posted, and keeps one that names nobody to its line until there are words', () => {
    // Asked in this channel: its thread isn't in use, so it shows here.
    const { unmount } = show(<Chat replies={[answering({ threadId: 't-1', answersIn: 'c-1' })]} />)
    expect(screen.getByRole('article', { name: 'Rook is answering' })).toBeVisible()
    expect(screen.queryByText('Tell it now')).not.toBeInTheDocument()
    unmount()
    const { unmount: again } = show(<Chat replies={[answering({ threadId: 't-1', answersIn: 't-1' })]} />)
    expect(screen.queryByRole('article')).not.toBeInTheDocument()
    expect(screen.getByText('m-1')).toBeVisible()
    again()
    const heard = { threadId: 't-1', answersIn: 'c-1', because: 'joins_in', required: false } as const
    const { unmount: last } = show(<Chat replies={[answering({ ...heard, draft: null })]} />)
    expect(screen.queryByRole('article')).not.toBeInTheDocument()
    last()
    show(<Chat replies={[answering(heard)]} />)
    expect(screen.getByRole('article', { name: 'Rook is answering' })).toBeVisible()
  })

  it('leaves the status line under the message where a layout hides live answers', () => {
    show(<Chat replies={[answering()]} showsAnswers={false} />)
    expect(screen.queryByRole('article')).not.toBeInTheDocument()
    expect(screen.getByText('m-1')).toBeVisible()
  })

  it('puts a question with its answers as buttons, only to who may answer', () => {
    const { rerender } = show(<Chat questions={[question()]} replies={[answering()]} />)
    expect(screen.getByRole('button', { name: 'Allow once' })).toBeEnabled()
    expect(screen.getByText('Needs your answer')).toBeVisible()
    rerender(
      <QueryClientProvider client={new QueryClient()}>
        <MemoryRouter>
          <Chat questions={[question({ mayAnswer: false })]} replies={[answering()]} />
        </MemoryRouter>
      </QueryClientProvider>,
    )
    expect(screen.queryByRole('button', { name: 'Allow once' })).not.toBeInTheDocument()
    expect(screen.getByText('Waiting for an answer')).toBeVisible()
  })

  it('keeps a settled question as one line, and leaves a run’s to its run', () => {
    show(
      <Chat
        questions={[
          question({ status: 'answered', answer: { optionId: 'once', label: 'Allow once' } as ConversationRequest['answer'] }),
          question({ id: 'q-2', title: 'Run it?', runId: 'run-1' }),
        ]}
      />,
    )
    expect(screen.getByText(/asked “Delete 4 branches\?” · /)).toBeVisible()
    expect(screen.queryByText(/Run it\?/)).not.toBeInTheDocument()
    expect(screen.queryByRole('button', { name: 'Deny' })).not.toBeInTheDocument()
  })

  it('stands work to check under the message that holds it, without saying its first words twice', () => {
    const handedIn = question({ id: 'w-1', kind: 'result', title: 'Here is the cover…', messageId: 'm-9', changes: ['A larger title'], createdAt: '2026-12-22T10:00:00Z' })
    const message = { id: 'm-9', author: rook, plainText: 'Here is the cover. Two sizes.', createdAt: '2026-12-22T10:00:05Z', removed: null }
    show(<Chat entries={[{ id: 'e-9', kind: 'message', message } as unknown as ConversationTimelineEntry]} questions={[handedIn]} />)
    expect(screen.getByRole('heading', { name: 'Ready for you to check' })).toBeVisible()
    expect(screen.getByText('A larger title')).toBeVisible()
    cleanup()
    show(<Chat questions={[handedIn, question({ ...handedIn, id: 'w-2', title: 'Icons', status: 'answered', answer: { optionId: 'deny', text: 'Bigger' } as ConversationRequest['answer'] })]} />)
    expect(screen.getByRole('heading', { name: 'Here is the cover…' })).toBeVisible()
    expect(screen.getByText(/sent back “Icons”/)).toBeVisible()
  })

  it('sends to a working agent the way that was chosen, once', async () => {
    const send = vi.fn(() => Promise.resolve())
    show(<Chat replies={[answering()]} send={send} />)
    fireEvent.click(screen.getByRole('button', { name: 'Send it' }))
    await waitFor(() => expect(send).toHaveBeenLastCalledWith({ ...written, whileWorking: 'steer' }, undefined))

    fireEvent.click(screen.getByRole('radio', { name: 'Do next' }))
    fireEvent.click(screen.getByRole('button', { name: 'Send it' }))
    await waitFor(() => expect(send).toHaveBeenLastCalledWith({ ...written, whileWorking: 'queue' }, undefined))
    // The next one is told at once again unless they choose otherwise.
    await waitFor(() => expect(screen.getByRole('radio', { name: 'Tell it now' })).toBeChecked())
    expect(stopReplyRequest).not.toHaveBeenCalled()

    fireEvent.click(screen.getByRole('radio', { name: 'Stop and send' }))
    fireEvent.click(screen.getByRole('button', { name: 'Send it' }))
    await waitFor(() => expect(send).toHaveBeenLastCalledWith({ ...written, whileWorking: undefined }, undefined))
    expect(stopReplyRequest).toHaveBeenCalledWith('r-1')
  })

  it('keeps how a refused message was meant, for sending it again', async () => {
    const send = vi.fn(() => Promise.reject(new Error('Too long.')))
    show(<Chat replies={[answering()]} send={send} />)
    fireEvent.click(screen.getByRole('radio', { name: 'Do next' }))
    fireEvent.click(screen.getByRole('button', { name: 'Send it' }))
    await waitFor(() => expect(send).toHaveBeenCalled())
    await waitFor(() => expect(screen.getByRole('radio', { name: 'Do next' })).toBeChecked())
  })

  it('sends a message that waited for the connection as it was meant', async () => {
    const send = vi.fn(() => Promise.resolve())
    show(<Chat replies={[answering()]} send={send} />)
    fireEvent.click(screen.getByRole('radio', { name: 'Stop and send' }))
    fireEvent.click(screen.getByRole('button', { name: 'Send the waiting one' }))
    await waitFor(() => expect(send).toHaveBeenCalledWith(written, 'queue'))
    expect(stopReplyRequest).not.toHaveBeenCalled()
  })

  it('offers no choice while nobody works', () => {
    show(<Chat />)
    expect(screen.queryByRole('radio')).not.toBeInTheDocument()
  })
})
