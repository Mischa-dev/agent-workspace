import { Editor, Extension, type ChainedCommands } from '@tiptap/core'
import { Collaboration } from '@tiptap/extension-collaboration'
import {
  Bold,
  Blocks,
  Code,
  GripVertical,
  Paperclip,
  Pilcrow,
  Plus,
  Heading1,
  Heading2,
  Heading3,
  Italic,
  Link,
  List,
  ListChecks,
  ListOrdered,
  MessageSquarePlus,
  Minus,
  Quote,
  Redo2,
  SquareCode,
  Strikethrough,
  Table,
  Undo2,
  type LucideIcon,
} from 'lucide-react'
import {
  Fragment,
  createElement,
  lazy,
  Suspense,
  useEffect,
  useEffectEvent,
  useId,
  useReducer,
  useRef,
  useState,
  useSyncExternalStore,
  type FormEvent,
  type ReactNode,
  type RefObject,
} from 'react'
import { createPortal } from 'react-dom'
import { useNavigate, useSearchParams } from 'react-router-dom'
import * as Y from 'yjs'

import { useProjectExperience } from '../../experience/layout'
import { projectLocationHref } from '../../projects/locations'
import type { EmbedRegistration } from '../../modules/define'
import { embedPicker, embedPickers } from '../../modules/embeds'
import { lastHeardVersion, onPageChange } from '../../realtime/liveDocuments'
import { useOptionalRealtime, useWatchDocument } from '../../realtime/realtimeContext'
import { Banner, Button, FormattingToolbar, IconButton, Menu, TextField, describeError, showToast, type MenuEntry } from '../../ui'
import { formatShortcut } from '../../ui/shortcut'
import { toastError } from '../../app/mutations'
import { isConnectionError } from '../../app/localDrafts'
import { uploadFile } from '../../files/api'
import { EmbedControls } from '../embeds/EmbedControls'
import { PageEmbed } from '../embeds/PageEmbed'
import { fileEmbed } from '../embeds/embedModel'
import { LazyMakePageDialog } from '../LazyMakePageDialog'
import type { PageSource } from '../MakePageDialog'
import { BlockHandle } from './BlockTools'
import { blockMenu, currentBlockIndex, type BlockMenuOptions } from './blockMenu'
import { moveBlock, positionOfBlock, showBlock } from './blocks'
import { canInsertTable, currentLink, inTasks, insertEmbed, insertTable, removeLink, selectedBlockIds, setLink, toggleTasks } from './commands'
import { fromBase64, getPageDocument, sendPageUpdate, syncPageDocument, type PageDocument } from './documentApi'
import { EmbedSlots } from './embeds'
import { DiscussionMarks, discussionKey, selectionAnchor, type EditedBlock, type MarkedThread, type Marks } from './highlights'
import { Outline } from './Outline'
import { FROM_SERVER, PageSync, saveLabel, type SaveFailure, type SaveState } from './pageSync'
import { pageExtensions } from './schema'
import { SlashCommands, SlashController, type SlashItem } from './slash'
import { SlashMenu } from './SlashMenu'
import { BlockTarget, targetKey } from './target'
import './live.css'
import '../../styles/conversation.css'
import '../../styles/markdown.css'
import '../../styles/pages.css'

const EmbedPicker = lazy(() => import('../embeds/EmbedPicker'))

// A page you write in place, live with everyone who has it open (AWD-53): a
// Tiptap editor on the page's Yjs document, kept in step with the server by
// PageSync. People and agents change the same document; the server merges
// every change and keeps the page's Markdown from it.

/** How often the page checks for changes while the live connection is down. */
const POLL_MS = 5_000

export type LivePageProps = {
  pageId: string
  /** The page's project, whose collections its views can come from. */
  projectId: string
  /** Names the editor for screen readers. */
  title: string
  /** The page as last saved: shown while the live copy loads, and if it can't. */
  fallback: ReactNode
  /** Comments and suggestions to show in the page, and what commenting does (AWD-53). */
  discussion?: LiveDiscussion | null
  /** Blocks someone changed recently, outlined (C1.10). */
  edited?: EditedBlock[]
}

export type LiveDiscussion = {
  threads: MarkedThread[]
  active: string | null
  /** Blocks a pending suggestion changes. */
  suggested: string[]
  /** Start a thread about these words. */
  onComment: (anchor: { blockId: string; quote: string }) => void
  /** Someone clicked words a thread is about. */
  onOpenThread: (id: string) => void
}

type Load = { attempt: number; snapshot: PageDocument; doc: Y.Doc } | { attempt: number; error: unknown }

/** This browser's copy of the page's document, as the server sent it. */
function openDocument(snapshot: PageDocument) {
  const doc = new Y.Doc()
  // Client 1 writes for the server (apps/server/src/page_docs/ydoc.rs).
  while (doc.clientID <= 1) doc.clientID = crypto.getRandomValues(new Uint32Array(1))[0]
  Y.applyUpdate(doc, fromBase64(snapshot.state), FROM_SERVER)
  return doc
}

export default function LivePage({ discussion = null, edited, fallback, pageId, projectId, title }: LivePageProps) {
  // What the toolbar offers to put in the page, besides an address (M1.5).
  const pickers = embedPickers(useProjectExperience(projectId))
  const [attempt, setAttempt] = useState(0)
  const [load, setLoad] = useState<Load | null>(null)
  const [unshowable, setUnshowable] = useState(false)
  // In the page's live room while it is open (W1.6).
  useWatchDocument(pageId ? { kind: 'page', id: pageId } : null)
  useEffect(() => {
    let alive = true
    getPageDocument(pageId)
      .then((snapshot) => {
        if (alive) setLoad({ attempt, snapshot, doc: openDocument(snapshot) })
      })
      .catch((error: unknown) => {
        if (alive) setLoad({ attempt, error })
      })
    return () => {
      alive = false
    }
  }, [attempt, pageId])
  const reload = () => setAttempt((value) => value + 1)
  const current = load?.attempt === attempt ? load : null
  if (unshowable) {
    return (
      <>
        <Banner title="This page holds something the editor can’t show yet,">
          so it’s shown as last saved. Edit details still changes it.
        </Banner>
        {fallback}
      </>
    )
  }
  if (current && 'error' in current && isConnectionError(current.error)) {
    // Offline (W1.31): the page as this device last kept it, said plainly, not as a failure.
    return (
      <>
        <Banner onRetry={reload} title="You’re offline," tone="info">
          so this is the page as last saved here. Editing comes back with the connection.
        </Banner>
        {fallback}
      </>
    )
  }
  if (current && 'error' in current) {
    return (
      <>
        <Banner onRetry={reload} title="Live editing didn’t load." tone="warning">
          {describeError(current.error).message} The page is shown as last saved.
        </Banner>
        {fallback}
      </>
    )
  }
  if (!current) {
    return (
      <div className="aw-live">
        <div className="aw-live__top">
          <div aria-hidden className="aw-live__bar" />
        </div>
        {fallback}
      </div>
    )
  }
  return (
    <LiveEditor
      pickers={pickers}
      discussion={discussion}
      edited={edited}
      doc={current.doc}
      key={current.attempt}
      onReload={reload}
      onUnshowable={() => setUnshowable(true)}
      projectId={projectId}
      snapshot={current.snapshot}
      title={title}
    />
  )
}

/** The page's own keys: a link, a list of tasks, a comment, and saving now. */
const PageKeys = Extension.create<{ onLink: () => void; onSave: () => void; onComment: () => boolean }>({
  name: 'pageKeys',

  addOptions() {
    return { onLink: () => undefined, onSave: () => undefined, onComment: () => false }
  },

  addKeyboardShortcuts() {
    return {
      'Mod-Alt-m': () => this.options.onComment(),
      'Mod-k': () => {
        this.options.onLink()
        return true
      },
      // Everything saves as you go; this just doesn't wait for the pause.
      'Mod-s': () => {
        this.options.onSave()
        return true
      },
      'Mod-Shift-9': () => toggleTasks(this.editor),
      // The block the cursor is in, one place up or down.
      'Alt-Shift-ArrowUp': () => moveBlock(this.editor, currentBlockIndex(this.editor), -1),
      'Alt-Shift-ArrowDown': () => moveBlock(this.editor, currentBlockIndex(this.editor), 1),
    }
  },
})

/** Starts a comment on the selected words, or says why it can't. */
function commentOnSelection(editor: Editor, discussion: LiveDiscussion) {
  const anchor = selectionAnchor(editor.state)
  if (anchor === 'empty') {
    showToast({ title: 'Select the words to comment on.' })
    return
  }
  if (anchor === 'unsaved') {
    showToast({ title: 'That part is still saving.', description: 'Try again in a moment.' })
    return
  }
  discussion.onComment(anchor)
}

function LiveEditor({
  discussion,
  doc,
  edited,
  onReload,
  onUnshowable,
  pickers,
  projectId,
  snapshot,
  title,
}: {
  discussion: LiveDiscussion | null
  doc: Y.Doc
  edited?: EditedBlock[]
  onReload: () => void
  onUnshowable: () => void
  /** What the toolbar offers to put in the page, besides an address. */
  pickers: (EmbedRegistration & { module: string })[]
  /** The space the page is in. */
  projectId: string
  snapshot: PageDocument
  title: string
}) {
  const navigate = useNavigate()
  // A layout can leave the list of headings beside the page out.
  const showsOutline = useProjectExperience(projectId).shows('page.outline')
  const realtime = useOptionalRealtime()
  const live = realtime?.connection === 'live'
  const resync = realtime?.resyncGeneration ?? 0
  const mount = useRef<HTMLDivElement>(null)
  // The page with its margin, where the handle beside a block sits.
  const canvas = useRef<HTMLDivElement>(null)
  const filePicker = useRef<HTMLInputElement>(null)
  const [slash] = useState(() => new SlashController())
  const [search] = useSearchParams()
  // The part of the page the address points at: `?block=<id>`.
  const target = search.get('block')
  const sync = useRef<PageSync | null>(null)
  const editorId = useId()
  const [editor, setEditor] = useState<Editor | null>(null)
  const [saveState, setSaveState] = useState<SaveState>('saved')
  const [failure, setFailure] = useState<SaveFailure | null>(null)
  const [linking, setLinking] = useState(false)
  // The blocks a new page is being made from.
  const [making, setMaking] = useState<Extract<PageSource, { kind: 'blocks' }> | null>(null)
  // Embedding by address, or with a module's picker (by "module:id").
  const [embedding, setEmbedding] = useState<string | null>(null)
  const picking = pickers.find((entry) => `${entry.module}:${entry.id}` === embedding) ?? null
  // One lazy picker per registration, made once and kept (embedPicker).
  const picker = picking ? embedPicker(picking.module, picking) : null
  // Each embed's live view, drawn into the element the editor keeps for it.
  const [slots] = useState(() => new EmbedSlots())
  const embeds = useSyncExternalStore(slots.subscribe, slots.getSnapshot)

  const open = useEffectEvent((href: string) => {
    if (href.startsWith('/')) navigate(href)
    else window.open(href, '_blank', 'noopener,noreferrer')
  })
  const replaced = useEffectEvent(() => onReload())
  const unshowable = useEffectEvent(() => onUnshowable())
  const label = useEffectEvent(() => title)
  const openThread = useEffectEvent((id: string) => discussion?.onOpenThread(id))
  // Files pasted, dropped or picked become files of the page (C1.33), each
  // shown where it was put, in the order given.
  const [uploading, setUploading] = useState(0)
  const addFiles = (editor: Editor, files: File[]) => {
    if (!snapshot.canEdit || files.length === 0) return false
    const upload = uploadFile({ kind: 'thing', thingKind: 'page', thingId: snapshot.pageId })
    const picked = files.slice(0, 10)
    setUploading((count) => count + picked.length)
    void (async () => {
      for (const file of picked) {
        try {
          const stored = await upload(file, () => undefined, new AbortController().signal)
          insertEmbed(editor, fileEmbed(stored))
        } catch (reason) {
          toastError(`${file.name || 'The file'} wasn’t added`, reason)
        } finally {
          setUploading((count) => count - 1)
        }
      }
    })()
    return true
  }
  const attach = useEffectEvent((editor: Editor, files: File[]) => addFiles(editor, files))
  const comment = useEffectEvent((editor: Editor) => {
    if (!discussion) return false
    commentOnSelection(editor, discussion)
    return true
  })

  useEffect(() => {
    const element = mount.current
    if (!element) return
    const pageSync = new PageSync({
      doc,
      generation: snapshot.generation,
      version: snapshot.version,
      api: {
        sync: (body) => syncPageDocument(snapshot.pageId, body),
        send: (body) => sendPageUpdate(snapshot.pageId, body),
      },
      editable: snapshot.canEdit,
      onState: setSaveState,
      onFailure: setFailure,
      onReplaced: () => replaced(),
    })
    sync.current = pageSync
    const instance: Editor = new Editor({
      element,
      extensions: [
        ...pageExtensions({ onOpen: (href) => open(href), embeds: slots }),
        Collaboration.configure({ document: doc }),
        PageKeys.configure({
          onLink: () => setLinking(true),
          onSave: () => pageSync.flush(),
          onComment: (): boolean => comment(instance),
        }),
        DiscussionMarks.configure({ onOpenThread: (id) => openThread(id) }),
        SlashCommands.configure({ controller: slash }),
        BlockTarget,
      ],
      editable: snapshot.canEdit,
      // Content this editor can't show stays in the document, untouched.
      enableContentCheck: true,
      injectCSS: false,
      editorProps: {
        attributes: { id: editorId, class: 'aw-md aw-doc aw-live__doc', 'aria-label': label() },
        handlePaste: (_view, event) => {
          const files = Array.from(event.clipboardData?.files ?? [])
          if (!files.length) return false
          event.preventDefault()
          return attach(instance, files)
        },
        handleDrop: (view, event) => {
          const files = Array.from(event.dataTransfer?.files ?? [])
          if (!files.length) return false
          event.preventDefault()
          const at = view.posAtCoords({ left: event.clientX, top: event.clientY })
          if (at) instance.commands.setTextSelection(at.pos)
          return attach(instance, files)
        },
      },
      onContentError: () => unshowable(),
      onCreate: ({ editor: created }) => setEditor(created),
    })
    // Changes from others: the realtime channel says when, and anything
    // heard while this was loading is fetched now.
    const stopHearing = onPageChange(snapshot.pageId, (change) => pageSync.heard(change.version))
    pageSync.heard(lastHeardVersion(snapshot.pageId))
    const online = () => pageSync.resume()
    const hidden = () => {
      if (window.document.visibilityState === 'hidden') pageSync.flush()
    }
    const leaving = () => pageSync.flush()
    // Don't let a closing tab lose typing that hasn't reached the server.
    const warn = (event: BeforeUnloadEvent) => {
      if (pageSync.unsaved) event.preventDefault()
    }
    window.addEventListener('online', online)
    window.document.addEventListener('visibilitychange', hidden)
    window.addEventListener('pagehide', leaving)
    window.addEventListener('beforeunload', warn)
    return () => {
      window.removeEventListener('online', online)
      window.document.removeEventListener('visibilitychange', hidden)
      window.removeEventListener('pagehide', leaving)
      window.removeEventListener('beforeunload', warn)
      stopHearing()
      instance.destroy()
      // Sends what's waiting, then goes quiet.
      pageSync.destroy()
      sync.current = null
    }
  }, [doc, editorId, slash, slots, snapshot])

  // The words open threads are about, and blocks with suggested edits.
  const threads = discussion?.threads
  const active = discussion?.active ?? null
  const suggested = discussion?.suggested
  useEffect(() => {
    if (!editor || editor.isDestroyed) return
    const marks: Marks = { threads: threads ?? [], active, suggested: suggested ?? [], edited }
    editor.view.dispatch(editor.state.tr.setMeta(discussionKey, marks).setMeta('addToHistory', false))
  }, [editor, threads, active, suggested, edited])

  // After a reconnect, and on a timer while the live connection is down.
  useEffect(() => {
    if (resync > 0) sync.current?.refresh()
  }, [resync])
  useEffect(() => {
    if (live) return
    const timer = window.setInterval(() => sync.current?.refresh(), POLL_MS)
    return () => window.clearInterval(timer)
  }, [live])

  // An address that names a part of the page opens on it, marked for a moment.
  useEffect(() => {
    if (!editor || editor.isDestroyed || !target) return
    const position = positionOfBlock(editor.state.doc, target)
    if (position === null) {
      showToast({ title: 'That part of the page isn’t there any more.' })
      return
    }
    editor.view.dispatch(editor.state.tr.setMeta(targetKey, target).setMeta('addToHistory', false))
    showBlock(editor, position)
    const timer = window.setTimeout(() => {
      if (!editor.isDestroyed) editor.view.dispatch(editor.state.tr.setMeta(targetKey, null).setMeta('addToHistory', false))
    }, TARGET_MS)
    return () => window.clearTimeout(timer)
  }, [editor, target])

  const blockOptions: BlockMenuOptions = {
    onCopyLink: (blockId) => {
      const address = new URL(`${projectLocationHref(projectId, { kind: 'page', pageId: snapshot.pageId })}?block=${encodeURIComponent(blockId)}`, window.location.origin)
      navigator.clipboard.writeText(address.toString()).then(
        () => showToast({ title: 'Link copied', description: 'Embed it in a page to show this part there, kept up to date.' }),
        () => showToast({ title: 'The link wasn’t copied.', tone: 'danger' }),
      )
    },
    onGone: () => showToast({ title: 'That part changed while its menu was open', description: 'Nothing was done. Open its menu again.' }),
  }
  const openLink = () => {
    setEmbedding(null)
    setLinking(true)
  }
  const openEmbed = () => {
    setLinking(false)
    setEmbedding('address')
  }
  // What "/" offers: the toolbar's blocks, and each module's picker.
  const slashItems: SlashItem[] = [
    { key: 'text', label: 'Text', icon: Pilcrow, keywords: 'paragraph plain', run: (editor) => editor.chain().focus().setParagraph().run() },
    ...SLASH_TOOLS.map((key): SlashItem => {
      const tool = TOOL_BY_KEY.get(key) as Tool
      return {
        key,
        label: tool.label,
        icon: tool.icon,
        keywords: SLASH_WORDS[key],
        enabled: tool.enabled,
        run: key === 'link' ? openLink : key === 'embed' ? openEmbed : key === 'file' ? () => filePicker.current?.click() : tool.run,
      }
    }),
    ...pickers.map(
      (entry): SlashItem => ({
        key: `${entry.module}:${entry.id}`,
        label: entry.picker?.label ?? entry.id,
        icon: Blocks,
        keywords: 'embed',
        run: () => {
          setLinking(false)
          setEmbedding(`${entry.module}:${entry.id}`)
        },
      }),
    ),
  ]

  const status = !snapshot.canEdit ? 'View only' : uploading > 0 ? 'Adding files…' : saveLabel(saveState)
  return (
    <div className="aw-live">
      {failure ? (
        <Banner
          action={
            <span className="aw-live__actions">
              <Button onClick={failure.retry} size="sm">
                Try again
              </Button>
              <Button onClick={onReload} size="sm" variant="ghost">
                Reload page
              </Button>
            </span>
          }
          title="Changes aren’t saving."
          tone="danger"
        >
          {failure.message} Reloading shows the saved page and drops what didn’t save.
        </Banner>
      ) : null}
      <div className="aw-live__top">
        <div className="aw-live__bar">
          {snapshot.canEdit ? (
            editor ? (
              <Toolbar
                controls={editorId}
                editor={editor}
                onComment={discussion ? () => commentOnSelection(editor, discussion) : null}
                blockOptions={{
                  ...blockOptions,
                  onMakePage: () => {
                    const blocks = selectedBlockIds(editor.state)
                    if (blocks === 'empty') showToast({ title: 'Select the blocks to make a page from.' })
                    else if (blocks === 'unsaved') showToast({ title: 'That part is still saving.', description: 'Try again in a moment.' })
                    else setMaking({ kind: 'blocks', pageId: snapshot.pageId, blockIds: blocks })
                  },
                }}
                filePicker={filePicker}
                inserts={slashItems
                  .filter((item) => INSERT_KEYS.has(item.key) || item.key.includes(':'))
                  // The two that ask something more before they add anything say so, as the pickers after them do.
                  .map((item) => ({ label: item.key === 'embed' || item.key === 'file' ? `${item.label}…` : item.label, icon: item.icon, disabled: item.enabled ? !item.enabled(editor) : false, onSelect: () => void item.run(editor) }))}
                onLink={openLink}
                onFiles={(files) => addFiles(editor, files)}
              />
            ) : (
              <div className="aw-format aw-live__tools" />
            )
          ) : null}
          <span aria-live="polite" className="aw-live__save" data-state={snapshot.canEdit ? saveState : 'reading'} title={status}>
            {status}
          </span>
        </div>
        {linking && editor ? <LinkForm editor={editor} onClose={() => setLinking(false)} /> : null}
        {embedding === 'address' && editor ? (
          <Suspense fallback={null}>
            <EmbedPicker
              onClose={() => {
                setEmbedding(null)
                editor.commands.focus()
              }}
              others={pickers.map((entry) => ({
                id: `${entry.module}:${entry.id}`,
                label: entry.picker?.label ?? entry.id,
                onOpen: () => setEmbedding(`${entry.module}:${entry.id}`),
              }))}
              onPick={(embed) => {
                insertEmbed(editor, embed)
                setEmbedding(null)
              }}
            />
          </Suspense>
        ) : null}
        {picker && editor ? (
          <Suspense fallback={null}>
            {createElement(picker, {
              onClose: () => {
                setEmbedding(null)
                editor.commands.focus()
              },
              onPick: (embed: { href: string; label: string }) => {
                insertEmbed(editor, embed)
                setEmbedding(null)
              },
              projectId,
            })}
          </Suspense>
        ) : null}
      </div>
      {making ? <LazyMakePageDialog onClose={() => setMaking(null)} projectId={projectId} source={making} /> : null}
      {editor && showsOutline ? <Outline editor={editor} title={title} /> : null}
      <div className="aw-live__canvas" ref={canvas}>
        <div className="aw-live__page" ref={mount} />
        {editor && snapshot.canEdit ? <BlockHandle canvas={canvas} editor={editor} options={blockOptions} /> : null}
      </div>
      {editor && snapshot.canEdit ? <SlashMenu controller={slash} editor={editor} items={slashItems} /> : null}
      {embeds.map((slot) =>
        createPortal(
          <>
            {editor && snapshot.canEdit ? <EmbedControls editor={editor} element={slot.element} href={slot.href} label={slot.label} pageId={snapshot.pageId} /> : null}
            <PageEmbed framed={false} href={slot.href} label={slot.label} />
          </>,
          slot.element,
          slot.key,
        ),
      )}
    </div>
  )
}

type Tool = {
  key: string
  label: string
  icon: LucideIcon
  shortcut?: string
  run: (editor: Editor) => unknown
  active?: (editor: Editor) => boolean
  enabled?: (editor: Editor) => boolean
}

const heading = (level: 1 | 2 | 3, icon: LucideIcon): Tool => ({
  key: `h${level}`,
  label: `Heading ${level}`,
  icon,
  shortcut: `mod+alt+${level}`,
  run: (editor) => editor.chain().focus().toggleHeading({ level }).run(),
  active: (editor) => editor.isActive('heading', { level }),
  enabled: (editor) => editor.can().toggleHeading({ level }),
})

const TOOLS: Tool[][] = [
  [heading(1, Heading1), heading(2, Heading2), heading(3, Heading3)],
  [
    {
      key: 'bold',
      label: 'Bold',
      icon: Bold,
      shortcut: 'mod+b',
      run: (editor) => editor.chain().focus().toggleBold().run(),
      active: (editor) => editor.isActive('bold'),
      enabled: (editor) => editor.can().toggleBold(),
    },
    {
      key: 'italic',
      label: 'Italic',
      icon: Italic,
      shortcut: 'mod+i',
      run: (editor) => editor.chain().focus().toggleItalic().run(),
      active: (editor) => editor.isActive('italic'),
      enabled: (editor) => editor.can().toggleItalic(),
    },
    {
      key: 'strike',
      label: 'Strikethrough',
      icon: Strikethrough,
      shortcut: 'mod+shift+s',
      run: (editor) => editor.chain().focus().toggleStrike().run(),
      active: (editor) => editor.isActive('strike'),
      enabled: (editor) => editor.can().toggleStrike(),
    },
    {
      key: 'code',
      label: 'Code',
      icon: Code,
      shortcut: 'mod+e',
      run: (editor) => editor.chain().focus().toggleCode().run(),
      active: (editor) => editor.isActive('code'),
      enabled: (editor) => editor.can().toggleCode(),
    },
    // Opens the link field: see Toolbar.
    {
      key: 'link',
      label: 'Link',
      icon: Link,
      shortcut: 'mod+k',
      run: () => undefined,
      active: (editor) => editor.isActive('link'),
      enabled: (editor) => editor.can().setMark('link', { href: '/' }),
    },
  ],
  [
    {
      key: 'bullets',
      label: 'Bulleted list',
      icon: List,
      shortcut: 'mod+shift+8',
      run: (editor) => editor.chain().focus().toggleBulletList().run(),
      active: (editor) => editor.isActive('bulletList') && !inTasks(editor.state),
      enabled: (editor) => editor.can().toggleBulletList(),
    },
    {
      key: 'numbers',
      label: 'Numbered list',
      icon: ListOrdered,
      shortcut: 'mod+shift+7',
      run: (editor) => editor.chain().focus().toggleOrderedList().run(),
      active: (editor) => editor.isActive('orderedList') && !inTasks(editor.state),
      enabled: (editor) => editor.can().toggleOrderedList(),
    },
    {
      key: 'tasks',
      label: 'Checklist',
      icon: ListChecks,
      shortcut: 'mod+shift+9',
      run: (editor) => toggleTasks(editor),
      active: (editor) => inTasks(editor.state),
      enabled: (editor) => inTasks(editor.state) || editor.can().toggleBulletList(),
    },
  ],
  [
    {
      key: 'quote',
      label: 'Quote',
      icon: Quote,
      shortcut: 'mod+shift+b',
      run: (editor) => editor.chain().focus().toggleBlockquote().run(),
      active: (editor) => editor.isActive('blockquote'),
      enabled: (editor) => editor.can().toggleBlockquote(),
    },
    {
      key: 'codeBlock',
      label: 'Code block',
      icon: SquareCode,
      shortcut: 'mod+alt+c',
      run: (editor) => editor.chain().focus().toggleCodeBlock().run(),
      active: (editor) => editor.isActive('codeBlock'),
      enabled: (editor) => editor.can().toggleCodeBlock(),
    },
    // In a table this is the table's menu: see Toolbar.
    {
      key: 'table',
      label: 'Table',
      icon: Table,
      run: (editor) => insertTable(editor),
      active: (editor) => editor.isActive('table'),
      enabled: (editor) => editor.isActive('table') || canInsertTable(editor),
    },
  ],
  [
    // Starts a comment on the selection: see Toolbar.
    {
      key: 'comment',
      label: 'Comment',
      icon: MessageSquarePlus,
      shortcut: 'mod+alt+m',
      run: () => undefined,
      enabled: (editor) => !editor.state.selection.empty,
    },
  ],
  [
    {
      key: 'undo',
      label: 'Undo',
      icon: Undo2,
      shortcut: 'mod+z',
      run: (editor) => editor.chain().focus().undo().run(),
      enabled: (editor) => editor.can().undo(),
    },
    {
      key: 'redo',
      label: 'Redo',
      icon: Redo2,
      shortcut: 'mod+shift+z',
      run: (editor) => editor.chain().focus().redo().run(),
      enabled: (editor) => editor.can().redo(),
    },
  ],
]

/** What goes into a page rather than changing its text: offered by the toolbar's Insert menu and by "/". */
const INSERTS: Tool[] = [
  {
    key: 'rule',
    label: 'Divider',
    icon: Minus,
    run: (editor) => editor.chain().focus().setHorizontalRule().run(),
    enabled: (editor) => editor.can().setHorizontalRule(),
  },
  // Opens the embed picker: see LivePage.
  {
    key: 'embed',
    label: 'Embed',
    icon: Blocks,
    run: () => undefined,
  },
  // Picks files to add to the page: see LivePage.
  {
    key: 'file',
    label: 'Add a picture or file',
    icon: Paperclip,
    run: () => undefined,
  },
]

const TOOL_BY_KEY = new Map([...TOOLS.flat(), ...INSERTS].map((tool) => [tool.key, tool]))

/** The "/" items the toolbar's Insert menu lists too: the things put into a page, then each module's picker. */
const INSERT_KEYS = new Set(['table', ...INSERTS.map((tool) => tool.key)])

/** The toolbar's tools "/" also offers, in the menu's order. */
const SLASH_TOOLS = ['h1', 'h2', 'h3', 'bullets', 'numbers', 'tasks', 'quote', 'codeBlock', 'table', 'rule', 'link', 'embed', 'file'] as const

/** Other words that find a tool in the "/" menu. */
const SLASH_WORDS: Partial<Record<(typeof SLASH_TOOLS)[number], string>> = {
  h1: 'title h1',
  h2: 'subtitle h2',
  h3: 'h3',
  bullets: 'unordered points',
  numbers: 'ordered steps',
  tasks: 'todo to-do tasks checkbox',
  quote: 'blockquote',
  codeBlock: 'snippet pre',
  table: 'grid rows columns',
  rule: 'line separator hr rule',
  link: 'url address',
  embed: 'show live task sheet board view',
  file: 'image photo upload attachment',
}

/** How long the part an address points at stays marked. */
const TARGET_MS = 2_400

function tableMenu(editor: Editor): MenuEntry[] {
  const run = (change: (chain: ChainedCommands) => ChainedCommands) => () => {
    change(editor.chain().focus()).run()
  }
  return [
    { label: 'Add row above', onSelect: run((chain) => chain.addRowBefore()) },
    { label: 'Add row below', onSelect: run((chain) => chain.addRowAfter()) },
    { label: 'Add column left', onSelect: run((chain) => chain.addColumnBefore()) },
    { label: 'Add column right', onSelect: run((chain) => chain.addColumnAfter()) },
    { separator: true },
    { label: 'Delete row', disabled: !editor.can().deleteRow(), onSelect: run((chain) => chain.deleteRow()) },
    { label: 'Delete column', disabled: !editor.can().deleteColumn(), onSelect: run((chain) => chain.deleteColumn()) },
    { label: 'Delete table', danger: true, onSelect: run((chain) => chain.deleteTable()) },
  ]
}

/** The formatting buttons, kept in step with where the cursor is. */
function Toolbar({
  blockOptions,
  controls,
  editor,
  filePicker: picker,
  inserts,
  onComment,
  onLink,
  onFiles,
}: {
  blockOptions: BlockMenuOptions
  controls: string
  editor: Editor
  filePicker: RefObject<HTMLInputElement | null>
  /** What can be put into the page: the same list "/" offers. */
  inserts: MenuEntry[]
  onComment: (() => void) | null
  onLink: () => void
  onFiles: (files: File[]) => void
}) {
  const [, redraw] = useReducer((count: number) => count + 1, 0)
  useEffect(() => {
    editor.on('transaction', redraw)
    return () => {
      editor.off('transaction', redraw)
    }
  }, [editor])
  return (
    <FormattingToolbar className="aw-live__tools" controls={controls}>
      {/* The block the cursor is in: what the handle beside a block does, for the keyboard and for touch. */}
      <div className="aw-live__group">
        <Menu
          items={blockMenu(editor, currentBlockIndex(editor), blockOptions)}
          label="Block"
          trigger={<IconButton icon={GripVertical} label="Block actions" onMouseDown={(event) => event.preventDefault()} size="sm" />}
        />
      </div>
      {TOOLS.map((group) => (
        <Fragment key={group[0].key}>
          {/* What goes into the page sits after the tools that shape its text. */}
          {group[0].key === 'comment' ? (
            <div className="aw-live__group">
              <Menu items={inserts} label="Insert" trigger={<IconButton icon={Plus} label="Insert" onMouseDown={(event) => event.preventDefault()} size="sm" />} />
            </div>
          ) : null}
          <div className="aw-live__group" hidden={group[0].key === 'comment' && !onComment}>
            {group.map((tool) => {
              if (tool.key === 'comment' && !onComment) return null
              const pressed = tool.active?.(editor)
              const table = tool.key === 'table' && pressed
              const button = (
                <IconButton
                  disabled={tool.enabled ? !tool.enabled(editor) : false}
                  icon={tool.icon}
                  key={tool.key}
                  label={tool.label}
                  onClick={tool.key === 'link' ? onLink : tool.key === 'comment' && onComment ? onComment : () => tool.run(editor)}
                  // Keep the page's selection when a button is pressed.
                  onMouseDown={(event) => event.preventDefault()}
                  pressed={tool.key === 'table' ? undefined : pressed}
                  shortcut={tool.shortcut ? formatShortcut(tool.shortcut) : undefined}
                  size="sm"
                  tooltip={!table}
                />
              )
              return table ? <Menu items={tableMenu(editor)} key={tool.key} label="Table" trigger={button} /> : button
            })}
          </div>
        </Fragment>
      ))}
      <input
        hidden
        multiple
        onChange={(event) => {
          const files = Array.from(event.target.files ?? [])
          event.target.value = ''
          if (files.length) onFiles(files)
        }}
        ref={picker}
        type="file"
      />
    </FormattingToolbar>
  )
}

/** Where a link goes: added to the selection, or the link the cursor is on changed or taken off. */
function LinkForm({ editor, onClose }: { editor: Editor; onClose: () => void }) {
  const [existing] = useState(() => currentLink(editor))
  const [address, setAddress] = useState(existing ?? '')
  const [error, setError] = useState<string | null>(null)
  const close = () => {
    onClose()
    editor.commands.focus()
  }
  const submit = (event: FormEvent) => {
    event.preventDefault()
    if (!setLink(editor, address)) {
      setError('Use a web address (https://…), an email address (mailto:…) or a path in this workspace (/…).')
      return
    }
    onClose()
  }
  return (
    <form
      className="aw-live__link"
      onKeyDown={(event) => {
        if (event.key !== 'Escape') return
        event.preventDefault()
        close()
      }}
      onSubmit={submit}
    >
      <TextField
        autoFocus
        className="aw-live__address"
        compact
        error={error}
        label="Link address"
        onChange={(event) => {
          setAddress(event.target.value)
          setError(null)
        }}
        placeholder="https://example.com"
        value={address}
      />
      <span className="aw-live__actions">
        <Button size="sm" type="submit" variant="primary">
          {existing ? 'Change link' : 'Add link'}
        </Button>
        {existing ? (
          <Button
            onClick={() => {
              removeLink(editor)
              onClose()
            }}
            size="sm"
          >
            Remove link
          </Button>
        ) : null}
        <Button onClick={close} size="sm" variant="ghost">
          Cancel
        </Button>
      </span>
    </form>
  )
}
