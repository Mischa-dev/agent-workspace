import { requestJson } from '../../api/client'

/** Changes the name people and agents see beside what you write. */
export const saveDisplayName = (displayName: string) =>
  requestJson('/api/v1/account/profile', { method: 'PATCH', json: { displayName: displayName.trim() } })
