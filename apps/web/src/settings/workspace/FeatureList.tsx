import { useState } from 'react'
import { useMutation, useQueryClient } from '@tanstack/react-query'

import { callOp, isVersionConflict } from '../../api/ops'
import { queryKeys } from '../../api/queryKeys'
import { describeError, toastError } from '../../app/mutations'
import { readWorkspaceLayout, refreshLayouts, writeWorkspaceLayout, type WorkspaceLayoutView } from '../../experience/api'
import type { PartId } from '../../experience/parts'
import { layoutShape } from '../../experience/registry'
import { ConfirmDialog, Switch, showToast } from '../../ui'
import { alsoOff, canEndLinks, featureParts, hiddenByLayout, layoutShowing, layoutWithPart, type ModuleView } from './featureModel'

const list = new Intl.ListFormat('en', { type: 'conjunction' })

/**
 * Show a feature's place where the workspace's layout puts it away. Worked
 * out from the layout as it is now, not the one on screen, which may be older
 * or still loading. When someone saves theirs in between, it starts again
 * once from what they saved, so their change stays.
 */
async function showInLayout(organizationId: string, moduleId: string) {
  for (let attempt = 0; ; attempt += 1) {
    const now = await readWorkspaceLayout(organizationId)
    const showing = now.capabilities.manageWorkspace ? layoutShowing(moduleId, now.layout, now.savedPresets) : null
    if (!showing) return
    try {
      return await writeWorkspaceLayout(organizationId, showing, now.version)
    } catch (error) {
      if (attempt > 0 || !isVersionConflict(error)) throw error
    }
  }
}

/**
 * Every feature the workspace can switch, one switch each. Under a feature
 * that's on, the smaller parts of it, which the workspace's layout shows or
 * hides: people look for both in the same place.
 */
export function FeatureList({
  layout,
  manage,
  modules,
  organizationId,
}: {
  /** The workspace's layout, once it has loaded; without it features still switch. */
  layout: WorkspaceLayoutView | undefined
  manage: boolean
  modules: ModuleView[]
  organizationId: string
}) {
  const queryClient = useQueryClient()
  const [asking, setAsking] = useState<ModuleView | null>(null)
  const names = new Map(modules.map((module) => [module.id, module.name]))
  const visible = layout ? layoutShape(layout.layout, layout.savedPresets).visible : null
  const canArrange = manage && (layout?.capabilities.manageWorkspace ?? false)

  const change = useMutation({
    mutationFn: async ({ module, on }: { module: ModuleView; on: boolean }) => {
      const answer = await callOp('workspace_update', { projectId: 'workspace', modules: { [module.id]: on } }, { workspaceId: organizationId })
      // A feature you turn on shows up, also where the layout had put it away.
      // That's a second save: if it fails, the feature is on all the same.
      let notShown: unknown = null
      if (on) await showInLayout(organizationId, module.id).catch((error: unknown) => (notShown = error))
      return { answer, notShown }
    },
    onSuccess: ({ answer, notShown }, { module, on }) => {
      if (notShown) {
        showToast({
          tone: 'danger',
          title: `${module.name} is on, but projects may not show it yet`,
          description: `${describeError(notShown).message} To show it, use “Choose what shows” under it, or the Layout tab.`,
        })
        return
      }
      const ended = answer.linksEnded
      showToast({
        tone: 'success',
        title: `${module.name} is ${on ? 'on' : 'off'}`,
        description:
          ended > 0
            ? `Everyone in the workspace sees the change. ${ended === 1 ? '1 share link' : `${ended} share links`} ended and will stay ended.`
            : 'Everyone in the workspace sees the change.',
      })
    },
    onError: (error) => toastError('The feature didn’t change', error),
    // Busy until the layouts are read again: the next change is made against them.
    onSettled: async () => {
      setAsking(null)
      void queryClient.invalidateQueries({ queryKey: queryKeys.workspaceModules(organizationId) })
      void queryClient.invalidateQueries({ queryKey: queryKeys.projectLists })
      // What everyone sees follows from the layouts, which carry the modules,
      // and the sidebar and the command menu from each project's modulesOff.
      await refreshLayouts(queryClient)
    },
  })
  const arrange = useMutation({
    mutationFn: ({ part, shown }: { part: PartId; shown: boolean }) =>
      writeWorkspaceLayout(organizationId, layoutWithPart(layout?.layout ?? null, layout?.savedPresets ?? [], part, shown), layout?.version ?? 0),
    onError: (error) => toastError('That didn’t change', error),
    onSettled: () => refreshLayouts(queryClient),
  })
  const busy = change.isPending || arrange.isPending

  const toggle = (module: ModuleView, on: boolean) => {
    if (!on && (alsoOff(module.id, modules).length || canEndLinks([module.id]))) setAsking(module)
    else change.mutate({ module, on })
  }
  const others = asking ? alsoOff(asking.id, modules) : []

  return (
    <>
      <ul aria-label="Features" className="aw-features">
        {modules
          .filter((module) => module.switchable)
          .map((module) => {
            const parts = canArrange && module.on && visible ? featureParts(module.id, visible) : []
            const shown = parts.filter((part) => visible?.has(part.id)).length
            return (
              <li className="aw-features__item" key={module.id}>
                <Switch
                  checked={module.switchedOn}
                  description={
                    <>
                      {module.description}
                      {!module.switchedOn && module.needs.length ? ` Needs ${list.format(module.needs.map((need) => names.get(need) ?? need))}.` : null}
                      {module.offBecause && module.switchedOn ? ` ${module.offBecause}` : null}
                      {module.on && visible && hiddenByLayout(module.id, visible) ? ' The layout hides it in projects.' : null}
                    </>
                  }
                  disabled={!manage || busy}
                  label={module.name}
                  onChange={(on) => toggle(module, on)}
                />
                {parts.length ? (
                  <details className="aw-features__parts">
                    <summary>
                      Choose what shows <span>{`${shown} of ${parts.length} on`}</span>
                    </summary>
                    {parts.map((part) => (
                      <Switch
                        checked={visible?.has(part.id) ?? true}
                        description={part.description}
                        disabled={busy}
                        key={part.id}
                        label={part.label}
                        onChange={(on) => arrange.mutate({ part: part.id, shown: on })}
                      />
                    ))}
                  </details>
                ) : null}
              </li>
            )
          })}
      </ul>
      <ConfirmDialog
        busy={change.isPending}
        confirmLabel={`Turn off ${asking?.name ?? ''}`}
        onClose={() => setAsking(null)}
        onConfirm={() => asking && change.mutate({ module: asking, on: false })}
        open={Boolean(asking)}
        title={`Turn off ${asking?.name ?? 'this'}?`}
      >
        {others.length ? `This also turns off ${list.format(others.map((module) => module.name))}, which ${others.length === 1 ? 'needs' : 'need'} it. ` : null}
        Nothing is deleted, and it all comes back when you turn it on again.
        {asking && canEndLinks([asking.id, ...others.map((module) => module.id)])
          ? ' Share links are the exception: any to what’s in it end now and stay ended.'
          : null}
      </ConfirmDialog>
    </>
  )
}
