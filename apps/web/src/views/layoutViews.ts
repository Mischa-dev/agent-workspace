import type { Experience } from '../experience/layout'
import type { PartId } from '../experience/parts'
import type { TaskView } from './api'

/** Whether the project's layout shows a saved view: Ready for agents goes with runs. */
export function viewShown(view: Pick<TaskView, 'builtin'>, experience: Experience): boolean {
  return view.builtin !== 'ready_for_agents' || experience.shows('area.runs')
}

/** A view's name in the layout's words: My tasks is "My to-dos" in Personal life. */
export function viewName(view: Pick<TaskView, 'builtin' | 'name'>, experience: Experience): string {
  return view.builtin === 'my_tasks' ? `My ${experience.word('task', 'many')}` : view.name
}

/** The list columns a layout can hide, by the part that hides them. */
export const COLUMN_PARTS: Partial<Record<string, PartId>> = {
  priority: 'task.priority',
  key: 'tech.task_keys',
  due: 'task.dates',
}

const FIELD_PARTS: Partial<Record<string, PartId>> = {
  priority: 'task.priority',
  labels: 'task.labels',
  label: 'task.labels',
  milestone: 'task.milestone',
  type: 'task.type',
  due: 'task.dates',
}

/** Only offer visible fields for filtering and grouping. Keep a value
 * already present in the URL available so it can still be changed. */
export function viewFieldOffered(experience: Experience, field: string, current?: string | null) {
  const part = FIELD_PARTS[field]
  return field === current || !part || experience.shows(part)
}
