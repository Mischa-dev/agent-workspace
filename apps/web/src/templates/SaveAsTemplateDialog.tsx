// "Save as template" (AWD-340), the same for a page, a sheet, a whiteboard
// and an artifact: a copy that keeps the structure goes into a library, and
// the original stays as it is. What the copy keeps, what it leaves and who
// will be able to use it are said before it is made.
import { useQuery, useQueryClient } from '@tanstack/react-query'
import { useState, type FormEvent } from 'react'
import { useNavigate } from 'react-router-dom'

import { callOp, invalidateOps, newRequestId, opQuery } from '../api/ops'
import { AudienceChange } from '../projects/AudienceChange'
import { Banner, Button, Dialog, SelectField, TextField, describeError, showToast } from '../ui'
import { KIND_WORDS, STAYS, leftOutLine, libraryAudience, libraryOption, madeHref, type TemplateKind } from './model'
import './templates.css'

export function SaveAsTemplateDialog({
  onClose,
  spaceId,
  thing,
}: {
  onClose: () => void
  /** The space the thing is in. */
  spaceId: string
  thing: { kind: TemplateKind; id: string; title: string }
}) {
  const client = useQueryClient()
  const navigate = useNavigate()
  const words = KIND_WORDS[thing.kind]
  // Someone's own library is their own space, which is made the first time it is asked for:
  // ask before listing, so "My templates" is offered to someone who never opened My space.
  const mine = useQuery(opQuery('space_personal_get', {}))
  const listed = useQuery({ ...opQuery('thing_template_list', { spaceId, kind: thing.kind }), enabled: !mine.isPending })
  const libraries = listed.data?.libraries ?? []
  const places = libraries.filter((place) => place.kinds.includes(thing.kind))
  // The workspace's library takes a kind while its module is on for the workspace.
  const workspaceShut = libraries.some((place) => place.library === 'workspace') && !places.some((place) => place.library === 'workspace')
  const [chosen, setTo] = useState('')
  const to = chosen || (places[0]?.spaceId ?? '')
  const place = places.find((candidate) => candidate.spaceId === to)
  const [title, setTitle] = useState(`${thing.title} template`.slice(0, thing.kind === 'sheet' ? 80 : 200))
  const [busy, setBusy] = useState(false)
  const [failed, setFailed] = useState<string | null>(null)
  // One request per template asked for: pressing again asks for the same one, a changed name or library for another.
  const [requestIds] = useState(() => new Map<string, string>())

  const submit = async (event: FormEvent) => {
    event.preventDefault()
    if (busy || !to || !title.trim()) return
    setBusy(true)
    setFailed(null)
    const asked = JSON.stringify([to, title.trim()])
    const requestId = requestIds.get(asked) ?? newRequestId()
    requestIds.set(asked, requestId)
    try {
      const saved = await callOp('thing_template_save', { kind: thing.kind, id: thing.id, toSpaceId: to, title: title.trim() }, { requestId })
      await invalidateOps(client, ['thing_template_list', 'page_template_list', 'whiteboard_template_list'])
      showToast({
        tone: 'success',
        title: `“${saved.title}” saved as a template`,
        description: leftOutLine(saved.kind, saved.leftOut) ?? undefined,
        action: { label: 'Open the template', onSelect: () => void navigate(madeHref(saved)) },
      })
      onClose()
    } catch (error) {
      setFailed(`The template wasn’t saved. ${describeError(error).message}`)
    } finally {
      setBusy(false)
    }
  }

  return (
    <Dialog
      description={`New ${words.noun}s can start from a copy of this one. This ${words.noun} stays as it is.`}
      dirty={title !== `${thing.title} template`}
      footer={
        <>
          <Button onClick={onClose}>Cancel</Button>
          <Button busy={busy} disabled={!place || !title.trim()} type="submit" variant="primary">
            Save as template
          </Button>
        </>
      }
      onClose={onClose}
      onSubmit={(event) => void submit(event)}
      open
      title={`Save “${thing.title}” as a template`}
    >
      {failed ? <Banner tone="danger">{failed}</Banner> : null}
      {listed.isError ? <Banner tone="danger">{describeError(listed.error).message}</Banner> : null}
      {listed.isSuccess && places.length === 0 ? (
        <Banner tone="warning">Your role doesn’t make {words.noun}s in this space, the workspace’s space or your own, so there is no library to save it to.</Banner>
      ) : null}
      <TextField label="Template name" maxLength={thing.kind === 'sheet' ? 80 : 200} onChange={(event) => setTitle(event.target.value)} required value={title} />
      <SelectField disabled={places.length === 0} label="Save to" onChange={(event) => setTo(event.target.value)} value={to}>
        {places.map((candidate) => (
          <option key={candidate.spaceId} value={candidate.spaceId}>
            {libraryOption(candidate)}
          </option>
        ))}
      </SelectField>
      {workspaceShut && places.length > 0 ? (
        <p className="aw-template-save__note">The workspace’s library isn’t offered: your workspace role doesn’t make {words.noun}s, or {words.many} are off for the workspace.</p>
      ) : null}
      <AudienceChange label="The template:" now={place ? libraryAudience(place) : listed.isPending ? 'Finding the libraries you can save to…' : ''}>
        <p>
          <strong>Kept:</strong> {words.keeps}
        </p>
        <p>
          <strong>Left out:</strong> {STAYS} Anything it shows from a space the library’s people may not open is left out too, and the result says what.
        </p>
      </AudienceChange>
    </Dialog>
  )
}
