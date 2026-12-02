import type { QueryClient } from '@tanstack/react-query'

import { callOp, opPrefix, ranOrThrow } from '../api/ops'
import { queryKeys } from '../api/queryKeys'
import { refreshLayouts } from '../experience/api'
import { onboardingKeys } from '../onboarding/api'
import { roleKeys } from '../settings/workspace/roles'

// AWD-76: workspace templates. A template sets the modules, the layout
// everyone starts with, roles and the role new members get, and can bring a
// starter project with channels and collections. They are listed and used
// through the directory like any package (directory_list, package_preview,
// package_install; AWD-205); what's here saves the workspace as one, or
// removes a saved one.

export type TemplateRole = {
  name: string
  description?: string
  baseRole?: 'admin' | 'member' | 'viewer'
  permissions?: string[]
  agentLimit?: string[]
  modulesOff?: string[]
}

export type TemplateDefinition = {
  modules?: string[]
  layout?: string
  layoutChanges?: Record<string, boolean>
  layoutWords?: Record<string, { one: string; many: string }>
  roles?: TemplateRole[]
  defaultRole?: string
  project?: { name: string; key: string; channels?: string[]; collections?: { name: string }[] }
}

export type WorkspaceTemplate = {
  id: string
  name: string
  description: string
  builtIn: boolean
  /** What using it does, in plain words, one line each. */
  whatItDoes: string[]
  definition: TemplateDefinition
  savedBy?: string
  savedAt?: string
}

/** Saves the workspace as a template; with a project, carrying its channels and collections. */
export async function saveTemplate(
  organizationId: string,
  input: { name: string; description: string; projectId?: string },
): Promise<WorkspaceTemplate> {
  const saved = ranOrThrow(
    await callOp(
      'workspace_template_save',
      {
        projectId: input.projectId ?? 'workspace',
        includeProject: Boolean(input.projectId),
        name: input.name,
        description: input.description,
      },
      { workspaceId: organizationId },
    ),
    'Saving the template',
  )
  if (!saved.template) throw new Error('The template wasn’t saved.')
  return saved.template as WorkspaceTemplate
}

export async function removeTemplate(organizationId: string, templateId: string) {
  ranOrThrow(
    await callOp('workspace_template_save', { projectId: 'workspace', remove: templateId }, { workspaceId: organizationId }),
    'Removing the template',
  )
}

/** After a template is used: everything it can touch reads again. */
export function refreshAfterTemplate(queryClient: QueryClient, organizationId: string) {
  void queryClient.invalidateQueries({ queryKey: opPrefix('directory_list', organizationId) })
  void queryClient.invalidateQueries({ queryKey: queryKeys.workspaceModules(organizationId) })
  void queryClient.invalidateQueries({ queryKey: roleKeys.roles(organizationId) })
  void queryClient.invalidateQueries({ queryKey: onboardingKeys.root })
  void queryClient.invalidateQueries({ queryKey: queryKeys.projectLists })
  void refreshLayouts(queryClient)
}
