import type { QueryClient } from '@tanstack/react-query'
import { describe, expect, it, vi } from 'vitest'

import type { LiveHandler, WebModule } from './define'
import { liveHandlerFor } from './live'

function module(id: string, handler: () => Promise<{ default: LiveHandler }>): WebModule {
  return { id, shell: 'project', live: [{ events: ['thing.changed'], handler }] }
}

const client = {} as QueryClient
const event = { type: 'thing.changed', projectId: 'p', payload: {} }

describe('an event more than one module answers', () => {
  it('reaches each module’s handler', async () => {
    const first = vi.fn()
    const second = vi.fn()
    const handle = await liveHandlerFor('thing.changed', [module('one', async () => ({ default: first })), module('two', async () => ({ default: second }))])
    handle?.(client, event)
    expect(first).toHaveBeenCalledWith(client, event)
    expect(second).toHaveBeenCalledWith(client, event)
  })

  it('still reaches the others when one module’s handler fails to load', async () => {
    const works = vi.fn()
    const handle = await liveHandlerFor('thing.changed', [module('broken', () => Promise.reject(new Error('no chunk'))), module('works', async () => ({ default: works }))])
    handle?.(client, event)
    expect(works).toHaveBeenCalledOnce()
  })

  it('is answered by nobody when no module names it', () => {
    expect(liveHandlerFor('other.changed', [module('one', async () => ({ default: vi.fn() }))])).toBeNull()
  })
})
