import { describe, expect, it } from 'vitest'

import type { Thing, ThingLink } from '../modules/contract'
import { codeLinksOf, outside, stateWords } from './codeLinks'

const other = (kind: string, title: string, status: string | null = null): Thing => ({ id: `${kind}-${title}`, kind, title, status, href: `https://code.example/${title}` }) as Thing
const link = (kind: ThingLink['kind'], direction: ThingLink['direction'], thing: Thing): ThingLink => ({ kind, direction, label: '', other: thing })

describe('the code a page is about', () => {
  it('lists the repositories and pull requests it links to, pull requests first', () => {
    const links = [
      link('about', 'outgoing', other('repository', 'acme/app')),
      link('about', 'outgoing', other('pull_request', 'acme/app#7 Offline', 'open')),
      // A task it is about, and a pull request that is about it, are other lists.
      link('about', 'outgoing', other('task', 'AW-1')),
      link('about', 'incoming', other('pull_request', 'acme/app#9 Other', 'merged')),
    ]
    expect(codeLinksOf(links).map((entry) => [entry.kind, entry.title, entry.status])).toEqual([
      ['pull_request', 'acme/app#7 Offline', 'open'],
      ['repository', 'acme/app', null],
    ])
    expect(codeLinksOf(undefined)).toEqual([])
  })

  it('opens only http addresses outside the app', () => {
    expect(outside('https://code.example/acme/app/pull/7')).toBe(true)
    expect(outside('/settings/projects/p/repositories')).toBe(false)
    expect(outside('javascript:alert(1)')).toBe(false)
  })

  it('words a state it knows and passes on one it doesn’t', () => {
    expect(stateWords('merged')).toBe('Merged')
    expect(stateWords('queued')).toBe('queued')
    expect(stateWords(null)).toBeNull()
  })
})
