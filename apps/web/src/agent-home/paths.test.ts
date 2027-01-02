import { describe, expect, it } from 'vitest'

import { agentHomeAt, agentHomePath, viewEntry } from './paths'

describe('agent home addresses', () => {
  it('reads the agent and entry from old and workspace addresses', () => {
    expect(agentHomeAt('/messages/agent/a1')).toEqual({ agentId: 'a1', entry: null })
    expect(agentHomeAt('/w/acme/messages/agent/a1/activity')).toEqual({ agentId: 'a1', entry: 'activity' })
    expect(agentHomeAt(`/w/acme${agentHomePath('a 1', viewEntry('plan'))}`)).toEqual({ agentId: 'a 1', entry: 'view-plan' })
  })

  it('is not any other Messages page', () => {
    expect(agentHomeAt('/messages/agents')).toBeNull()
    expect(agentHomeAt('/w/acme/dm/c1')).toBeNull()
    expect(agentHomeAt('/messages/agent/a1/activity/more')).toBeNull()
  })
})
