import { Forward } from 'lucide-react'
import { Link } from 'react-router-dom'

import { Markdown } from '../ui/markdown/Markdown'
import { readForwarded } from './quotedMessage'
import { formatDateTime, formatFullDate } from '../ui/time'
import '../styles/conversation.css'

/**
 * The message a forward quotes: read live for you, with a link back, when you
 * can see the original; else the copy its forwarder shared (AWD-323), marked
 * as shared and with no link. Someone who can't see the original, of a
 * forward that didn't share its text, sees only that a message was forwarded.
 */
export function ForwardedQuote({ value }: { value: unknown }) {
  const forwarded = readForwarded(value)
  if (!forwarded) return null
  if (!forwarded.available && !forwarded.shared) {
    return (
      <div className="aw-forward is-unavailable">
        <Forward aria-hidden="true" className="aw-icon" size={14} />
        <span>Forwarded from a conversation you can’t see. Its text wasn’t shared.</span>
      </div>
    )
  }
  const copy = !forwarded.available
  const meta = (
    <>
      <Forward aria-hidden="true" className="aw-icon" size={14} />
      <span className="aw-forward__author">{forwarded.authorName}</span>
      {forwarded.place ? <span className="aw-forward__place">in {forwarded.place}</span> : null}
      {forwarded.createdAt ? (
        <time className="aw-forward__time" dateTime={forwarded.createdAt} title={formatFullDate(forwarded.createdAt)}>
          {formatDateTime(forwarded.createdAt)}
        </time>
      ) : null}
    </>
  )
  return (
    <blockquote className="aw-forward" data-shared={copy ? 'true' : undefined}>
      {forwarded.href ? (
        <Link aria-label={`Open the original message from ${forwarded.authorName ?? 'someone'}`} className="aw-forward__meta" to={forwarded.href}>
          {meta}
        </Link>
      ) : (
        <div className="aw-forward__meta">{meta}</div>
      )}
      {forwarded.removed ? (
        <p className="aw-forward__removed">The original was removed.</p>
      ) : (
        <Markdown className="aw-forward__text" source={forwarded.text ?? ''} />
      )}
      {copy && !forwarded.removed ? (
        <p className="aw-forward__note">Shared by whoever forwarded it. You can’t open the original.</p>
      ) : null}
    </blockquote>
  )
}
