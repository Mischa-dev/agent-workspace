import { useState, type FormEvent } from 'react'

import { toastError } from '../app/mutations'
import { Button, Dialog, Icon, IconButton, showToast, TextField } from '../ui'
import './files.css'
import { checkLinkAddress, linkLabel, MAX_LINK_LENGTH } from './model'

/** A link as a card needs it: one sent or attached, or one waiting in a composer. */
export type LinkCard = { id: string; url: string; host: string; title?: string | null }

async function copyAddress(url: string) {
  try {
    if (!navigator.clipboard) throw new Error('This browser can’t copy from here.')
    await navigator.clipboard.writeText(url)
    showToast({ tone: 'success', title: 'Link copied' })
  } catch (reason) {
    toastError('The link wasn’t copied', reason)
  }
}

/**
 * External links as compact cards: a link icon, the title (or the address),
 * and the host it really goes to. Opening goes to a new tab with no referrer;
 * the app never fetches the address itself.
 */
export function LinkAttachments({
  links,
  onRemove,
  label = 'Attached links',
  waiting = false,
}: {
  links: LinkCard[]
  onRemove?: (link: LinkCard) => void
  label?: string
  /** Waiting in a composer: no copying yet, and taking one out is an ✕, as for files. */
  waiting?: boolean
}) {
  if (links.length === 0) return null
  return (
    <ul aria-label={label} className="aw-links">
      {links.map((link) => {
        const name = linkLabel(link)
        return (
          <li className="aw-file aw-link" key={link.id}>
            <a className="aw-file__main" href={link.url} rel="noopener noreferrer" target="_blank" title={link.url}>
              <span aria-hidden="true" className="aw-file__icon">
                <Icon name="link" size={18} />
              </span>
              <span className="aw-file__text">
                <span className="aw-file__name">
                  <span>{name}</span>
                </span>
                <span className="aw-file__meta aw-link__host">{link.host}</span>
              </span>
              <Icon name="external" />
            </a>
            {waiting ? null : <IconButton icon="copy" label={`Copy link to ${name}`} onClick={() => void copyAddress(link.url)} size="sm" />}
            {onRemove ? <IconButton icon={waiting ? 'x' : 'trash'} label={`Remove ${name}`} onClick={() => onRemove(link)} size="sm" /> : null}
          </li>
        )
      })}
    </ul>
  )
}

/** What the dialog hands back: an address checked as the server will, and a title if one was typed. */
export type NewLink = { url: string; host: string; title: string | null }

/** Asks for an address and an optional title. `onAdd` may throw to keep the dialog open with its words. */
export function AddLinkDialog({
  onAdd,
  onClose,
  open,
  busy = false,
}: {
  onAdd: (link: NewLink) => void | Promise<void>
  onClose: () => void
  open: boolean
  busy?: boolean
}) {
  const [address, setAddress] = useState('')
  const [title, setTitle] = useState('')
  const [error, setError] = useState<string | null>(null)
  const [saving, setSaving] = useState(false)
  const close = () => {
    setAddress('')
    setTitle('')
    setError(null)
    onClose()
  }
  const submit = async (event: FormEvent<HTMLFormElement>) => {
    event.preventDefault()
    const checked = checkLinkAddress(address)
    if ('error' in checked) {
      setError(checked.error)
      return
    }
    setSaving(true)
    try {
      await onAdd({ ...checked, title: title.trim().replace(/\s+/g, ' ') || null })
      setAddress('')
      setTitle('')
      setError(null)
    } catch {
      // The caller said why; the words stay for another try.
    } finally {
      setSaving(false)
    }
  }
  return (
    <Dialog
      dirty={Boolean(address.trim() || title.trim())}
      footer={
        <>
          <Button onClick={close} variant="ghost">
            Cancel
          </Button>
          <Button busy={busy || saving} icon="link" type="submit" variant="primary">
            Add link
          </Button>
        </>
      }
      onClose={close}
      onSubmit={(event) => void submit(event)}
      open={open}
      title="Add a link"
      width={440}
    >
      <TextField
        autoCapitalize="off"
        autoComplete="url"
        autoCorrect="off"
        data-autofocus=""
        error={error ?? undefined}
        hint="Any http or https address. It’s saved as written, and the app never visits it."
        inputMode="url"
        label="Address"
        maxLength={MAX_LINK_LENGTH}
        onChange={(event) => {
          setAddress(event.target.value)
          if (error) setError(null)
        }}
        placeholder="https://"
        spellCheck={false}
        value={address}
      />
      <TextField
        label="Title (optional)"
        maxLength={300}
        onChange={(event) => setTitle(event.target.value)}
        placeholder="Shown instead of the address"
        value={title}
      />
    </Dialog>
  )
}
