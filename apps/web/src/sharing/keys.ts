// Query keys for sharing one thing by link or with a person.

/** The kinds of thing shared one by one. */
export type SharedKind = 'page' | 'sheet' | 'whiteboard' | 'artifact'

export const shareKeys = {
  of: (kind: SharedKind, id: string) => ['thing-shares', kind, id] as const,
  people: (workspaceId: string | null, search: string) => ['thing-share-people', workspaceId, search] as const,
  opened: (token: string, dark: boolean) => ['shared-thing', token, dark] as const,
}
