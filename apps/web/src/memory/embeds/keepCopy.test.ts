import { describe, expect, it } from 'vitest'

import { captionContent, sizeOf, tableContent } from './keepCopy'

describe('a copy an embed leaves in the page', () => {
  it('writes the values as a table whose first row names the columns', () => {
    const table = tableContent({ kind: 'table', from: 'Budget', header: ['Item', 'Cost'], rows: [['Venue', '4,200'], ['Catering', '']] })
    expect(table.type).toBe('table')
    expect(table.content?.map((row) => row.content?.map((cell) => cell.type))).toEqual([
      ['tableHeader', 'tableHeader'],
      ['tableCell', 'tableCell'],
      ['tableCell', 'tableCell'],
    ])
    expect(table.content?.[1].content?.[1].content).toEqual([{ type: 'paragraph', content: [{ type: 'text', text: '4,200' }] }])
    // An empty cell is an empty paragraph: the editor refuses an empty text node.
    expect(table.content?.[2].content?.[1].content).toEqual([{ type: 'paragraph', content: [] }])
  })

  it('says where the copy came from, linking only an address the page may hold', () => {
    const when = new Date(2026, 11, 20)
    const day = new Intl.DateTimeFormat(undefined, { dateStyle: 'medium' }).format(when)
    const caption = captionContent('Budget', '/projects/p/sheets/s?range=A1:B3', when, '3 more rows stayed in the sheet')
    expect(caption.content?.[1]).toEqual({ type: 'text', text: 'Budget', marks: [{ type: 'link', attrs: { href: '/projects/p/sheets/s?range=A1:B3' } }] })
    expect(caption.content?.[2].text).toBe(` on ${day}. 3 more rows stayed in the sheet.`)
    expect(captionContent('Budget', 'javascript:alert(1)', when).content?.[1].marks).toEqual([])
  })

  it('reads a drawing’s size from its width and height, or its view box', () => {
    expect(sizeOf('<svg xmlns="http://www.w3.org/2000/svg" width="640" height="360px"></svg>')).toEqual({ width: 640, height: 360 })
    expect(sizeOf('<svg viewBox="0 0 800 420"><rect width="5" height="5"/></svg>')).toEqual({ width: 800, height: 420 })
    expect(sizeOf('<svg></svg>')).toBeNull()
  })
})
