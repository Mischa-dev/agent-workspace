import { useState, type FormEvent } from 'react'

import { Button, TextArea, showToast } from '../../ui'
import { NotSaved } from './ControlPart'

/**
 * A text the agent keeps on its computer and may change itself: saved only
 * over the version that was read, so neither writes over the other.
 */
export function KeptText({
  error,
  hint,
  id,
  label,
  limit,
  onReset,
  onSave,
  readOnly,
  rows,
  saved,
  saving,
  text,
}: {
  error: unknown
  hint?: string
  id: string
  label: string
  limit?: number
  /** Read it again, after someone changed it first. */
  onReset: () => void
  onSave: (text: string) => Promise<unknown>
  readOnly?: boolean
  rows: number
  saved: string
  saving: boolean
  text: string
}) {
  // What someone typed; null while it is as it was read.
  const [draft, setDraft] = useState<string | null>(null)
  const shown = draft ?? text
  const changed = draft !== null && draft.trim() !== text.trim()
  const over = limit !== undefined && shown.trim().length > Math.max(limit, text.length)
  const submit = (event: FormEvent) => {
    event.preventDefault()
    if (!changed || over) return
    onSave(shown).then(
      () => {
        setDraft(null)
        showToast({ tone: 'success', title: saved })
      },
      () => undefined,
    )
  }
  return (
    <form className="aw-control__form" onSubmit={submit}>
      <TextArea
        disabled={saving}
        error={over ? `Keep it to ${limit} characters: it’s ${shown.trim().length}.` : undefined}
        hint={limit !== undefined ? `${shown.trim().length} of ${limit}` : hint}
        id={id}
        label={label}
        onChange={(event) => setDraft(event.target.value)}
        readOnly={readOnly}
        rows={rows}
        value={shown}
      />
      <NotSaved error={error} />
      {changed ? (
        <div className="aw-card__actions">
          <Button busy={saving} disabled={over} type="submit" variant="primary">
            Save
          </Button>
          <Button
            disabled={saving}
            onClick={() => {
              setDraft(null)
              onReset()
            }}
            variant="ghost"
          >
            Undo changes
          </Button>
        </div>
      ) : null}
    </form>
  )
}
