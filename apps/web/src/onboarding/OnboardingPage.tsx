import { lazy, Suspense, useState } from 'react'
import { useMutation, useQuery, useQueryClient } from '@tanstack/react-query'

import { here } from '../app/href'
import { toastError } from '../app/mutations'
import { useWorkspace } from '../app/workspace'
import { useAuthenticatedSession } from '../auth/session'
import { defaultWorkspace } from '../settings/workspaceChoice'
import { useShellPage } from '../shell/shellStore'
import { ButtonLink, EmptyState, ErrorState, ListSkeleton, PageHeader, SettingsSkeleton } from '../ui'
import {
  getOnboarding,
  onboardingKeys,
  updateOnboarding,
  type FirstAgent,
  type Onboarding,
  type OnboardingChange,
  type OnboardingStepId,
} from './api'
import { NameStep } from './NameStep'
import { StepPath } from './StepPath'
import { WhatNext } from './WhatNext'
import './onboarding.css'

// Each step's own pieces (setup messages, the chat) load when it shows.
const FirstAgentStep = lazy(() => import('./FirstAgentStep').then((module) => ({ default: module.FirstAgentStep })))
const SayHi = lazy(() => import('./SayHi').then((module) => ({ default: module.SayHi })))

/**
 * /welcome: the first run, in three steps: your name, your first agent, say
 * hi. The server ticks each one when it sees it done, wherever it was done.
 * Everything else a workspace can have waits in the app until it's wanted.
 */
export function OnboardingPage() {
  const session = useAuthenticatedSession()
  // The workspace in the address; the person's default only outside one.
  const workspace = useWorkspace() ?? defaultWorkspace(session)
  useShellPage({ mainClassName: 'aw-main--page' })
  return (
    <div className="aw-page aw-page--reading aw-onboarding">
      {workspace ? (
        <OnboardingFor key={workspace.id} organizationId={workspace.id} />
      ) : (
        <EmptyState icon="home" title="No workspace yet">
          Ask an owner to invite you to their workspace, or set one up from the command line.
        </EmptyState>
      )}
    </div>
  )
}

function OnboardingFor({ organizationId }: { organizationId: string }) {
  const onboarding = useQuery({
    queryKey: onboardingKeys.workspace(organizationId),
    queryFn: () => getOnboarding(organizationId),
    // An agent connects from another window, so the wait for one is watched closely.
    refetchInterval: (query) => (query.state.data?.complete ? false : query.state.data?.nextStep === 'agent' ? 3_000 : 10_000),
    refetchOnWindowFocus: true,
  })
  if (onboarding.isPending) return <SettingsSkeleton label="Loading setup" sections={1} />
  if (onboarding.isError) {
    return <ErrorState error={onboarding.error} onRetry={() => void onboarding.refetch()} title="Setup didn’t load" />
  }
  return <Path onboarding={onboarding.data} />
}

type Shown = OnboardingStepId | 'next'

function Path({ onboarding }: { onboarding: Onboarding }) {
  const queryClient = useQueryClient()
  // A step picked while still to do gives way to the next one once it's done.
  const [chosen, setChosen] = useState<{ id: OnboardingStepId; wasDone: boolean } | null>(null)
  // The one added here stays the one the path is about, even with another connected already.
  const [made, setMade] = useState<FirstAgent | null>(null)
  const agent = made && made.accountId !== onboarding.agent?.accountId ? made : onboarding.agent
  const isDone = (id: OnboardingStepId) => onboarding.steps.find((step) => step.id === id)?.done ?? false
  // Saying hi stays on screen once it's answered: the answer is the point.
  const rest: Shown = isDone('hello') ? 'hello' : 'next'
  const active: Shown = chosen && (chosen.wasDone || !isDone(chosen.id)) ? chosen.id : (onboarding.nextStep ?? rest)
  const goTo = (id: OnboardingStepId) => setChosen({ id, wasDone: isDone(id) })
  const change = useMutation({
    mutationFn: (input: OnboardingChange) => updateOnboarding(onboarding.organizationId, input),
    onSuccess: (updated) => {
      setChosen(null)
      queryClient.setQueryData(onboardingKeys.workspace(onboarding.organizationId), updated)
    },
    onError: (reason) => toastError('Setup didn’t save', reason),
  })
  const later = {
    busy: change.isPending,
    onLater: (step: 'agent' | 'hello') => change.mutate({ skip: step }),
  }

  return (
    <>
      <PageHeader
        actions={
          onboarding.complete ? (
            <ButtonLink to={here('/home')} variant={active === 'next' ? 'primary' : 'secondary'}>
              Go to Home
            </ButtonLink>
          ) : undefined
        }
        icon="home"
        title={
          onboarding.complete
            ? `${onboarding.organizationName} is ready`
            : onboarding.canManageWorkspace
              ? `Set up ${onboarding.organizationName}`
              : `Get started in ${onboarding.organizationName}`
        }
      />
      <StepPath active={active === 'next' ? null : active} onGoTo={goTo} steps={onboarding.steps} />
      <section aria-labelledby="onboarding-step-title" className="aw-onboarding__panel" data-part="setup-step">
        <Suspense fallback={<ListSkeleton avatars label="Loading this step" rows={3} />}>
          {active === 'name' ? (
            <NameStep onNext={() => (onboarding.nextStep ? goTo(onboarding.nextStep) : setChosen(null))} />
          ) : active === 'agent' ? (
            <FirstAgentStep agent={agent} later={later} onMade={setMade} onNext={() => goTo('hello')} onboarding={onboarding} />
          ) : active === 'hello' ? (
            agent ? (
              <SayHi agent={agent} done={isDone('hello')} key={agent.accountId} later={later} onboarding={onboarding} />
            ) : (
              <FirstAgentStep agent={agent} later={later} onMade={setMade} onNext={() => goTo('hello')} onboarding={onboarding} />
            )
          ) : (
            <WhatNext onAddAgent={() => goTo('agent')} onboarding={onboarding} titleId="onboarding-step-title" />
          )}
        </Suspense>
      </section>
      {active === 'hello' && isDone('hello') ? <WhatNext onboarding={onboarding} titleId="onboarding-next-title" /> : null}
    </>
  )
}
