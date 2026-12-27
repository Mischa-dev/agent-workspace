// A part of the app whose code didn't arrive: the connection dropped for a
// moment, or a deploy replaced the file. React keeps a failed part failed, so
// trying again can't help; loading the page again does.

const RELOADED_KEY = 'aw.reloaded-for-code'
/** A page that still fails this soon after a reload says so instead. */
const AGAIN_AFTER_MS = 60_000

/** How Chrome, Firefox, Safari and the build's own style loader say it. */
const MISSING =
  /dynamically imported module|Importing a module script failed|Unable to preload CSS/i

/** Whether loading the page again is likely to bring what is missing. */
export function reloadBringsIt(error: unknown): boolean {
  if (!(error instanceof Error) || !MISSING.test(error.message) || !navigator.onLine) return false
  try {
    const last = Number(window.sessionStorage.getItem(RELOADED_KEY) ?? 0)
    return Date.now() - last > AGAIN_AFTER_MS
  } catch {
    // Without a note of the last time, it could reload for ever.
    return false
  }
}

export function reloadForCode(): void {
  window.sessionStorage.setItem(RELOADED_KEY, String(Date.now()))
  window.location.reload()
}
