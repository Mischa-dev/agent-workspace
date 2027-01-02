import { Editor, type JSONContent } from '@tiptap/core'
import { afterAll, afterEach, beforeAll, describe, expect, it } from 'vitest'

import { blockMenu } from './blockMenu'
import { blockAtIndex, deleteBlock, duplicateBlock, headingsOf, indexOfMarked, moveBlock, positionOfBlock, shapeOf, topBlockAt, turnInto } from './blocks'
import { pageExtensions } from './schema'
import { slashMatches, slashQueryAt, type SlashItem } from './slash'

let editor: Editor | null = null

afterEach(() => {
  editor?.destroy()
  editor = null
})

afterAll(async () => {
  // A closed editor still reads the page's last changes a moment later
  // (ProseMirror's observer, 20 ms): let it, while there is a document to read.
  await new Promise((resolve) => setTimeout(resolve, 40))
})

beforeAll(() => {
  // jsdom has no layout, and ProseMirror measures when it scrolls the cursor into view.
  const empty = () => ({ x: 0, y: 0, top: 0, left: 0, right: 0, bottom: 0, width: 0, height: 0, toJSON: () => ({}) }) as DOMRect
  Range.prototype.getBoundingClientRect ??= empty
  Range.prototype.getClientRects ??= () => ({ length: 0, item: () => null, [Symbol.iterator]: [][Symbol.iterator] }) as unknown as DOMRectList
  document.elementFromPoint ??= () => null
})

const text = (value: string): JSONContent => ({ type: 'text', text: value })
const paragraph = (id: string | null, value: string): JSONContent => ({ type: 'paragraph', attrs: { id }, content: value ? [text(value)] : [] })
const heading = (id: string, level: number, value: string): JSONContent => ({ type: 'heading', attrs: { id, level }, content: [text(value)] })
const list = (id: string, items: string[]): JSONContent => ({
  type: 'bulletList',
  attrs: { id },
  content: items.map((item, index) => ({ type: 'listItem', content: [paragraph(`${id}-${index}`, item)] })),
})

function open(content: JSONContent[]) {
  editor = new Editor({ extensions: pageExtensions(), content: { type: 'doc', content }, injectCSS: false })
  return editor
}

/** Each top-level block as "type:id:text". */
const shape = (page: Editor) => {
  const lines: string[] = []
  page.state.doc.forEach((node) => lines.push(`${node.type.name}:${String(node.attrs.id ?? '')}:${node.textContent}`))
  return lines
}

/** What saving does to a new block at `index`: gives it an id, and changes nothing else. */
const save = (page: Editor, index: number, id: string) => {
  const at = blockAtIndex(page.state.doc, index)
  if (at) page.view.dispatch(page.state.tr.setNodeMarkup(at.position, undefined, { ...at.node.attrs, id }))
}

describe('a page’s blocks', () => {
  it('finds the block a position is in', () => {
    const page = open([paragraph('a', 'One'), paragraph('b', 'Two')])
    expect(topBlockAt(page.state.doc, 0)?.index).toBe(0)
    expect(topBlockAt(page.state.doc, 6)?.index).toBe(1)
    // The page's very end is its last block.
    expect(topBlockAt(page.state.doc, page.state.doc.content.size)?.index).toBe(1)
    expect(blockAtIndex(page.state.doc, 1)?.position).toBe(5)
    expect(blockAtIndex(page.state.doc, 2)).toBeNull()
    expect(positionOfBlock(page.state.doc, 'b')).toBe(5)
    expect(positionOfBlock(page.state.doc, 'gone')).toBeNull()
  })

  it('moves a block up and down with its id', () => {
    const page = open([paragraph('a', 'One'), list('b', ['Two', 'Three']), paragraph('c', 'Four')])
    expect(moveBlock(page, 1, -1)).toBe(true)
    expect(shape(page)).toEqual(['bulletList:b:TwoThree', 'paragraph:a:One', 'paragraph:c:Four'])
    expect(moveBlock(page, 0, 1)).toBe(true)
    expect(moveBlock(page, 1, 1)).toBe(true)
    expect(shape(page)).toEqual(['paragraph:a:One', 'paragraph:c:Four', 'bulletList:b:TwoThree'])
    // Nothing above the first block or under the last.
    expect(moveBlock(page, 0, -1)).toBe(false)
    expect(moveBlock(page, 2, 1)).toBe(false)
  })

  it('duplicates a block as a new block, with no id anywhere in the copy', () => {
    const page = open([list('b', ['Two', 'Three']), paragraph('c', 'Four')])
    expect(duplicateBlock(page, 0)).toBe(true)
    expect(shape(page)).toEqual(['bulletList:b:TwoThree', 'bulletList::TwoThree', 'paragraph:c:Four'])
    const ids: unknown[] = []
    page.state.doc.child(1).descendants((node) => {
      if ('id' in node.attrs) ids.push(node.attrs.id)
    })
    expect(ids.every((id) => id === null)).toBe(true)
  })

  it('deletes a block, and leaves an empty line when it was the only one', () => {
    const page = open([paragraph('a', 'One'), paragraph('b', 'Two')])
    expect(deleteBlock(page, 0)).toBe(true)
    expect(shape(page)).toEqual(['paragraph:b:Two'])
    expect(deleteBlock(page, 0)).toBe(true)
    expect(shape(page)).toEqual(['paragraph::'])
  })

  it('acts on the block its menu was opened for after someone adds a block above it', () => {
    const page = open([paragraph('a', 'One'), paragraph('b', 'Two'), paragraph(null, 'Three')])
    let gone = 0
    const options = { onCopyLink: () => undefined, onGone: () => (gone += 1) }
    const pick = (index: number, label: string) => {
      const items = blockMenu(page, index, options)
      return () => {
        const item = items.find((entry) => 'label' in entry && entry.label === label)
        if (item && 'onSelect' in item) item.onSelect?.()
      }
    }
    // The menus open for "Two" (it has an id) and "Three" (typed a moment ago, no id yet).
    const deleteTwo = pick(1, 'Delete')
    const deleteThree = pick(2, 'Delete')
    const moveThree = pick(2, 'Move up')
    // Someone else adds a line at the top while they are open.
    page.view.dispatch(page.state.tr.insert(0, page.schema.nodes.paragraph.create({ id: 'new' }, page.schema.text('Zero'))))
    deleteTwo()
    expect(shape(page)).toEqual(['paragraph:new:Zero', 'paragraph:a:One', 'paragraph::Three'])
    moveThree()
    expect(shape(page)).toEqual(['paragraph:new:Zero', 'paragraph::Three', 'paragraph:a:One'])
    // A line with no id that someone changes meanwhile can't be told from another: its menu does nothing rather than guess.
    page.view.dispatch(page.state.tr.insertText('!', 7))
    expect(shape(page)).toEqual(['paragraph:new:Zero', 'paragraph::!Three', 'paragraph:a:One'])
    deleteThree()
    expect(shape(page)).toEqual(['paragraph:new:Zero', 'paragraph::!Three', 'paragraph:a:One'])
    expect(gone).toBe(1)
    // A block that was removed meanwhile is gone too.
    const deleteOne = pick(2, 'Delete')
    deleteBlock(page, 2)
    deleteOne()
    expect(shape(page)).toEqual(['paragraph:new:Zero', 'paragraph::!Three'])
    expect(gone).toBe(2)
  })

  it('acts on a new block whose save lands while its menu is open', () => {
    const page = open([paragraph('a', 'One'), paragraph(null, 'Two'), paragraph('c', 'Three')])
    let gone = 0
    const pick = (index: number, label: string) => {
      const items = blockMenu(page, index, { onCopyLink: () => undefined, onGone: () => (gone += 1) })
      return () => {
        const item = items.find((entry) => 'label' in entry && entry.label === label)
        if (item && 'onSelect' in item) item.onSelect?.()
      }
    }
    const moveTwo = pick(1, 'Move up')
    save(page, 1, 'b')
    moveTwo()
    expect(shape(page)).toEqual(['paragraph:b:Two', 'paragraph:a:One', 'paragraph:c:Three'])
    expect(gone).toBe(0)
  })

  it('doesn’t take one new block for another that said the same', () => {
    const page = open([paragraph('a', 'One'), paragraph(null, 'Same'), paragraph(null, 'Same')])
    const mark = { id: null, node: page.state.doc.child(1), doc: page.state.doc }
    expect(indexOfMarked(page.state.doc, mark)).toBe(1)
    // The marked one changes before both are saved: the other is the only one left that reads as it did.
    page.view.dispatch(page.state.tr.insertText('!', (blockAtIndex(page.state.doc, 1)?.position ?? 0) + 1))
    save(page, 1, 'b')
    save(page, 2, 'c')
    expect(shape(page)).toEqual(['paragraph:a:One', 'paragraph:b:!Same', 'paragraph:c:Same'])
    expect(indexOfMarked(page.state.doc, mark)).toBeNull()
  })

  it('turns a line into a heading and back with its id', () => {
    const page = open([paragraph('a', 'One'), paragraph('b', 'Two')])
    expect(turnInto(page, 1, 'h2')).toBe(true)
    expect(shape(page)).toEqual(['paragraph:a:One', 'heading:b:Two'])
    expect(shapeOf(page.state.doc.child(1))).toBe('h2')
    expect(turnInto(page, 1, 'text')).toBe(true)
    expect(shape(page)).toEqual(['paragraph:a:One', 'paragraph:b:Two'])
    // Already that: nothing to do.
    expect(turnInto(page, 1, 'text')).toBe(false)
  })

  it('turns a line into a list, a checklist, a quote and code, and a list back into lines', () => {
    const page = open([paragraph('a', 'One'), paragraph('b', 'Two')])
    expect(turnInto(page, 0, 'bullets')).toBe(true)
    expect(shapeOf(page.state.doc.child(0))).toBe('bullets')
    expect(turnInto(page, 0, 'tasks')).toBe(true)
    expect(shapeOf(page.state.doc.child(0))).toBe('tasks')
    expect(turnInto(page, 0, 'numbers')).toBe(true)
    expect(shapeOf(page.state.doc.child(0))).toBe('numbers')
    expect(turnInto(page, 0, 'quote')).toBe(true)
    expect(shapeOf(page.state.doc.child(0))).toBe('quote')
    expect(turnInto(page, 0, 'code')).toBe(true)
    expect(shapeOf(page.state.doc.child(0))).toBe('code')
    expect(turnInto(page, 0, 'text')).toBe(true)
    expect(page.state.doc.child(0).textContent).toBe('One')
    expect(shapeOf(page.state.doc.child(0))).toBe('text')
    // The line under it was never touched.
    expect(page.state.doc.lastChild?.attrs.id).toBe('b')
  })

  it('takes a list apart into its lines', () => {
    const page = open([list('l', ['Two', 'Three'])])
    expect(turnInto(page, 0, 'text')).toBe(true)
    expect(shape(page).map((line) => line.split(':')[0] + ':' + line.split(':')[2])).toEqual(['paragraph:Two', 'paragraph:Three'])
  })

  it('leaves a table, a divider and an embed as they are', () => {
    const page = open([{ type: 'horizontalRule' }, paragraph('a', 'One')])
    expect(shapeOf(page.state.doc.child(0))).toBeNull()
    expect(turnInto(page, 0, 'text')).toBe(false)
  })

  it('lists the headings that say something', () => {
    const page = open([heading('h1', 1, 'Plan'), paragraph('a', 'One'), heading('h2', 2, 'Costs'), { type: 'heading', attrs: { id: 'h3', level: 2 } }])
    expect(headingsOf(page.state.doc).map((entry) => `${entry.level}:${entry.text}:${entry.id}`)).toEqual(['1:Plan:h1', '2:Costs:h2'])
  })
})

describe('the "/" menu', () => {
  const typed = (value: string, content: JSONContent[] = [paragraph('a', value)]) => {
    const page = open(content)
    page.commands.setTextSelection(page.state.doc.content.size - 1)
    return slashQueryAt(page.state)
  }

  it('opens on "/" at the start of a line or after a space', () => {
    expect(typed('/')).toEqual({ from: 1, to: 2, query: '' })
    expect(typed('/head')).toEqual({ from: 1, to: 6, query: 'head' })
    expect(typed('Then /heading 2')).toEqual({ from: 6, to: 16, query: 'heading 2' })
  })

  it('stays away from fractions, addresses, dates and a "/" with a space after it', () => {
    expect(typed('1/2')).toBeNull()
    expect(typed('https://example.com/a')).toBeNull()
    expect(typed('and/or')).toBeNull()
    expect(typed('/ ')).toBeNull()
    expect(typed('12/20')).toBeNull()
  })

  it('stays away in a code block', () => {
    expect(typed('/x', [{ type: 'codeBlock', attrs: { id: 'c' }, content: [text('/x')] }])).toBeNull()
  })

  it('finds a choice by the start of any of its words, labels first', () => {
    const item = (key: string, label: string, keywords?: string): SlashItem => ({ key, label, keywords, icon: 'link', run: () => undefined })
    const items = [item('h1', 'Heading 1', 'title'), item('tasks', 'Checklist', 'todo tasks'), item('table', 'Table', 'grid'), item('text', 'Text')]
    expect(slashMatches(items, '').map((found) => found.key)).toEqual(['h1', 'tasks', 'table', 'text'])
    expect(slashMatches(items, 't').map((found) => found.key)).toEqual(['table', 'text', 'h1', 'tasks'])
    expect(slashMatches(items, 'heading 1').map((found) => found.key)).toEqual(['h1'])
    expect(slashMatches(items, 'todo').map((found) => found.key)).toEqual(['tasks'])
    expect(slashMatches(items, 'zebra')).toEqual([])
  })
})
