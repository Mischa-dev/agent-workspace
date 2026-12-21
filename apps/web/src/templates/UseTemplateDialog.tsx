import { useQueryClient } from '@tanstack/react-query'
import { useState, type FormEvent } from 'react'
import { useNavigate } from 'react-router-dom'

import type { TemplateEntry } from '../api/generated/operations'
import { callOp, invalidateOps, newRequestId } from '../api/ops'
import { Banner, Button, Dialog, TextField, describeError, showToast } from '../ui'
import { KIND_WORDS, leftOutLine, madeHref, templateTitle } from './model'

const READS = ['doc_list', 'page_list', 'sheet_list', 'whiteboard_list', 'artifact_list'] as const

/**
 * Starts a new thing from a template in the space the library was opened
 * from, and opens it. The new one is a copy: it stays as made when the
 * template changes later.
 */
export function UseTemplateDialog({ entry, onClose, spaceId }: { entry: TemplateEntry; onClose: () => void; spaceId: string }) {
  const client = useQueryClient()
  const navigate = useNavigate()
  const words = KIND_WORDS[entry.kind]
  const [title, setTitle] = useState('')
  const [busy, setBusy] = useState(false)
  const [failed, setFailed] = useState<string | null>(null)
  // One request per thing asked for: pressing again asks for the same one, a changed name for another.
  const [requestIds] = useState(() => new Map<string, string>())
  const own = templateTitle(entry.title)

  const submit = async (event: FormEvent) => {
    event.preventDefault()
    if (busy) return
    setBusy(true)
    setFailed(null)
    const asked = title.trim()
    const requestId = requestIds.get(asked) ?? newRequestId()
    requestIds.set(asked, requestId)
    try {
      const made = await callOp('thing_from_template', { kind: entry.kind, templateId: entry.id, toSpaceId: spaceId, ...(asked ? { title: asked } : {}) }, { requestId })
      await invalidateOps(client, [...READS])
      const left = leftOutLine(made.kind, made.leftOut)
      showToast({ tone: 'success', title: `“${made.title}” made from ${own}`, description: left ?? undefined, duration: left ? 12000 : undefined })
      onClose()
      void navigate(madeHref(made))
    } catch (error) {
      setFailed(`The ${words.noun} wasn’t made. ${describeError(error).message}`)
    } finally {
      setBusy(false)
    }
  }

  return (
    <Dialog
      description={`A new ${words.noun} here, laid out like the template. It is yours to change: the template stays as it is, and later changes to the template don’t reach it.`}
      dirty={Boolean(title)}
      footer={
        <>
          <Button onClick={onClose}>Cancel</Button>
          <Button busy={busy} type="submit" variant="primary">
            Create {words.noun}
          </Button>
        </>
      }
      onClose={onClose}
      onSubmit={(event) => void submit(event)}
      open
      title={`Start from ${own}`}
    >
      {failed ? <Banner tone="danger">{failed}</Banner> : null}
      <TextField
        hint="Left empty, it takes the template’s name."
        label="Name"
        maxLength={entry.kind === 'sheet' ? 80 : 200}
        onChange={(event) => setTitle(event.target.value)}
        placeholder={own}
        value={title}
      />
    </Dialog>
  )
}
