import { describe, expect, it } from 'vitest'

import { leftOutLine, libraryAudience, libraryHeading, matchesWords, templateAbout, templateHref, templateSummary, templateTitle } from './model'

describe('the template library’s words', () => {
  it('says what a copy left behind, and nothing when all of it came', () => {
    expect(leftOutLine('page', { outsideThings: 0, files: 0, bindings: [] })).toBeNull()
    expect(leftOutLine('page', { outsideThings: 1, files: 2, bindings: [] })).toBe('Left out: 1 embed of something in another space and 2 files the text doesn’t show.')
    expect(leftOutLine('whiteboard', { outsideThings: 2, files: 0, bindings: [] })).toBe('Left out: 2 cards of things in another space.')
    expect(leftOutLine('artifact', { outsideThings: 0, files: 0, bindings: ['numbers'] })).toBe('Left out: 1 data source from another space (numbers).')
  })

  it('names each library and who can use what is kept there', () => {
    expect(libraryHeading('space', 'Launch')).toBe('Launch')
    expect(libraryHeading('built_in')).toBe('Built in')
    expect(libraryAudience({ library: 'personal', spaceName: 'Mine' })).toBe('Only you can use it.')
    expect(libraryAudience({ library: 'space', spaceName: 'Launch' })).toBe('Everyone who can open Launch can use it.')
  })

  it('shows a built-in title without its variables', () => {
    expect(templateTitle('Meeting notes {{date}}')).toBe('Meeting notes')
    expect(templateTitle('{{date}}')).toBe('{{date}}')
    expect(templateTitle('{{project}} brief')).toBe('Brief')
    expect(templateSummary('# Kickoff for {{project}} Written by **{{author}}**. [Costs](/s/1 "embed") ## Agenda 1. Goals')).toBe('Kickoff for … Written by …. Costs · Agenda 1. Goals')
    expect(templateSummary('Tabs: Plan, Costs')).toBe('Tabs: Plan, Costs')
  })

  it('names a built-in page’s headings, and keeps a saved page’s own words', () => {
    const summary = '# Meeting notes {{date}} **Date:** {{date}} ## Attendees - … ## Agenda 1. … ## Not in scope ## Context What is the situation? ## Action items - [ ] …'
    expect(templateAbout({ kind: 'page', library: 'built_in', summary })).toBe('Attendees, Agenda, Not in scope, Context, Action items')
    expect(templateAbout({ kind: 'page', library: 'space', summary: 'Costs ## Launch Plan' })).toBe('Costs · Launch Plan')
  })

  it('finds a template by every word, in its title or its summary', () => {
    const entry = { title: 'Quarterly budget', summary: 'Costs by team' }
    expect(matchesWords(entry, 'budget team')).toBe(true)
    expect(matchesWords(entry, 'budget roadmap')).toBe(false)
    expect(matchesWords(entry, '  ')).toBe(true)
  })

  it('opens a saved template as the thing it is, and has no address for a built-in one', () => {
    expect(templateHref({ kind: 'page', id: 'retro', spaceId: null })).toBeNull()
    expect(templateHref({ kind: 'artifact', id: 'a1', spaceId: 's1' })).toContain('/artifacts/a1')
    expect(templateHref({ kind: 'sheet', id: 'x1', spaceId: 's1' })).toContain('/sheets/x1')
  })
})
