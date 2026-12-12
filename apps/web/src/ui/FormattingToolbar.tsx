import { useLayoutEffect, useRef, useState, type KeyboardEvent, type ReactNode } from 'react'

import { revealChoice } from './revealChoice'

function tools(bar: HTMLElement) {
  return Array.from(bar.querySelectorAll<HTMLButtonElement>('button:enabled')).filter((button) => !button.closest('[hidden]'))
}

// A selection change can disable a command or turn a button into a menu.
// Keep the last available tool as the single stop in the editor's Tab order.
function tabStop(bar: HTMLElement, target: HTMLButtonElement | null) {
  const buttons = tools(bar)
  const current = target && buttons.includes(target) ? target : buttons.find((button) => button.tabIndex === 0) ?? buttons[0]
  for (const button of buttons) {
    const next = button === current ? 0 : -1
    if (button.tabIndex !== next) button.tabIndex = next
  }
}

function move(event: KeyboardEvent<HTMLDivElement>) {
  if (event.defaultPrevented || event.nativeEvent.isComposing || event.altKey || event.ctrlKey || event.metaKey || event.shiftKey) return
  if (!(event.target instanceof HTMLButtonElement)) return
  const buttons = tools(event.currentTarget)
  const index = buttons.indexOf(event.target)
  if (index < 0) return // A menu in a portal has its own keys.
  let next: number
  if (event.key === 'Home') next = 0
  else if (event.key === 'End') next = buttons.length - 1
  else if (event.key === 'ArrowRight') next = (index + 1) % buttons.length
  else if (event.key === 'ArrowLeft') next = (index + buttons.length - 1) % buttons.length
  else return
  event.preventDefault()
  event.stopPropagation()
  buttons[next].focus()
}

export function FormattingToolbar({ children, className, controls }: { children: ReactNode; className?: string; controls: string }) {
  const bar = useRef<HTMLDivElement>(null)
  const [focused, setFocused] = useState<HTMLButtonElement | null>(null)
  useLayoutEffect(() => {
    if (bar.current) tabStop(bar.current, focused)
  })
  useLayoutEffect(() => revealChoice(focused, bar.current), [focused])
  return (
    <div
      aria-controls={controls}
      aria-label="Formatting"
      className={['aw-format', className].filter(Boolean).join(' ')}
      onBlur={() => setFocused(null)}
      onFocus={(event) => {
        if (event.target instanceof HTMLButtonElement && event.currentTarget.contains(event.target)) setFocused(event.target)
      }}
      onKeyDown={move}
      ref={bar}
      role="toolbar"
    >
      {children}
    </div>
  )
}
