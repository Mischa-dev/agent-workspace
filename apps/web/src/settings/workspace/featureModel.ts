import partClaims from 'virtual:modules/slots/parts'

import type { OpOutput } from '../../api/ops'
import type { PartId } from '../../experience/parts'
import { REGISTRY, layoutFrom, layoutShape, moduleSwitches, withModuleSwitches, type Layout, type RegistryPart, type SavedPreset } from '../../experience/registry'
import { ownerOf } from '../../modules/ownership'

export type ModuleView = Pick<
  OpOutput<'module_list'>['modules'][number],
  'id' | 'name' | 'description' | 'switchable' | 'on' | 'switchedOn' | 'offBecause' | 'needs'
>

/** Modules whose things can have share links, which end for good when the module is turned off. */
const WITH_LINKS = new Set(['pages', 'sheets', 'whiteboards', 'artifacts'])

/** What else turning a feature off turns off: every feature that's on and needs it, directly or through another. */
export function alsoOff(id: string, modules: ModuleView[]): ModuleView[] {
  const off = new Set([id])
  for (let before = 0; before !== off.size; ) {
    before = off.size
    for (const module of modules) if (module.on && module.needs.some((need) => off.has(need))) off.add(module.id)
  }
  return modules.filter((module) => module.id !== id && off.has(module.id))
}

/** Whether turning these off can end share links, which can't be undone. */
export const canEndLinks = (ids: string[]) => ids.some((id) => WITH_LINKS.has(id))

/** The place in a project a feature is, where it has one: what turning the feature on must show. */
function placeOfFeature(id: string): PartId | null {
  const wanted = id === 'channels' ? 'area.chat' : `area.${id}`
  return REGISTRY.parts.find((part) => part.id === wanted)?.id ?? null
}

/**
 * The parts of a feature someone can show or hide one by one. Its own place
 * is the feature's switch, so it's listed only while the layout hides it.
 */
export function featureParts(id: string, visible: ReadonlySet<PartId>): RegistryPart[] {
  const place = placeOfFeature(id)
  return REGISTRY.parts.filter((part) => ownerOf(partClaims, part.id) === id && (part.id !== place || !visible.has(part.id)))
}

/** Whether a feature that's on is still out of sight, because the layout hides its place. */
export function hiddenByLayout(id: string, visible: ReadonlySet<PartId>) {
  const place = placeOfFeature(id)
  return place !== null && !visible.has(place)
}

/** `layout` with one part shown or hidden. With no layout, everything shows, so it starts from the fullest preset. */
export function layoutWithPart(layout: Layout | null, saved: SavedPreset[], part: PartId, shown: boolean): Layout {
  const shape = layoutShape(layout, saved)
  const visible = new Set(shape.visible)
  if (shown) visible.add(part)
  else visible.delete(part)
  return withModuleSwitches(layoutFrom(layout?.preset ?? 'software_team', visible, shape.words, saved), moduleSwitches(layout?.changes))
}

/** The layout a feature needs once it's on: null when the one in use shows its place already. */
export function layoutShowing(id: string, layout: Layout | null, saved: SavedPreset[]): Layout | null {
  const place = placeOfFeature(id)
  if (!place || layoutShape(layout, saved).visible.has(place)) return null
  return layoutWithPart(layout, saved, place, true)
}
