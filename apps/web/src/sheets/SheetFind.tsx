// Find and replace for the sheet page (C1.16).
import { useEffect, useMemo, useRef, useState } from 'react'
import { useQuery } from '@tanstack/react-query'

import { opQuery } from '../api/ops'
import { Button, Checkbox, IconButton, TextField } from '../ui'
import type { SheetChange, SheetTab } from './api'
import { parseRange } from './sheetModel'
import { replaced } from './sheetViews'

/**
 * The find bar: matches in reading order across the sheet's tabs, Enter
 * for the next one, and (for editors) replacing them all, each only if the
 * cell hasn't changed since it was found.
 */
export function SheetFind({
  editable,
  onClose,
  onGo,
  onReplace,
  sheetId,
  tabs,
}: {
  editable: boolean
  onClose: () => void
  onGo: (tabId: string, row: number, column: number) => void
  onReplace: (changes: SheetChange[]) => Promise<boolean>
  sheetId: string
  tabs: SheetTab[]
}) {
  const [query, setQuery] = useState('')
  const [settled, setSettled] = useState('')
  const [replacement, setReplacement] = useState('')
  const [matchCase, setMatchCase] = useState(false)
  const [wholeCell, setWholeCell] = useState(false)
  const [inFormulas, setInFormulas] = useState(false)
  // Which match is current, for the answer it was picked from.
  const [cursor, setCursor] = useState<{ of: unknown; index: number }>({ of: null, index: 0 })
  const [busy, setBusy] = useState(false)
  const field = useRef<HTMLInputElement>(null)
  useEffect(() => field.current?.focus(), [])
  useEffect(() => {
    const timer = window.setTimeout(() => setSettled(query), 250)
    return () => window.clearTimeout(timer)
  }, [query])
  const input = { sheetId, query: settled, matchCase, wholeCell, inFormulas }
  const search = useQuery({ ...opQuery('sheet_search', input), enabled: settled.trim().length > 0 })
  const matches = useMemo(() => search.data?.matches ?? [], [search.data])
  const at = cursor.of === search.data ? cursor.index : 0
  const setAt = (index: number) => setCursor({ of: search.data, index })

  const go = (index: number) => {
    if (!matches.length) return
    const next = (index + matches.length) % matches.length
    setAt(next)
    const match = matches[next]
    const tab = tabs.find((entry) => entry.name === match.tab)
    const range = parseRange(match.cell)
    if (tab && range) onGo(tab.id, range.top, range.left)
  }

  const replaceAll = async () => {
    if (!search.data) return
    const changes: SheetChange[] = []
    for (const match of matches) {
      const tab = tabs.find((entry) => entry.name === match.tab)
      const range = parseRange(match.cell)
      // A formula changes only when looking in formulas; a value worked out by one stays.
      if (!tab || !range || (match.input.startsWith('=') && !inFormulas)) continue
      const next = replaced(match.input, settled, replacement, { matchCase, wholeCell })
      if (next !== match.input) changes.push({ type: 'cell', tab: tab.id, row: range.top, column: range.left, input: next, ifRevision: search.data.revision })
    }
    if (!changes.length) return
    setBusy(true)
    await onReplace(changes)
    setBusy(false)
    void search.refetch()
  }

  const count = search.data ? `${matches.length ? at + 1 : 0} of ${matches.length}${search.data.truncated ? '+' : ''}` : ''
  return (
    <div className="aw-sheet__find" role="search">
      <TextField
        aria-label="Find in sheet"
        compact
        onChange={(event) => setQuery(event.target.value)}
        onKeyDown={(event) => {
          if (event.key === 'Enter') {
            event.preventDefault()
            go(event.shiftKey ? at - 1 : at + (matches.length && search.data ? 1 : 0))
          } else if (event.key === 'Escape') onClose()
        }}
        placeholder="Find"
        ref={field}
        value={query}
      />
      <span aria-live="polite" className="aw-sheet__find-count">
        {count}
      </span>
      <IconButton disabled={!matches.length} icon="arrow-up" label="Previous match" onClick={() => go(at - 1)} size="sm" />
      <IconButton disabled={!matches.length} icon="arrow-down" label="Next match" onClick={() => go(at + 1)} size="sm" />
      <Checkbox checked={matchCase} label="Match case" onChange={setMatchCase} />
      <Checkbox checked={wholeCell} label="Whole cell" onChange={setWholeCell} />
      <Checkbox checked={inFormulas} label="In formulas" onChange={setInFormulas} />
      {editable ? (
        <>
          <TextField aria-label="Replace with" compact onChange={(event) => setReplacement(event.target.value)} placeholder="Replace with" value={replacement} />
          <Button busy={busy} disabled={!matches.length} onClick={() => void replaceAll()} size="sm" variant="ghost">
            Replace all
          </Button>
        </>
      ) : null}
      <IconButton icon="x" label="Close find" onClick={onClose} size="sm" />
    </div>
  )
}
