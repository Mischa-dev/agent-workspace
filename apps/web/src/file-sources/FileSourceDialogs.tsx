import { useQueryClient } from '@tanstack/react-query'
import { useState, type FormEvent, type ReactNode } from 'react'
import { useNavigate } from 'react-router-dom'

import type { FileItem, FileSourceSendFormat, FileStore } from '../api/generated/operations'
import { isApiError } from '../api/errors'
import { callOp, invalidateOps, newRequestId } from '../api/ops'
import { thingHref } from '../app/thingHref'
import { formatBytes } from '../files/model'
import { Banner, Button, Dialog, EmptyState, Icon, ListSkeleton, Row, RowList, SegmentedControl, SelectField, TextField, describeError, formatRelative, showToast } from '../ui'
import { readyStores, storesTakingFiles, useFileStores } from '../pieces/resourceActions'
import { SEND_FORMATS, becomes, cannotBring, sorted, type Becomes, type Crumb } from './model'
import { useFolder } from './stores'
import './fileSources.css'

const READS = ['doc_list', 'page_list', 'sheet_list'] as const
const KIND_WORDS: Record<Becomes, string> = { page: 'page', sheet: 'sheet' }

/** Which store, when the workspace has more than one. */
function StoreField({ onChange, stores, value }: { onChange: (moduleId: string) => void; stores: FileStore[]; value: string }) {
  if (stores.length < 2) return null
  return (
    <SelectField label="File source" onChange={(event) => onChange(event.target.value)} value={value}>
      {stores.map((store) => (
        <option key={store.moduleId} value={store.moduleId}>
          {store.name}
        </option>
      ))}
    </SelectField>
  )
}

/** Where the dialog is in the store's folders, each step a way back. */
function Trail({ onGo, trail }: { onGo: (depth: number) => void; trail: Crumb[] }) {
  return (
    <nav aria-label="Folder" className="aw-filesource__trail">
      {trail.map((crumb, depth) => {
        const here = depth === trail.length - 1
        return (
          <span className="aw-filesource__crumb" key={crumb.ref ?? 'root'}>
            {depth ? <Icon name="chevron-right" size={12} /> : null}
            {here ? (
              <span aria-current="location">{crumb.name}</span>
            ) : (
              <button className="aw-filesource__back" onClick={() => onGo(depth)} type="button">
                {crumb.name}
              </button>
            )}
          </span>
        )
      })}
    </nav>
  )
}

/**
 * One folder of a store: its folders to step into, and its files, each
 * with what `file` draws at its end. `foldersOnly` leaves the files out,
 * for choosing where something goes.
 */
function Folder({
  file,
  foldersOnly,
  moduleId,
  onOpen,
  storeName,
  trail,
}: {
  file?: (item: FileItem) => { actions?: ReactNode; note?: string | null }
  foldersOnly?: boolean
  moduleId: string
  onOpen: (crumb: Crumb) => void
  storeName: string
  trail: Crumb[]
}) {
  const folder = trail[trail.length - 1].ref
  const list = useFolder(moduleId, folder)
  if (list.isPending) return <ListSkeleton rows={4} />
  if (list.isError) {
    return (
      <Banner tone="danger">
        {storeName} didn’t answer. {isApiError(list.error) && list.error.status >= 500 ? 'Try again in a moment.' : describeError(list.error).message}{' '}
        <button className="aw-filesource__back" onClick={() => void list.refetch()} type="button">
          Try again
        </button>
      </Banner>
    )
  }
  const items = sorted(list.data.pages.flatMap((page) => page.items)).filter((item) => !foldersOnly || item.kind === 'folder')
  if (items.length === 0 && !list.hasNextPage) {
    return <p className="aw-filesource__empty">{foldersOnly ? 'No folders in here.' : 'Nothing in this folder.'}</p>
  }
  return (
    <>
      <RowList className="aw-filesource__rows" flat label={`Files in ${trail[trail.length - 1].name}`}>
        {items.map((item) => {
          if (item.kind === 'folder') {
            return (
              <Row
                key={item.ref}
                leading={<Icon name="folder" size={16} />}
                title={
                  <button className="aw-filesource__open" onClick={() => onOpen({ ref: item.ref, name: item.name })} type="button">
                    {item.name}
                  </button>
                }
              />
            )
          }
          const kind = becomes(item)
          const extra = file?.(item)
          const facts = [extra?.note ?? (kind ? `Becomes a ${KIND_WORDS[kind]}` : null), item.size != null ? formatBytes(item.size) : null, `Changed ${formatRelative(item.modifiedAt)}`]
          return (
            <Row
              actions={extra?.actions}
              key={item.ref}
              leading={<Icon name={kind === 'sheet' ? 'table' : kind === 'page' ? 'list' : 'copy'} size={16} />}
              meta={facts.filter(Boolean).join(' · ')}
              title={
                item.webUrl ? (
                  <a className="aw-filesource__name" href={item.webUrl} rel="noreferrer" target="_blank" title={`Open in ${storeName}`}>
                    {item.name}
                    <Icon className="aw-filesource__out" name="external" size={12} />
                  </a>
                ) : (
                  item.name
                )
              }
            />
          )
        })}
      </RowList>
      {list.hasNextPage ? (
        <Button busy={list.isFetchingNextPage} onClick={() => void list.fetchNextPage()} variant="ghost">
          Show more
        </Button>
      ) : null}
    </>
  )
}

function NoStore({ taking }: { taking?: boolean }) {
  return (
    <EmptyState icon="folder" title={taking ? 'No file source takes new files' : 'No file source is connected'}>
      A file source is an outside store of files that a workspace admin connects under Settings, Connected modules.
    </EmptyState>
  )
}

/**
 * Brings a file from a connected store into a space as a page or a sheet,
 * and opens it. What is made is a copy of the file as it is now.
 */
export function BringInDialog({ makes, onClose, spaceId }: { makes: ReadonlySet<Becomes>; onClose: () => void; spaceId: string }) {
  const client = useQueryClient()
  const navigate = useNavigate()
  const stores = useFileStores()
  const usable = readyStores(stores.data?.sources)
  const [chosen, setChosen] = useState<string | null>(null)
  const store = usable.find((candidate) => candidate.moduleId === chosen) ?? usable[0]
  const [trail, setTrail] = useState<Crumb[]>([])
  const [busy, setBusy] = useState<string | null>(null)
  const [failed, setFailed] = useState<string | null>(null)
  // One id per file, so a second press after a lost answer makes no second page.
  const [requestIds] = useState(() => new Map<string, string>())
  const path: Crumb[] = store ? [{ ref: null, name: store.name }, ...trail] : []

  const bring = async (item: FileItem) => {
    if (busy || !store) return
    setBusy(item.ref)
    setFailed(null)
    const key = `${store.moduleId} ${item.ref}`
    const requestId = requestIds.get(key) ?? newRequestId()
    requestIds.set(key, requestId)
    try {
      const made = await callOp('file_source_import', { moduleId: store.moduleId, ref: item.ref, toSpaceId: spaceId }, { requestId })
      await invalidateOps(client, [...READS])
      showToast({
        tone: 'success',
        title: `“${made.title}” brought in from ${store.name}`,
        description: made.setAside.length ? `Left out, because a page can’t hold them: ${made.setAside.join(', ')}.` : undefined,
        duration: made.setAside.length ? 12000 : undefined,
      })
      onClose()
      void navigate(thingHref(made.kind, made.id))
    } catch (error) {
      // The id stays with the file: if the page was made and only the answer
      // was lost, the next press gets that page instead of a second one.
      setFailed(`“${item.name}” wasn’t brought in. ${describeError(error).message}`)
    } finally {
      setBusy(null)
    }
  }

  return (
    <Dialog
      description="A file from a connected store becomes a page or a sheet in this space. It is a copy of the file as it is now: later changes to the file don’t reach it, and changes here don’t reach the file."
      footer={<Button onClick={onClose}>Close</Button>}
      onClose={onClose}
      open
      title="Bring in a file"
      width={620}
    >
      <div className="aw-filesource">
        {stores.isPending ? <ListSkeleton rows={4} /> : null}
        {stores.isError ? <Banner tone="danger">The file sources didn’t load. {describeError(stores.error).message}</Banner> : null}
        {stores.isSuccess && !store ? <NoStore /> : null}
        {store ? (
          <>
            <StoreField
              onChange={(moduleId) => {
                setChosen(moduleId)
                setTrail([])
              }}
              stores={usable}
              value={store.moduleId}
            />
            <Trail onGo={(depth) => setTrail(trail.slice(0, depth))} trail={path} />
            {failed ? <Banner tone="danger">{failed}</Banner> : null}
            <Folder
              file={(item) => {
                const why = cannotBring(item, makes)
                return why
                  ? { note: why }
                  : {
                      actions: (
                        <Button aria-label={`Bring in ${item.name}`} busy={busy === item.ref} disabled={Boolean(busy) && busy !== item.ref} onClick={() => void bring(item)} size="sm">
                          Bring in
                        </Button>
                      ),
                    }
              }}
              key={`${store.moduleId} ${path[path.length - 1].ref ?? ''}`}
              moduleId={store.moduleId}
              onOpen={(crumb) => setTrail([...trail, crumb])}
              storeName={store.name}
              trail={path}
            />
          </>
        ) : null}
      </div>
    </Dialog>
  )
}

/**
 * Puts a copy of a page or a sheet into a connected store that takes new
 * files, in the folder chosen. The copy is as it reads now.
 */
export function SendCopyDialog({ id, kind, onClose, title }: { id: string; kind: Becomes; onClose: () => void; title: string }) {
  const stores = useFileStores()
  const usable = storesTakingFiles(stores.data?.sources)
  const [chosen, setChosen] = useState<string | null>(null)
  const store = usable.find((candidate) => candidate.moduleId === chosen) ?? usable[0]
  const formats = SEND_FORMATS[kind]
  const [format, setFormat] = useState<FileSourceSendFormat>(formats[0].value)
  const [name, setName] = useState('')
  const [trail, setTrail] = useState<Crumb[]>([])
  const [busy, setBusy] = useState(false)
  const [failed, setFailed] = useState<string | null>(null)
  // One id per thing asked for (store, folder, format, name): pressing again
  // after a lost answer or an approval finishes that request, and asking for
  // something else is a new one.
  const [requestIds] = useState(() => new Map<string, string>())
  const path: Crumb[] = store ? [{ ref: null, name: store.name }, ...trail] : []
  const into = path[path.length - 1]

  const submit = async (event: FormEvent) => {
    event.preventDefault()
    if (busy || !store) return
    setBusy(true)
    setFailed(null)
    const input = { moduleId: store.moduleId, kind, id, format, ...(into.ref ? { folder: into.ref } : {}), ...(name.trim() ? { name: name.trim() } : {}) }
    const asked = JSON.stringify(input)
    const requestId = requestIds.get(asked) ?? newRequestId()
    requestIds.set(asked, requestId)
    try {
      const sent = await callOp('file_source_send', input, { requestId })
      showToast({
        tone: 'success',
        title: `A copy is in ${store.name}`,
        description: `“${sent.file.name}” in ${into.name}, as it reads now.`,
        link: sent.file.webUrl ? { label: `Open in ${store.name}`, href: sent.file.webUrl } : undefined,
      })
      onClose()
    } catch (error) {
      setFailed(`The copy wasn’t sent. ${describeError(error).message}`)
    } finally {
      setBusy(false)
    }
  }

  return (
    <Dialog
      description={`A copy of “${title}” as it reads now goes into a connected store as a new file. It isn’t kept in step: later changes here don’t reach the file.`}
      dirty={Boolean(name)}
      footer={
        <>
          <Button onClick={onClose}>Cancel</Button>
          <Button busy={busy} disabled={!store} type="submit" variant="primary">
            Send a copy
          </Button>
        </>
      }
      onClose={onClose}
      onSubmit={(event) => void submit(event)}
      open
      title="Send a copy to a file source"
      width={560}
    >
      <div className="aw-filesource">
        {stores.isPending ? <ListSkeleton rows={3} /> : null}
        {stores.isError ? <Banner tone="danger">The file sources didn’t load. {describeError(stores.error).message}</Banner> : null}
        {stores.isSuccess && !store ? <NoStore taking /> : null}
        {store ? (
          <>
            {failed ? <Banner tone="danger">{failed}</Banner> : null}
            <StoreField
              onChange={(moduleId) => {
                setChosen(moduleId)
                setTrail([])
              }}
              stores={usable}
              value={store.moduleId}
            />
            <div className="aw-filesource__format">
              <SegmentedControl label="File type" onChange={setFormat} options={formats.map(({ value, label }) => ({ value, label }))} value={format} />
              <p className="aw-filesource__hint">{formats.find((option) => option.value === format)?.hint}</p>
            </div>
            <TextField hint="Left empty, it takes the title." label="File name" maxLength={120} onChange={(event) => setName(event.target.value)} placeholder={title} value={name} />
            <div className="aw-filesource__where">
              <span className="aw-filesource__label">Goes in</span>
              <Trail onGo={(depth) => setTrail(trail.slice(0, depth))} trail={path} />
              <Folder
                foldersOnly
                key={`${store.moduleId} ${into.ref ?? ''}`}
                moduleId={store.moduleId}
                onOpen={(crumb) => setTrail([...trail, crumb])}
                storeName={store.name}
                trail={path}
              />
            </div>
          </>
        ) : null}
      </div>
    </Dialog>
  )
}
