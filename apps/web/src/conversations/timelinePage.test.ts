import { describe, expect, it } from 'vitest'

import { normalizeTimelinePage } from './api'

const page = (conversation: Record<string, unknown>) =>
  normalizeTimelinePage({ conversation: { id: 'c1', projectId: 'p1', kind: 'channel', name: 'plans', ...conversation }, entries: [] })

describe('who can read a conversation, as its page says it', () => {
  it('keeps what the server says about a private channel', () => {
    expect(page({ private: true }).conversation.private).toBe(true)
    expect(page({ private: false }).conversation.private).toBe(false)
  })
})
