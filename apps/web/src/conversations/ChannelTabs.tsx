import { useRef, useState } from 'react'
import { useQuery, useQueryClient } from '@tanstack/react-query'

import { isApiError } from '../api/errors'
import { callOp } from '../api/ops'
import { queryKeys } from '../api/queryKeys'
import { toastError } from '../app/mutations'
import { createPage } from '../memory/api'
import { IconButton, showToast } from '../ui'
import { revealChoice } from '../ui/revealChoice'

/**
 * A channel's tabs (C1.26): its messages, then each page shown on it, and
 * for people who can post, a way to add a page. A page the viewer can't
 * open has no tab.
 */
export function useChannelTabs({
  enabled,
  canAdd,
  channelId,
  channelName,
  onSelect,
  projectId,
  selected,
}: {
  enabled: boolean
  canAdd: boolean
  channelId: string
  channelName: string
  onSelect: (pageId: string | null) => void
  projectId: string
  selected: string | null
}) {
  const queryClient = useQueryClient()
  const key = queryKeys.conversationTabs(projectId, channelId)
  const tabs = useQuery({
    enabled,
    queryKey: key,
    queryFn: () => callOp('conversation_tab_list', { conversationId: channelId }, { retries: 0 }),
  })
  const [busy, setBusy] = useState(false)
  const messages = useRef<HTMLButtonElement>(null)
  const items = tabs.data?.tabs ?? []

  const set = (pageId: string, remove: boolean) =>
    callOp('conversation_tab_set', { conversationId: channelId, page: pageId, remove }).then((result) => {
      queryClient.setQueryData(key, result)
      return result
    })
  const add = () => {
    setBusy(true)
    void newTabPage(projectId, channelName)
      .then((page) => set(page.id, false).then(() => onSelect(page.id)))
      .catch((reason: unknown) => toastError('The page tab wasn’t added', reason))
      .finally(() => setBusy(false))
  }
  const remove = (pageId: string, title: string) => {
    const trigger = document.activeElement
    void set(pageId, true)
      .then(() => {
        if (selected === pageId) {
          onSelect(null)
          if (document.activeElement === trigger || document.activeElement === document.body) messages.current?.focus({ preventScroll: true })
        }
        showToast({ title: `“${title}” is no longer a tab`, onUndo: () => void set(pageId, false).catch(() => undefined) })
      })
      .catch((reason: unknown) => toastError('The tab wasn’t removed', reason))
  }

  // Until a channel has a second destination the action lives in its menu.
  const firstPage = enabled && canAdd && tabs.isSuccess && !items.length && !selected
    ? [{ label: 'Add a page tab', icon: 'plus' as const, disabled: busy, onSelect: add }]
    : []
  const strip = enabled && (items.length || selected) ? (
    <nav aria-label={`Tabs in #${channelName}`} className="aw-chtabs">
      <button aria-current={selected === null ? 'page' : undefined} className="aw-chtabs__tab" onClick={() => onSelect(null)} ref={messages} type="button">
        Messages
      </button>
      {items.length ? (
        <div className="aw-chtabs__pages">
          {items.map((tab) => (
            <span className="aw-chtabs__item" key={tab.id} ref={selected === tab.id ? revealChoice : undefined}>
              <button
                aria-current={selected === tab.id ? 'page' : undefined}
                className="aw-chtabs__tab"
                onClick={() => onSelect(tab.id)}
                title={tab.title}
                type="button"
              >
                {tab.title}
              </button>
              {canAdd && selected === tab.id ? (
                <IconButton icon="x" label={`Remove the ${tab.title} tab`} onClick={() => remove(tab.id, tab.title)} size="sm" />
              ) : null}
            </span>
          ))}
        </div>
      ) : null}
      {canAdd && items.length < 20 ? <IconButton disabled={busy} icon="plus" label="Add a page tab" onClick={add} size="sm" /> : null}
    </nav>
  ) : null
  return { firstPage, strip }
}

/**
 * A new page for a tab, titled after the channel: a space's pages have
 * distinct titles, so a second tab is "name 2", then "name 3".
 */
async function newTabPage(projectId: string, channelName: string) {
  for (let attempt = 1; ; attempt += 1) {
    try {
      return await createPage(projectId, { title: attempt === 1 ? channelName : `${channelName} ${attempt}` })
    } catch (reason) {
      if (!(isApiError(reason) && reason.status === 409) || attempt >= 20) throw reason
    }
  }
}
