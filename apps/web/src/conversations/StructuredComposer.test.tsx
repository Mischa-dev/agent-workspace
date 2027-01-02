import { QueryClient, QueryClientProvider } from '@tanstack/react-query'
import { act, cleanup, fireEvent, render as plainRender, screen, waitFor } from '@testing-library/react'
import type { ReactElement, ReactNode } from 'react'
import { afterEach, describe, expect, it, vi } from 'vitest'

import { opKey } from '../api/ops'
import { atWidth } from '../pieces/testing'
import { SLASH_COMMANDS } from '../later/slashCommands'
import { StructuredComposer } from './StructuredComposer'

// The box reads statuses through the query cache, as it does in the app.
const queryClient = new QueryClient({ defaultOptions: { queries: { retry: false, enabled: false } } })
const Providers = ({ children }: { children: ReactNode }) => <QueryClientProvider client={queryClient}>{children}</QueryClientProvider>
const render = (ui: ReactElement) => plainRender(ui, { wrapper: Providers })

const human = {
  id: '019fb8b0-0000-7000-8000-000000000001',
  kind: 'human' as const,
  displayName: 'Mischa Nelson',
  handle: 'mischa',
  avatarUrl: null,
}

const worker = {
  id: '019fb8b0-0000-7000-8000-000000000002',
  kind: 'execution_worker' as const,
  displayName: 'Agent',
  handle: 'agent',
  avatarUrl: null,
}

const workItem = {
  id: '019fb8b0-0000-7000-8000-000000000003',
  key: 'AW-42',
  title: 'Structured reference proof',
  statusCategory: 'started',
  archivedAt: null,
  href: '/projects/project-a/work-items/019fb8b0-0000-7000-8000-000000000003',
}

afterEach(cleanup)

function type(value: string) {
  const box = screen.getByLabelText('Message') as HTMLTextAreaElement
  fireEvent.change(box, { target: { value } })
  return box
}

describe('StructuredComposer', () => {
  it('returns to a comment box once it is enabled and respects a later focus change', async () => {
    let finish = () => {}
    const submit = () => new Promise<void>((resolve) => { finish = resolve })
    const editor = (disabled: boolean) => (
      <>
        <StructuredComposer disabled={disabled} onSubmit={submit} searchActors={vi.fn()} />
        <button type="button">Back</button>
      </>
    )
    const { rerender } = render(editor(false))
    const box = type('A reviewed comment')
    box.focus()
    fireEvent.click(screen.getByRole('button', { name: 'Send message' }))
    rerender(editor(true))
    box.blur()
    await act(async () => finish())
    rerender(editor(false))
    expect(box).toHaveFocus()

    type('Another comment')
    fireEvent.click(screen.getByRole('button', { name: 'Send message' }))
    const back = screen.getByRole('button', { name: 'Back' })
    back.focus()
    await act(async () => finish())
    expect(back).toHaveFocus()
  })

  it('says what each agent after @ is for, and offers those that can’t answer last, with why', async () => {
    const agent = (id: string, displayName: string) => ({ ...worker, id, displayName, handle: displayName.toLowerCase(), kind: 'external_agent' as const })
    const [anvil, rook] = [agent('a-1', 'Anvil'), agent('a-2', 'Rook')]
    queryClient.setQueryData(opKey('agent_ready_list', { accounts: ['a-1', 'a-2'], spaceId: 'space-1' }), {
      agents: [
        { accountId: 'a-2', name: 'Rook', handle: 'rook', about: 'Reviews pull requests', reach: 'online', canAnswer: true },
        { accountId: 'a-1', name: 'Anvil', handle: 'anvil', about: 'Builds things', reach: 'never_connected', canAnswer: false, why: 'never_connected', reason: 'Never connected yet' },
      ],
    })
    render(<StructuredComposer onSubmit={vi.fn()} searchActors={vi.fn().mockResolvedValue([anvil, human, rook])} spaceId="space-1" />)
    type('@')
    await waitFor(() => expect(screen.getAllByRole('option')).toHaveLength(3))
    const options = screen.getAllByRole('option')
    expect(options[0]).toHaveTextContent('Mischa Nelson')
    expect(options[1]).toHaveTextContent('Reviews pull requests')
    expect(options[2]).toHaveTextContent('Never connected yet')
    expect(screen.getByText('Not answering now')).toBeVisible()
    // One that can't answer can still be named.
    fireEvent.mouseDown(options[2])
    expect(screen.getByLabelText('Message')).toHaveValue('@anvil ')
  })

  it('leaves the final Enter of an input method to the editor', () => {
    const submit = vi.fn()
    render(<StructuredComposer onSubmit={submit} searchActors={vi.fn()} />)
    const box = type('確認')
    fireEvent.keyDown(box, { key: 'Enter', isComposing: true })
    expect(submit).not.toHaveBeenCalled()
    expect(box).toHaveValue('確認')
  })

  it('sends a message that is only a file once its upload finishes', async () => {
    const onSubmit = vi.fn().mockResolvedValue(undefined)
    let finish: (value: unknown) => void = () => undefined
    const upload = vi.fn(
      () =>
        new Promise((resolve) => {
          finish = resolve
        }),
    )
    const { container } = render(<StructuredComposer onSubmit={onSubmit} searchActors={vi.fn()} upload={upload as never} />)
    const input = container.querySelector('input[type="file"]') as HTMLInputElement
    fireEvent.change(input, { target: { files: [new File(['hi'], 'notes.txt', { type: 'text/plain' })] } })
    expect(await screen.findByText('notes.txt')).toBeInTheDocument()
    expect(screen.getByRole('button', { name: 'Send message' })).toBeDisabled()

    const file = {
      id: '019fb8b0-0000-7000-8000-0000000000f1',
      name: 'notes.txt',
      contentType: 'text/plain',
      size: 2,
      width: null,
      height: null,
      commentId: null,
      preview: null,
      uploadedBy: human.id,
      createdAt: '',
    }
    finish(file)
    await waitFor(() => expect(screen.getByRole('button', { name: 'Send message' })).toBeEnabled())
    fireEvent.click(screen.getByRole('button', { name: 'Send message' }))
    await waitFor(() => expect(onSubmit).toHaveBeenCalledTimes(1))
    expect(onSubmit.mock.calls[0][0].attachments).toEqual([file])
    expect(onSubmit.mock.calls[0][0].content).toEqual({ version: 1, nodes: [{ type: 'text', text: '' }] })
    await waitFor(() => expect(screen.queryByText('notes.txt')).not.toBeInTheDocument())
  })

  it('attaches a file dropped anywhere on the conversation, once, and leaves another composer its own', async () => {
    const upload = vi.fn(() => new Promise(() => undefined))
    const edit = vi.fn(() => new Promise(() => undefined))
    render(
      <section>
        <p>Earlier messages</p>
        <div>
          <StructuredComposer onSubmit={vi.fn()} searchActors={vi.fn()} upload={edit as never} />
        </div>
        <StructuredComposer
          label="Message #general"
          onSubmit={vi.fn()}
          outbox={{ kind: 'message', conversationId: '019fb8b0-0000-7000-8000-0000000000c1', conversationKind: 'channel', href: '/' }}
          searchActors={vi.fn()}
          upload={upload as never}
        />
      </section>,
    )
    const drop = (target: Element, name: string) => {
      const dataTransfer = { types: ['Files'], files: [new File(['hi'], name, { type: 'text/plain' })], dropEffect: 'none' }
      // Not prevented, the browser would leave the app for the file.
      expect(fireEvent.dragOver(target, { dataTransfer })).toBe(false)
      expect(fireEvent.drop(target, { dataTransfer })).toBe(false)
    }
    drop(screen.getByText('Earlier messages'), 'over-messages.txt')
    drop(screen.getByLabelText('Message #general'), 'over-composer.txt')
    await waitFor(() => expect(upload).toHaveBeenCalledTimes(2))
    expect(edit).not.toHaveBeenCalled()
    drop(document.querySelectorAll('textarea')[0], 'over-edit.txt')
    await waitFor(() => expect(edit).toHaveBeenCalledTimes(1))
    expect(upload).toHaveBeenCalledTimes(2)
    expect(screen.queryByText('Drop to attach')).not.toBeInTheDocument()
  })

  it('attaches a link from the Attach menu and sends a message that is only that link', async () => {
    const onSubmit = vi.fn().mockRejectedValueOnce(new Error('Refused')).mockResolvedValue(undefined)
    render(<StructuredComposer attachLinks onSubmit={onSubmit} searchActors={vi.fn()} upload={vi.fn() as never} />)
    expect(screen.getByRole('button', { name: 'Send message' })).toBeDisabled()
    fireEvent.click(screen.getByRole('button', { name: 'Attach' }))
    fireEvent.click(await screen.findByRole('menuitem', { name: 'Link…' }))
    fireEvent.change(screen.getByLabelText('Address'), { target: { value: 'docs.example.com/plan?view=1#goals' } })
    fireEvent.change(screen.getByLabelText('Title (optional)'), { target: { value: 'Plan' } })
    fireEvent.click(screen.getByRole('button', { name: 'Add link' }))
    expect(await screen.findByRole('link', { name: /Plan/ })).toHaveAttribute('href', 'https://docs.example.com/plan?view=1#goals')
    fireEvent.click(screen.getByRole('button', { name: 'Send message' }))
    await waitFor(() => expect(onSubmit).toHaveBeenCalledTimes(1))
    const sent = onSubmit.mock.calls[0][0]
    expect(sent.links).toEqual([expect.objectContaining({ url: 'https://docs.example.com/plan?view=1#goals', host: 'docs.example.com', title: 'Plan' })])
    expect(sent.content).toEqual({ version: 1, nodes: [{ type: 'text', text: '' }] })
    // A refused send puts the link back, and the retry keeps the same key.
    expect(await screen.findByRole('link', { name: /Plan/ })).toBeInTheDocument()
    fireEvent.click(screen.getByRole('button', { name: 'Send message' }))
    await waitFor(() => expect(onSubmit).toHaveBeenCalledTimes(2))
    expect(onSubmit.mock.calls[1][0].idempotencyKey).toBe(sent.idempotencyKey)
    await waitFor(() => expect(screen.queryByRole('link', { name: /Plan/ })).not.toBeInTheDocument())
  })

  it('keeps links waiting to go out with the draft, even a message that is only links', async () => {
    const first = render(<StructuredComposer attachLinks draftKey="channel-links" onSubmit={vi.fn()} searchActors={vi.fn()} />)
    fireEvent.click(screen.getByRole('button', { name: 'Add a link' }))
    fireEvent.change(screen.getByLabelText('Address'), { target: { value: 'https://docs.example.com/plan' } })
    fireEvent.click(screen.getByRole('button', { name: 'Add link' }))
    expect(await screen.findByRole('link', { name: /docs\.example\.com\/plan/ })).toBeInTheDocument()
    first.unmount()

    render(<StructuredComposer attachLinks draftKey="channel-links" onSubmit={vi.fn()} searchActors={vi.fn()} />)
    expect(screen.getByRole('link', { name: /docs\.example\.com\/plan/ })).toHaveAttribute('href', 'https://docs.example.com/plan')
    window.localStorage.clear()
  })

  it('formats the selection with Slack-style shortcuts', () => {
    render(<StructuredComposer onSubmit={vi.fn()} searchActors={vi.fn()} />)
    const box = type('make this bold')
    box.setSelectionRange(5, 9)
    fireEvent.keyDown(box, { key: 'b', ctrlKey: true })
    expect(box).toHaveValue('make **this** bold')
  })

  it('retains the same idempotency key and draft across a retry', async () => {
    const onSubmit = vi.fn().mockRejectedValueOnce(new Error('Temporary failure')).mockResolvedValueOnce(undefined)
    render(<StructuredComposer onSubmit={onSubmit} searchActors={vi.fn()} />)

    type('Hello Project')
    fireEvent.click(screen.getByRole('button', { name: 'Send message' }))
    expect(await screen.findByRole('alert')).toHaveTextContent('Temporary failure')
    expect(screen.getByLabelText('Message')).toHaveValue('Hello Project')

    fireEvent.click(screen.getByRole('button', { name: 'Send message' }))
    await waitFor(() => expect(onSubmit).toHaveBeenCalledTimes(2))
    expect(onSubmit.mock.calls[0][0].idempotencyKey).toBe(onSubmit.mock.calls[1][0].idempotencyKey)
    await waitFor(() => expect(screen.getByLabelText('Message')).toHaveValue(''))
  })

  it('sends a reply with the message it answers, and keeps it when the send fails', async () => {
    const onSubmit = vi.fn().mockRejectedValueOnce(new Error('Temporary failure')).mockResolvedValueOnce(undefined)
    const target = { messageId: '019fb8b0-0000-7000-8000-0000000000a1', authorName: 'Wren', text: 'Can we ship Friday?' }
    let replyTo: typeof target | null = target
    const onReplyChange = vi.fn((next: typeof target | null) => {
      replyTo = next
    })
    const view = () => <StructuredComposer onReplyChange={onReplyChange} onSubmit={onSubmit} replyTo={replyTo} searchActors={vi.fn()} />
    const { rerender } = render(view())
    expect(screen.getByRole('button', { name: 'Replying to Wren. Go to their message' })).toHaveTextContent('Can we ship Friday?')

    type('Yes')
    fireEvent.click(screen.getByRole('button', { name: 'Send message' }))
    expect(onSubmit.mock.calls[0][0].replyTo).toEqual(target)
    expect(onReplyChange).toHaveBeenNthCalledWith(1, null)
    // The send failed: the reply comes back with the draft.
    expect(await screen.findByRole('alert')).toHaveTextContent('Temporary failure')
    expect(onReplyChange).toHaveBeenLastCalledWith(target)
    rerender(view())

    // Esc stops replying.
    fireEvent.keyDown(screen.getByLabelText('Message'), { key: 'Escape' })
    expect(onReplyChange).toHaveBeenLastCalledWith(null)
    rerender(view())
    expect(screen.queryByRole('button', { name: /Replying to/ })).not.toBeInTheDocument()
  })

  it('doesn’t schedule a reply, which would drop its quote', () => {
    const onSchedule = vi.fn().mockResolvedValue(undefined)
    const target = { messageId: '019fb8b0-0000-7000-8000-0000000000a1', authorName: 'Wren', text: 'Can we ship Friday?' }
    const view = (replyTo: typeof target | null) => (
      <StructuredComposer onReplyChange={vi.fn()} onSchedule={onSchedule} onSubmit={vi.fn()} replyTo={replyTo} searchActors={vi.fn()} />
    )
    const { rerender } = render(view(target))
    type('Yes')
    expect(screen.getByRole('button', { name: 'Replies can’t be scheduled yet' })).toBeDisabled()
    expect(screen.queryByRole('button', { name: 'Schedule message' })).not.toBeInTheDocument()

    // Not replying any more: scheduling is back.
    rerender(view(null))
    expect(screen.getByRole('button', { name: 'Schedule message' })).toBeEnabled()
    expect(onSchedule).not.toHaveBeenCalled()
  })

  it('keeps the draft through a reload and sends what failed offline once the connection is back', async () => {
    // The composer retries a queued send straight away, so every send fails
    // until the connection is back; otherwise the queue can empty before the
    // test sees it.
    let online = false
    const onSubmit = vi.fn<(submission: { idempotencyKey: string }, source?: 'queue') => Promise<void>>(async () => {
      if (!online) throw new TypeError('Failed to fetch')
    })
    const first = render(<StructuredComposer draftKey="channel-1" onSubmit={onSubmit} searchActors={vi.fn()} />)
    type('Half written')
    first.unmount()

    render(<StructuredComposer draftKey="channel-1" onSubmit={onSubmit} searchActors={vi.fn()} />)
    expect(screen.getByLabelText('Message')).toHaveValue('Half written')
    fireEvent.click(screen.getByRole('button', { name: 'Send message' }))
    expect(await screen.findByText('Half written', { selector: '.aw-composer__queued-text' })).toBeInTheDocument()
    expect(screen.getByRole('status')).toHaveTextContent('Not sent yet. Retrying automatically.')
    await waitFor(() => expect(screen.getByRole('button', { name: 'Try now' })).toBeEnabled())
    expect(onSubmit).toHaveBeenLastCalledWith(expect.objectContaining({ text: 'Half written' }), 'queue')
    expect(screen.getByLabelText('Message')).toHaveValue('')

    online = true
    // An 'online' event that lands while a retry is still failing is skipped
    // (the composer tries again on its timer), so keep announcing it.
    await waitFor(() => {
      window.dispatchEvent(new Event('online'))
      expect(screen.queryByRole('list', { name: 'Waiting to send' })).not.toBeInTheDocument()
    })
    const keys = new Set(onSubmit.mock.calls.map(([submission]) => submission.idempotencyKey))
    expect(keys.size).toBe(1)
    expect(window.localStorage.length).toBe(0)
  })

  it('sends what waited for the connection the way it was meant for a working agent', async () => {
    const onSubmit = vi.fn().mockRejectedValueOnce(new TypeError('Failed to fetch')).mockResolvedValue(undefined)
    const box = (whileWorking?: 'queue') => <StructuredComposer draftKey="channel-3" onSubmit={onSubmit} searchActors={vi.fn()} whileWorking={whileWorking} />
    const { rerender } = render(box('queue'))
    type('Then the changelog')
    fireEvent.click(screen.getByRole('button', { name: 'Send message' }))
    rerender(box())
    await waitFor(() => expect(onSubmit).toHaveBeenLastCalledWith(expect.anything(), 'queue'))
    const [first, retry] = onSubmit.mock.calls.map(([submission]) => submission)
    expect(first.whileWorking).toBe('queue')
    expect(retry).toMatchObject({ idempotencyKey: first.idempotencyKey, whileWorking: 'queue' })
    window.localStorage.clear()
  })

  it('keeps a failed send as the draft when the box closed while it was sending', async () => {
    let refuse: (reason: Error) => void = () => undefined
    const onSubmit = vi.fn(() => new Promise<void>((_, reject) => (refuse = reject)))
    const first = render(<StructuredComposer draftKey="channel-2" onSubmit={onSubmit} searchActors={vi.fn()} />)
    type('Sent while leaving')
    fireEvent.click(screen.getByRole('button', { name: 'Send message' }))
    await waitFor(() => expect(onSubmit).toHaveBeenCalledTimes(1))
    first.unmount()
    refuse(new Error('Too long.'))
    await new Promise((resolve) => setTimeout(resolve, 0))

    render(<StructuredComposer draftKey="channel-2" onSubmit={onSubmit} searchActors={vi.fn()} />)
    expect(screen.getByLabelText('Message')).toHaveValue('Sent while leaving')
    window.localStorage.clear()
  })

  it('puts a queued message the server refuses back with its mentions', async () => {
    const onSubmit = vi
      .fn()
      .mockRejectedValueOnce(new TypeError('Failed to fetch'))
      .mockRejectedValueOnce(new Error('Not allowed.'))
      .mockResolvedValue(undefined)
    const searchActors = vi.fn().mockResolvedValue([worker])
    render(<StructuredComposer draftKey="channel-3" onSubmit={onSubmit} searchActors={searchActors} />)
    const box = type('Ask @ag')
    await screen.findByRole('option', { name: /Agent/ })
    fireEvent.keyDown(box, { key: 'Enter' })
    await waitFor(() => expect(screen.queryByRole('listbox')).toBeNull())
    fireEvent.keyDown(box, { key: 'Enter' })

    expect(await screen.findByRole('alert')).toHaveTextContent('Not allowed.')
    expect(box).toHaveValue('Ask @agent')
    fireEvent.keyDown(box, { key: 'Enter' })
    await waitFor(() => expect(onSubmit).toHaveBeenCalledTimes(3))
    expect(onSubmit.mock.calls[2][0].content.nodes).toContainEqual({ type: 'mention', actorId: worker.id })
    window.localStorage.clear()
  })

  it('picks a mention inline with the keyboard and submits an Actor ID node where it was typed', async () => {
    const onSubmit = vi.fn().mockResolvedValue(undefined)
    const searchActors = vi.fn().mockResolvedValue([human, worker])
    render(<StructuredComposer onSubmit={onSubmit} searchActors={searchActors} />)

    const box = type('Please review @ag')
    await screen.findByRole('option', { name: /Mischa Nelson/ })
    expect(searchActors).toHaveBeenLastCalledWith('ag')
    fireEvent.keyDown(box, { key: 'ArrowDown' })
    fireEvent.keyDown(box, { key: 'Enter' })

    expect(box).toHaveValue('Please review @agent ')
    await waitFor(() => expect(screen.queryByRole('listbox')).toBeNull())
    fireEvent.keyDown(box, { key: 'Enter' })
    await waitFor(() => expect(onSubmit).toHaveBeenCalledTimes(1))
    expect(onSubmit.mock.calls[0][0].content.nodes).toEqual([
      { type: 'text', text: 'Please review ' },
      { type: 'mention', actorId: worker.id },
    ])
  })

  it('keeps literal @agent text as text when no mention is picked', async () => {
    const onSubmit = vi.fn().mockResolvedValue(undefined)
    render(<StructuredComposer onSubmit={onSubmit} searchActors={vi.fn().mockResolvedValue([])} />)

    type('literal @agent text')
    fireEvent.click(screen.getByRole('button', { name: 'Send message' }))
    // Nobody has that handle: it says so first, and sending again sends it as typed.
    expect(await screen.findByRole('alert')).toHaveTextContent('@agent isn’t anyone here.')
    expect(onSubmit).not.toHaveBeenCalled()
    fireEvent.click(screen.getByRole('button', { name: 'Send message' }))
    await waitFor(() => expect(onSubmit).toHaveBeenCalledTimes(1))
    expect(onSubmit.mock.calls[0][0].content.nodes).toEqual([{ type: 'text', text: 'literal @agent text' }])
  })

  it('makes a handle typed without the list into a mention when it matches someone', async () => {
    const onSubmit = vi.fn().mockResolvedValue(undefined)
    const searchActors = vi.fn().mockResolvedValue([worker])
    render(<StructuredComposer onSubmit={onSubmit} searchActors={searchActors} />)

    type('@Agent can you look')
    fireEvent.click(screen.getByRole('button', { name: 'Send message' }))
    await waitFor(() => expect(onSubmit).toHaveBeenCalledTimes(1))
    expect(onSubmit.mock.calls[0][0].content.nodes).toEqual([
      { type: 'mention', actorId: worker.id },
      { type: 'text', text: ' can you look' },
    ])
  })

  it('references a work item with # and submits only its canonical ID', async () => {
    const onSubmit = vi.fn().mockResolvedValue(undefined)
    render(
      <StructuredComposer onSubmit={onSubmit} searchActors={vi.fn()} searchWorkItems={vi.fn().mockResolvedValue([workItem])} />,
    )
    const box = type('Track #AW')
    await screen.findByRole('option', { name: /AW-42/ })
    fireEvent.keyDown(box, { key: 'Enter' })
    expect(box).toHaveValue('Track AW-42 ')
    fireEvent.click(screen.getByRole('button', { name: 'Send message' }))
    await waitFor(() => expect(onSubmit).toHaveBeenCalledTimes(1))
    expect(onSubmit.mock.calls[0][0].content.nodes).toEqual([
      { type: 'text', text: 'Track ' },
      { type: 'work_item_ref', workItemId: workItem.id },
    ])
  })

  it('counts Unicode scalars explicitly and preserves an over-limit draft', async () => {
    const onSubmit = vi.fn().mockResolvedValue(undefined)
    render(<StructuredComposer onSubmit={onSubmit} searchActors={vi.fn()} />)

    const message = screen.getByLabelText('Message')
    expect(message).not.toHaveAttribute('maxlength')
    const overLimit = '🙂'.repeat(20_001)
    type(overLimit)

    expect(message).toHaveValue(overLimit)
    expect(screen.getByRole('alert')).toHaveTextContent('Shorten this by 1 character to send it.')
    expect(screen.getByRole('button', { name: 'Send message' })).toBeDisabled()
    expect(onSubmit).not.toHaveBeenCalled()

    const exactLimit = '🙂'.repeat(20_000)
    type(exactLimit)
    expect(screen.queryByRole('alert')).not.toBeInTheDocument()
    expect(screen.getByText('characters left')).toBeInTheDocument()
    fireEvent.click(screen.getByRole('button', { name: 'Send message' }))
    await waitFor(() => expect(onSubmit).toHaveBeenCalledTimes(1))
    expect(onSubmit.mock.calls[0][0].content.nodes).toEqual([{ type: 'text', text: exactLimit }])
  })

  it('opens the mention list from its button and closes it with Escape, keeping focus in the box', async () => {
    render(<StructuredComposer onSubmit={vi.fn()} searchActors={vi.fn().mockResolvedValue([])} />)
    fireEvent.click(screen.getByRole('button', { name: 'Mention someone' }))
    const list = await screen.findByRole('listbox', { name: 'People and agents' })
    expect(list).toBeInTheDocument()
    const box = screen.getByLabelText('Message')
    expect(box).toHaveValue('@')
    await waitFor(() => expect(box).toHaveFocus())
    fireEvent.keyDown(box, { key: 'Escape' })
    await waitFor(() => expect(screen.queryByRole('listbox')).toBeNull())
    expect(box).toHaveFocus()
  })

  it('runs a slash command instead of sending, and sends an unknown one as text', async () => {
    const onSubmit = vi.fn().mockResolvedValue(undefined)
    const onCommand = vi.fn().mockResolvedValue({ kind: 'done' })
    render(<StructuredComposer commands={SLASH_COMMANDS} onCommand={onCommand} onSubmit={onSubmit} searchActors={vi.fn()} />)

    // Typing the name offers it; Enter completes it rather than sending.
    const box = type('/rem')
    expect(screen.getByRole('option', { name: /remind/ })).toBeInTheDocument()
    fireEvent.keyDown(box, { key: 'Enter' })
    expect(box).toHaveValue('/remind ')
    expect(onSubmit).not.toHaveBeenCalled()

    type('/remind me to stretch at 3pm')
    fireEvent.click(screen.getByRole('button', { name: 'Send message' }))
    await waitFor(() => expect(onCommand).toHaveBeenCalledTimes(1))
    expect(onCommand.mock.calls[0][0].name).toBe('remind')
    expect(onCommand.mock.calls[0][1]).toBe('me to stretch at 3pm')
    expect(onSubmit).not.toHaveBeenCalled()
    await waitFor(() => expect(screen.getByLabelText('Message')).toHaveValue(''))

    type('/shrug fine')
    fireEvent.click(screen.getByRole('button', { name: 'Send message' }))
    await waitFor(() => expect(onSubmit).toHaveBeenCalledTimes(1))
    expect(onSubmit.mock.calls[0][0].text).toBe('/shrug fine')
    expect(onCommand).toHaveBeenCalledTimes(1)
  })

  it('keeps the text when a command fails', async () => {
    const onCommand = vi.fn().mockRejectedValue(new Error('Add a time, like “at 3pm”.'))
    render(<StructuredComposer commands={SLASH_COMMANDS} onCommand={onCommand} onSubmit={vi.fn()} searchActors={vi.fn()} />)
    type('/remind me to stretch')
    fireEvent.click(screen.getByRole('button', { name: 'Send message' }))
    expect(await screen.findByRole('alert')).toHaveTextContent('Add a time')
    expect(screen.getByLabelText('Message')).toHaveValue('/remind me to stretch')
  })

  it('is one row on a phone, with the rest behind +', async () => {
    atWidth('narrow')
    try {
      const onChange = vi.fn()
      const box = (value: 'steer' | 'queue') => (
        <StructuredComposer draftKey="phone-1" modes={{ who: 'Rook', several: false, value, onChange }} onSubmit={vi.fn()} searchActors={vi.fn()} upload={vi.fn() as never} />
      )
      const { rerender } = render(box('steer'))
      expect(screen.getAllByRole('button').map((button) => button.getAttribute('aria-label'))).toEqual(['Add to your message', 'Send message'])
      fireEvent.click(screen.getByRole('button', { name: 'Add to your message' }))
      for (const name of ['Upload files…', 'Mention someone', 'Formatting']) expect(screen.getByRole('menuitem', { name })).toBeInTheDocument()
      fireEvent.click(screen.getByRole('menuitemcheckbox', { name: 'Do next' }))
      expect(onChange).toHaveBeenCalledWith('queue')
      // Anything but the usual is said beside the box, and one tap takes it back.
      rerender(box('queue'))
      fireEvent.click(screen.getByRole('button', { name: 'Do next' }))
      expect(onChange).toHaveBeenLastCalledWith('steer')
    } finally {
      vi.unstubAllGlobals()
    }
  })
})
