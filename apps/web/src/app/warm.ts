// Opens pages ahead of time (AWD-348). When someone is about to follow a
// link (the pointer rests on it, it takes focus, or a finger comes down), the
// page's code and everything its first screen reads are asked for, so it is
// there, or nearly, when they do. It works from the address alone, so any
// link to any page in the app is covered and a new page has nothing to add
// here: its reads are listed once, on the server
// (apps/server/src/start/screens.rs).

import { loadPage } from './routes'

/** How long a pointer rests on a link before its page is worth asking for. */
const REST_MS = 60

/** Whether the person asked their browser to spend less data. */
const savingData = () => (navigator as Navigator & { connection?: { saveData?: boolean } }).connection?.saveData === true

/** Ask for a page now: its code, and what it reads that this page hasn't. Settles once its reads are on their way. */
export async function warmPage(address: string) {
  const [pathname] = address.split(/[?#]/)
  if (pathname === window.location.pathname || savingData() || !navigator.onLine) return
  loadPage(pathname)
  await window.awStart?.open(address, window.location.pathname + window.location.search)
}

/** The page a pointed-at link opens in this tab, if it is one of the app's. */
function addressOf(target: EventTarget | null): string | null {
  const link = target instanceof Element ? target.closest('a') : null
  if (!link || link.origin !== window.location.origin || link.target || link.hasAttribute('download')) return null
  return link.pathname.startsWith('/w/') ? link.pathname + link.search : null
}

/** Watches the app's links from now on; answers how to stop. */
export function warmLinks() {
  let timer = 0
  const soon = (event: Event) => {
    const address = addressOf(event.target)
    window.clearTimeout(timer)
    if (address) timer = window.setTimeout(() => void warmPage(address), REST_MS)
  }
  const now = (event: Event) => {
    const address = addressOf(event.target)
    window.clearTimeout(timer)
    if (address) void warmPage(address)
  }
  const watched = [
    ['pointerover', soon],
    ['focusin', soon],
    ['pointerdown', now],
  ] as const
  for (const [name, listener] of watched) document.addEventListener(name, listener, { passive: true })
  return () => {
    window.clearTimeout(timer)
    for (const [name, listener] of watched) document.removeEventListener(name, listener)
  }
}
