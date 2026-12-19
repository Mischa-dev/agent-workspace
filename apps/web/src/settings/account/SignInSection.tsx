import { useEffect, useState } from 'react'
import { useMutation, useQuery, useQueryClient } from '@tanstack/react-query'
import { useSearchParams } from 'react-router-dom'

import { origins } from '../../api/client'
import { offersSignIn } from '../../app/clientConfig'
import { describeError } from '../../app/mutations'
import { accountSignIn, linkProvider, signInKeys, unlinkIdentity, type LinkedIdentity, type ProviderView } from '../../auth/signInApi'
import { Banner, Button, ConfirmDialog, Row, RowList, Section, SettingsSkeleton, describeLoadError, showToast } from '../../ui'

/** Why a link from a provider didn't go through, as it came back in the address. */
function linkFailure(reason: string | null) {
  switch (reason) {
    case null:
      return null
    case 'linked_elsewhere':
      return 'That sign-in is already linked to a different account here, so it can’t be linked to this one.'
    case 'not_allowed':
      return 'That sign-in isn’t allowed on this server. Ask whoever runs it for access.'
    default:
      return 'The sign-in didn’t link. Try again.'
  }
}

function linkedDetail(identity: LinkedIdentity) {
  const who = identity.email ? `Linked as ${identity.email}` : 'Linked'
  const used = identity.lastSignInAt ? `, last used ${new Date(identity.lastSignInAt).toLocaleDateString()}` : ''
  return `${who}${used}`
}

function Mark({ provider }: { provider: ProviderView }) {
  return provider.icon ? <img alt="" className="aw-signin__icon" height={20} src={provider.icon} width={20} /> : null
}

/** Account › Profile › Sign-in: every way into this account, linked or not. */
export function SignInSection() {
  const client = useQueryClient()
  const [parameters, setParameters] = useSearchParams()
  // Read once, then taken out of the address so a reload doesn't show it again.
  const [linkError] = useState(() => linkFailure(parameters.get('oidcError') ?? parameters.get('workosError')))
  useEffect(() => {
    if (!parameters.has('workosError') && !parameters.has('oidcError')) return
    const next = new URLSearchParams(parameters)
    next.delete('workosError')
    next.delete('oidcError')
    setParameters(next, { replace: true })
  }, [parameters, setParameters])
  const [error, setError] = useState<string | null>(null)
  const [unlinking, setUnlinking] = useState<{ issuer: string; name: string } | null>(null)
  const mine = useQuery({ queryKey: signInKeys.mine, queryFn: accountSignIn })
  const link = useMutation({
    mutationFn: ({ provider, method }: { provider: string; method?: 'GoogleOAuth' }) => linkProvider(provider, method),
    onError: () => setError('The sign-in didn’t open. Try again.'),
  })
  const unlink = useMutation({
    mutationFn: unlinkIdentity,
    onSuccess: async () => {
      setError(null)
      setUnlinking(null)
      showToast({ tone: 'success', title: 'Sign-in unlinked' })
      await client.invalidateQueries({ queryKey: signInKeys.mine })
    },
    onError: (reason) => {
      setUnlinking(null)
      setError(`That sign-in wasn’t unlinked. ${describeError(reason).message}`)
    },
  })

  if (mine.isPending) return <SettingsSkeleton label="Loading sign-in settings" sections={1} />
  if (mine.isError) {
    return (
      <Section id="sign-in-heading" title="Sign-in">
        <Banner onRetry={() => void mine.refetch()} title="Sign-in settings didn’t load." tone="danger">
          {describeLoadError(mine.error)}
        </Banner>
      </Section>
    )
  }
  const data = mine.data
  const usable = data.identities.filter((identity) => identity.provider !== null).length + (data.passwordOffered && data.hasPassword ? 1 : 0)
  const removed = data.identities.filter((identity) => identity.provider === null)
  // The callback comes back to Profile on the API origin; a separate API may serve no web app.
  const linkable = (provider: ProviderView) => provider.kind !== 'oidc' || !origins.api
  const google = offersSignIn('google')

  return (
    <Section
      description="Every way into this account. Link another one to keep your projects, conversations and username when you sign in with it."
      id="sign-in-heading"
      title="Sign-in"
    >
      {linkError && <Banner tone="danger">{linkError}</Banner>}
      {error && <Banner tone="danger">{error}</Banner>}
      <RowList label="Ways to sign in">
        {data.passwordOffered ? (
          <Row
            meta={data.hasPassword ? 'Set. Change it under Security.' : 'Not set. Set one under Security.'}
            title="Password"
          />
        ) : null}
        {data.providers.map((provider) => {
          const identity = data.identities.find((candidate) => candidate.provider === provider.id)
          const only = identity !== undefined && usable <= 1
          return (
            <Row
              actions={
                identity ? (
                  <Button
                    disabled={only || unlink.isPending}
                    onClick={() => setUnlinking({ issuer: identity.issuer, name: provider.name })}
                    size="sm"
                    title={only ? 'Your only way to sign in. Link another one first.' : undefined}
                  >
                    Unlink
                  </Button>
                ) : linkable(provider) ? (
                  <>
                    {provider.kind === 'workos' && google ? (
                      <Button busy={link.isPending && link.variables?.method === 'GoogleOAuth'} onClick={() => link.mutate({ provider: provider.id, method: 'GoogleOAuth' })} size="sm">
                        Link Google
                      </Button>
                    ) : null}
                    <Button busy={link.isPending && link.variables?.provider === provider.id && !link.variables.method} onClick={() => link.mutate({ provider: provider.id })} size="sm">
                      Link
                    </Button>
                  </>
                ) : null
              }
              key={provider.id}
              leading={provider.icon ? <Mark provider={provider} /> : undefined}
              meta={identity ? linkedDetail(identity) : 'Not linked'}
              title={provider.name}
            />
          )
        })}
        {removed.map((identity) => (
          <Row
            actions={
              <Button disabled={usable < 1 || unlink.isPending} onClick={() => setUnlinking({ issuer: identity.issuer, name: 'this sign-in' })} size="sm">
                Unlink
              </Button>
            }
            key={identity.issuer}
            meta={`No longer used on this server (${identity.issuer})`}
            title={identity.email ?? identity.providerId}
          />
        ))}
      </RowList>
      {data.providers.length === 0 && !data.passwordOffered ? <p className="aw-quiet">This server lists no ways to sign in.</p> : null}
      <ConfirmDialog
        busy={unlink.isPending}
        confirmLabel="Unlink"
        onClose={() => setUnlinking(null)}
        onConfirm={() => unlinking && unlink.mutate(unlinking.issuer)}
        open={unlinking !== null}
        title={`Unlink ${unlinking?.name ?? 'sign-in'}?`}
      >
        You won’t be able to sign in with it until you link it again, and the sessions it started end.
      </ConfirmDialog>
    </Section>
  )
}
