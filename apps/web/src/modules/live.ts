import type { LiveHandler, LiveRegistration, WebModule } from './define'
import { WEB_MODULES } from './registry'

// M1.5: the live-update events modules answer. The socket hands an event of
// a registered type to its module's handler, loaded the first time one
// arrives; the handler refreshes exactly what the event names.

/** A module that answers each event type (the first to register it; others may answer it too). */
export function liveEventOwners(modules: readonly WebModule[] = WEB_MODULES): Map<string, WebModule> {
  const owners = new Map<string, WebModule>()
  for (const module of modules) {
    for (const registration of module.live ?? []) {
      for (const type of registration.events) if (!owners.has(type)) owners.set(type, module)
    }
  }
  return owners
}

const OWNERS = liveEventOwners()

/** Whether a module answers this event type. */
export function liveEventRegistered(type: string) {
  return OWNERS.has(type)
}

const loaded = new Map<string, Promise<LiveHandler>>()

function load(module: WebModule, registration: LiveRegistration): Promise<LiveHandler> {
  const key = `${module.id}:${registration.events.join(',')}`
  let handler = loaded.get(key)
  if (!handler) {
    handler = registration.handler().then((found) => found.default)
    // A failed load is tried again with the next event.
    handler.catch(() => loaded.delete(key))
    loaded.set(key, handler)
  }
  return handler
}

/**
 * The handler for this event type, loading once; null when no module answers
 * it. More than one module may answer a type (a sheet's cells changing is
 * Sheets' to refetch and also news to whatever reads those cells): each
 * handler runs, and one that fails to load doesn't hold back the others.
 */
export function liveHandlerFor(type: string, modules: readonly WebModule[] = WEB_MODULES): Promise<LiveHandler> | null {
  if (modules === WEB_MODULES && !OWNERS.has(type)) return null
  const handlers = modules.flatMap((module) => (module.live ?? []).filter((entry) => entry.events.includes(type)).map((entry) => load(module, entry)))
  if (handlers.length === 0) return null
  if (handlers.length === 1) return handlers[0]
  return Promise.allSettled(handlers).then((settled) => {
    const ready = settled.flatMap((result) => (result.status === 'fulfilled' ? [result.value] : []))
    return (queryClient, event) => {
      for (const handle of ready) handle(queryClient, event)
    }
  })
}
