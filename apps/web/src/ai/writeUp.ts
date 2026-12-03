// Write it up (AWD-231): a task drafted from someone's rough words with the
// workspace's model. Nothing is made; the new-task form shows the draft to
// change or undo, and creating it stays a separate step.
import { callOp, ranOrThrow, type OpOutput } from '../api/ops'

export type WrittenTask = OpOutput<'task_draft'>

/** The most words a draft is written from (the server's limit). */
export const MAX_WRITE_UP_CHARS = 6000

/**
 * The words a draft is written from: the title and description as typed so
 * far, whole. Longer than `MAX_WRITE_UP_CHARS` isn't written up at all, so
 * no part of them is quietly left out of the draft that replaces them.
 */
export function wordsForWriteUp(title: string, description: string): string {
  return [title.trim(), description.trim()].filter(Boolean).join('\n\n')
}

export function writeUpTask(projectId: string, words: string): Promise<WrittenTask> {
  return callOp('task_draft', { spaceId: projectId, words })
    .then((written) => ranOrThrow(written, 'Writing it up'))
    .then((written) => {
      // A retry of a call whose answer was lost hears an empty draft: the
      // server never keeps the words it wrote.
      if (typeof (written as { title?: unknown }).title !== 'string') {
        throw new Error('The draft didn’t arrive. Write it up again.')
      }
      return written
    })
}
