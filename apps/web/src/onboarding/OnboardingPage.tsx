import { here } from '../app/href'
import { useState } from 'react'
import { useQuery } from '@tanstack/react-query'

import { useAuthenticatedSession } from '../auth/session'
import { useProjects } from '../projects/hooks'
import { useWorkspace } from '../app/workspace'
import { defaultWorkspace } from '../settings/workspaceChoice'
import { useShellPage } from '../shell/shellStore'
import { ButtonLink, EmptyState, ErrorState, Icon, PageHeader, SettingsSkeleton } from '../ui'
import { getOnboarding, onboardingKeys, progressText, STEP_TITLES, type Onboarding, type OnboardingStepId } from './api'
import { HandOver, StepPanel } from './StepPanel'
import '../settings/settings.css'
import './onboarding.css'

/**
 * /welcome: the first-run path (P5). A new workspace goes from its name to
 * its first run here: each step shows just the settings it needs right in
 * the path, and ticks itself when the server sees it done, wherever it was
 * done.
 */
export function OnboardingPage() {
  const session = useAuthenticatedSession()
  // The workspace in the address; the person's default only outside one.
  const workspace = useWorkspace() ?? defaultWorkspace(session)
  useShellPage({ mainClassName: 'aw-main--page' })
  return (
    <div className="aw-page aw-onboarding">
      {workspace ? (
        <OnboardingFor organizationId={workspace.id} />
      ) : (
        <EmptyState icon="home" title="No workspace yet">
          Ask an owner to invite you to their workspace, or set one up from the command line.
        </EmptyState>
      )}
    </div>
  )
}

function OnboardingFor({ organizationId }: { organizationId: string }) {
  // Steps done elsewhere (a GitHub install, a sign-in in another tab) tick here soon after.
  const onboarding = useQuery({
    queryKey: onboardingKeys.workspace(organizationId),
    queryFn: () => getOnboarding(organizationId),
    refetchInterval: 10_000,
    refetchOnWindowFocus: true,
  })
  if (onboarding.isPending) return <SettingsSkeleton label="Loading setup" sections={2} />
  if (onboarding.isError) {
    return <ErrorState error={onboarding.error} onRetry={() => void onboarding.refetch()} title="Setup didn’t load" />
  }
  return <Path onboarding={onboarding.data} />
}

function Path({ onboarding }: { onboarding: Onboarding }) {
  const projects = useProjects()
  // A step picked while still to do gives way to the next one once it's done.
  const [chosen, setChosen] = useState<{ id: OnboardingStepId; wasDone: boolean } | null>(null)
  const isDone = (id: OnboardingStepId) => onboarding.steps.find((step) => step.id === id)?.done ?? false
  // Where this server starts no runs itself there is no launch step: the
  // path ends by handing over to the agent the person connected.
  const launches = onboarding.steps.some((step) => step.id === 'launch')
  const picked = chosen && (chosen.wasDone || !isDone(chosen.id)) ? chosen.id : null
  const active = picked ?? onboarding.nextStep ?? (launches ? 'launch' : null)
  const project = (projects.data?.projects ?? []).find((candidate) => candidate.id === onboarding.projectId) ?? null

  return (
    <>
      <PageHeader
        actions={
          onboarding.complete ? (
            <ButtonLink to={here('/home')} variant="primary">
              Go to Home
            </ButtonLink>
          ) : (
            <ButtonLink title="Setup waits on Home until it’s done" to={here('/home')}>
              Finish later
            </ButtonLink>
          )
        }
        icon="home"
        title={
          onboarding.complete
            ? `${onboarding.organizationName} is set up`
            : onboarding.canManageWorkspace
              ? `Set up ${onboarding.organizationName}`
              : `Get started in ${onboarding.organizationName}`
        }
      >
        {onboarding.complete
          ? launches
            ? 'Everything’s in place. Start agents from any task’s page.'
            : 'Everything’s in place.'
          : `${progressText(onboarding)}.`}
      </PageHeader>
      <div className="aw-onboarding__layout">
        <nav aria-label="Setup steps" className="aw-onboarding__steps">
          <ol>
            {onboarding.steps.map((step, index) => {
              const state = step.done ? 'done' : step.skipped ? 'skipped' : step.id === onboarding.nextStep ? 'next' : 'todo'
              return (
                <li key={step.id}>
                  <button
                    aria-current={step.id === active ? 'step' : undefined}
                    className={`aw-onboarding__step is-${state}`}
                    onClick={() => setChosen({ id: step.id, wasDone: step.done })}
                    type="button"
                  >
                    <span aria-hidden="true" className="aw-onboarding__mark">
                      {step.done ? <Icon name="check" size={14} /> : index + 1}
                    </span>
                    <span className="aw-onboarding__steptitle">{STEP_TITLES[step.id]}</span>
                    <span className="aw-sr-only">
                      {step.done ? ', done' : step.skipped ? ', skipped' : step.optional ? ', optional' : ''}
                    </span>
                    {step.optional && !step.done ? <span className="aw-onboarding__optional">Optional</span> : null}
                  </button>
                </li>
              )
            })}
          </ol>
        </nav>
        <section aria-labelledby="onboarding-step-title" className="aw-onboarding__panel">
          {active ? (
            <StepPanel
              onGoTo={(id) => setChosen({ id, wasDone: isDone(id) })}
              onboarding={onboarding}
              project={project}
              projects={projects.data?.projects ?? []}
              step={active}
            />
          ) : (
            <HandOver project={project} />
          )}
        </section>
      </div>
    </>
  )
}
