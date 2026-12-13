import { createContext, useContext } from 'react'
import owners from 'virtual:modules/thing-owners'

import type { Experience } from '../../experience/layout'

/** Reuse the conversation's layout. Loading it for every link in a long
 * conversation would add observers for the same query on every row. */
export type ReferenceLayout = Pick<Experience, 'moduleOn' | 'modules'>
export const ReferenceModules = createContext<ReferenceLayout | undefined>(undefined)

export function useReferenceShown(kind: string) {
  const layout = useContext(ReferenceModules)
  const owner = owners[kind]
  return !layout || !owner || (layout.modules !== 'loading' && layout.moduleOn(owner))
}
