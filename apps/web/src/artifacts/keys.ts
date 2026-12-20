// Artifacts' query keys that aren't an operation's own (`opKey`): the pass a
// viewer's frame loads with, which is made for one design and never shared,
// and what a move would do, asked before it is made.

export const artifactKeys = {
  view: (artifactId: string, revision: number, state: string) => ['artifact', artifactId, 'view', revision, state] as const,
  movePreview: (artifactId: string, to: string, collected: string) => ['artifact', artifactId, 'move-preview', to, collected] as const,
}
