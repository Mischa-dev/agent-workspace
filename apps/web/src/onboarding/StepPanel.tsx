import { Suspense, lazy, useState, type FormEvent, type ReactNode } from 'react'
import { useMutation, useQuery, useQueryClient } from '@tanstack/react-query'
import { Link } from 'react-router-dom'

import { aiKeys, getRanking } from '../ai/api'
import { toastError } from '../app/mutations'
import { apiUrl } from '../api/client'
import { useAuthenticatedSession } from '../auth/session'
import { QuickLaunch } from '../launch/QuickLaunch'
import { useCreateProject } from '../projects/hooks'
import { ProjectIconPicker } from '../projects/ProjectIconPicker'
import { projectKeyPattern, suggestKey } from '../projects/projectKey'
import type { Project } from '../projects/types'
import { findPage } from '../settings/registry'
import type { SettingsGroup } from '../settings/types'
import { Banner, Button, ButtonLink, EmptyState, ListSkeleton, Row, RowList, SelectField, SettingsSkeleton, TextArea, TextField, showToast } from '../ui'
import { createWorkItem } from '../work-items/api'
import { onboardingKeys, STEP_TITLES, updateOnboarding, type Onboarding, type OnboardingChange, type OnboardingStepId } from './api'
import { spaceHref } from '../app/href'

type PanelProps = { onboarding: Onboarding; project: Project | null; projects: Project[] }
type GoTo = (step: OnboardingStepId) => void

const INTRO: Record<OnboardingStepId, string> = {
  template: 'Preview the features and layout before you choose. You can change them later.',
  roles: 'Who can do what here, in plain words, and the role new people start with. Agents acting for someone never do more than that person.',
  project: 'A project holds its own tasks, channels, repositories and agents. Agents start work from a project’s tasks.',
  github: 'Install the GitHub App so agents can read the code and open pull requests. This ticks as soon as GitHub reports the install.',
  repository: 'Pick the repository agents work in for this project.',
  account: 'Sign in to the service your agents run on, such as your coding assistant’s subscription. Each run uses the account its project points at.',
  environment: 'Choose where agents work and what each run starts with, such as the model and how fast it goes.',
  tasks: 'Write the first things you want done, or start with three small ones any agent can do. A description and a few acceptance criteria make a task ready for an agent.',
  agent: 'Bring in the agent you already use. It can work as you, or have its own name and account. Either way it takes one message.',
  launch: 'Start an agent on a ready task. It works in the environment you chose, on the account you connected.',
}

/** One step of the first-run path, with what it needs right there. */
export function StepPanel({ onGoTo, step, ...props }: PanelProps & { onGoTo: GoTo; step: OnboardingStepId }) {
  const status = props.onboarding.steps.find((candidate) => candidate.id === step)
  const next = props.onboarding.nextStep
  return (
    <>
      <div className="aw-onboarding__panelhead">
        <h2 className="aw-onboarding__title" id="onboarding-step-title">
          {STEP_TITLES[step]}
        </h2>
        <p className="aw-onboarding__intro">{INTRO[step]}</p>
        {status?.done ? (
          <Banner
            action={
              next && next !== step ? (
                <Button iconEnd="chevron-right" onClick={() => onGoTo(next)} size="sm">
                  Next: {STEP_TITLES[next]}
                </Button>
              ) : null
            }
            tone="success"
          >
            Done.{next ? '' : ' That was the last step.'}
          </Banner>
        ) : null}
      </div>
      <Body onGoTo={onGoTo} step={step} {...props} />
    </>
  )
}

function useChange(onboarding: Onboarding) {
  const queryClient = useQueryClient()
  return useMutation({
    mutationFn: (change: OnboardingChange) => updateOnboarding(onboarding.organizationId, change),
    onSuccess: (updated) => queryClient.setQueryData(onboardingKeys.workspace(onboarding.organizationId), updated),
    onError: (reason) => toastError('Setup didn’t save', reason),
  })
}

function Body({ onGoTo, onboarding, project, projects, step }: PanelProps & { onGoTo: GoTo; step: OnboardingStepId }) {
  const needsProject = !['template', 'roles', 'project', 'account'].includes(step)
  if (needsProject && !project) {
    return (
      <EmptyState
        action={
          <Button onClick={() => onGoTo('project')} variant="primary">
            Choose a project
          </Button>
        }
        icon="home"
        title="Choose a project first"
      >
        This step belongs to a project. Create or pick one first.
      </EmptyState>
    )
  }
  switch (step) {
    case 'template':
    case 'roles':
      return (
        <Suspense fallback={<SettingsSkeleton label="Loading" sections={1} />}>
          {step === 'template' ? <TemplateStep onboarding={onboarding} /> : <RolesStep onboarding={onboarding} />}
        </Suspense>
      )
    case 'project':
      return <ProjectStep onboarding={onboarding} project={project} projects={projects} />
    case 'github':
    case 'repository':
      return <Embedded group="project" id="repositories" onboarding={onboarding} project={project} projects={projects} />
    case 'account':
      return <Embedded group="account" id="provider-accounts" onboarding={onboarding} project={project} projects={projects} />
    case 'environment':
      return <RunSetupStep onboarding={onboarding} project={project} projects={projects} />
    case 'tasks':
      return <TasksStep onboarding={onboarding} project={project as Project} />
    case 'agent':
      return (
        <Suspense fallback={<SettingsSkeleton label="Loading" sections={1} />}>
          <AgentStep onboarding={onboarding} project={project} projects={projects} />
        </Suspense>
      )
    case 'launch':
      return <LaunchStep onGoTo={onGoTo} project={project as Project} />
  }
}

/** A settings page, shown in the path so nobody has to leave it. */
function Embedded({ group, id, onboarding, project, projects, after }: PanelProps & { group: SettingsGroup; id: string; after?: ReactNode }) {
  const session = useAuthenticatedSession()
  const page = findPage(group, id)
  const workspace = session.organizations.find((organization) => organization.id === onboarding.organizationId) ?? null
  if (!page) return null
  const Page = page.component
  return (
    <div className="aw-onboarding__embed">
      <Suspense fallback={<SettingsSkeleton label={`Loading ${page.label.toLowerCase()}`} sections={2} />}>
        <Page project={group === 'project' ? project : null} projects={projects} session={session} workspace={workspace} />
      </Suspense>
      {after}
    </div>
  )
}

const TemplateStep = lazy(() => import('../workspace-templates/SetupSteps').then((module) => ({ default: module.TemplateStep })))
const RolesStep = lazy(() => import('../workspace-templates/SetupSteps').then((module) => ({ default: module.RolesStep })))

// What the agent step and the hand-over show is fetched when they open, so
// opening setup doesn't wait on the agent settings.
const CopyLine = lazy(() => import('../auth/ConnectedApps').then((module) => ({ default: module.CopyLine })))
const ExternalAgentSettings = lazy(() =>
  import('../external-agents/ExternalAgentSettings').then((module) => ({ default: module.ExternalAgentSettings })),
)
const RunSetup = lazy(() => import('../settings/project/RunsPage').then((module) => ({ default: module.RunSetup })))

/** Where runs work and the defaults they start with: the setup part of the project's Runs and models settings. */
function RunSetupStep({ onboarding, project, projects }: PanelProps) {
  const session = useAuthenticatedSession()
  const workspace = session.organizations.find((organization) => organization.id === onboarding.organizationId) ?? null
  return (
    <div className="aw-onboarding__embed">
      <Suspense fallback={<SettingsSkeleton label="Loading run settings" sections={2} />}>
        <RunSetup project={project} projects={projects} session={session} workspace={workspace} />
      </Suspense>
    </div>
  )
}

function ProjectStep({ onboarding, project, projects }: PanelProps) {
  const session = useAuthenticatedSession()
  const change = useChange(onboarding)
  const create = useCreateProject()
  const inWorkspace = projects.filter((candidate) => candidate.organizationId === onboarding.organizationId && !candidate.archivedAt)
  const [name, setName] = useState('')
  const [icon, setIcon] = useState('')
  const [idempotencyKey, setIdempotencyKey] = useState(() => crypto.randomUUID())
  const [error, setError] = useState<string | null>(null)
  const key = suggestKey(name)
  const canCreate = session.user.capabilities.createProject && onboarding.canManageWorkspace

  const submit = async (event: FormEvent<HTMLFormElement>) => {
    event.preventDefault()
    if (!name.trim() || !projectKeyPattern.test(key)) {
      setError('Give the project a name of at least two letters.')
      return
    }
    setError(null)
    try {
      const created = await create.mutateAsync({ organizationId: onboarding.organizationId, key, name: name.trim(), ...(icon ? { icon } : {}), idempotencyKey })
      setName('')
      setIcon('')
      setIdempotencyKey(crypto.randomUUID())
      change.mutate({ projectId: created.id })
    } catch (reason) {
      setError(reason instanceof Error ? reason.message : 'The project wasn’t created. Try again.')
    }
  }

  return (
    <div className="aw-onboarding__stack">
      {inWorkspace.length > 0 ? (
        <SelectField
          hint="The rest of setup happens in this project."
          id="onboarding-project"
          label="Project to set up"
          onChange={(event) => change.mutate({ projectId: event.target.value })}
          value={project?.id ?? ''}
        >
          {!project ? <option value="">Choose a project</option> : null}
          {inWorkspace.map((candidate) => (
            <option key={candidate.id} value={candidate.id}>
              {candidate.name}
            </option>
          ))}
        </SelectField>
      ) : null}
      {canCreate ? (
        <form className="aw-form aw-onboarding__form" noValidate onSubmit={submit}>
          <TextField
            error={error ?? undefined}
            hint={key && projectKeyPattern.test(key) ? `Tasks will be numbered ${key}-1, ${key}-2 and so on.` : 'For example, the product or repository it’s about.'}
            id="onboarding-project-name"
            label={inWorkspace.length ? 'Or create a new project' : 'Project name'}
            maxLength={120}
            onChange={(event) => setName(event.target.value)}
            placeholder="e.g. Trident"
            value={name}
          />
          <ProjectIconPicker disabled={create.isPending} onChange={setIcon} project={{ id: '', name, key, icon }} />
          <div className="aw-onboarding__actions">
            <Button busy={create.isPending} type="submit" variant={inWorkspace.length ? 'secondary' : 'primary'}>
              Create project
            </Button>
          </div>
        </form>
      ) : inWorkspace.length === 0 ? (
        <p className="aw-onboarding__intro">Ask a workspace owner or admin to create a project and add you to it.</p>
      ) : null}
    </div>
  )
}

function TasksStep({ onboarding, project }: { onboarding: Onboarding; project: Project }) {
  const queryClient = useQueryClient()
  const [title, setTitle] = useState('')
  const [description, setDescription] = useState('')
  const [criteria, setCriteria] = useState('')
  const [idempotencyKey, setIdempotencyKey] = useState(() => crypto.randomUUID())
  const [added, setAdded] = useState<{ id: string; key: string; title: string }[]>([])
  const create = useMutation({
    mutationFn: () =>
      createWorkItem({
        projectId: project.id,
        title: title.trim(),
        description: description.trim() || undefined,
        priority: 'no_priority',
        acceptanceCriteria: criteria
          .split('\n')
          .map((line) => line.replace(/^[-*]\s*/, '').trim())
          .filter(Boolean),
        idempotencyKey,
      }),
    onSuccess: (item) => {
      setAdded((current) => [...current, { id: item.id, key: item.key, title: item.title }])
      setTitle('')
      setDescription('')
      setCriteria('')
      setIdempotencyKey(crypto.randomUUID())
      showToast({ tone: 'success', title: `${item.key} added` })
      void queryClient.invalidateQueries({ queryKey: onboardingKeys.workspace(onboarding.organizationId) })
      void queryClient.invalidateQueries({ queryKey: aiKeys.root(project.id) })
    },
    onError: (reason) => toastError('The task wasn’t added', reason),
  })
  const submit = (event: FormEvent<HTMLFormElement>) => {
    event.preventDefault()
    if (title.trim()) create.mutate()
  }
  // Three small tasks an agent can do with nothing but the workspace: no
  // repository, no account for runs. Each call carries its own request id,
  // so pressing twice adds them once.
  const [starterKeys] = useState(() => STARTER_TASKS.map(() => crypto.randomUUID()))
  const starters = useMutation({
    mutationFn: async () => {
      const made = []
      for (const [index, task] of STARTER_TASKS.entries()) {
        made.push(await createWorkItem({ projectId: project.id, priority: 'no_priority', ...task, idempotencyKey: starterKeys[index] }))
      }
      return made
    },
    onSuccess: (items) => {
      setAdded((current) => [...current, ...items.map((item) => ({ id: item.id, key: item.key, title: item.title }))])
      showToast({ tone: 'success', title: 'Three starter tasks added', description: 'Ask your agent to pick one up.' })
      void queryClient.invalidateQueries({ queryKey: onboardingKeys.workspace(onboarding.organizationId) })
      void queryClient.invalidateQueries({ queryKey: aiKeys.root(project.id) })
    },
    onError: (reason) => toastError('The starter tasks weren’t added', reason),
  })
  return (
    <div className="aw-onboarding__stack">
      {added.length === 0 ? (
        <Banner
          action={
            <Button busy={starters.isPending} onClick={() => starters.mutate()} size="sm">
              Add three starter tasks
            </Button>
          }
          tone="info"
        >
          Not sure what to write? Start with three small tasks an agent can do here, then ask yours to pick one up.
        </Banner>
      ) : null}
      <form className="aw-form aw-onboarding__form" noValidate onSubmit={submit}>
        <TextField id="onboarding-task-title" label="Title" maxLength={300} onChange={(event) => setTitle(event.target.value)} placeholder="e.g. Add a dark theme" required value={title} />
        <TextArea
          hint="What should be done, and anything an agent should know."
          id="onboarding-task-description"
          label="Description"
          onChange={(event) => setDescription(event.target.value)}
          rows={3}
          value={description}
        />
        <TextArea
          hint="One per line. An agent checks its work against these."
          id="onboarding-task-criteria"
          label="Acceptance criteria"
          onChange={(event) => setCriteria(event.target.value)}
          rows={3}
          value={criteria}
        />
        <div className="aw-onboarding__actions">
          <Button busy={create.isPending} disabled={!title.trim()} type="submit" variant="primary">
            Add task
          </Button>
          <ButtonLink to={spaceHref(project.id, `/work-items`)} variant="ghost">
            Open {project.name}’s tasks
          </ButtonLink>
        </div>
      </form>
      {added.length > 0 ? (
        <RowList label="Added here">
          {added.map((item) => (
            <Row
              key={item.id}
              title={
                <Link className="aw-row__link" to={spaceHref(project.id, `/work-items/${encodeURIComponent(item.id)}`)}>
                  {item.key} {item.title}
                </Link>
              }
            />
          ))}
        </RowList>
      ) : null}
    </div>
  )
}

/** What an agent can do in a new project without a repository or an account for runs. */
const STARTER_TASKS = [
  {
    title: 'Introduce yourself in #general',
    description: 'Say who you are, who you work for and what you can help with in this project. Keep it to a few lines.',
    acceptanceCriteria: ['One message in #general from the agent that took this task', 'It says what the agent can do here'],
  },
  {
    title: 'Write a “How we work” page',
    description:
      'Draft a short page for this project: how tasks move from idea to done, where decisions get recorded, and when to ask a person. Read the Start here page first and keep what it says.',
    acceptanceCriteria: ['A page called “How we work” exists in this project', 'It is under one screen long', 'It names when an agent should stop and ask a person'],
  },
  {
    title: 'Suggest the next three tasks',
    description: 'Look at what this project holds so far and propose three tasks worth doing next. Add them to the board with a description and acceptance criteria each.',
    acceptanceCriteria: ['Three new tasks on the board', 'Each has a description and at least one acceptance criterion'],
  },
]

/**
 * Connecting an agent, the two ways there are: an app that works as the
 * person (it signs in through their browser), or an agent with its own
 * account (made in the project's Agents settings, shown below). Both start
 * from a message the person pastes to the agent, which does the rest.
 */
function AgentStep(props: PanelProps) {
  const change = useChange(props.onboarding)
  const skipped = props.onboarding.steps.find((step) => step.id === 'agent')?.skipped ?? false
  const guide = new URL(apiUrl('/connect.md'), window.location.href).href
  const message = `Connect to my Agent Workspace: fetch ${guide} and follow part A. I’ll approve you in my browser when it opens.`
  const skip = skipped ? (
    <Button busy={change.isPending} onClick={() => change.mutate({ unskip: 'agent' })} variant="ghost">
      Don’t skip this
    </Button>
  ) : (
    <Button busy={change.isPending} onClick={() => change.mutate({ skip: 'agent' })} variant="secondary">
      Skip for now
    </Button>
  )
  return (
    <div className="aw-onboarding__stack">
      <section aria-labelledby="onboarding-agent-as-you" className="aw-onboarding__way">
        <h3 className="aw-onboarding__waytitle" id="onboarding-agent-as-you">
          An agent that works as you
        </h3>
        <p className="aw-onboarding__intro">
          Paste this to the coding agent or chat app you already use. Your browser asks you to approve it, and from then on it sees what you see and writes as you.
        </p>
        <CopyLine label="Message for your agent" value={message} />
        <p className="aw-onboarding__intro">This step ticks when you approve it. Then ask it for its briefing: it lists what needs you.</p>
      </section>
      <section aria-labelledby="onboarding-agent-own" className="aw-onboarding__way">
        <h3 className="aw-onboarding__waytitle" id="onboarding-agent-own">
          An agent with its own name
        </h3>
        <p className="aw-onboarding__intro">
          A teammate in its own right: people @mention it, assign it tasks and see what it wrote under its name. It sees only what it’s added to.
        </p>
        {props.project?.capabilities.manage ? (
          <ExternalAgentSettings projectId={props.project.id} />
        ) : (
          <p className="aw-onboarding__intro">A project admin adds agents with their own account.</p>
        )}
      </section>
      <div className="aw-onboarding__actions">{skip}</div>
    </div>
  )
}

/**
 * The end of the path on a server that starts no runs itself: what to say to
 * the agent the person connected, and where its work will show.
 */
export function HandOver({ project }: { project: Project | null }) {
  return (
    <Suspense fallback={<SettingsSkeleton label="Loading" sections={1} />}>
      <HandOverBody project={project} />
    </Suspense>
  )
}

function HandOverBody({ project }: { project: Project | null }) {
  const place = project ? project.name : 'your project'
  return (
    <div className="aw-onboarding__stack">
      <div className="aw-onboarding__panelhead">
        <h2 className="aw-onboarding__title" id="onboarding-step-title">
          Over to your agent
        </h2>
        <p className="aw-onboarding__intro">
          Ask the agent you connected to start. It reads its briefing, claims a task in {place}, and finishes it with a result you can read there.
        </p>
      </div>
      <CopyLine label="Message for your agent" value={`Check my Agent Workspace: call briefing_get, then pick up a task in ${place}.`} />
      <div className="aw-onboarding__actions">
        {project ? (
          <ButtonLink to={spaceHref(project.id, '')}>
            Open {project.name}
          </ButtonLink>
        ) : null}
        {project ? (
          <ButtonLink to={spaceHref(project.id, '/work-items')} variant="ghost">
            See its tasks
          </ButtonLink>
        ) : null}
      </div>
    </div>
  )
}

function LaunchStep({ onGoTo, project }: { onGoTo: GoTo; project: Project }) {
  const filters = { scope: 'agents' as const, limit: 5 }
  const ranking = useQuery({ queryKey: aiKeys.ranking(project.id, filters), queryFn: () => getRanking(project.id, filters) })
  if (ranking.isPending) return <ListSkeleton label="Finding ready tasks" rows={3} />
  if (ranking.isError) {
    return (
      <Banner onRetry={() => void ranking.refetch()} tone="danger">
        Ready tasks didn’t load.
      </Banner>
    )
  }
  if (ranking.data.tasks.length === 0) {
    return (
      <EmptyState
        action={
          <Button onClick={() => onGoTo('tasks')} variant="primary">
            Add a task
          </Button>
        }
        icon="checklist"
        title="No task is ready for an agent yet"
      >
        Give a task a description and acceptance criteria, and make sure the project has a repository. It shows here once it’s ready.
      </EmptyState>
    )
  }
  return (
    <RowList label="Ready for an agent">
      {ranking.data.tasks.map((task) => {
        const missing = task.readiness.checks.filter((check) => !check.ok && check.forAgents)
        return (
          <Row
            actions={task.readiness.readyForAgents ? <QuickLaunch task={{ id: task.id, key: task.key, projectId: project.id }} /> : null}
            key={task.id}
            meta={missing.length ? `Needs: ${missing.map((check) => check.label.toLowerCase()).join(', ')}` : task.reasons.slice(0, 2).join(' · ')}
            title={
              <Link className="aw-row__link" to={task.href}>
                {task.key} {task.title}
              </Link>
            }
          />
        )
      })}
    </RowList>
  )
}
