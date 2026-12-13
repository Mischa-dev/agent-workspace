import { useLayoutEffect, useRef, useState, type FocusEvent, type KeyboardEvent } from 'react'

import { revealChoice } from './revealChoice'

function buttonsIn(group: HTMLElement) {
  return [...group.querySelectorAll<HTMLButtonElement>('button:enabled')].filter((button) => !button.closest('[hidden]'))
}

/** A toolbar remembers the last tool. A group of choices returns to the
 * active one. Arrow keys only move focus, so exploring themes never saves
 * a different appearance. Enter or Space activates the button as usual. */
export function useRovingButtons(kind: 'toolbar' | 'choices') {
  const group = useRef<HTMLDivElement>(null)
  const [focused, setFocused] = useState<HTMLButtonElement | null>(null)
  useLayoutEffect(() => {
    if (!group.current) return
    const buttons = buttonsIn(group.current)
    const selected = kind === 'choices' ? buttons.find((button) => button.matches('[aria-checked="true"],[aria-pressed="true"]')) : undefined
    // A selection change can disable a command or replace it with a menu.
    const current = focused && buttons.includes(focused) ? focused : selected ?? buttons.find((button) => button.tabIndex === 0) ?? buttons[0]
    for (const button of buttons) {
      const index = button === current ? 0 : -1
      if (button.tabIndex !== index) button.tabIndex = index
    }
  })
  useLayoutEffect(() => kind === 'toolbar' ? revealChoice(focused, group.current) : undefined, [focused, kind])

  const onFocus = (event: FocusEvent<HTMLDivElement>) => {
    if (event.target instanceof HTMLButtonElement && event.currentTarget.contains(event.target)) setFocused(event.target)
  }
  const onKeyDown = (event: KeyboardEvent<HTMLDivElement>) => {
    if (event.defaultPrevented || event.nativeEvent.isComposing || event.altKey || event.ctrlKey || event.metaKey || event.shiftKey) return
    if (!(event.target instanceof HTMLButtonElement)) return
    const buttons = buttonsIn(event.currentTarget)
    const index = buttons.indexOf(event.target)
    if (index < 0) return // A menu in a portal has its own keys.
    let next: number
    if (event.key === 'Home') next = 0
    else if (event.key === 'End') next = buttons.length - 1
    else if (event.key === 'ArrowRight' || (kind === 'choices' && event.key === 'ArrowDown')) next = (index + 1) % buttons.length
    else if (event.key === 'ArrowLeft' || (kind === 'choices' && event.key === 'ArrowUp')) next = (index + buttons.length - 1) % buttons.length
    else return
    event.preventDefault()
    event.stopPropagation()
    buttons[next].focus()
  }
  return { ref: group, onFocus, onKeyDown, onBlur: () => setFocused(null) }
}
