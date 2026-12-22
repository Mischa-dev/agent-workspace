import { describe, expect, it } from 'vitest'

import type { Thing, ThingLink } from '../contract'
import { linkWords, partWords, titlesOf, usesOfPart } from './linkParts'

const thing = (title: string): Thing => ({ id: title, kind: 'page', module: 'pages', title, href: `/${title}` }) as Thing
const link = (title: string, parts: ThingLink['parts'], kind: ThingLink['kind'] = 'embeds'): ThingLink => ({ kind, direction: 'incoming', label: '', other: thing(title), parts })

describe('link parts', () => {
  it('names a part by what the thing calls it now', () => {
    expect(partWords({ kind: 'chart', key: 'c1', label: 'Costs', gone: false })).toBe('chart “Costs”')
    expect(partWords({ kind: 'range', key: 'Totals', label: 'Totals', gone: false })).toBe('range “Totals”')
    expect(partWords({ kind: 'cells', key: 'Budget!A1:B9', label: 'Budget!A1:B9', gone: false })).toBe('cells Budget!A1:B9')
    expect(partWords({ kind: 'view', key: 'v1', label: '', gone: false })).toBe('a view')
    expect(partWords({ kind: 'chart', key: 'c1', label: '', gone: true })).toBe('a chart that is gone')
    expect(partWords({ kind: 'block', key: 'b1', label: 'Goals', gone: false })).toBe('part “Goals”')
    expect(partWords({ kind: 'block', key: 'b1', label: '', gone: false })).toBe('a part')
    expect(partWords({ kind: 'block', key: 'b1', label: '', gone: true })).toBe('a part that is gone')
  })

  it('says what a link shows or uses', () => {
    expect(linkWords(link('Review', []))).toBe('embeds it')
    expect(linkWords(link('Review', [], 'about'))).toBe('')
    expect(
      linkWords(
        link('Review', [
          { kind: 'chart', key: 'c1', label: 'Costs', gone: false },
          { kind: 'range', key: 'Totals', label: 'Totals', gone: false },
        ]),
      ),
    ).toBe('shows chart “Costs” and range “Totals”')
    expect(linkWords(link('What if', [{ kind: 'design', key: '3', label: '', gone: false }], 'about'))).toBe('uses design 3')
  })

  it('finds what names one part, whatever the case of a range name', () => {
    const links = [
      link('Review', [{ kind: 'range', key: 'Totals', label: 'Totals', gone: false }]),
      link('Notes', []),
      link('What if', [{ kind: 'range', key: 'totals', label: 'Totals', gone: false }], 'about'),
      { ...link('Mine', [{ kind: 'range', key: 'Totals', label: 'Totals', gone: false }]), direction: 'outgoing' as const },
    ]
    expect(usesOfPart(links, 'range', 'TOTALS').map((use) => use.title)).toEqual(['Review', 'What if'])
    expect(usesOfPart(links, 'chart', 'Totals')).toEqual([])
    expect(titlesOf([thing('A'), thing('B'), thing('C'), thing('D')])).toBe('A, B and 2 more')
    expect(titlesOf([thing('A'), thing('B')])).toBe('A and B')
  })
})
