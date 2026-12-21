import type { Editor } from '@tiptap/core'
import { useState } from 'react'
import { useNavigate } from 'react-router-dom'

import { toastError } from '../../app/toastError'
import { uploadFile } from '../../files/api'
import { registeredEmbed } from '../../modules/embeds'
import { ConfirmDialog, IconButton, Menu, showToast, type MenuEntry } from '../../ui'
import { fileEmbed } from './embedModel'
import './embeds.css'

/**
 * What the writer can do with something shown in the page (AWD-340): open
 * it, copy its link, choose whether it keeps following its source, and take
 * it out. An embed follows its source unless it says otherwise. Where the
 * source keeps versions it can show again, the embed can stay on the one
 * that is current now; where what it shows can be held by the page itself
 * (values, a picture), the page can keep a copy, which is then the page's
 * own and read by everyone who reads the page.
 */
export function EmbedControls({ editor, element, href, label, pageId }: { editor: Editor; element: HTMLElement; href: string; label: string; pageId: string }) {
  const navigate = useNavigate()
  const found = registeredEmbed(href)
  const pin = found?.registration.pin
  const copy = found?.registration.copy
  const held = pin && found ? pin.held(found.params) : null
  const [busy, setBusy] = useState(false)
  const [asking, setAsking] = useState(false)
  const [failed, setFailed] = useState<string | null>(null)
  const name = label || 'what is shown'

  /** Where the embed is in the page now: it may have moved since it was drawn. */
  const place = () => {
    try {
      const at = editor.view.posAtDOM(element, 0)
      for (const position of [at, at - 1]) {
        const node = position >= 0 ? editor.state.doc.nodeAt(position) : null
        if (node?.type.name === 'embed' && node.attrs.href === href) return { position, node }
      }
    } catch {
      // The element is no longer part of the page.
    }
    return null
  }
  const setHref = (next: string) => {
    const spot = place()
    if (!spot) return false
    return editor
      .chain()
      .command(({ tr }) => {
        tr.setNodeMarkup(spot.position, undefined, { ...spot.node.attrs, href: next })
        return true
      })
      .run()
  }
  const stay = async () => {
    if (!pin || !found || busy) return
    setBusy(true)
    try {
      const next = await (await pin.stay()).default(href, found.params)
      if (setHref(next.href)) showToast({ tone: 'success', title: `Stays on ${next.held}`, description: 'It no longer changes when a newer one is saved.' })
    } catch (error) {
      toastError(`${name} still follows ${pin.follows}`, error)
    } finally {
      setBusy(false)
    }
  }
  const keep = async () => {
    if (!copy || !found || busy) return
    setBusy(true)
    setFailed(null)
    try {
      const made = await (await copy()).default(found.params)
      const { captionContent, pictureFile, tableContent } = await import('./keepCopy')
      const caption = captionContent(made.from, href, new Date(), made.kind === 'table' ? made.cut : undefined)
      let content
      if (made.kind === 'table') {
        content = [tableContent(made), caption]
      } else {
        const stored = await uploadFile({ kind: 'thing', thingKind: 'page', thingId: pageId })(await pictureFile(made), () => undefined, new AbortController().signal)
        content = [{ type: 'embed', attrs: fileEmbed(stored) }, caption]
      }
      const spot = place()
      if (!spot) throw new Error('It is no longer in the page.')
      editor
        .chain()
        .focus()
        .insertContentAt({ from: spot.position, to: spot.position + spot.node.nodeSize }, content)
        .run()
      setAsking(false)
      showToast({ tone: 'success', title: 'A copy is kept in the page', description: 'It stays as it is now. Undo brings the live one back.' })
    } catch (error) {
      setFailed(error instanceof Error && error.message ? error.message : 'The copy wasn’t made.')
    } finally {
      setBusy(false)
    }
  }
  const remove = () => {
    const spot = place()
    if (spot) editor.chain().focus().deleteRange({ from: spot.position, to: spot.position + spot.node.nodeSize }).run()
  }
  const copyLink = async () => {
    try {
      await navigator.clipboard.writeText(new URL(href, window.location.origin).toString())
      showToast({ tone: 'success', title: 'Link copied' })
    } catch (error) {
      toastError('The link wasn’t copied', error)
    }
  }

  const items: MenuEntry[] = [
    { label: 'Open', icon: 'arrow-right', onSelect: () => void navigate(href) },
    { label: 'Copy link', icon: 'link', onSelect: () => void copyLink() },
    ...(pin || copy ? [{ separator: true } as const] : []),
    ...(pin && held ? [{ label: `Follow ${pin.follows}`, icon: 'undo' as const, onSelect: () => void setHref(pin.follow(href)) }] : []),
    ...(pin && !held ? [{ label: 'Stay on what it shows now', icon: 'lock' as const, disabled: busy, onSelect: () => void stay() }] : []),
    ...(copy ? [{ label: 'Keep a copy here…', icon: 'copy' as const, disabled: busy, onSelect: () => setAsking(true) }] : []),
    { separator: true },
    { label: 'Remove from the page', icon: 'trash', danger: true, onSelect: remove },
  ]
  const state = held ? `Stays on ${held}` : pin ? `Follows ${pin.follows}` : copy ? 'Follows its source' : null

  return (
    <div className="aw-embedbar">
      {state ? <span className="aw-embedbar__state">{state}</span> : null}
      <Menu items={items} label={`Actions for ${name}`} placement="bottom-end" trigger={<IconButton icon="more" label={`Actions for ${name}`} size="sm" />} />
      <ConfirmDialog busy={busy} confirmLabel="Keep a copy" error={failed} onClose={() => setAsking(false)} onConfirm={() => void keep()} open={asking} title="Keep a copy in this page?" tone="primary">
        What {name} shows now is copied into the page and takes the place of the live one. The copy no longer changes with its source, and everyone who can read this page reads it, including people
        who can’t open the source.
      </ConfirmDialog>
    </div>
  )
}
