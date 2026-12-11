import { useLocation, useNavigate, useSearchParams } from 'react-router-dom'

const panelKeys = ['thread', 'threads', 'details', 'members'] as const

/**
 * One entry for the panel beside a conversation. A thread opened here has
 * a route back. A pasted address doesn't, so the shell supplies a temporary
 * Back entry while it covers the conversation on small screens.
 */
export function useConversationPanel() {
  const location = useLocation()
  const navigate = useNavigate()
  const [searchParams, setSearchParams] = useSearchParams()
  const active = panelKeys.some((key) => searchParams.has(key))
  const state = location.state as { conversationPanel?: string } | null
  const hasParent = active && state?.conversationPanel === location.pathname

  const showPanel = (key: (typeof panelKeys)[number], value: string | null) => {
    if (!value && !active) return
    const sheet = (window.history.state as { awSheet?: string } | null)?.awSheet
    // The shell dismisses a pasted link on popstate. At that point the
    // temporary entry is gone, and we can remove the query in place.
    if (!value && (hasParent || sheet)) {
      navigate(-1)
      return
    }
    const next = new URLSearchParams(searchParams)
    for (const param of panelKeys) next.delete(param)
    if (value) next.set(key, value)
    if (next.toString() === searchParams.toString()) return
    // Changing tabs in a panel, or opening a thread from the phone's
    // thread list, uses its existing slot in history.
    setSearchParams(next, {
      replace: active || Boolean(sheet),
      preventScrollReset: true,
      state: value && (!active || hasParent || sheet) ? { ...state, conversationPanel: location.pathname } : state,
    })
  }

  const contextHistory = active ? (hasParent ? 'route' as const : 'temporary' as const) : undefined
  return { contextHistory, searchParams, setSearchParams, showPanel }
}
