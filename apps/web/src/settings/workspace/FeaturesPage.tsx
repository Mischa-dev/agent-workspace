import { useQuery } from '@tanstack/react-query'
import { Blocks } from 'lucide-react'
import { useLocation, useNavigate } from 'react-router-dom'

import { callOp } from '../../api/ops'
import { queryKeys } from '../../api/queryKeys'
import { can } from '../../auth/can'
import { useWorkspaceLayout } from '../../experience/api'
import { ErrorState, Icon, PageHeader, Section, SegmentedControl, SettingsSkeleton } from '../../ui'
import { ShapePicker } from '../../workspace-templates/ShapePicker'
import type { SettingsPageProps } from '../types'
import { AvailablePackages } from './AvailablePackages'
import { BuiltModules } from './BuiltModules'
import { ConnectedModules } from './ConnectedModules'
import { FeatureList } from './FeatureList'
import { WorkspaceLayout } from './LayoutTab'
import './features.css'

// AWD-383: Workspace › Features, the one place for "what do we want to see
// here": the features themselves (AWD-75's modules, with the parts of each),
// how projects are laid out and worded (AWD-66), and what was added from
// outside. Off hides a feature everywhere without deleting anything.

type Tab = 'features' | 'layout' | 'add-ons'

/** The tab is in the address, so a link (and an old Layout link) opens on it. */
function tabOf(hash: string): Tab {
  if (hash.startsWith('#layout')) return 'layout'
  return hash === '#add-ons' ? 'add-ons' : 'features'
}

export default function FeaturesPage({ projects, workspace }: SettingsPageProps) {
  return workspace ? <WorkspaceFeatures key={workspace.id} projects={projects} workspace={workspace} /> : null
}

function WorkspaceFeatures({ projects, workspace }: { projects: SettingsPageProps['projects']; workspace: NonNullable<SettingsPageProps['workspace']> }) {
  const location = useLocation()
  const navigate = useNavigate()
  const tab = tabOf(location.hash)
  const modules = useQuery({
    queryKey: queryKeys.workspaceModules(workspace.id),
    queryFn: ({ signal }) => callOp('module_list', {}, { workspaceId: workspace.id, signal }),
  })
  const layout = useWorkspaceLayout(workspace.id)

  if (modules.isPending) return <SettingsSkeleton label="Loading features" />
  if (modules.isError) return <ErrorState error={modules.error} onRetry={() => void modules.refetch()} title="Features didn’t load" />
  const manage = can(workspace, 'modules.manage')

  return (
    <>
      <PageHeader
        mark={
          <span className="aw-pagehead__icon">
            <Icon name={Blocks} size={20} />
          </span>
        }
        title="Features"
      >
        What people and agents in {workspace.name} see and use. Turning something off hides it and deletes nothing.
      </PageHeader>
      <SegmentedControl<Tab>
        label="What to change"
        onChange={(next) => navigate({ hash: next === 'features' ? '' : next, search: location.search }, { replace: true })}
        options={[
          { value: 'features', label: 'Features' },
          { value: 'layout', label: 'Layout' },
          { value: 'add-ons', label: 'Add-ons' },
        ]}
        value={tab}
      />
      {tab === 'features' ? (
        <>
          <Section
            description={manage ? 'Everyone here sees the change. Projects that have their own layout keep it.' : 'Workspace owners and admins change these.'}
            title="On or off"
          >
            <FeatureList layout={layout.data} manage={manage} modules={modules.data.modules} organizationId={workspace.id} />
          </Section>
          <Section description="Switches the features above to suit a kind of workspace, and sets where everyone starts." title="Start over from a shape">
            <ShapePicker canChange={manage} organizationId={workspace.id} />
          </Section>
        </>
      ) : null}
      {tab === 'layout' ? <WorkspaceLayout organizationId={workspace.id} /> : null}
      {tab === 'add-ons' ? (
        <>
          <BuiltModules canBuild={can(workspace, 'modules.build')} projects={projects} workspaceId={workspace.id} />
          {manage ? <ConnectedModules workspaceId={workspace.id} /> : null}
          <Section
            description="Packages bring ready-made parts: collections, forms, automations, pages, roles and more. Built-in ones, this server’s and your workspace’s own lists, and saved templates."
            title="Packages"
          >
            <AvailablePackages canManage={manage} organizationId={workspace.id} />
          </Section>
        </>
      ) : null}
    </>
  )
}
