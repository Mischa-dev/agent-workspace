/**
 * The code from a setup link (`/setup#code=…`, printed by
 * `agent-workspace-server setup-link`). It is taken out of the address at
 * once, so it isn't left in the history or copied with the page's link.
 */
export const takeCodeFromLink = (target: Pick<Window, 'location' | 'history'> = window): string => {
  const match = /^#code=([0-9a-z-]{1,128})$/.exec(target.location.hash)
  if (!match) return ''
  target.history.replaceState(null, '', target.location.pathname + target.location.search)
  return match[1]
}
