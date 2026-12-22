import { cleanup, fireEvent, render, screen } from '@testing-library/react'
import { MemoryRouter } from 'react-router-dom'
import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest'

import { TimelineEntries } from './Timeline'
import type { ConversationActor, ConversationTimelineEntry } from './types'

afterEach(cleanup)

const person = (id: string, displayName: string, kind: ConversationActor['kind'] = 'external_agent'): ConversationActor => ({
  id,
  kind,
  displayName,
  handle: displayName.toLowerCase(),
  avatarUrl: null,
})

const mara = person('a-mara', 'Mara')
const rook = person('a-rook', 'Rook')
const dana = person('p-dana', 'Dana', 'human')

function entry(
  sequence: number,
  author: ConversationActor,
  text: string,
  extra: { note?: boolean; interim?: boolean; mentions?: ConversationActor[] } = {},
): ConversationTimelineEntry {
  const id = `m-${sequence}`
  return {
    id: `e-${sequence}`,
    sequence,
    kind: 'message',
    createdAt: new Date(Date.UTC(2026, 10, 27, 20, sequence)).toISOString(),
    workerEvent: null,
    message: {
      id,
      author,
      content: { version: 1, nodes: [{ type: 'text', text }] },
      plainText: text,
      mentionedActors: extra.mentions ?? [],
      referencedWorkItems: [],
      createdAt: new Date(Date.UTC(2026, 10, 27, 20, sequence)).toISOString(),
      via: null,
      revision: 1,
      editedAt: null,
      removed: null,
      note: extra.note,
      interim: extra.interim,
    },
  }
}

function view(entries: ConversationTimelineEntry[], props: { foldNotes?: boolean; at?: string } = {}) {
  return render(
    <MemoryRouter initialEntries={[props.at ?? '/']}>
      <TimelineEntries entries={entries} foldNotes={props.foldNotes} viewerId={dana.id} />
    </MemoryRouter>,
  )
}

describe('working notes in a timeline', () => {
  const entries = [
    entry(1, dana, 'Please split the importer.'),
    entry(2, mara, 'I have parse.rs.', { note: true }),
    entry(3, rook, 'Then I take write.rs.', { note: true }),
    entry(4, mara, 'Both halves are up.'),
  ]

  it('folds a run of notes to one line and opens it on request', () => {
    view(entries)
    expect(screen.getByText('Please split the importer.')).toBeTruthy()
    expect(screen.getByText('Both halves are up.')).toBeTruthy()
    expect(document.querySelectorAll('.aw-msg')).toHaveLength(2)
    const fold = screen.getByRole('button', { name: /2 working notes/ })
    expect(fold.textContent).toContain('Mara and Rook')
    // The newest note's first line is the preview.
    expect(fold.textContent).toContain('Then I take write.rs.')
    fireEvent.click(fold)
    expect(screen.getByText('I have parse.rs.')).toBeTruthy()
    expect(fold.getAttribute('aria-expanded')).toBe('true')
  })

  it('never folds a note that mentions you or one you wrote', () => {
    view([
      entry(1, mara, 'Quiet one.', { note: true }),
      entry(2, mara, 'Dana, we need a folder name.', { note: true, mentions: [dana] }),
      entry(3, dana, 'My own note.', { note: true }),
    ])
    expect(document.querySelectorAll('.aw-msg')).toHaveLength(2)
    expect(screen.getByText('Dana, we need a folder name.')).toBeTruthy()
    expect(screen.getByText('My own note.')).toBeTruthy()
    expect(screen.getByRole('button', { name: /1 working note/ })).toBeTruthy()
  })

  it('shows notes as written in a working channel', () => {
    view(entries, { foldNotes: false })
    expect(screen.getByText('I have parse.rs.')).toBeTruthy()
    expect(screen.queryByRole('button', { name: /working note/ })).toBeNull()
  })

  it('opens the fold a linked note is in', () => {
    view(entries, { at: '/#message-m-3' })
    expect(screen.getByText('Then I take write.rs.')).toBeTruthy()
  })
})

/** The same entry written a few minutes ago, or `minutes` ago. */
function recent(item: ConversationTimelineEntry, minutes = 3 - item.sequence * 0.5): ConversationTimelineEntry {
  const at = new Date(Date.now() - minutes * 60_000).toISOString()
  return { ...item, createdAt: at, message: item.message ? { ...item.message, createdAt: at } : null }
}

function step(sequence: number, agentRunId: string, kind: string): ConversationTimelineEntry {
  return {
    id: `e-${sequence}`,
    sequence,
    kind: 'worker_event',
    createdAt: new Date(Date.now() - (10 - sequence) * 1000).toISOString(),
    message: null,
    workerEvent: { id: `w-${sequence}`, agentRunId, kind, summary: `${kind} ${sequence}`, createdAt: new Date().toISOString() },
  }
}

describe('an agent’s work in a timeline', () => {
  // Midday: in the first half hour of a day, "30 minutes ago" is yesterday,
  // and a new day splits the work in two.
  beforeEach(() => {
    vi.useFakeTimers({ now: new Date(2026, 10, 28, 12), toFake: ['Date'] })
    return () => void vi.useRealTimers()
  })

  const working = [
    recent(entry(1, dana, 'Can you fix the build?')),
    recent(entry(2, rook, 'Reading the failing job.', { interim: true })),
    recent(entry(3, rook, 'Running the tests.', { interim: true })),
  ]

  it('keeps its steps open in one box while it works, and closes it once the answer follows', () => {
    const { rerender } = view(working)
    const box = screen.getByRole('button', { name: /Rook is working.*2 steps/ })
    expect(box.getAttribute('aria-expanded')).toBe('true')
    expect(screen.getByText('Running the tests.')).toBeTruthy()

    rerender(
      <MemoryRouter>
        <TimelineEntries entries={[...working, entry(4, rook, 'Fixed: a missing import.')]} viewerId={dana.id} />
      </MemoryRouter>,
    )
    const done = screen.getByRole('button', { name: /Rook worked.*2 steps/ })
    expect(done.getAttribute('aria-expanded')).toBe('false')
    expect(screen.queryByText('Reading the failing job.')).toBeNull()
    expect(screen.getByText('Fixed: a missing import.')).toBeTruthy()
    fireEvent.click(done)
    expect(screen.getByText('Reading the failing job.')).toBeTruthy()
  })

  it('stops showing an agent as working once its last message is long past', () => {
    view([entry(1, dana, 'Can you fix the build?'), recent(entry(2, rook, 'Reading the failing job.', { interim: true }), 30), recent(entry(3, rook, 'Running the tests.', { interim: true }), 20)])
    expect(screen.getByRole('button', { name: /Rook worked.*2 steps/ })).toBeTruthy()
  })

  it('shows a run’s steps as work going on only while that run is active', () => {
    const steps = [step(1, 'run-1', 'tool_call'), step(2, 'run-1', 'run_failed')]
    const { rerender } = render(
      <MemoryRouter>
        <TimelineEntries activeRunId="run-1" agentName={() => 'Rook'} entries={steps} viewerId={dana.id} />
      </MemoryRouter>,
    )
    expect(screen.getByRole('button', { name: /Rook is working/ })).toBeTruthy()
    rerender(
      <MemoryRouter>
        <TimelineEntries activeRunId={null} agentName={() => 'Rook'} entries={steps} viewerId={dana.id} />
      </MemoryRouter>,
    )
    expect(screen.getByRole('button', { name: /Rook worked/ })).toBeTruthy()
  })
})
