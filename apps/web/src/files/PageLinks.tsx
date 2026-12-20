import { useQueryClient } from '@tanstack/react-query'
import { useId, useState } from 'react'

import { toastError } from '../app/mutations'
import { Banner, Button, ConfirmDialog, Section, describeError, describeLoadError, showToast } from '../ui'
import { addLink, removeLink } from './api'
import { AddLinkDialog, LinkAttachments, type LinkCard } from './LinkAttachments'
import { linkLabel } from './model'
import { linksKey, useAttachedLinks } from './useLinks'

/**
 * A page's attached links (AWD-339), under the page. Its editors add and
 * remove them; readers see them. Left out while there are none and the reader
 * can't add one.
 */
export default function PageLinks({ canEdit, pageId }: { canEdit: boolean; pageId: string }) {
  const queryClient = useQueryClient()
  const headingId = useId()
  const holder = { kind: 'page' as const, pageId }
  const links = useAttachedLinks(holder)
  const [adding, setAdding] = useState(false)
  const [removing, setRemoving] = useState<LinkCard | null>(null)
  const [busy, setBusy] = useState(false)
  const [removeError, setRemoveError] = useState<string | null>(null)
  const refresh = () => queryClient.invalidateQueries({ queryKey: linksKey(holder) })

  const attach = async (link: { url: string; title: string | null }) => {
    try {
      const added = await addLink(holder, link)
      setAdding(false)
      await refresh()
      showToast({ title: added.alreadyAttached ? 'That link is already on this page' : 'Link added', tone: 'success' })
    } catch (reason) {
      toastError('The link wasn’t added', reason)
      throw reason
    }
  }
  const confirmRemove = () => {
    if (!removing) return
    setBusy(true)
    setRemoveError(null)
    removeLink(removing.id)
      .then(async () => {
        setRemoving(null)
        await refresh()
        showToast({ title: 'Link removed', tone: 'success' })
      })
      .catch((reason: unknown) => setRemoveError(`The link wasn’t removed. ${describeError(reason).message}`))
      .finally(() => setBusy(false))
  }

  const list = links.data ?? []
  if (!canEdit && !list.length && !links.isError) return null
  return (
    <Section
      actions={
        canEdit ? (
          <Button icon="link" onClick={() => setAdding(true)} size="sm">
            Add link
          </Button>
        ) : undefined
      }
      id={headingId}
      title="Links"
    >
      {links.isError ? (
        <Banner onRetry={() => void links.refetch()} title="Links didn’t load" tone="danger">
          {describeLoadError(links.error)}
        </Banner>
      ) : null}
      {list.length ? (
        <LinkAttachments
          links={list}
          onRemove={
            canEdit
              ? (link) => {
                  setRemoveError(null)
                  setRemoving(link)
                }
              : undefined
          }
        />
      ) : links.isSuccess ? (
        <p className="aw-quiet">Keep the docs, dashboards and sites this page relies on here.</p>
      ) : null}
      {canEdit ? (
        <>
          <AddLinkDialog onAdd={attach} onClose={() => setAdding(false)} open={adding} />
          <ConfirmDialog
            busy={busy}
            confirmLabel="Remove link"
            error={removeError}
            onClose={() => setRemoving(null)}
            onConfirm={confirmRemove}
            open={removing !== null}
            title={`Remove ${removing ? linkLabel(removing) : 'this link'}?`}
          >
            It’s taken off this page for everyone. Nothing changes where it points.
          </ConfirmDialog>
        </>
      ) : null}
    </Section>
  )
}
