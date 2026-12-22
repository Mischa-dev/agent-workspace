import { requestJson } from '../api/client'

// The first-run path (P5). Each step is read on the server from what exists,
// so doing a step anywhere in the app ticks it here.

export type OnboardingStepId = 'name' | 'agent' | 'hello'

export type OnboardingStep = { id: OnboardingStepId; done: boolean; skipped: boolean; optional: boolean }

/** The agent the path is about: the one that answered you, else one that's connected, else the newest. */
export type FirstAgent = {
  accountId: string
  name: string
  handle: string
  /** The ready-made teammate it was made as. */
  teammate: string | null
  connected: boolean
  /** Your DM with it, once there is one. */
  conversationId: string | null
}

export type Onboarding = {
  organizationId: string
  organizationName: string
  steps: OnboardingStep[]
  nextStep: OnboardingStepId | null
  complete: boolean
  dismissed: boolean
  agent: FirstAgent | null
  canAddAgents: boolean
  canManageWorkspace: boolean
}

export type OnboardingChange = {
  skip?: 'agent' | 'hello'
  unskip?: 'agent' | 'hello'
  dismissed?: boolean
}

export const onboardingKeys = {
  root: ['onboarding'] as const,
  workspace: (organizationId: string) => ['onboarding', organizationId] as const,
  /** The first words with the agent; every conversation's when none is named. */
  hello: (organizationId: string, conversationId?: string | null) =>
    ['onboarding', organizationId, 'hello', ...(conversationId === undefined ? [] : [conversationId])] as const,
}

const path = (organizationId: string) => `/api/v1/organizations/${encodeURIComponent(organizationId)}/onboarding`

export const getOnboarding = (organizationId: string) => requestJson<Onboarding>(path(organizationId))

export const updateOnboarding = (organizationId: string, change: OnboardingChange) =>
  requestJson<Onboarding>(path(organizationId), { method: 'PUT', json: change })

export const STEP_TITLES: Record<OnboardingStepId, string> = {
  name: 'Your name',
  agent: 'Your first agent',
  hello: 'Say hi',
}

/** "1 of 3 done", counting steps left for later as out of the way. */
export function progressText(onboarding: Pick<Onboarding, 'steps'>) {
  const counted = onboarding.steps.filter((step) => !step.skipped)
  const done = counted.filter((step) => step.done).length
  return `${done} of ${counted.length} done`
}
