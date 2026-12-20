import { describe, expect, it } from 'vitest'

import type { SpaceAudience } from '../api/generated/operations'
import { audienceLine } from './moveBetween'

describe('who can open what is in a space', () => {
  const audience: SpaceAudience = { spaceId: 's', spaceName: 'Launch', spaceKind: 'project', private: false, openToWorkspace: false, members: 4 }

  it('is one sentence for each kind of place', () => {
    expect(audienceLine({ ...audience, private: true })).toBe('Only you can open it')
    expect(audienceLine(audience)).toBe('The 4 members of Launch can open it')
    expect(audienceLine({ ...audience, openToWorkspace: true })).toBe('Anyone in the workspace can open it (Launch is open)')
  })
})
