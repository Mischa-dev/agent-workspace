import {
  useEffect,
  useId,
  useImperativeHandle,
  useLayoutEffect,
  useRef,
  useState,
  type FocusEvent,
  type KeyboardEvent,
  type MouseEvent,
  type RefObject,
} from 'react'

import { Button, IconButton } from '../ui'
import { MarkdownToolbar } from '../ui/markdown/MarkdownToolbar'
import { markdownShortcut } from '../ui/markdown/markdownTools'
import { Markdown } from '../ui/markdown/Markdown'
import { applyEdit, formatEdit, type FormatAction } from '../ui/markdown/editing'
import { thingLink } from '../modules/references/thingLinks'
import { TaskNotice } from './TaskNotice'
import type { WorkItem } from './types'
import type { TaskSave } from './useTaskSave'

// Buttons inside the editor keep the text area focused, so pressing one never counts as leaving it.
const keepFocus = (event: MouseEvent) => event.preventDefault()

/** The element the page scrolls in around this one. */
function scrollerOf(element: HTMLElement) {
  let scroller = element.parentElement
  while (scroller && !/auto|scroll/.test(getComputedStyle(scroller).overflowY)) scroller = scroller.parentElement
  return scroller
}

/**
 * The description, rendered as Markdown. A click on it (not on a link), its
 * pencil or E opens the editor; it saves when you click away, press
 * Ctrl/⌘+Enter or Escape. A save that meets someone else's edit keeps the
 * person's text in the editor until they keep it or take theirs.
 */
export function TaskDescription({
  disabled,
  editRef,
  item,
  save,
}: {
  disabled: boolean
  /** Set to a function that opens the editor, for the E shortcut. */
  editRef: RefObject<(() => void) | null>
  item: WorkItem
  save: TaskSave
}) {
  const pending = save.pending('description')
  const stopped = pending && pending.state !== 'saving' ? pending : null
  const shown = pending?.text ?? item.description
  const [editing, setEditing] = useState(false)
  const [draft, setDraft] = useState('')
  const [showTheirs, setShowTheirs] = useState(false)
  // What the description was when editing began, to tell whether someone else changed it meanwhile.
  const [base, setBase] = useState('')
  const focusOnOpen = useRef(false)
  const open = useRef(false)
  const wrapper = useRef<HTMLDivElement>(null)
  const textarea = useRef<HTMLTextAreaElement>(null)
  const foot = useRef<HTMLDivElement>(null)
  const returnTo = useRef<HTMLButtonElement>(null)
  const selection = useRef<[number, number] | null>(null)
  const id = useId()

  // A save that stops opens the editor again with the person's text, without taking their focus.
  const stopKey = stopped ? `${stopped.state}\n${stopped.text ?? ''}` : null
  const [seenStop, setSeenStop] = useState<string | null>(null)
  if (stopKey !== seenStop) {
    setSeenStop(stopKey)
    if (stopped && !editing) {
      setDraft(stopped.text ?? '')
      setEditing(true)
    }
  }

  const start = () => {
    if (disabled) return
    if (editing) {
      textarea.current?.focus()
      return
    }
    setBase(save.baseFor('description'))
    focusOnOpen.current = true
    setDraft(shown)
    setEditing(true)
  }
  useImperativeHandle(editRef, () => start)

  useLayoutEffect(() => {
    open.current = editing
    const element = textarea.current
    if (!editing || !element) return
    // Measuring collapses the text for a moment. The page is shorter then, and
    // the browser moves it up to fit, so put it back where the person had it.
    const scroller = scrollerOf(element)
    const top = scroller?.scrollTop ?? 0
    element.style.height = 'auto'
    element.style.height = `${element.scrollHeight + 2}px`
    if (scroller && scroller.scrollTop !== top) scroller.scrollTop = top
    if (focusOnOpen.current) {
      focusOnOpen.current = false
      element.focus({ preventScroll: true })
      element.setSelectionRange(element.value.length, element.value.length)
      element.scrollIntoView?.({ block: 'nearest' })
    }
    if (selection.current) {
      element.setSelectionRange(selection.current[0], selection.current[1])
      selection.current = null
    }
  }, [draft, editing])

  // On a narrow screen the tools wrap above Cancel and Save. The browser
  // brings only the focused tool into view, and where the page then rests
  // depends on what else the task shows, so Save could be left under the
  // tab bar. While focus is in that row, keep the whole row on screen:
  // when focus arrives, and when the room around it changes (a rotation,
  // the tab bar appearing, a keyboard). Never on a scroll: that is the
  // person's own.
  useEffect(() => {
    const editor = wrapper.current
    if (!editing || !editor) return
    const reveal = () => {
      const row = foot.current
      if (row?.contains(document.activeElement)) row.scrollIntoView?.({ block: 'nearest' })
    }
    editor.addEventListener('focusin', reveal)
    window.addEventListener('resize', reveal)
    const scroller = scrollerOf(editor)
    const observer = scroller && typeof ResizeObserver !== 'undefined' ? new ResizeObserver(reveal) : null
    if (scroller) observer?.observe(scroller)
    return () => {
      editor.removeEventListener('focusin', reveal)
      window.removeEventListener('resize', reveal)
      observer?.disconnect()
    }
  }, [editing])

  const close = (refocus: boolean) => {
    setEditing(false)
    setShowTheirs(false)
    if (refocus) window.requestAnimationFrame(() => returnTo.current?.focus({ preventScroll: true }))
  }

  const commit = (refocus = false) => {
    if (stopped) return
    close(refocus)
    if (draft !== shown) save.save('description', { description: draft }, base)
  }

  const cancel = () => {
    if (stopped) save.discard('description')
    close(true)
  }

  const onBlur = (event: FocusEvent<HTMLDivElement>) => {
    if (stopped) return
    const next = event.relatedTarget as Node | null
    if (next && wrapper.current?.contains(next)) return
    window.requestAnimationFrame(() => {
      // Switching to another window keeps the editor open; it saves once you click elsewhere here.
      if (!open.current || !document.hasFocus() || wrapper.current?.contains(document.activeElement)) return
      commit()
    })
  }

  const format = (action: FormatAction) => {
    const element = textarea.current
    if (!element) return
    const edit = formatEdit(action, { value: draft, start: element.selectionStart, end: element.selectionEnd })
    const next = applyEdit(draft, edit)
    if (next.length > 100_000) return
    element.focus()
    element.setSelectionRange(edit.from, edit.to)
    // insertText keeps the browser's undo history; fall back to a plain update where it isn't supported.
    let inserted: boolean
    try {
      inserted = typeof document.execCommand === 'function' && document.execCommand('insertText', false, edit.insert)
    } catch {
      inserted = false
    }
    if (!inserted || element.value !== next) setDraft(next)
    if (inserted && element.value === next) element.setSelectionRange(edit.selectStart, edit.selectEnd)
    else selection.current = [edit.selectStart, edit.selectEnd]
  }

  // A pressed tool leaves focus in the text, so the row's own focus handling
  // never runs: bring Save back into view once the edit has been laid out.
  // A shortcut doesn't, since the person is looking at the text.
  const formatFromTools = (action: FormatAction) => {
    format(action)
    window.requestAnimationFrame(() => foot.current?.scrollIntoView?.({ block: 'nearest' }))
  }

  const onKeyDown = (event: KeyboardEvent<HTMLTextAreaElement>) => {
    if (event.nativeEvent.isComposing) return
    if (event.key === 'Escape') {
      event.preventDefault()
      event.stopPropagation()
      commit(true)
      return
    }
    if (!(event.metaKey || event.ctrlKey) || event.altKey) return
    if (event.key === 'Enter') {
      event.preventDefault()
      commit(true)
      return
    }
    const action = event.shiftKey ? undefined : markdownShortcut(event.key)
    if (!action) return
    event.preventDefault()
    format(action)
  }

  const onViewClick = (event: MouseEvent<HTMLDivElement>) => {
    if (disabled) return
    const target = event.target as HTMLElement
    if (target.closest('a, button, input, label, summary')) return
    // Selecting text to copy isn't asking to edit.
    if (window.getSelection()?.toString()) return
    start()
  }

  if (editing) {
    const theirs = stopped?.theirs?.description ?? ''
    // What the person saw is out of date: say so now rather than at save time.
    const changedMeanwhile = !stopped && item.description !== base
    return (
      <div className="aw-taskdesc aw-taskdesc--editing" onBlur={onBlur} ref={wrapper}>
        {stopped?.state === 'conflict' ? (
          <TaskNotice
            actions={
              <>
                <Button
                  onClick={() => {
                    save.keepMine('description', { description: draft })
                    close(true)
                  }}
                  onMouseDown={keepFocus}
                  size="sm"
                  variant="primary"
                >
                  Keep yours
                </Button>
                <Button
                  onClick={() => {
                    save.discard('description')
                    close(true)
                  }}
                  onMouseDown={keepFocus}
                  size="sm"
                >
                  Use theirs
                </Button>
                <Button aria-expanded={showTheirs} onClick={() => setShowTheirs(!showTheirs)} onMouseDown={keepFocus} size="sm" variant="ghost">
                  {showTheirs ? 'Hide their version' : 'See their version'}
                </Button>
              </>
            }
            icon="triangle-alert"
            live="alert"
            title="Someone else changed the description while you were editing."
            tone="warning"
          >
            Your text is still here. Keep yours to replace theirs, or use theirs and let yours go.
          </TaskNotice>
        ) : null}
        {stopped?.state === 'failed' ? (
          <TaskNotice
            actions={
              <>
                <Button
                  onClick={() => {
                    save.retry('description', { description: draft })
                    close(true)
                  }}
                  onMouseDown={keepFocus}
                  size="sm"
                  variant="primary"
                >
                  Try again
                </Button>
                <Button onClick={cancel} onMouseDown={keepFocus} size="sm">
                  Discard
                </Button>
              </>
            }
            icon="circle-alert"
            live="alert"
            title="Your description didn’t save."
            tone="danger"
          >
            {stopped.message}
          </TaskNotice>
        ) : null}
        {showTheirs && stopped ? (
          <div aria-label="Their version" className="aw-taskdesc__theirs" role="region">
            <Markdown empty={<p className="aw-taskdesc__placeholder">They left it empty.</p>} source={theirs} />
          </div>
        ) : null}
        <div className="aw-taskdesc__box">
          <textarea
            aria-label="Description"
            className="aw-taskdesc__input"
            id={id}
            maxLength={100_000}
            onChange={(event) => setDraft(event.target.value)}
            onKeyDown={onKeyDown}
            placeholder="What should happen, any limits, and links that help."
            ref={textarea}
            rows={3}
            value={draft}
          />
          {changedMeanwhile ? (
            <p className="aw-taskdesc__note" role="status">
              Someone else just changed the description. Saving asks which version to keep.
            </p>
          ) : null}
          <div className="aw-taskdesc__foot" ref={foot}>
            <MarkdownToolbar controls={id} onFormat={formatFromTools} />
            {stopped ? null : (
              <span className="aw-taskdesc__actions">
                <Button onClick={cancel} onMouseDown={keepFocus} size="sm" variant="ghost">
                  Cancel
                </Button>
                <Button onClick={() => commit(true)} onMouseDown={keepFocus} size="sm" variant="primary">
                  Save
                </Button>
              </span>
            )}
          </div>
        </div>
      </div>
    )
  }

  if (!shown.trim()) {
    if (disabled) return null
    return (
      <button className="aw-taskdesc__empty" onClick={start} ref={returnTo} type="button">
        Add a description…
      </button>
    )
  }

  return (
    <div className={disabled ? 'aw-taskdesc' : 'aw-taskdesc is-editable'} onClick={onViewClick}>
      <Markdown className="aw-taskdesc__body" renderLink={thingLink} source={shown} />
      {disabled ? null : (
        <IconButton className="aw-taskdesc__edit" icon="pencil" label="Edit description" onClick={start} ref={returnTo} shortcut="E" size="sm" />
      )}
    </div>
  )
}
