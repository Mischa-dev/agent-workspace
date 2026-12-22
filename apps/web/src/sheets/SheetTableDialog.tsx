// "Format as a table" (AWD-340): a block with a header row gets a name and
// a type for each column. Nothing new is stored for it: the name is a named
// range, and each type a validation rule, so the server holds people and
// agents to the same types and everything that reads a range reads a table.
import { useMemo, useState } from 'react'

import { callOp } from '../api/ops'
import { Banner, Button, Checkbox, Dialog, SelectField, TextField, describeError } from '../ui'
import type { NamedRange, SheetChange, SheetTab } from './api'
import { columnName, parseRange, rangeName, type Range } from './sheetModel'
import { COLUMN_TYPES, suggestedName, tableChanges, tableColumns, type ColumnType } from './sheetTable'

export function SheetTableDialog({
  inputAt,
  onChanged,
  onChanges,
  onClose,
  ranges,
  selection,
  sheetId,
  tab,
}: {
  inputAt: (row: number, column: number) => string
  onChanged: () => void
  /** Sends the tab's changes; true when they saved. */
  onChanges: (changes: SheetChange[]) => Promise<boolean>
  onClose: () => void
  ranges: NamedRange[]
  /** The block to start from: the selection, or everything the tab holds. */
  selection: Range
  sheetId: string
  tab: SheetTab
}) {
  const [cells, setCells] = useState(() => rangeName(selection))
  const [name, setName] = useState(() => suggestedName(tab.name, ranges.map((range) => range.name)))
  const [strict, setStrict] = useState(true)
  // What the person chose for a column, over what its cells suggest.
  const [chosen, setChosen] = useState<Record<number, { type?: ColumnType; choices?: string }>>({})
  const [busy, setBusy] = useState(false)
  const [problem, setProblem] = useState<string | null>(null)
  const range = parseRange(cells)
  const columns = useMemo(() => (range ? tableColumns(range, inputAt) : []), [range, inputAt])
  const typed = columns.map((column) => {
    const pick = chosen[column.column]
    const type = pick?.type ?? column.type
    const choices =
      pick?.choices !== undefined
        ? pick.choices
            .split(',')
            .map((choice) => choice.trim())
            .filter(Boolean)
        : column.choices
    return { ...column, type, choices }
  })
  const moving = ranges.some((entry) => entry.name.toLowerCase() === name.trim().toLowerCase())

  const save = async () => {
    if (!range || range.bottom <= range.top) return setProblem('A table is a header row and at least one row under it, such as A1:D20.')
    if (!name.trim()) return setProblem('Give the table a name.')
    const empty = typed.find((column) => column.type === 'list' && column.choices.length === 0)
    if (empty) return setProblem(`Write the choices for ${empty.header || `column ${columnName(empty.column)}`}, with commas between them.`)
    setBusy(true)
    setProblem(null)
    try {
      const quoted = /^[A-Za-z0-9_]+$/.test(tab.name) ? tab.name : `'${tab.name.replaceAll("'", "''")}'`
      // The name first: a name the sheet refuses leaves the cells as they were.
      await callOp('sheet_range_set', { sheetId, name: name.trim(), range: `${quoted}!${rangeName(range)}` })
      const saved = await onChanges(tableChanges(tab, range, typed, strict))
      onChanged()
      if (saved) onClose()
    } catch (error) {
      setProblem(describeError(error).message)
    } finally {
      setBusy(false)
    }
  }

  return (
    <Dialog
      description="A table is a block with a header row, a name and a type for each column. Charts, summaries, pages and agents read it by its name, and each column takes only what its type allows. Include empty rows under it for what comes later."
      footer={
        <>
          <Button disabled={busy} onClick={onClose} variant="ghost">
            Cancel
          </Button>
          <Button busy={busy} type="submit" variant="primary">
            {moving ? 'Update table' : 'Make table'}
          </Button>
        </>
      }
      onClose={onClose}
      onSubmit={(event) => {
        event.preventDefault()
        void save()
      }}
      open
      title="Format as a table"
      width={560}
    >
      {problem ? <Banner tone="danger">{problem}</Banner> : null}
      <div className="aw-sheet-table__where">
        <TextField hint="A letter first, then letters, digits, _ and dots." label="Name" maxLength={60} onChange={(event) => setName(event.target.value)} value={name} />
        <TextField hint={`On ${tab.name}. The first row is the header.`} label="Cells" maxLength={40} onChange={(event) => setCells(event.target.value)} value={cells} />
      </div>
      {range ? (
        <ul aria-label="Columns" className="aw-sheet-table__columns">
          {typed.map((column) => {
            const label = column.header || `Column ${columnName(column.column)}`
            return (
              <li key={column.column}>
                <span className="aw-sheet-table__column">
                  <span>{label}</span>
                  <span className="aw-sheet-table__letter">{columnName(column.column)}</span>
                </span>
                <SelectField
                  compact
                  label={`Type of ${label}`}
                  onChange={(event) => setChosen({ ...chosen, [column.column]: { ...chosen[column.column], type: event.target.value as ColumnType } })}
                  value={column.type}
                >
                  {COLUMN_TYPES.map(([id, text]) => (
                    <option key={id} value={id}>
                      {text}
                    </option>
                  ))}
                </SelectField>
                {column.type === 'list' ? (
                  <TextField
                    compact
                    label={`Choices for ${label}`}
                    onChange={(event) => setChosen({ ...chosen, [column.column]: { ...chosen[column.column], choices: event.target.value } })}
                    placeholder="Open, Done"
                    value={chosen[column.column]?.choices ?? column.choices.join(', ')}
                  />
                ) : null}
              </li>
            )
          })}
        </ul>
      ) : (
        <p className="aw-sheet__proposals-empty">Write the table’s cells, such as A1:D20.</p>
      )}
      <Checkbox checked={strict} description="Otherwise a cell that doesn’t fit is marked and kept." label="Refuse an entry that doesn’t fit its column" onChange={setStrict} />
    </Dialog>
  )
}
