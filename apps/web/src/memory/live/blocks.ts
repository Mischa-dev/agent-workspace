import type { Editor } from '@tiptap/core'
import { Fragment, type Node as ProseMirrorNode } from '@tiptap/pm/model'
import { NodeSelection, TextSelection, type Selection } from '@tiptap/pm/state'

import { toggleTasks } from './commands'

// What the page editor does to one whole block: the blocks at the page's
// top level, which its block menu, the handle beside a block and the
// outline work on.

export type TopBlock = { node: ProseMirrorNode; position: number; index: number }

/** The top-level block at `index`. */
export function blockAtIndex(doc: ProseMirrorNode, index: number): TopBlock | null {
  if (index < 0 || index >= doc.childCount) return null
  let position = 0
  for (let before = 0; before < index; before += 1) position += doc.child(before).nodeSize
  return { node: doc.child(index), position, index }
}

/** The top-level block that holds `position`: the last one for the page's end. */
export function topBlockAt(doc: ProseMirrorNode, position: number): TopBlock | null {
  if (doc.childCount === 0) return null
  const at = Math.max(0, Math.min(position, doc.content.size - 1))
  let start = 0
  for (let index = 0; index < doc.childCount; index += 1) {
    const node = doc.child(index)
    if (at < start + node.nodeSize) return { node, position: start, index }
    start += node.nodeSize
  }
  return null
}

/** A block's lasting id, once the server has given it one. */
export function blockId(node: ProseMirrorNode): string | null {
  const id: unknown = node.attrs.id
  return typeof id === 'string' && id ? id : null
}

/** A top-level block, and the page, as they were when something was opened for it. */
export type BlockMark = { id: string | null; node: ProseMirrorNode; doc: ProseMirrorNode }

/**
 * Where a marked top-level block is now. Other people change the page while a
 * menu is open, so a place in the list of blocks says nothing later: the
 * block is found by its lasting id, or, before it has one, by being the very
 * same node (an unchanged node stays itself through other people's edits).
 * Saving gives a new block its id, which makes it another node: it is the one
 * that has an id the page didn't have before, and is otherwise the same.
 * Null when it is gone, or changed with no id to know it by, or when another
 * new block said the same as it did: one match later could be the other one,
 * with this one changed or deleted in between.
 */
export function indexOfMarked(doc: ProseMirrorNode, mark: BlockMark): number | null {
  for (let index = 0; index < doc.childCount; index += 1) {
    const node = doc.child(index)
    if (mark.id ? blockId(node) === mark.id : node === mark.node) return index
  }
  if (mark.id) return null
  const alike = (node: ProseMirrorNode) =>
    node.hasMarkup(mark.node.type, { ...mark.node.attrs, id: node.attrs.id }) && node.content.eq(mark.node.content)
  const known = new Set<string | null>()
  let twins = 0
  mark.doc.forEach((node) => {
    known.add(blockId(node))
    if (!blockId(node) && alike(node)) twins += 1
  })
  if (twins > 1) return null
  const saved: number[] = []
  doc.forEach((node, _position, index) => {
    if (blockId(node) && !known.has(blockId(node)) && alike(node)) saved.push(index)
  })
  return saved.length === 1 ? saved[0] : null
}

/** Where the block with this id starts, at any depth. */
export function positionOfBlock(doc: ProseMirrorNode, id: string): number | null {
  let found: number | null = null
  doc.descendants((node, position) => {
    if (found !== null) return false
    if (blockId(node) === id) {
      found = position
      return false
    }
    return !node.isTextblock
  })
  return found
}

export type OutlineHeading = { id: string | null; level: number; text: string; position: number }

/** The page's headings in order, for its outline. Empty headings are left out. */
export function headingsOf(doc: ProseMirrorNode): OutlineHeading[] {
  const headings: OutlineHeading[] = []
  doc.forEach((node, position) => {
    if (node.type.name !== 'heading') return
    const text = node.textContent.trim()
    if (!text) return
    const level: unknown = node.attrs.level
    headings.push({ id: blockId(node), level: typeof level === 'number' ? level : 1, text, position })
  })
  return headings
}

/** The cursor in the block that starts at `position`, or the block itself where it holds no text. */
function selectionIn(doc: ProseMirrorNode, position: number): Selection {
  const node = doc.nodeAt(position)
  if (node && (node.isAtom || node.isLeaf)) return NodeSelection.create(doc, position)
  return TextSelection.near(doc.resolve(position + 1))
}

/** Moves a top-level block one place up or down, with its id. */
export function moveBlock(editor: Editor, index: number, by: -1 | 1) {
  const { doc } = editor.state
  const block = blockAtIndex(doc, index)
  const other = blockAtIndex(doc, index + by)
  if (!block || !other) return false
  const tr = editor.state.tr.delete(block.position, block.position + block.node.nodeSize)
  const at = by < 0 ? other.position : block.position + other.node.nodeSize
  tr.insert(at, block.node)
  tr.setSelection(selectionIn(tr.doc, at))
  editor.view.dispatch(tr.scrollIntoView())
  editor.view.focus()
  return true
}

/** A copy of a block that is a new block: the server gives it, and the blocks in it, new ids. */
function fresh(node: ProseMirrorNode): ProseMirrorNode {
  if (node.isText) return node
  const children: ProseMirrorNode[] = []
  node.forEach((child) => children.push(fresh(child)))
  const attrs = 'id' in node.attrs ? { ...node.attrs, id: null } : node.attrs
  return node.type.create(attrs, Fragment.fromArray(children), node.marks)
}

/** Puts a copy of a top-level block under it. */
export function duplicateBlock(editor: Editor, index: number) {
  const block = blockAtIndex(editor.state.doc, index)
  if (!block) return false
  const at = block.position + block.node.nodeSize
  const tr = editor.state.tr.insert(at, fresh(block.node))
  tr.setSelection(selectionIn(tr.doc, at))
  editor.view.dispatch(tr.scrollIntoView())
  editor.view.focus()
  return true
}

/** Takes a top-level block out. The page keeps one empty line when it was the only block. */
export function deleteBlock(editor: Editor, index: number) {
  const { doc, schema } = editor.state
  const block = blockAtIndex(doc, index)
  if (!block) return false
  const end = block.position + block.node.nodeSize
  const tr = editor.state.tr
  if (doc.childCount === 1) tr.replaceWith(block.position, end, schema.nodes.paragraph.create())
  else tr.delete(block.position, end)
  const near = Math.min(block.position, tr.doc.content.size - 1)
  const next = topBlockAt(tr.doc, near)
  if (next) tr.setSelection(selectionIn(tr.doc, next.position))
  editor.view.dispatch(tr.scrollIntoView())
  editor.view.focus()
  return true
}

export type BlockShape = 'text' | 'h1' | 'h2' | 'h3' | 'bullets' | 'numbers' | 'tasks' | 'quote' | 'code'

export const BLOCK_SHAPES: ReadonlyArray<{ shape: BlockShape; label: string }> = [
  { shape: 'text', label: 'Text' },
  { shape: 'h1', label: 'Heading 1' },
  { shape: 'h2', label: 'Heading 2' },
  { shape: 'h3', label: 'Heading 3' },
  { shape: 'bullets', label: 'Bulleted list' },
  { shape: 'numbers', label: 'Numbered list' },
  { shape: 'tasks', label: 'Checklist' },
  { shape: 'quote', label: 'Quote' },
  { shape: 'code', label: 'Code block' },
]

/** What a top-level block is now, in the block menu's words; null for a table, a divider or an embed. */
export function shapeOf(node: ProseMirrorNode): BlockShape | null {
  switch (node.type.name) {
    case 'paragraph':
      return 'text'
    case 'heading': {
      const level: unknown = node.attrs.level
      return level === 1 ? 'h1' : level === 2 ? 'h2' : 'h3'
    }
    case 'bulletList': {
      let tasks = node.childCount > 0
      node.forEach((item) => {
        if (typeof item.attrs.checked !== 'boolean') tasks = false
      })
      return tasks ? 'tasks' : 'bullets'
    }
    case 'orderedList':
      return 'numbers'
    case 'blockquote':
      return 'quote'
    case 'codeBlock':
      return 'code'
    default:
      return null
  }
}

const TEXTBLOCK: Partial<Record<BlockShape, { type: string; attrs?: Record<string, unknown> }>> = {
  text: { type: 'paragraph' },
  h1: { type: 'heading', attrs: { level: 1 } },
  h2: { type: 'heading', attrs: { level: 2 } },
  h3: { type: 'heading', attrs: { level: 3 } },
  code: { type: 'codeBlock' },
}

/**
 * Makes a top-level block another kind of block. A line of text that
 * becomes a heading (or back) keeps its id, so links and comments on it
 * hold; a list or a quote is taken apart first.
 */
export function turnInto(editor: Editor, index: number, shape: BlockShape) {
  const block = blockAtIndex(editor.state.doc, index)
  if (!block || shapeOf(block.node) === null || shapeOf(block.node) === shape) return false
  const { node, position } = block
  const end = position + node.nodeSize
  const chain = editor
    .chain()
    .focus()
    .command(({ tr }) => {
      tr.setSelection(TextSelection.between(tr.doc.resolve(position + 1), tr.doc.resolve(end - 1)))
      return true
    })
  if (!node.isTextblock) chain.clearNodes()
  const textblock = TEXTBLOCK[shape]
  if (textblock) return chain.setNode(textblock.type, textblock.attrs).run()
  if (node.type.name === 'codeBlock') chain.setNode('paragraph')
  if (shape === 'quote') return chain.setBlockquote().run()
  if (shape === 'numbers') return chain.toggleOrderedList().run()
  if (!chain.toggleBulletList().run()) return false
  return shape === 'tasks' ? toggleTasks(editor) : true
}

/** Brings the block that starts at `position` into view. */
export function showBlock(editor: Editor, position: number) {
  const dom = editor.view.nodeDOM(position)
  if (!(dom instanceof HTMLElement)) return
  const calm = window.matchMedia('(prefers-reduced-motion: reduce)').matches
  dom.scrollIntoView({ block: 'start', behavior: calm ? 'auto' : 'smooth' })
}

/**
 * Starts dragging the top-level block at `position`: the editor moves what
 * it is told is being dragged to where it is dropped, with the block's id.
 */
export function dragBlock(editor: Editor, position: number, transfer: DataTransfer) {
  const { view } = editor
  const node = view.state.doc.nodeAt(position)
  if (!node) return
  const selection = NodeSelection.create(view.state.doc, position)
  view.dispatch(view.state.tr.setSelection(selection))
  view.dragging = { slice: selection.content(), move: true }
  transfer.effectAllowed = 'move'
  transfer.setData('text/plain', node.textContent)
  const dom = view.nodeDOM(position)
  if (dom instanceof Element) transfer.setDragImage(dom, 0, 0)
}
