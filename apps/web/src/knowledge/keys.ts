// The Knowledge module's query keys.

export const knowledgeKeys = {
  root: ['knowledge'] as const,
  list: (workspaceId: string | null, about: string | null, query: string) =>
    ['knowledge', 'list', workspaceId ?? 'current', about ?? 'mine', query] as const,
  people: (workspaceId: string | null, search: string) => ['knowledge', 'people', workspaceId ?? 'current', search] as const,
}
