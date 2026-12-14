import { useState } from 'react'
import { useLocation, useNavigate, useSearchParams } from 'react-router-dom'

import type { ShellPresence } from '../shell/ShellFrame'
import { sheetMarker } from '../shell/mobileNavigation'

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
  const state = location.state as { conversationPanel?: string; conversationSheet?: string } | null
  const hasParent = active && state?.conversationPanel === location.pathname
  // On Back the router can render the original pasted address before the
  // shell's popstate listener runs. Keep that listener through this render,
  // even if the sheet has since docked beside the conversation.
  const [replacedAt, setReplacedAt] = useState<string | null>(null)
  const replaced = active && !hasParent && (Boolean(state?.conversationSheet) || replacedAt === location.pathname)
  const current = replaced ? location.pathname : null
  if (current !== replacedAt) setReplacedAt(current)

  const showPanel = (key: (typeof panelKeys)[number], value: string | null) => {
    if (!value && !active) return
    const sheet = sheetMarker(window.history.state)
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
    // The entry below a pasted panel still has its original query. Keep
    // the shell's Back handler when replacing a tab so it clears that
    // query on pop. A thread opened from a local list has a real parent.
    const nextState = { ...state }
    delete nextState.conversationPanel
    delete nextState.conversationSheet
    if (value && (!active || hasParent)) nextState.conversationPanel = location.pathname
    else if (value && sheet) nextState.conversationSheet = sheet
    setSearchParams(next, {
      replace: active || Boolean(sheet),
      preventScrollReset: true,
      state: nextState,
    })
  }

  const contextHistory: ShellPresence['contextHistory'] = !active ? undefined
    : hasParent ? 'route'
    : replaced ? 'replaced'
    : 'temporary'
  return { contextHistory, searchParams, setSearchParams, showPanel }
}
