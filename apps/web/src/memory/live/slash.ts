import { Extension, type Editor } from '@tiptap/core'
import { Plugin, PluginKey, type EditorState } from '@tiptap/pm/state'

import type { IconGlyph } from '../../ui'

// The slash menu's half inside the editor: it notices "/words" typed at
// the start of a line or after a space, says where that is, and hands the
// menu's keys to it. The menu itself is SlashMenu.

/** The "/words" being typed: where it starts and ends in the page, and the words. */
export type SlashQuery = { from: number; to: number; query: string }

const TRIGGER = /(?:^|\s)\/([\p{L}\p{N}][\p{L}\p{N} ]{0,23}|)$/u

/** The "/words" the cursor is at the end of, if it is typing one. */
export function slashQueryAt(state: EditorState): SlashQuery | null {
  const { selection } = state
  if (!selection.empty) return null
  const $at = selection.$from
  const parent = $at.parent
  if (!parent.isTextblock || parent.type.spec.code) return null
  if ($at.marks().some((mark) => mark.type.spec.code)) return null
  // An embed or a break in the line counts as one character, so offsets hold.
  const before = parent.textBetween(0, $at.parentOffset, undefined, '\ufffc')
  const found = TRIGGER.exec(before)
  if (!found) return null
  return { from: $at.pos - found[1].length - 1, to: $at.pos, query: found[1] }
}

type Listener = () => void

/**
 * What the editor and the menu share: the query being typed, whether any
 * choice matches it (the menu stays away when none does, so "1/2" and a
 * date are just text), and the keys the menu takes while it is open.
 */
export class SlashController {
  private current: SlashQuery | null = null
  private listeners = new Set<Listener>()
  private matcher: (query: string) => boolean = () => true
  private keys: (key: string) => boolean = () => false

  /** Whether a choice matches these words. */
  matches(query: string) {
    return this.matcher(query)
  }

  /** Hands an arrow, Enter or Tab to the open menu; false when it didn't take it. */
  onKey(key: string) {
    return this.keys(key)
  }

  /** The menu says which words find a choice, and takes the keys while it is open. */
  attach(matcher: (query: string) => boolean, keys: (key: string) => boolean) {
    this.matcher = matcher
    this.keys = keys
    return () => {
      this.matcher = () => true
      this.keys = () => false
    }
  }

  subscribe = (listener: Listener) => {
    this.listeners.add(listener)
    return () => {
      this.listeners.delete(listener)
    }
  }

  getSnapshot = () => this.current

  set(next: SlashQuery | null) {
    const now = this.current
    if (now === next || (now && next && now.from === next.from && now.to === next.to && now.query === next.query)) return
    this.current = next
    for (const listener of this.listeners) listener()
  }
}

const slashKey = new PluginKey<{ dismissed: number | null }>('slashMenu')

const MENU_KEYS = new Set(['ArrowDown', 'ArrowUp', 'Enter', 'Tab'])

export const SlashCommands = Extension.create<{ controller: SlashController | null }>({
  name: 'slashCommands',

  addOptions() {
    return { controller: null }
  },

  addProseMirrorPlugins() {
    const controller = this.options.controller
    if (!controller) return []
    const open = (state: EditorState): SlashQuery | null => {
      const query = slashQueryAt(state)
      if (!query || slashKey.getState(state)?.dismissed === query.from) return null
      return controller.matches(query.query) ? query : null
    }
    return [
      new Plugin<{ dismissed: number | null }>({
        key: slashKey,
        state: {
          init: () => ({ dismissed: null }),
          apply(tr, value, _old, state) {
            const dismiss: unknown = tr.getMeta(slashKey)
            if (typeof dismiss === 'number') return { dismissed: dismiss }
            // Escape holds for the "/" it was pressed on, until the cursor leaves it.
            if (value.dismissed !== null && slashQueryAt(state)?.from !== value.dismissed) return { dismissed: null }
            return value
          },
        },
        view: () => ({
          update: (view) => controller.set(view.editable && view.hasFocus() ? open(view.state) : null),
          destroy: () => controller.set(null),
        }),
        props: {
          handleKeyDown(view, event) {
            const query = open(view.state)
            if (!query || event.isComposing) return false
            if (event.key === 'Escape') {
              view.dispatch(view.state.tr.setMeta(slashKey, query.from).setMeta('addToHistory', false))
              return true
            }
            return MENU_KEYS.has(event.key) && !event.shiftKey ? controller.onKey(event.key) : false
          },
          handleDOMEvents: {
            blur: () => {
              controller.set(null)
              return false
            },
            focus: (view) => {
              controller.set(view.editable ? open(view.state) : null)
              return false
            },
          },
        },
      }),
    ]
  },
})

/** One thing the slash menu puts in the page, or turns the line into. */
export type SlashItem = {
  key: string
  label: string
  icon: IconGlyph
  /** Other words that find it. */
  keywords?: string
  enabled?: (editor: Editor) => boolean
  run: (editor: Editor) => void
}

const words = (text: string) => text.toLowerCase().split(/\s+/).filter(Boolean)

/** The items the typed words find: every word starts a word of the label or its keywords. Labels first. */
export function slashMatches(items: readonly SlashItem[], query: string): SlashItem[] {
  const typed = words(query)
  if (typed.length === 0) return [...items]
  const found = (text: string) => {
    const have = words(text)
    return typed.every((word) => have.some((candidate) => candidate.startsWith(word)))
  }
  const byLabel = items.filter((item) => found(item.label))
  const byKeyword = items.filter((item) => !byLabel.includes(item) && found(`${item.label} ${item.keywords ?? ''}`))
  return [...byLabel, ...byKeyword]
}
