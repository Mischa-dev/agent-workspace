import { useState, type FormEvent } from 'react'
import { useMutation, useQueryClient } from '@tanstack/react-query'
import { Link } from 'react-router-dom'

import { requestJson } from '../api/client'
import { queryKeys } from '../api/queryKeys'
import { useAuthenticatedSession } from '../auth/session'
import { accountSettingsHref } from '../settings/paths'
import { Avatar, Button, TextField, describeError } from '../ui'

/** Step one: who you are here. It was asked for with your account, so this is where you change it. */
export function NameStep({ onNext }: { onNext: () => void }) {
  const { user } = useAuthenticatedSession()
  const queryClient = useQueryClient()
  const [name, setName] = useState(user.displayName)
  const changed = name.trim() !== user.displayName
  const save = useMutation({
    mutationFn: () => requestJson('/api/v1/account/profile', { method: 'PATCH', json: { displayName: name.trim() } }),
    onSuccess: async () => {
      await queryClient.invalidateQueries({ queryKey: queryKeys.session })
      onNext()
    },
  })
  const submit = (event: FormEvent<HTMLFormElement>) => {
    event.preventDefault()
    if (!name.trim() || save.isPending) return
    if (changed) save.mutate()
    else onNext()
  }
  return (
    <form className="aw-onboarding__form" onSubmit={submit}>
      <h2 className="aw-onboarding__title" id="onboarding-step-title">
        Your name
      </h2>
      <div className="aw-onboarding__me">
        <Avatar name={name.trim() || user.displayName} seed={user.actorId} size={56} />
        <TextField
          error={save.isError ? `Your name wasn’t saved. ${describeError(save.error).message}` : undefined}
          hint="People and agents see this beside what you write."
          id="onboarding-name"
          label="Name"
          maxLength={120}
          onChange={(event) => setName(event.target.value)}
          required
          value={name}
        />
      </div>
      <div className="aw-onboarding__actions">
        <Button busy={save.isPending} disabled={!name.trim()} type="submit" variant="primary">
          {changed ? 'Save and go on' : 'Next'}
        </Button>
        <Link className="aw-onboarding__aside" to={accountSettingsHref('profile')}>
          Add a picture
        </Link>
      </div>
    </form>
  )
}
