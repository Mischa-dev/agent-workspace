import { describe, expect, it } from 'vitest'

import type { ArtifactDependency } from '../api/generated/operations'
import { dependencyProblem, fileChanges, frameState, kindOf, lifeLine, madeLine, payloadLines, reviewLine, sourceLine } from './model'

const now = new Date('2026-12-20T12:00:00Z')

describe('how long an artifact lasts', () => {
  const base = { archivedAt: null, archivedReason: null, expiresAt: null, restorableUntil: null, retention: 'kept' as const }

  it('says nothing for a kept one and names the others', () => {
    expect(lifeLine(base, now)).toBeNull()
    expect(lifeLine({ ...base, retention: 'pinned' }, now)).toBe('Pinned')
    expect(lifeLine({ ...base, retention: 'scratch' }, now)).toBe('Temporary')
    expect(lifeLine({ ...base, retention: 'scratch', expiresAt: '2026-12-27T12:00:00Z' }, now)).toMatch(/^Temporary, archived /)
  })

  it('tells an expired one from an archived one, and until when it can come back', () => {
    expect(lifeLine({ ...base, archivedAt: '2026-12-19T00:00:00Z', archivedReason: 'expired', restorableUntil: '2027-01-18T00:00:00Z' }, now)).toMatch(/^Expired, kept until /)
    expect(lifeLine({ ...base, archivedAt: '2026-12-19T00:00:00Z', archivedReason: 'archived' }, now)).toBe('Archived')
  })
})

describe('data a design reads', () => {
  const dependency: ArtifactDependency = { name: 'budget', kind: 'sheet', thingId: 't', title: 'Budget', range: 'A1:B4', state: 'ok' }

  it('has no problem when the viewer can read it', () => {
    expect(dependencyProblem(dependency)).toBeNull()
  })

  it('says why its numbers are left out, without naming a sheet the viewer can’t see', () => {
    expect(dependencyProblem({ ...dependency, state: 'unavailable', title: null, range: null })).toBe('A sheet it reads isn’t shared with you, so its numbers are left out for you.')
    expect(dependencyProblem({ ...dependency, state: 'module_off' })).toBe('Budget (A1:B4) is in a space where Sheets is off, so its numbers are left out.')
    expect(dependencyProblem({ ...dependency, state: 'needs_review' })).toMatch(/save the design again/)
    expect(dependencyProblem({ ...dependency, state: 'range_missing' })).toMatch(/no longer has the cells/)
  })
})

describe('what differs between two designs', () => {
  it('goes by content, file by file', () => {
    const before = [
      { path: 'index.html', sha256: 'a' },
      { path: 'old.js', sha256: 'b' },
      { path: 'same.css', sha256: 'c' },
    ]
    const after = [
      { path: 'index.html', sha256: 'a2' },
      { path: 'new.js', sha256: 'd' },
      { path: 'same.css', sha256: 'c' },
    ]
    expect(fileChanges(before, after)).toEqual([
      { path: 'index.html', change: 'changed' },
      { path: 'new.js', change: 'added' },
      { path: 'old.js', change: 'removed' },
    ])
    expect(fileChanges(after, after)).toEqual([])
  })
})

describe('a response as a person reads it', () => {
  it('is one line per field, and anything else as it is', () => {
    expect(payloadLines({ q1: 'Yes', q2: 3, q3: '', q4: ['a', 'b'], q5: true }, { q1: 'Did it work?' })).toEqual([
      { key: 'q1', label: 'Did it work?', value: 'Yes' },
      { key: 'q2', label: 'q2', value: '3' },
      { key: 'q3', label: 'q3', value: '—' },
      { key: 'q4', label: 'q4', value: '["a","b"]' },
      { key: 'q5', label: 'q5', value: 'true' },
    ])
    expect(payloadLines('just text')).toEqual([{ key: '', label: 'Response', value: 'just text' }])
    expect(payloadLines(null)).toEqual([{ key: '', label: 'Response', value: '—' }])
  })
})

describe('small things the screens say', () => {
  it('names a file’s kind without its character set', () => {
    expect(kindOf('text/javascript; charset=utf-8')).toBe('text/javascript')
    expect(kindOf('image/png')).toBe('image/png')
  })

  it('opens a frame again when an artifact starts or stops collecting, or is archived', () => {
    const states = [
      frameState({ retention: 'scratch', archivedAt: null }),
      frameState({ retention: 'kept', archivedAt: null }),
      frameState({ retention: 'kept', archivedAt: '2026-12-20T00:00:00Z' }),
    ]
    expect(new Set(states).size).toBe(3)
    expect(frameState({ retention: 'pinned', archivedAt: null })).toBe(states[1])
  })
})

describe('what was decided about a response', () => {
  it('names the decision and who made it', () => {
    expect(reviewLine({})).toBe('Waiting')
    expect(reviewLine({ review: 'approved', reviewedByName: 'Mara' })).toBe('Approved by Mara')
    expect(reviewLine({ review: 'declined' })).toBe('Declined')
  })
})

describe('where a design came from and who keeps it', () => {
  it('names the label and the commit a design was made from', () => {
    expect(sourceLine({ sourceLabel: 'offline-mode', sourceCommit: 'a1b2c3d4e5f6' })).toBe('From offline-mode at a1b2c3d')
    expect(sourceLine({ sourceLabel: 'offline-mode' })).toBe('From offline-mode')
    expect(sourceLine({ sourceCommit: 'a1b2c3d4e5f6' })).toBe('From commit a1b2c3d')
    expect(sourceLine({})).toBeNull()
    expect(sourceLine(undefined)).toBeNull()
  })

  it('says who keeps it only when that is not who made it', () => {
    expect(madeLine({ createdBy: 'a', createdByName: 'Finch', owner: 'a', ownerName: 'Finch' })).toBe('by Finch')
    expect(madeLine({ createdBy: 'a', createdByName: 'Finch', owner: 'b', ownerName: 'Lena' })).toBe('by Finch, kept by Lena')
  })
})
