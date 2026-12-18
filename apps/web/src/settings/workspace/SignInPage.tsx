import { useState } from 'react'
import { keepPreviousData, useMutation, useQuery, useQueryClient } from '@tanstack/react-query'

import { describeError } from '../../app/mutations'
import {
  offerLink,
  serverSignIn,
  signInKeys,
  unlinkFor,
  withdrawOffer,
  type ConfiguredProvider,
  type LinkedIdentity,
  type PersonSignIn,
} from '../../auth/signInApi'
import {
  Banner,
  Button,
  ConfirmDialog,
  DetailList,
  ErrorState,
  PageHeader,
  Row,
  RowList,
  Section,
  SelectField,
  SettingsSkeleton,
  StatusChip,
  TextField,
  formatFullDate,
  formatRelative,
  showToast,
} from '../../ui'
import type { SettingsPageProps } from '../types'

const LINKED_BY: Record<LinkedIdentity['linkedBy'], string> = {
  account_settings: 'linked in Account settings',
  verified_email: 'linked by verified email',
  sign_up: 'made the account',
  operator: 'linked by an operator',
  migrated: 'carried over',
}

const list = (values: string[]) => (values.length ? values.join(', ') : 'None')

function ProviderDetails({ provider }: { provider: ConfiguredProvider }) {
  return (
    <Section
      actions={provider.automatic ? <StatusChip tone="success">Starts by itself</StatusChip> : undefined}
      id={`sign-in-provider-${provider.id}`}
      title={provider.name}
    >
      <DetailList
        items={[
          { label: 'Id', value: <code>{provider.id}</code> },
          { label: 'Kind', value: provider.kind === 'oidc' ? 'OpenID Connect' : 'WorkOS' },
          { label: 'Issuer', value: <code>{provider.issuer}</code> },
          { label: 'New people', value: provider.allowSignup ? 'Get an account' : 'Need an account first' },
          { label: 'Links by verified email', value: provider.trustEmail ? 'Yes' : 'Only when offered here' },
          { label: 'Email domains', value: list(provider.emailDomains) },
          { label: 'Required claims', value: list(provider.require) },
          { label: 'Joins', value: list(provider.joins) },
          ...(provider.logoutAtProvider === null
            ? []
            : [{ label: 'Signing out', value: provider.logoutAtProvider ? 'Also signs out there' : 'Only here' }]),
        ]}
      />
    </Section>
  )
}

type Pending =
  | { kind: 'unlink'; person: PersonSignIn; identity: LinkedIdentity; name: string }
  | null

/**
 * Workspace › Sign-in: the server's ways in as configured (read-only: they
 * come from its configuration), and every person's linked identities, for
 * the server's operators. An operator can let one account link a provider by
 * its verified email, or unlink an identity.
 */
export default function SignInPage({ workspace }: SettingsPageProps) {
  const workspaceId = workspace?.id ?? ''
  const client = useQueryClient()
  const [missing, setMissing] = useState('')
  const [query, setQuery] = useState('')
  const [pending, setPending] = useState<Pending>(null)
  const [error, setError] = useState<string | null>(null)
  const view = useQuery({
    queryKey: signInKeys.server(workspaceId, missing, query),
    queryFn: () => serverSignIn(workspaceId, missing, query),
    enabled: Boolean(workspaceId),
    placeholderData: keepPreviousData,
  })
  const refresh = () => client.invalidateQueries({ queryKey: signInKeys.server(workspaceId, missing, query).slice(0, 2) })
  const offer = useMutation({
    mutationFn: ({ person, provider, withdraw }: { person: PersonSignIn; provider: ConfiguredProvider; withdraw: boolean }) =>
      withdraw ? withdrawOffer(workspaceId, person.userId, provider.id) : offerLink(workspaceId, person.userId, provider.id),
    onSuccess: async (_, { person, provider, withdraw }) => {
      setError(null)
      showToast({
        tone: 'success',
        title: withdraw ? 'Offer withdrawn' : `${person.displayName} can link ${provider.name}`,
        description: withdraw ? undefined : `Their next ${provider.name} sign-in with a verified email they have here links it. The offer stands for 7 days.`,
      })
      await refresh()
    },
    onError: (reason) => setError(describeError(reason).message),
  })
  const unlink = useMutation({
    mutationFn: ({ person, identity }: { person: PersonSignIn; identity: LinkedIdentity }) => unlinkFor(workspaceId, person.userId, identity.issuer),
    onSuccess: async () => {
      setError(null)
      setPending(null)
      showToast({ tone: 'success', title: 'Sign-in unlinked' })
      await refresh()
    },
    onError: (reason) => {
      setPending(null)
      setError(describeError(reason).message)
    },
  })
  if (!workspace) return null

  const providers = view.data?.providers ?? []
  const providerFor = (identity: LinkedIdentity) => providers.find((provider) => provider.id === identity.provider)

  return (
    <>
      <PageHeader icon="lock" title="Sign-in">
        The ways into this server and who has linked them. They come from the server’s configuration, so changing one is a
        change there.
      </PageHeader>
      {view.isPending ? (
        <SettingsSkeleton label="Loading sign-in" sections={2} />
      ) : view.isError ? (
        <ErrorState error={view.error} onRetry={() => void view.refetch()} title="Sign-in didn’t load" />
      ) : (
        <>
          <Section id="sign-in-password" title="Passwords">
            <p className="aw-quiet">
              {view.data.password ? 'People with a password can sign in with it.' : 'Passwords aren’t used to sign in on this server.'}
            </p>
          </Section>
          {providers.length === 0 ? (
            <Section id="sign-in-providers" title="Providers">
              <p className="aw-quiet">No sign-in providers are configured. The self-hosting guide’s sign-in page has examples.</p>
            </Section>
          ) : (
            providers.map((provider) => <ProviderDetails key={provider.id} provider={provider} />)
          )}
          <Section
            description="Everyone with an account on this server, with how each can sign in."
            id="sign-in-people"
            title="People"
          >
            {error && <Banner tone="danger">{error}</Banner>}
            <div className="aw-form__row">
              <TextField
                compact
                id="sign-in-people-search"
                label="Search"
                maxLength={120}
                onChange={(event) => setQuery(event.target.value)}
                placeholder="Name, username or email"
                value={query}
              />
              {providers.length > 0 ? (
                <SelectField compact id="sign-in-people-missing" label="Show" onChange={(event) => setMissing(event.target.value)} value={missing}>
                  <option value="">Everyone</option>
                  {providers.map((provider) => (
                    <option key={provider.id} value={provider.id}>
                      Not linked to {provider.name}
                    </option>
                  ))}
                </SelectField>
              ) : null}
            </div>
            {view.data.people.length === 0 ? (
              <p className="aw-quiet">{missing ? 'Everyone has linked it.' : 'Nobody matches.'}</p>
            ) : (
              <RowList label="People">
                {view.data.people.map((person) => {
                  const ways = [
                    ...(view.data.password && person.hasPassword ? ['Password'] : []),
                    ...person.identities.map((identity) => {
                      const provider = providerFor(identity)
                      const name = provider?.name ?? `${identity.providerId} (no longer used)`
                      return `${name}${identity.email ? ` as ${identity.email}` : ''}, ${LINKED_BY[identity.linkedBy]}${
                        identity.lastSignInAt ? `, last used ${formatRelative(identity.lastSignInAt)}` : ''
                      }`
                    }),
                  ]
                  const unlinked = providers.filter((provider) => !person.identities.some((identity) => identity.provider === provider.id))
                  return (
                    <Row
                      actions={
                        <>
                          {unlinked.map((provider) => {
                            const offered = person.offers.find((candidate) => candidate.issuer === provider.issuer)
                            if (!offered && person.verifiedEmails.length === 0) return null
                            return (
                              <Button
                                busy={offer.isPending && offer.variables?.person.userId === person.userId && offer.variables.provider.id === provider.id}
                                key={provider.id}
                                onClick={() => offer.mutate({ person, provider, withdraw: Boolean(offered) })}
                                size="sm"
                                title={
                                  offered
                                    ? `Offered until ${formatFullDate(offered.expiresAt)}`
                                    : `Lets ${person.displayName} link ${provider.name} by signing in with ${person.verifiedEmails.join(' or ')}`
                                }
                              >
                                {offered ? `Withdraw ${provider.name} offer` : `Offer ${provider.name} link`}
                              </Button>
                            )
                          })}
                          {person.identities.map((identity) => (
                            <Button
                              key={identity.issuer}
                              onClick={() =>
                                setPending({ kind: 'unlink', person, identity, name: providerFor(identity)?.name ?? identity.providerId })
                              }
                              size="sm"
                              variant="ghost"
                            >
                              Unlink {providerFor(identity)?.name ?? identity.providerId}
                            </Button>
                          ))}
                        </>
                      }
                      key={person.userId}
                      meta={ways.length ? ways.join(' · ') : 'No way to sign in'}
                      title={
                        <>
                          {person.displayName} <span className="aw-quiet">@{person.loginName}</span>
                          {person.status !== 'active' ? <StatusChip tone="muted">{person.status}</StatusChip> : null}
                        </>
                      }
                    />
                  )
                })}
              </RowList>
            )}
            {view.data.more ? <p className="aw-quiet">More people than shown. Search to narrow the list.</p> : null}
          </Section>
        </>
      )}
      <ConfirmDialog
        busy={unlink.isPending}
        confirmLabel="Unlink"
        onClose={() => setPending(null)}
        onConfirm={() => pending && unlink.mutate({ person: pending.person, identity: pending.identity })}
        open={pending !== null}
        title={pending ? `Unlink ${pending.name} from ${pending.person.displayName}?` : 'Unlink?'}
      >
        They can’t sign in with it until it’s linked again, and the sessions it started end now.
      </ConfirmDialog>
    </>
  )
}
