import { Extension } from '@tiptap/core'
import { Plugin, PluginKey } from '@tiptap/pm/state'
import { Decoration, DecorationSet } from '@tiptap/pm/view'

import { positionOfBlock } from './blocks'

// The part of the page an address points at (`?block=<id>`), or the outline
// was just asked for: marked for a moment so the eye finds it.

export const targetKey = new PluginKey<string | null>('blockTarget')

export const BlockTarget = Extension.create({
  name: 'blockTarget',

  addProseMirrorPlugins() {
    return [
      new Plugin<string | null>({
        key: targetKey,
        state: {
          init: () => null,
          apply(tr, value) {
            const next: unknown = tr.getMeta(targetKey)
            return typeof next === 'string' || next === null ? next : value
          },
        },
        props: {
          decorations(state) {
            const id = targetKey.getState(state)
            if (!id) return null
            const position = positionOfBlock(state.doc, id)
            const node = position === null ? null : state.doc.nodeAt(position)
            if (position === null || !node) return null
            return DecorationSet.create(state.doc, [Decoration.node(position, position + node.nodeSize, { class: 'aw-live__target' })])
          },
        },
      }),
    ]
  },
})
