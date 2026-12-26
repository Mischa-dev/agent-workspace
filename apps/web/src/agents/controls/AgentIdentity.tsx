import { useRef, useState, type ChangeEvent, type FormEvent } from 'react'
import { useQueryClient } from '@tanstack/react-query'

import { invalidateOps } from '../../api/ops'
import { toastError } from '../../app/toastError'
import { useWorkspaceId } from '../../app/workspace'
import { fileBase64, useProfile, useProfileUpdate, type Profile } from '../../profiles/api'
import { Avatar, Banner, Button, ErrorState, Section, SettingsSkeleton, TextField, describeError, showToast } from '../../ui'
import { aboutHandle } from '../connect/create'
import './controls.css'

const PICTURES = 'image/png,image/jpeg,image/gif,image/webp'
const MAX_PICTURE = 256 * 1024

/** An agent's name, handle and face (AWD-324), changed by whoever manages it. What it wrote stays its own under the new name. */
export function AgentIdentity({ accountId }: { accountId: string }) {
  const profile = useProfile(accountId)
  if (profile.isError) return <ErrorState error={profile.error} onRetry={() => void profile.refetch()} title="Its name and face didn’t load" />
  if (!profile.data) return <SettingsSkeleton label="Loading its name and face" sections={1} />
  if (!profile.data.canEdit) return null
  return (
    <Section title="Name and face">
      <IdentityForm key={`${profile.data.name}:${profile.data.handle}:${profile.data.title ?? ''}`} profile={profile.data} />
    </Section>
  )
}

/** What a save changed, the most noticeable part of it. */
function savedWords(before: Profile, saved: Profile) {
  if (saved.name !== before.name) return `It’s called ${saved.name} now`
  if (saved.handle !== before.handle) return `It’s @${saved.handle} now`
  return 'What it’s for is saved'
}

function IdentityForm({ profile }: { profile: Profile }) {
  const workspaceId = useWorkspaceId() ?? undefined
  const queryClient = useQueryClient()
  const update = useProfileUpdate()
  const file = useRef<HTMLInputElement>(null)
  const [name, setName] = useState(profile.name)
  const [handle, setHandle] = useState(profile.handle)
  const [about, setAbout] = useState(profile.title ?? '')
  const [busy, setBusy] = useState<'names' | 'face' | null>(null)
  const [error, setError] = useState<unknown>(null)
  const [tooBig, setTooBig] = useState(false)
  const account = profile.accountId
  const changed = name.trim() !== profile.name || handle.trim() !== profile.handle || about.trim() !== (profile.title ?? '')
  const save = (event: FormEvent) => {
    event.preventDefault()
    if (!changed || busy) return
    setBusy('names')
    setError(null)
    update({
      account,
      ...(name.trim() !== profile.name ? { name: name.trim() } : {}),
      ...(handle.trim() !== profile.handle ? { handle: handle.trim() } : {}),
      ...(about.trim() !== (profile.title ?? '') ? { title: about.trim() } : {}),
    })
      .then(async (saved) => {
        await invalidateOps(queryClient, ['agent_settings_get', 'agent_history_list'], workspaceId)
        showToast({ tone: 'success', title: savedWords(profile, saved) })
      })
      .catch(setError)
      .finally(() => setBusy(null))
  }
  const face = (change: { avatarBase64: string } | { removeAvatar: true }, said: string) => {
    setBusy('face')
    update({ account, ...change })
      .then(() => showToast({ tone: 'success', title: said }))
      .catch((reason: unknown) => toastError('Its picture didn’t change', reason))
      .finally(() => setBusy(null))
  }
  const pick = (event: ChangeEvent<HTMLInputElement>) => {
    const chosen = event.target.files?.[0]
    event.target.value = ''
    if (!chosen) return
    setTooBig(chosen.size > MAX_PICTURE)
    if (chosen.size > MAX_PICTURE) return
    fileBase64(chosen).then(
      (avatarBase64) => face({ avatarBase64 }, 'Picture changed'),
      (reason: unknown) => toastError('That picture couldn’t be read', reason),
    )
  }
  const handleError = error && aboutHandle(error) ? describeError(error).message : undefined
  return (
    <form className="aw-identity" data-part="agent-identity" onSubmit={save}>
      <div className="aw-identity__face">
        <Avatar kind="agent" name={name || profile.name} seed={account} size={64} src={profile.avatarUrl} />
        <Button busy={busy === 'face'} onClick={() => file.current?.click()} size="sm" variant="ghost">
          {profile.avatarUrl ? 'Change picture' : 'Add a picture'}
        </Button>
        {profile.avatarUrl ? (
          <Button disabled={busy === 'face'} onClick={() => face({ removeAvatar: true }, 'Picture removed')} size="sm" variant="ghost">
            Remove
          </Button>
        ) : null}
        <input accept={PICTURES} aria-label="Picture file" hidden onChange={pick} ref={file} type="file" />
      </div>
      <div className="aw-identity__fields">
        <TextField disabled={busy === 'names'} id="agent-name" label="Name" maxLength={80} onChange={(event) => setName(event.target.value)} required value={name} />
        <TextField
          disabled={busy === 'names'}
          error={handleError}
          id="agent-handle"
          label="Handle"
          maxLength={32}
          onChange={(event) => setHandle(event.target.value)}
          prefix="@"
          required
          spellCheck={false}
          value={handle}
        />
        <TextField
          className="aw-identity__wide"
          disabled={busy === 'names'}
          hint="A few words. People see them when they type @, so they know whom to ask."
          id="agent-about"
          label="What it’s for"
          maxLength={80}
          onChange={(event) => setAbout(event.target.value)}
          placeholder="Reviews pull requests and answers questions about the code"
          value={about}
        />
        {tooBig ? (
          <Banner className="aw-identity__wide" tone="danger">
            Pick a picture of at most 256 KB.
          </Banner>
        ) : null}
        {error && !handleError ? (
          <Banner className="aw-identity__wide" tone="danger">
            {`Nothing changed. ${describeError(error).message}`}
          </Banner>
        ) : null}
        {changed ? (
          <div className="aw-card__actions aw-identity__wide">
            <Button busy={busy === 'names'} disabled={!name.trim() || !handle.trim()} type="submit" variant="primary">
              Save
            </Button>
            <Button
              disabled={busy === 'names'}
              onClick={() => {
                setName(profile.name)
                setHandle(profile.handle)
                setAbout(profile.title ?? '')
                setError(null)
              }}
              variant="ghost"
            >
              Undo changes
            </Button>
          </div>
        ) : null}
      </div>
    </form>
  )
}
