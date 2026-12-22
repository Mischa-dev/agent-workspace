import { useState, type ReactNode } from 'react'

import { Banner, Icon, ListSkeleton, describeError } from '../../ui'
import { saidBy } from './ask'
import './controls.css'

/**
 * One part of an agent's settings, closed until someone wants it: its name,
 * what it is set to now, and the part itself once opened. The computer is
 * only asked for what is open.
 */
export function ControlPart({
  children,
  id,
  now,
  title,
}: {
  children: () => ReactNode
  id: string
  /** What it is set to, when that fits on the line. */
  now?: ReactNode
  title: string
}) {
  const [open, setOpen] = useState(false)
  return (
    <details className="aw-control" data-part={`agent-${id}`} onToggle={(event) => setOpen(event.currentTarget.open)}>
      <summary className="aw-control__head">
        <Icon className="aw-control__chevron" name="chevron-right" size={16} />
        <span className="aw-control__title">{title}</span>
        {now ? <span className="aw-control__now">{now}</span> : null}
      </summary>
      {open ? <div className="aw-control__body">{children()}</div> : null}
    </details>
  )
}

type Asked<T> = { data: T | undefined; error: unknown; isError: boolean; refetch: () => unknown }

/** The answer from the computer, or what stands in for it while there is none. */
export function Answered<T>({ asked, children, label }: { asked: Asked<T>; children: (value: T) => ReactNode; label: string }) {
  if (asked.data !== undefined) return <>{children(asked.data)}</>
  if (asked.isError) {
    return (
      <Banner onRetry={() => void asked.refetch()} tone="danger">
        {saidBy(asked.error, describeError)}
      </Banner>
    )
  }
  return <ListSkeleton label={label} rows={2} />
}

/** Why a change wasn't made, beside what was being changed. */
export function NotSaved({ error }: { error: unknown }) {
  if (!error) return null
  return <Banner tone="danger">{`That wasn’t saved. ${saidBy(error, describeError)}`}</Banner>
}
