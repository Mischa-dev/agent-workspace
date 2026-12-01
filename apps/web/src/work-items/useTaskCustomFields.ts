import { useFields } from '../fields/api'
import type { FieldDefinition } from '../fields/fieldModel'
import type { WorkItem } from './types'

/** The fields every task has, under fixed IDs, as a collection that acts like a task lists them first. */
const BUILT_IN = new Set(['1', '2', '3', '4', '5', '6'].map((n) => `0192f5c0-0000-7000-8000-00000000000${n}`))

/**
 * The custom fields a task shows: its project's, or, for a record of a
 * collection that acts like a task, that collection's (after the built-in
 * ones the page already shows).
 */
export function useTaskCustomFields(item: Pick<WorkItem, 'projectId' | 'collectionId'>): FieldDefinition[] {
  const fields = useFields(
    item.collectionId
      ? {
          projectId: item.projectId,
          path: `/api/v1/projects/${encodeURIComponent(item.projectId)}/collections/${encodeURIComponent(item.collectionId)}`,
        }
      : { projectId: item.projectId },
  )
  return (fields.data?.fields ?? []).filter((field) => !field.archived && !BUILT_IN.has(field.id))
}
