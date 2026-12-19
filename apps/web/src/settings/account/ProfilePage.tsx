import { useState, type FormEvent } from 'react'
import { useMutation, useQuery, useQueryClient } from '@tanstack/react-query'

import { can } from '../../auth/can'
import { requestJson } from '../../api/client'
import { queryKeys } from '../../api/queryKeys'
import { describeError } from '../../app/mutations'
import { accountKeys } from './api'
import { Avatar, Banner, Button, PageHeader, Section, TextField, showToast } from '../../ui'
import type { SettingsPageProps } from '../types'
import { EmailSection } from './EmailSection'
import { SignInSection } from './SignInSection'
import { ProfileSection } from '../../profiles/ProfileSection'
import '../../styles/pages.css'

/** Account › Profile: your name, about you (title, pronouns, time zone, picture), your email address, your GitHub username and how you sign in. */
export default function ProfilePage({ session, workspace }: SettingsPageProps) {
  const client = useQueryClient()
  const [name, setName] = useState(session.user.displayName)
  const [error, setError] = useState<string | null>(null)
  const profile = useQuery({
    queryKey: accountKeys.profile,
    queryFn: () => requestJson<{ githubLogin?: string | null }>('/api/v1/account/profile'),
  })
  const [githubDraft, setGithubDraft] = useState<string | null>(null)
  const githubLogin = githubDraft ?? profile.data?.githubLogin ?? ''
  const saveGithub = useMutation({
    mutationFn: () => requestJson('/api/v1/account/profile', { method: 'PATCH', json: { githubLogin: githubLogin.trim() } }),
    onSuccess: async () => {
      setError(null)
      setGithubDraft(null)
      showToast({ tone: 'success', title: githubLogin.trim() ? 'GitHub username saved' : 'GitHub username removed' })
      await client.invalidateQueries({ queryKey: accountKeys.profile })
    },
    onError: (reason) => setError(`Your GitHub username wasn’t saved. ${describeError(reason).message}`),
  })
  const save = useMutation({
    mutationFn: () => requestJson('/api/v1/account/profile', { method: 'PATCH', json: { displayName: name.trim() } }),
    onSuccess: async () => {
      setError(null)
      showToast({ tone: 'success', title: 'Display name saved' })
      await client.invalidateQueries({ queryKey: queryKeys.session })
    },
    onError: (reason) => setError(`Your display name wasn’t saved. ${describeError(reason).message}`),
  })
  const submit = (event: FormEvent) => {
    event.preventDefault()
    save.mutate()
  }

  return (
    <>
      <PageHeader
        mark={<Avatar name={session.user.displayName} seed={session.user.actorId} size={40} />}
        title="Profile"
      >
        Your identity stays with you across workspaces and projects.
      </PageHeader>
      {error && <Banner tone="danger">{error}</Banner>}
      <Section id="profile-heading" title="Name">
        <form className="aw-inline-form" onSubmit={submit}>
          <TextField id="account-username" label="Username" mono readOnly value={session.user.loginName} />
          <TextField
            id="account-name"
            label="Display name"
            maxLength={120}
            onChange={(event) => setName(event.target.value)}
            required
            value={name}
          />
          <Button busy={save.isPending} disabled={!name.trim() || name.trim() === session.user.displayName} type="submit" variant="primary">
            Save
          </Button>
        </form>
      </Section>
      <ProfileSection name={session.user.displayName} />
      <EmailSection canSetUpEmail={can(workspace, 'settings.manage')} />
      <Section
        description="Used only to find pull requests that ask for your review."
        id="github-username-heading"
        title="GitHub username"
      >
        <form className="aw-inline-form" onSubmit={(event) => { event.preventDefault(); saveGithub.mutate() }}>
          <TextField
            id="account-github"
            label="GitHub username"
            maxLength={39}
            onChange={(event) => setGithubDraft(event.target.value)}
            value={githubLogin}
          />
          <Button
            busy={saveGithub.isPending}
            disabled={profile.isPending || githubLogin.trim() === (profile.data?.githubLogin ?? '')}
            type="submit"
            variant="primary"
          >
            Save
          </Button>
        </form>
      </Section>
      <SignInSection />
    </>
  )
}
