import {
  cloneElement,
  useCallback,
  useEffect,
  useId,
  useRef,
  useState,
  type KeyboardEvent as ReactKeyboardEvent,
  type FormEvent,
  type MouseEvent as ReactMouseEvent,
  type ReactElement,
  type ReactNode,
  type RefObject,
} from 'react'
import { createPortal } from 'react-dom'

import { canFocus, inOwnControl, resumeTab, tabStops } from './focusRule'
import { Icon, type IconGlyph } from './icons'
import { Badge } from './identity'
import type { Placement } from './popoverModel'
import { useAnchoredPosition } from './useAnchoredPosition'

export type { Placement } from './popoverModel'

/** `element.matches`, treating a selector the browser can't parse as a match. */
function safeMatches(element: Element, selector: string) {
  try {
    return element.matches(selector)
  } catch {
    return true
  }
}

type TriggerProps = {
  'aria-describedby'?: string
}

/** A short label on hover or focus. The trigger keeps its own accessible name. */
export function Tooltip({
  children,
  label,
  shortcut,
  side = 'top',
}: {
  children: ReactElement<TriggerProps>
  label: string
  shortcut?: string
  side?: 'top' | 'bottom' | 'right'
}) {
  const [open, setOpen] = useState(false)
  const [anchor, setAnchor] = useState<HTMLSpanElement | null>(null)
  const bubble = useRef<HTMLSpanElement>(null)
  const timer = useRef<number | undefined>(undefined)
  const position = useAnchoredPosition(anchor, bubble, open, side)
  const show = () => {
    window.clearTimeout(timer.current)
    timer.current = window.setTimeout(() => setOpen(true), 350)
  }
  const hide = () => {
    window.clearTimeout(timer.current)
    setOpen(false)
  }
  useEffect(() => () => window.clearTimeout(timer.current), [])
  return (
    <span
      className="aw-tip"
      onBlur={hide}
      onFocus={(event) => {
        // Keyboard focus only: a click focuses the button too, and the label
        // popping up right after the click is noise.
        const target = event.target as HTMLElement
        if (typeof target.matches === 'function' && !safeMatches(target, ':focus-visible')) return
        window.clearTimeout(timer.current)
        setOpen(true)
      }}
      onKeyDown={(event) => event.key === 'Escape' && hide()}
      onMouseDown={hide}
      onMouseEnter={show}
      onMouseLeave={hide}
      ref={setAnchor}
    >
      {children}
      {open
        ? createPortal(
            <span
              aria-hidden="true"
              className={`aw-tooltip aw-tooltip--${side}`}
              ref={bubble}
              style={position ? { top: position.top, left: position.left } : { visibility: 'hidden' }}
            >
              {label}
              {shortcut ? <kbd>{shortcut}</kbd> : null}
            </span>,
            document.body,
          )
        : null}
    </span>
  )
}

export type MenuEntry =
  | {
      label: string
      icon?: IconGlyph
      shortcut?: string
      /** An unread count shown after the label, such as another workspace's. */
      badge?: number
      danger?: boolean
      /** Makes it a checkbox item: ✓ when true. */
      checked?: boolean
      disabled?: boolean
      /** Leaves the menu open after choosing, for toggling several checkbox items in a row. */
      keepOpen?: boolean
      onSelect: () => void
    }
  | { separator: true }
  | { heading: string }

type MenuTriggerProps = {
  'aria-controls'?: string
  'aria-expanded'?: boolean
  'aria-haspopup'?: 'menu'
  onClick?: (event: ReactMouseEvent<HTMLElement>) => void
  ref?: (element: HTMLElement | null) => void
}

/** A button-anchored action menu with arrow-key navigation, rendered in a portal. */
export function Menu({
  items,
  label,
  placement = 'bottom-start',
  trigger,
}: {
  items: MenuEntry[]
  label: string
  placement?: Placement
  trigger: ReactElement<MenuTriggerProps>
}) {
  const [open, setOpen] = useState(false)
  const [anchor, setAnchor] = useState<HTMLElement | null>(null)
  const panel = useRef<HTMLDivElement>(null)
  const id = useId()
  const position = useAnchoredPosition(anchor, panel, open, placement)

  const close = useCallback(
    (returnFocus = true) => {
      setOpen(false)
      if (returnFocus) window.requestAnimationFrame(() => {
        if (anchor?.isConnected && document.activeElement === document.body && canFocus(anchor)) anchor.focus({ preventScroll: true })
      })
    },
    [anchor],
  )

  useEffect(() => {
    if (!open) return undefined
    const onPointer = (event: MouseEvent) => {
      const target = event.target as Node
      if (panel.current?.contains(target) || anchor?.contains(target)) return
      close(false)
    }
    document.addEventListener('mousedown', onPointer)
    return () => document.removeEventListener('mousedown', onPointer)
  }, [anchor, close, open])

  const focusedOnOpen = useRef(false)
  useEffect(() => {
    if (!open) {
      focusedOnOpen.current = false
      return
    }
    if (position && !focusedOnOpen.current) {
      focusedOnOpen.current = true
      const first = Array.from(panel.current?.querySelectorAll<HTMLElement>('[role^="menuitem"]') ?? []).find(canFocus)
      const target = first ?? panel.current
      target?.focus()
    }
  }, [open, position])

  const onKeyDown = (event: ReactKeyboardEvent<HTMLDivElement>) => {
    if (event.defaultPrevented || event.nativeEvent.isComposing) return
    const entries = Array.from(event.currentTarget.querySelectorAll<HTMLElement>('[role^="menuitem"]')).filter(canFocus)
    const index = entries.indexOf(document.activeElement as HTMLElement)
    const go = (next: number) => {
      event.preventDefault()
      if (!entries.length) return
      entries[(next + entries.length) % entries.length]?.focus()
    }
    if (event.key === 'ArrowDown') go(index + 1)
    else if (event.key === 'ArrowUp') go(index - 1)
    else if (event.key === 'Home') go(0)
    else if (event.key === 'End') go(entries.length - 1)
    else if (event.key === 'Escape') {
      event.preventDefault()
      event.stopPropagation()
      close()
    } else if (event.key === 'Tab') {
      if (anchor) resumeTab(anchor, event)
      close(false)
    }
  }

  const triggerElement = cloneElement(trigger, {
    'aria-controls': open ? id : undefined,
    'aria-expanded': open,
    'aria-haspopup': 'menu',
    onClick: (event: ReactMouseEvent<HTMLElement>) => {
      trigger.props.onClick?.(event)
      setOpen((current) => !current)
    },
    ref: setAnchor,
  })

  return (
    <>
      {triggerElement}
      {open
        ? createPortal(
            <div
              aria-label={label}
              className="aw-menu"
              id={id}
              onKeyDown={onKeyDown}
              ref={panel}
              role="menu"
              style={position ? { top: position.top, left: position.left } : { visibility: 'hidden' }}
              tabIndex={-1}
            >
              {items.map((item, index) => {
                if ('separator' in item) return <div className="aw-menu__sep" key={index} role="separator" />
                if ('heading' in item) {
                  return (
                    <div className="aw-menu__heading" key={index} role="presentation">
                      {item.heading}
                    </div>
                  )
                }
                const checkable = item.checked !== undefined
                return (
                  <button
                    aria-checked={checkable ? item.checked : undefined}
                    aria-label={item.badge ? `${item.label}, ${item.badge} unread` : undefined}
                    className={item.danger ? 'aw-menu__item is-danger' : 'aw-menu__item'}
                    disabled={item.disabled}
                    key={index}
                    onClick={() => {
                      if (item.keepOpen) {
                        item.onSelect()
                        return
                      }
                      // Focus goes back to the trigger before the action runs, so a
                      // dialog it opens remembers the trigger and returns focus there.
                      setOpen(false)
                      anchor?.focus({ preventScroll: true })
                      item.onSelect()
                    }}
                    role={checkable ? 'menuitemcheckbox' : 'menuitem'}
                    tabIndex={-1}
                    title={item.label.length > 40 ? item.label : undefined}
                    type="button"
                  >
                    {item.icon ? <Icon name={item.icon} /> : null}
                    <span className="aw-menu__label">{item.label}</span>
                    {item.badge ? <Badge count={item.badge} max={99} /> : null}
                    {item.shortcut ? <kbd>{item.shortcut}</kbd> : null}
                    {item.checked ? <Icon className="aw-menu__check" name="check" /> : null}
                  </button>
                )
              })}
            </div>,
            document.body,
          )
        : null}
    </>
  )
}

function initialControl(dialog: HTMLElement) {
  const preferred = Array.from(dialog.querySelectorAll<HTMLElement>('[data-autofocus]')).find(canFocus)
  if (preferred) return preferred
  const controls = tabStops(dialog)
  return controls.find((control) => control.matches('.aw-dialog__body :is(input, textarea, select)')) ??
    controls.find((control) => control.matches('.aw-dialog__foot .aw-btn:not(.aw-btn--danger)')) ??
    controls[0] ?? dialog
}

/** A modal for one short task. Traps focus, closes on Escape, restores focus on close. */
export function Dialog({
  children,
  description,
  detail = false,
  dirty = false,
  footer,
  onClose,
  onSubmit,
  open,
  returnFocus,
  title,
  width = 480,
}: {
  children?: ReactNode
  description?: ReactNode
  /** A side sheet whose detail view supplies its own pinned bar and Close or Back button. */
  detail?: boolean
  /** Something typed would be lost: a click outside doesn't close it (Escape, Cancel and ✕ still do). */
  dirty?: boolean
  footer?: ReactNode
  onClose: () => void
  /** Makes the body and footer one form, so the footer's submit button sends it. */
  onSubmit?: (event: FormEvent<HTMLFormElement>) => void
  open: boolean
  /** Where focus goes on close. Defaults to whatever had focus when it opened. */
  returnFocus?: RefObject<HTMLElement | null>
  title: string
  width?: number
}) {
  const panel = useRef<HTMLDivElement>(null)
  const restore = useRef<HTMLElement | null>(null)
  const returnRef = useRef(returnFocus)
  const closeRef = useRef(onClose)
  const dirtyRef = useRef(dirty)
  const titleId = useId()
  const descriptionId = useId()
  useEffect(() => {
    closeRef.current = onClose
    returnRef.current = returnFocus
    dirtyRef.current = dirty
  }, [dirty, onClose, returnFocus])

  useEffect(() => {
    if (!open || !panel.current) return undefined
    restore.current = document.activeElement as HTMLElement | null
    // A pointer press needn't focus the button it clicked. Find the previous
    // surface in portal order even when the browser left focus on the body.
    const dialogs = Array.from(document.querySelectorAll<HTMLElement>('.aw-dialog-layer > .aw-dialog'))
    const root = dialogs[dialogs.indexOf(panel.current) - 1] ?? document.querySelector<HTMLElement>('#root')
    const rootWasInert = root?.hasAttribute('inert') ?? false
    root?.setAttribute('inert', '')
    const first = detail ? panel.current : initialControl(panel.current)
    first.focus({ preventScroll: true })
    const onKey = (event: KeyboardEvent) => {
      const dialog = panel.current
      // A picker or another dialog above us owns this key. A single Escape
      // must never dismiss the task along with the editor it opened.
      if (!dialog || event.defaultPrevented || event.isComposing || dialog.closest('[inert]')) return
      if (event.target instanceof Element && event.target.closest('.aw-popover, .aw-k-sheet, [role="menu"]')) return
      if (event.key === 'Escape') {
        if (detail && inOwnControl(event.target)) return
        event.preventDefault()
        closeRef.current()
        return
      }
      if (event.key !== 'Tab') return
      const controls = tabStops(dialog)
      if (!controls.length) {
        event.preventDefault()
        dialog.focus()
        return
      }
      const firstControl = controls[0]
      const lastControl = controls[controls.length - 1]
      const outside = document.activeElement === dialog || !dialog.contains(document.activeElement)
      if (event.shiftKey && (document.activeElement === firstControl || outside)) {
        event.preventDefault()
        lastControl.focus()
      } else if (!event.shiftKey && (document.activeElement === lastControl || outside)) {
        event.preventDefault()
        firstControl.focus()
      }
    }
    document.addEventListener('keydown', onKey)
    return () => {
      document.removeEventListener('keydown', onKey)
      if (!rootWasInert) root?.removeAttribute('inert')
      const target = returnRef.current?.current ?? restore.current
      window.requestAnimationFrame(() => {
        if (target?.isConnected && document.activeElement === document.body && canFocus(target)) target.focus({ preventScroll: true })
      })
    }
  }, [detail, open])

  if (!open) return null
  return createPortal(
    <div className={detail ? 'aw-dialog-layer aw-dialog-layer--detail' : 'aw-dialog-layer'}>
      <div
        className="aw-scrim"
        onMouseDown={() => {
          if (!dirtyRef.current) closeRef.current()
        }}
      />
      <div
        aria-describedby={description ? descriptionId : undefined}
        aria-label={detail ? title : undefined}
        aria-labelledby={detail ? undefined : titleId}
        aria-modal="true"
        className={detail ? 'aw-dialog aw-dialog--detail' : 'aw-dialog'}
        data-region="content"
        ref={panel}
        role="dialog"
        style={detail ? undefined : { width }}
        tabIndex={-1}
      >
        {detail ? null : (
          <header className="aw-dialog__head">
            <h2 className="aw-dialog__title" id={titleId}>
              {title}
            </h2>
            <button aria-label="Close" className="aw-iconbtn aw-iconbtn--sm" onClick={() => closeRef.current()} type="button">
              <Icon name="x" />
            </button>
          </header>
        )}
        {description ? (
          <p className="aw-dialog__desc" id={descriptionId}>
            {description}
          </p>
        ) : null}
        {onSubmit ? (
          <form className="aw-dialog__form" noValidate onSubmit={onSubmit}>
            <div className="aw-dialog__body">{children}</div>
            {footer ? <footer className="aw-dialog__foot">{footer}</footer> : null}
          </form>
        ) : (
          <>
            <div className="aw-dialog__body">{children}</div>
            {footer ? <footer className="aw-dialog__foot">{footer}</footer> : null}
          </>
        )}
      </div>
    </div>,
    document.body,
  )
}
