import { describe, expect, it } from 'vitest'

import { diffBlocks, diffWords, foldSame, splitBlocks, tally } from './versionDiff'

const BEFORE = ['# Plan', 'Ship the beta to forty teams.', '- one\n- two', 'A line that goes away entirely.', 'The end.'].join('\n\n')
const AFTER = ['# Plan', 'Ship the beta to sixty teams by June.', '- one\n- two', 'Something new was written here instead of nothing.', 'A second new paragraph.', 'The end.'].join('\n\n')

describe('what changed between two versions of a page', () => {
  it('reads a version as its blocks, a fenced code block whole', () => {
    expect(splitBlocks('# Title\n\nOne\ntwo\n\n\n```js\nconst a = 1\n\nconst b = 2\n```\nAfter\n')).toEqual(['# Title', 'One\ntwo', '```js\nconst a = 1\n\nconst b = 2\n```', 'After'])
    expect(splitBlocks('')).toEqual([])
    // A fence that never closes keeps the rest, as a reader would see it.
    expect(splitBlocks('Text\n\n~~~\ncode\n\nmore')).toEqual(['Text', '~~~\ncode\n\nmore'])
  })

  it('says which blocks were added, removed and rewritten, in reading order', () => {
    const changes = diffBlocks(BEFORE, AFTER)
    expect(changes.map((change) => change.kind)).toEqual(['same', 'changed', 'same', 'removed', 'added', 'added', 'same'])
    expect(tally(changes)).toEqual({ added: 2, removed: 1, changed: 1 })
    const rewritten = changes[1]
    expect(rewritten.kind === 'changed' && rewritten.words).toEqual([
      { kind: 'same', text: 'Ship the beta to ' },
      { kind: 'removed', text: 'forty' },
      { kind: 'added', text: 'sixty' },
      { kind: 'same', text: ' teams' },
      { kind: 'added', text: ' by June' },
      { kind: 'same', text: '.' },
    ])
  })

  it('finds nothing in a version that is the page', () => {
    expect(diffBlocks(BEFORE, BEFORE).every((change) => change.kind === 'same')).toBe(true)
    expect(tally(diffBlocks(BEFORE, `${BEFORE}\n\n`))).toEqual({ added: 0, removed: 0, changed: 0 })
  })

  it('puts the words of a text back together from its parts', () => {
    const before = 'Costs rose 4% (hosting), not 3%.'
    const after = 'Costs rose 5% (hosting and mail), not 3%!'
    const parts = diffWords(before, after)
    expect(parts.filter((part) => part.kind !== 'added').map((part) => part.text).join('')).toBe(before)
    expect(parts.filter((part) => part.kind !== 'removed').map((part) => part.text).join('')).toBe(after)
  })

  it('folds what did not change into one line', () => {
    const groups = foldSame(diffBlocks(BEFORE, AFTER))
    expect(groups.map((group) => (group.kind === 'same' ? `same:${group.count}` : `changes:${group.changes.length}`))).toEqual(['same:1', 'changes:1', 'same:1', 'changes:3', 'same:1'])
  })

  it('answers for an empty version and a new one', () => {
    expect(diffBlocks('', 'New.').map((change) => change.kind)).toEqual(['added'])
    expect(diffBlocks('Old.', '').map((change) => change.kind)).toEqual(['removed'])
  })
})
