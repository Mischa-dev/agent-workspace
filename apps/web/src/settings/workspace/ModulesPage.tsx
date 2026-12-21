import { useMutation, useQuery, useQueryClient } from '@tanstack/react-query'
import { useState } from 'react'
import { Blocks } from 'lucide-react'

import { requestJson } from '../../api/client'
import { callOp } from '../../api/ops'
import { can } from '../../auth/can'
import { queryKeys } from '../../api/queryKeys'
import { toastError } from '../../app/mutations'
import { refreshLayouts } from '../../experience/api'
import {
  Button,
  ErrorState,
  Icon,
  PageHeader,
  Row,
  RowList,
  Section,
  SegmentedControl,
  SettingsSkeleton,
  StatusChip,
  Switch,
  showToast,
} from '../../ui'
import { ShapePicker } from '../../workspace-templates/ShapePicker'
import type { SettingsPageProps } from '../types'
import { AvailablePackages } from './AvailablePackages'
import { BuiltModules } from './BuiltModules'
import { ConnectedModules } from './ConnectedModules'

// AWD-75: Workspace › Modules. Which whole features are on in the workspace.
// Off hides a module everywhere (its pages, sidebar rows, palette entries,
// agents' tools, search and notifications) without deleting anything.

type ModuleView = {
  id: string
  name: string
  description: string
  switchable: boolean
  on: boolean
  switchedOn: boolean
  offBecause?: string
  needs: string[]
}

type ModulePreset = { id: string; name: string; description: string; on: string[] }

type ModulesResponse = {
  organizationId: string
  modules: ModuleView[]
  presets: ModulePreset[]
  preset: string | null
  canManage: boolean
}

const modulesKey = queryKeys.workspaceModules
const modulesPath = (organizationId: string) => `/api/v1/organizations/${encodeURIComponent(organizationId)}/modules`

export default function ModulesPage({ projects, workspace }: SettingsPageProps) {
  return workspace ? (
    <WorkspaceModules
      canBuild={can(workspace, 'modules.build')}
      canConnect={can(workspace, 'modules.manage')}
      key={workspace.id}
      name={workspace.name}
      organizationId={workspace.id}
      projects={projects}
    />
  ) : null
}

type Tab = 'installed' | 'available'

function WorkspaceModules({
  canBuild,
  canConnect,
  name,
  organizationId,
  projects,
}: {
  canBuild: boolean
  canConnect: boolean
  name: string
  organizationId: string
  projects: SettingsPageProps['projects']
}) {
  const queryClient = useQueryClient()
  const [tab, setTab] = useState<Tab>('installed')
  const modules = useQuery({
    queryKey: modulesKey(organizationId),
    queryFn: () => requestJson<ModulesResponse>(modulesPath(organizationId)),
  })
  const change = useMutation({
    // Through `workspace_update`, in the workspace's own space.
    mutationFn: async (body: { preset?: string; switches?: Record<string, boolean> }) =>
      await callOp('workspace_update', { projectId: 'workspace', preset: body.preset, modules: body.switches }, { workspaceId: organizationId }),
    onSuccess: (answer) => {
      void queryClient.invalidateQueries({ queryKey: modulesKey(organizationId) })
      // What everyone sees follows from the layouts, which carry the modules,
      // and the rail and the command menu from each project's modulesOff.
      void refreshLayouts(queryClient)
      void queryClient.invalidateQueries({ queryKey: queryKeys.projectLists })
      const ended = answer.linksEnded
      showToast({
        tone: 'success',
        title: 'Modules saved',
        description:
          ended > 0
            ? `Everyone in the workspace sees the change. ${ended === 1 ? '1 share link' : `${ended} share links`} ended and will stay ended.`
            : 'Everyone in the workspace sees the change.',
      })
    },
    onError: (error) => {
      if (toastError('The modules weren’t saved', error)) void modules.refetch()
    },
  })

  if (modules.isPending) return <SettingsSkeleton label="Loading modules" />
  if (modules.isError) return <ErrorState error={modules.error} onRetry={() => void modules.refetch()} title="Modules didn’t load" />
  const view = modules.data
  const manage = view.canManage
  const names = new Map(view.modules.map((module) => [module.id, module.name]))

  return (
    <>
      <PageHeader
        mark={
          <span className="aw-pagehead__icon">
            <Icon name={Blocks} size={20} />
          </span>
        }
        title="Modules"
      >
        Which features {name} uses. A module that’s off is hidden everywhere, for people and agents, and nothing in it is
        deleted: turn it back on and everything comes back. Share links to its things are the exception: they end when it is
        turned off and stay ended, so turning it on again publishes nothing by itself.
      </PageHeader>
      <SegmentedControl<Tab>
        label="Modules to show"
        onChange={setTab}
        options={[
          { value: 'installed', label: 'Installed' },
          { value: 'available', label: 'Available' },
        ]}
        value={tab}
      />
      {tab === 'available' ? (
        <Section
          description="Packages bring ready-made parts: collections, forms, automations, pages, roles and more. Built-in ones, this server’s and your workspace’s own lists, and saved templates."
          title="Packages"
        >
          <AvailablePackages canManage={manage} organizationId={organizationId} />
        </Section>
      ) : (
        <>
          <Section
            description="What the workspace is for: it turns modules on and off and sets where everyone starts. Nothing is deleted when you change it."
            title="Shape"
          >
            <ShapePicker canChange={manage} organizationId={organizationId} />
          </Section>
          <Section description="Start from one of these, then switch single modules below." title="Presets">
            <RowList>
              {view.presets.map((preset) => (
                <Row
                  actions={
                    view.preset === preset.id ? (
                      <StatusChip tone="success">In use</StatusChip>
                    ) : manage ? (
                      <Button disabled={change.isPending} onClick={() => change.mutate({ preset: preset.id })} size="sm">
                        Use
                      </Button>
                    ) : null
                  }
                  key={preset.id}
                  meta={preset.description}
                  title={preset.name}
                />
              ))}
            </RowList>
          </Section>
          <Section
            description={
              manage ? 'A module needs the ones it builds on; turning one off turns off what needs it.' : 'Workspace owners and admins change these.'
            }
            title="Modules"
          >
            <RowList>
              {view.modules
                .filter((module) => module.switchable)
                .map((module) => (
                  <Row
                    actions={
                      <Switch
                        checked={module.switchedOn}
                        disabled={!manage || change.isPending}
                        label={<span className="visually-hidden">{module.name}</span>}
                        onChange={(checked) => change.mutate({ switches: { [module.id]: checked } })}
                      />
                    }
                    key={module.id}
                    meta={
                      <>
                        {module.description}
                        {module.needs.length ? ` Needs ${module.needs.map((need) => names.get(need) ?? need).join(', ')}.` : null}
                        {module.offBecause && module.switchedOn ? ` ${module.offBecause}` : null}
                      </>
                    }
                    title={module.name}
                  />
                ))}
            </RowList>
          </Section>
          <BuiltModules canBuild={canBuild} projects={projects} workspaceId={organizationId} />
          {canConnect ? <ConnectedModules workspaceId={organizationId} /> : null}
        </>
      )}
    </>
  )
}
