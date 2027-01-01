import { describe, expect, it } from 'vitest'

import type { DocEntry } from '../api/generated/operations'
import { docRows, folderChoices, indexedDocs } from './docsModel'

const entry = (id: string, kind: DocEntry['kind'], parentId?: string): DocEntry => ({
  id,
  kind,
  title: id,
  restricted: false,
  restrictedHere: false,
  report: false,
  updatedAt: '2026-11-27T00:00:00Z',
  ...(parentId ? { parentId } : {}),
})

const entries = [
  entry('Notes', 'page'),
  entry('Design', 'folder'),
  entry('Sketches', 'folder', 'Design'),
  entry('Board', 'whiteboard', 'Sketches'),
  entry('Budget', 'sheet', 'Design'),
  entry('Orphan', 'page', 'gone'),
]

describe('the Docs tree', () => {
  it('sorts numbered titles naturally in the tree and folder picker', () => {
    const docs = [entry('Box 11', 'folder'), entry('box 2', 'folder'), entry('Box 1', 'folder')]
    const sorted = ['Box 1', 'box 2', 'Box 11']
    expect(docRows(docs, new Set()).map((row) => row.entry.title)).toEqual(sorted)
    expect(folderChoices(docs).map((choice) => choice.label)).toEqual(sorted)
  })

  it('lists folders first and shows what an open folder holds under it', () => {
    expect(docRows(entries, new Set()).map((row) => row.entry.id)).toEqual(['Design', 'Notes', 'Orphan'])
    const open = docRows(entries, new Set(['Design', 'Sketches']))
    expect(open.map((row) => `${row.depth}:${row.entry.id}`)).toEqual(['0:Design', '1:Sketches', '2:Board', '1:Budget', '0:Notes', '0:Orphan'])
    expect(open[0].holds).toBe(2)
  })

  it('never draws a loop twice', () => {
    const loop = [entry('a', 'folder', 'b'), entry('b', 'folder', 'a')]
    expect(docRows(loop, new Set(['a', 'b']))).toEqual([])
  })

  it('offers every folder by its path, except the one being moved and what it holds', () => {
    expect(folderChoices(entries).map((choice) => choice.label)).toEqual(['Design', 'Design / Sketches'])
    expect(folderChoices(entries, 'Design')).toEqual([])
    expect(folderChoices(entries, 'Sketches').map((choice) => choice.id)).toEqual(['Design'])
  })
})

describe('finding documents', () => {
  const label = (kind: DocEntry['kind']) => kind === 'page' ? 'Draft' : kind

  it('matches title, path and the layout’s own names through closed folders', () => {
    expect(indexedDocs(entries, '  DESIGN board ', false, label)).toMatchObject([
      { entry: { id: 'Board' }, depth: 0, path: 'Design / Sketches', parents: ['Design', 'Sketches'] },
    ])
    expect(indexedDocs(entries, 'draft', false, label).map((row) => row.path)).toEqual(['', ''])
    expect(indexedDocs(entries, 'gone', false, label)).toEqual([])
  })

  it('sorts recent documents across folders without opening the tree or changing the input', () => {
    const updated = [...entries, { ...entry('Report', 'page', 'Design'), updatedAt: '2026-12-02T00:00:00Z' }]
    expect(indexedDocs(updated, '', true, label).map((row) => row.entry.id)).toEqual(['Report', 'Board', 'Budget', 'Notes', 'Orphan'])
    expect(docRows(updated, new Set()).map((row) => row.entry.id)).toEqual(['Design', 'Notes', 'Orphan'])
  })
})
