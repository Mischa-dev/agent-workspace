import { createElement, lazy, Suspense, type ComponentType, type LazyExoticComponent, type ReactNode } from 'react'
import { useParams } from 'react-router-dom'

import { useHomeExperience } from '../experience/layout'
import type { AgentHomeEntryRegistration, AgentHomeViewProps } from '../modules/define'
import { agentHomeEntries } from '../modules/registry'
import { useShellPage } from '../shell/shellStore'
import { EmptyState, ListSkeleton } from '../ui'
import { useAgentHome } from './api'
import { AgentHomeState } from './AgentHomeState'
import { AgentView } from './AgentView'
import { viewEntry } from './paths'
import './agentHome.css'


const views = new Map<string, LazyExoticComponent<ComponentType<AgentHomeViewProps>>>()

/** A registration's view, loaded the first time it is opened (one lazy component each). */
function entryView(module: string, registration: AgentHomeEntryRegistration) {
  const key = `${module}:${registration.id}`
  let view = views.get(key)
  if (!view) {
    view = lazy(registration.view)
    views.set(key, view)
  }
  return view
}

/** One entry of an agent's home: Activity, a module's entry, or a view the agent declared. */
export function AgentEntryPage() {
  const { agentId = '', entry = '' } = useParams()
  const experience = useHomeExperience()
  const home = useAgentHome(agentId)
  const registered = agentHomeEntries(experience).find((candidate) => candidate.id === entry)
  if (registered) {
    return (
      <EntryFrame>
        {/* One lazy view per registration, made once and kept (entryView). */}
        <Suspense fallback={<ListSkeleton label={`Loading ${registered.label}`} rows={4} />}>
          {createElement(entryView(registered.module, registered), { agentId })}
        </Suspense>
      </EntryFrame>
    )
  }
  if (home.isError) return <AgentHomeState error={home.error} onRetry={() => void home.refetch()} title="This agent’s home didn’t load" />
  if (!home.data) return <AgentHomeState loading title="Loading" />
  const view = home.data.views.find((candidate) => viewEntry(candidate.key) === entry)
  return (
    <EntryFrame>
      {view ? (
        <AgentView view={view} />
      ) : (
        <EmptyState icon="search" title="Nothing here">
          {home.data.agent.name} has no view by that name. It may have been taken out of its home.
        </EmptyState>
      )}
    </EntryFrame>
  )
}

function EntryFrame({ children }: { children: ReactNode }) {
  useShellPage({ direct: true, mainClassName: 'aw-main--page' })
  return <div className="aw-page aw-agent-home">{children}</div>
}
