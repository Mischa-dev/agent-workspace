import { useQuery, useQueryClient } from '@tanstack/react-query'
import { useState, type FormEvent } from 'react'

import type { ArtifactView } from '../api/generated/operations'
import { callOp, invalidateOps, opQuery } from '../api/ops'
import { Banner, Button, Checkbox, Dialog, SelectField, TextArea, TextField, describeError } from '../ui'
import { EMPTY_FORM, FORM_WORDS, TEMPLATE_KEYS, formProblem, templateInputs, type TemplateForm, type TemplateKey } from './templateForms'

/**
 * Starts an artifact from a built-in template. It is kept, unless whoever
 * makes it asks for a temporary one, which is archived after a while.
 */
export function NewArtifactDialog({
  initialKey = 'compare',
  onClose,
  onCreated,
  spaceId,
}: {
  /** The template the dialog opens on, as when it is started from the template library. */
  initialKey?: TemplateKey
  onClose: () => void
  onCreated: (artifact: ArtifactView) => void
  spaceId: string
}) {
  const templates = useQuery(opQuery('artifact_template_list', {}))
  const [key, setKey] = useState<TemplateKey>(initialKey)
  const [form, setForm] = useState<TemplateForm>(EMPTY_FORM)
  const [temporary, setTemporary] = useState(false)
  const [busy, setBusy] = useState(false)
  const [failed, setFailed] = useState<string | null>(null)
  const sheets = useQuery({ ...opQuery('sheet_list', { projectId: spaceId }), enabled: key === 'what_if' })
  const client = useQueryClient()
  const offered = TEMPLATE_KEYS.flatMap((offeredKey) => {
    const template = templates.data?.templates.find((candidate) => candidate.key === offeredKey)
    return template ? [{ key: offeredKey, title: template.title, description: template.description }] : []
  })
  const picked = offered.find((template) => template.key === key)
  const packs = templates.data?.brandPacks ?? []
  const words = FORM_WORDS[key]
  const problem = formProblem(key, form)
  const set = (change: Partial<TemplateForm>) => setForm((before) => ({ ...before, ...change }))

  const create = async (event: FormEvent) => {
    event.preventDefault()
    if (problem) {
      setFailed(problem)
      return
    }
    setBusy(true)
    setFailed(null)
    try {
      const made = await callOp('artifact_create', { spaceId, title: form.heading.trim().slice(0, 200), template: { key, inputs: templateInputs(key, form) }, ...(temporary ? { retention: 'scratch' as const } : {}) })
      await invalidateOps(client, ['artifact_list'])
      onClose()
      onCreated(made.artifact)
    } catch (error) {
      setFailed(describeError(error).message)
    } finally {
      setBusy(false)
    }
  }

  return (
    <Dialog
      dirty={form !== EMPTY_FORM || temporary}
      footer={
        <>
          <Button onClick={onClose}>Cancel</Button>
          <Button busy={busy} disabled={!picked} type="submit" variant="primary">
            Create artifact
          </Button>
        </>
      }
      onClose={onClose}
      onSubmit={(event) => void create(event)}
      open
      title="New artifact"
      width={560}
    >
      {failed ? <Banner tone="danger">{failed}</Banner> : null}
      {templates.isError ? <Banner onRetry={() => void templates.refetch()} tone="danger">{describeError(templates.error).message}</Banner> : null}
      <SelectField hint={picked?.description} label="Start from" onChange={(event) => setKey(event.target.value as TemplateKey)} value={key}>
        {offered.map((template) => (
          <option key={template.key} value={template.key}>
            {template.title}
          </option>
        ))}
      </SelectField>
      <TextField label={words.heading} maxLength={200} onChange={(event) => set({ heading: event.target.value })} required value={form.heading} />
      {words.detail ? <TextArea label={`${words.detail} (optional)`} maxLength={500} onChange={(event) => set({ detail: event.target.value })} rows={2} value={form.detail} /> : null}
      {words.lines ? <TextArea hint={words.linesHint} label={words.lines} onChange={(event) => set({ lines: event.target.value })} required rows={4} value={form.lines} /> : null}
      {key === 'poll' ? <Checkbox checked={form.changeable} label="Let people change their vote" onChange={(changeable) => set({ changeable })} /> : null}
      {key === 'compare' ? (
        <>
          <Checkbox checked={form.vote} label="Let people pick one" onChange={(vote) => set({ vote })} />
          <Checkbox checked={form.notes} label="Let people leave a note" onChange={(notes) => set({ notes })} />
        </>
      ) : null}
      {key === 'what_if' ? (
        <>
          <SelectField
            error={sheets.isError ? describeError(sheets.error).message : undefined}
            hint="It reads labels from the first column and numbers from the second. Whoever opens it sees them only if they can read the sheet."
            label="Sheet"
            onChange={(event) => set({ sheetId: event.target.value })}
            required
            value={form.sheetId}
          >
            <option value="">{sheets.isPending ? 'Loading sheets…' : 'Choose a sheet'}</option>
            {(sheets.data?.sheets ?? [])
              .filter((sheet) => !sheet.archived)
              .map((sheet) => (
                <option key={sheet.id} value={sheet.id}>
                  {sheet.name}
                </option>
              ))}
          </SelectField>
          <TextField label="Cells" mono onChange={(event) => set({ range: event.target.value })} placeholder="A1:B12" required value={form.range} />
        </>
      ) : null}
      <div className="aw-artifact__look">
        <SelectField hint={packs.find((pack) => pack.key === form.look)?.description} label="Look" onChange={(event) => set({ look: event.target.value })} value={form.look}>
          {packs.map((pack) => (
            <option key={pack.key} value={pack.key}>
              {pack.title}
            </option>
          ))}
        </SelectField>
        <div className="aw-artifact__look-row">
          <TextField label="Name above it (optional)" maxLength={60} onChange={(event) => set({ brandName: event.target.value })} value={form.brandName} />
          <TextField label="Accent colour (optional)" maxLength={7} mono onChange={(event) => set({ accent: event.target.value })} placeholder="#1d4ed8" value={form.accent} />
        </div>
      </div>
      <Checkbox
        checked={temporary}
        description="It’s archived after a few days unless someone keeps it, and doesn’t take votes or responses."
        label="Temporary"
        onChange={setTemporary}
      />
    </Dialog>
  )
}
