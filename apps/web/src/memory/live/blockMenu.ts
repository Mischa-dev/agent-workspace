import type { Editor } from '@tiptap/core'
import { FilePlus } from 'lucide-react'

import type { MenuEntry } from '../../ui'
import { BLOCK_SHAPES, blockAtIndex, blockId, deleteBlock, duplicateBlock, moveBlock, shapeOf, topBlockAt, turnInto } from './blocks'

export type BlockMenuOptions = {
  /** Copies the address of the block with this id. */
  onCopyLink: (blockId: string) => void
  /** Makes a new page from the blocks the selection covers; offered where there is a selection to act on. */
  onMakePage?: () => void
}

/** What can be done to the top-level block at `index`: the same list from the toolbar and from the handle beside a block. */
export function blockMenu(editor: Editor, index: number, options: BlockMenuOptions): MenuEntry[] {
  const { doc } = editor.state
  const block = blockAtIndex(doc, index)
  if (!block) return []
  const shape = shapeOf(block.node)
  const id = blockId(block.node)
  return [
    ...(shape
      ? [
          { heading: 'Turn into' } as MenuEntry,
          ...BLOCK_SHAPES.map(
            (entry): MenuEntry => ({
              label: entry.label,
              checked: entry.shape === shape,
              onSelect: () => {
                turnInto(editor, index, entry.shape)
              },
            }),
          ),
          { separator: true } as MenuEntry,
        ]
      : []),
    { label: 'Move up', icon: 'arrow-up', shortcut: 'Alt ⇧ ↑', disabled: index === 0, onSelect: () => void moveBlock(editor, index, -1) },
    { label: 'Move down', icon: 'arrow-down', shortcut: 'Alt ⇧ ↓', disabled: index >= doc.childCount - 1, onSelect: () => void moveBlock(editor, index, 1) },
    { label: 'Duplicate', icon: 'copy', onSelect: () => void duplicateBlock(editor, index) },
    // A block typed a moment ago has no address until it is saved.
    { label: 'Copy link to this part', icon: 'link', disabled: !id, onSelect: () => (id ? options.onCopyLink(id) : undefined) },
    ...(options.onMakePage ? [{ label: 'Make a page from the selection…', icon: FilePlus, disabled: editor.state.selection.empty, onSelect: options.onMakePage } as MenuEntry] : []),
    { separator: true },
    { label: 'Delete', icon: 'trash', danger: true, onSelect: () => void deleteBlock(editor, index) },
  ]
}

/** The top-level block the cursor is in. */
export function currentBlockIndex(editor: Editor): number {
  return topBlockAt(editor.state.doc, editor.state.selection.from)?.index ?? 0
}
