import { useQueryClient } from '@tanstack/react-query'
import { useImperativeHandle, useRef, useState, type RefObject } from 'react'

import { toastError } from '../app/mutations'
import { Attachments } from '../files/Attachments'
import { addLink, removeFile, removeLink, uploadFile, type FileAttachment } from '../files/api'
import { Paperclip } from '../files/icons'
import { AddLinkDialog, LinkAttachments, type LinkCard } from '../files/LinkAttachments'
import { linkLabel } from '../files/model'
import { UploadChips } from '../files/UploadChips'
import { useAttachedLinks, linksKey } from '../files/useLinks'
import { useUploads } from '../files/useUploads'
import { Banner, ConfirmDialog, IconButton, Menu, describeError, describeLoadError, showToast } from '../ui'
import { taskFilesKey, useTaskFiles } from './hooks'
import { TaskSection } from './TaskSection'
import type { WorkItem } from './types'

/** Lets the rest of the page add files and links: the Add row's picker, or files dropped anywhere on the task. */
export type TaskFilesHandle = { choose: () => void; add: (files: FileList) => void; addLink: () => void }

/**
 * The task's own files and links: files by picker, phone camera or drop,
 * links by address (AWD-339); anyone who can edit the task can remove one.
 * Hidden while there are none. A comment's files and links stay with it.
 */
export function TaskFiles({ disabled, handle, item }: { disabled: boolean; handle: RefObject<TaskFilesHandle | null>; item: WorkItem }) {
  const queryClient = useQueryClient()
  const files = useTaskFiles(item.projectId, item.id)
  const input = useRef<HTMLInputElement>(null)
  const [error, setError] = useState<string | null>(null)
  // Removing deletes the file for everyone, so it asks first.
  const [removing, setRemoving] = useState<FileAttachment | null>(null)
  const [removeBusy, setRemoveBusy] = useState(false)
  const [removeError, setRemoveError] = useState<string | null>(null)
  const refresh = () => queryClient.invalidateQueries({ queryKey: taskFilesKey(item.projectId, item.id) })
  const holder = { kind: 'task' as const, taskId: item.id }
  const links = useAttachedLinks(holder)
  const [addingLink, setAddingLink] = useState(false)
  const [removingLink, setRemovingLink] = useState<LinkCard | null>(null)
  const refreshLinks = () => queryClient.invalidateQueries({ queryKey: linksKey(holder) })
  const upload = uploadFile({ kind: 'task', projectId: item.projectId, workItemId: item.id })
  const uploads = useUploads(async (file, onProgress, signal) => {
    const uploaded = await upload(file, onProgress, signal)
    await refresh()
    return uploaded
  })
  useImperativeHandle(handle, () => ({
    choose: () => input.current?.click(),
    add: (list: FileList) => setError(uploads.add(list)),
    addLink: () => setAddingLink(true),
  }))
  // A finished upload shows in the list; only running and failed ones stay as chips.
  const waiting = uploads.items.filter((entry) => !entry.file)
  const own = (files.data ?? []).filter((file) => !file.commentId)
  const ownLinks = (links.data ?? []).filter((link) => !link.messageId)
  const attachLink = async (link: { url: string; title: string | null }) => {
    try {
      const added = await addLink(holder, link)
      setAddingLink(false)
      await refreshLinks()
      showToast({ title: added.alreadyAttached ? 'That link is already on this task' : 'Link added', tone: 'success' })
    } catch (reason) {
      toastError('The link wasn’t added', reason)
      throw reason
    }
  }
  const confirmRemoveLink = () => {
    if (!removingLink) return
    const link = removingLink
    setRemoveBusy(true)
    setRemoveError(null)
    removeLink(link.id)
      .then(async () => {
        setRemovingLink(null)
        await refreshLinks()
        showToast({ title: 'Link removed', tone: 'success' })
      })
      .catch((reason: unknown) => setRemoveError(`The link wasn’t removed. ${describeError(reason).message}`))
      .finally(() => setRemoveBusy(false))
  }
  const confirmRemove = () => {
    if (!removing) return
    const file = removing
    setRemoveBusy(true)
    setRemoveError(null)
    removeFile(file.id)
      .then(async () => {
        setRemoving(null)
        await refresh()
        showToast({ title: `Removed ${file.name}`, tone: 'success' })
      })
      .catch((reason: unknown) => setRemoveError(`The file wasn’t removed. ${describeError(reason).message}`))
      .finally(() => setRemoveBusy(false))
  }
  const dialog = (
    <ConfirmDialog
      busy={removeBusy}
      confirmLabel="Remove file"
      error={removeError}
      onClose={() => setRemoving(null)}
      onConfirm={confirmRemove}
      open={removing !== null}
      title={`Remove ${removing?.name ?? 'this file'}?`}
    >
      It’s deleted from this task for everyone.
    </ConfirmDialog>
  )
  const linkDialogs = (
    <>
      <AddLinkDialog onAdd={attachLink} onClose={() => setAddingLink(false)} open={addingLink} />
      <ConfirmDialog
        busy={removeBusy}
        confirmLabel="Remove link"
        error={removeError}
        onClose={() => setRemovingLink(null)}
        onConfirm={confirmRemoveLink}
        open={removingLink !== null}
        title={`Remove ${removingLink ? linkLabel(removingLink) : 'this link'}?`}
      >
        It’s taken off this task for everyone. Nothing changes where it points.
      </ConfirmDialog>
    </>
  )
  const picker = disabled ? null : (
    <input
      aria-label="Choose files to attach"
      className="visually-hidden"
      multiple
      onChange={(event) => {
        if (event.target.files) setError(uploads.add(event.target.files))
        event.target.value = ''
      }}
      ref={input}
      tabIndex={-1}
      type="file"
    />
  )
  if (!own.length && !ownLinks.length && !waiting.length && !error && !files.isError && !links.isError) {
    return (
      <>
        {picker}
        {disabled ? null : linkDialogs}
      </>
    )
  }
  return (
    <TaskSection
      actions={
        disabled ? null : (
          <Menu
            items={[
              { label: 'Upload files…', icon: Paperclip, onSelect: () => input.current?.click() },
              { label: 'Link…', icon: 'link', onSelect: () => setAddingLink(true) },
            ]}
            label="Attach"
            placement="bottom-end"
            trigger={<IconButton icon="plus" label="Attach files or links" size="sm" />}
          />
        )
      }
      count={own.length + ownLinks.length || undefined}
      id={`files-${item.id}`}
      title="Attachments"
    >
      {picker}
      {files.isError ? (
        <Banner onRetry={() => void files.refetch()} title="Files didn’t load" tone="danger">
          {describeLoadError(files.error)}
        </Banner>
      ) : null}
      {error ? <Banner tone="danger">{error}</Banner> : null}
      <UploadChips items={waiting} onRemove={uploads.remove} />
      {own.length ? (
        <Attachments
          files={own}
          onRemove={
            disabled
              ? undefined
              : (file) => {
                  setRemoveError(null)
                  setRemoving(file)
                }
          }
        />
      ) : null}
      {links.isError ? (
        <Banner onRetry={() => void links.refetch()} title="Links didn’t load" tone="danger">
          {describeLoadError(links.error)}
        </Banner>
      ) : null}
      <LinkAttachments
        links={ownLinks}
        onRemove={
          disabled
            ? undefined
            : (link) => {
                setRemoveError(null)
                setRemovingLink(link)
              }
        }
      />
      {dialog}
      {disabled ? null : linkDialogs}
    </TaskSection>
  )
}
