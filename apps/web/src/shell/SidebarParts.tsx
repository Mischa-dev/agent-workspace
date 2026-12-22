import { Children, isValidElement, useEffect, useId, useRef, useState, type LiHTMLAttributes, type ReactElement, type ReactNode } from 'react'
import { Link, NavLink, useLocation } from 'react-router-dom'

import { Avatar, Badge, Dots, Icon, IconButton, Menu, RowLabel, type ActorKind, type IconName, type MenuEntry } from '../ui'

type RowProps = { keep?: boolean }

/** A collapsible group. Collapsed, it still shows the current row and anything that needs you. */
export function SidebarSection({
  addLabel,
  children,
  label,
  menu,
  onAdd,
  onToggle,
  open: kept,
}: {
  addLabel?: string
  children: ReactNode
  label: string
  /** The section's own actions, behind a button beside its name. */
  menu?: MenuEntry[]
  onAdd?: () => void
  /** With `open`, the section's folding is kept by its owner, not here. */
  onToggle?: (open: boolean) => void
  open?: boolean
}) {
  const [remembered, setOpenState] = useState(true)
  const open = kept ?? remembered
  const setOpen = (next: boolean) => {
    if (onToggle) return onToggle(next)
    setOpenState(next)
  }
  const id = useId()
  const rows = Children.toArray(children).filter(
    (child) => open || (isValidElement(child) && (child as ReactElement<RowProps>).props.keep),
  )
  return (
    <section className="aw-section">
      <div className="aw-section__head">
        <button aria-controls={id} aria-expanded={open} className="aw-section__toggle" onClick={() => setOpen(!open)} type="button">
          <Icon className="aw-section__caret" name="chevron-down" size={14} />
          <span>{label}</span>
        </button>
        {menu ? (
          <Menu
            items={menu}
            label={`${label} section menu`}
            trigger={<IconButton className="aw-section__add" icon="more" label={`${label} section options`} size="sm" />}
          />
        ) : null}
        {onAdd ? <IconButton className="aw-section__add" icon="plus" label={addLabel ?? `Add to ${label}`} onClick={onAdd} size="sm" /> : null}
      </div>
      <ul className="aw-section__list" id={id}>
        {rows}
      </ul>
    </section>
  )
}

export type SidebarAttention = 'needs-you' | 'working' | 'failed' | 'done'

function AttentionMark({ kind }: { kind: SidebarAttention }) {
  if (kind === 'needs-you') return <span aria-hidden="true" className="aw-attn aw-attn--needs">Needs you</span>
  if (kind === 'working') return <Dots />
  if (kind === 'failed') {
    return (
      <span aria-hidden="true" className="aw-attn aw-attn--failed">
        <Icon name="triangle-alert" size={12} />
      </span>
    )
  }
  return (
    <span aria-hidden="true" className="aw-attn aw-attn--done">
      <Icon name="check" size={14} />
    </span>
  )
}

/** The row you are on comes into view when it is further down a long sidebar, as after a link or a reload. */
function useInView(active?: boolean) {
  const { pathname } = useLocation()
  const link = useRef<HTMLAnchorElement>(null)
  useEffect(() => {
    if (link.current?.getAttribute('aria-current') !== 'page') return
    const list = link.current.closest('.aw-sidebar__scroll')
    if (!list) return
    const row = link.current.getBoundingClientRect()
    const view = list.getBoundingClientRect()
    if (row.top < view.top || row.bottom > view.bottom) list.scrollTop += row.top - view.top - (view.height - row.height) / 2
  }, [active, pathname])
  return link
}

/** One row: a link with an icon or avatar, bold when unread, with optional state on the right. */
export function SidebarLink({
  active,
  attention,
  attentionLabel,
  avatar,
  badge,
  badgeLabel,
  dataAttention,
  end,
  icon,
  label,
  mark,
  meta,
  nested = false,
  onNavigate,
  onIntent,
  row,
  to,
  unread = false,
}: {
  /** Marks the row current for pages it holds besides its own, such as Tasks on Milestones. */
  active?: boolean
  attention?: SidebarAttention
  /** Spoken state, for example "Needs your response". */
  attentionLabel?: string
  /** `live` also shows how the account is doing now. */
  avatar?: { name: string; kind: ActorKind; seed?: string; live?: boolean }
  badge?: number
  /** What the number says aloud, such as "3 need you". */
  badgeLabel?: string
  dataAttention?: string
  end?: boolean
  icon?: IconName
  keep?: boolean
  label: string
  mark?: ReactNode
  meta?: string
  nested?: boolean
  onNavigate?: () => void
  /** A pointer rests on it or it takes focus: a chance to fetch what it opens (C2.29). */
  onIntent?: () => void
  /** Props for the row itself, such as dragging it to a new place. */
  row?: LiHTMLAttributes<HTMLLIElement>
  to: string
  unread?: boolean
}) {
  const link = useInView(active)
  const rowClass = (isActive: boolean) =>
    ['aw-item', isActive ? 'is-active' : '', unread || badge ? 'is-unread' : '', nested ? 'aw-item--nested' : ''].filter(Boolean).join(' ')
  const content = (
    <>
      {nested ? null : (
        <span className="aw-item__lead">
          {mark ?? (avatar ? <Avatar kind={avatar.kind} name={avatar.name} seed={avatar.seed} showPresence={avatar.live} size={20} working={avatar.live && attention === 'working'} /> : icon ? <Icon name={icon} /> : null)}
        </span>
      )}
      <RowLabel title={label} />
      {attentionLabel ? <span className="visually-hidden">, {attentionLabel}</span> : null}
      {attention || badge || meta ? (
        <span className="aw-item__trail">
          {attention ? <AttentionMark kind={attention} /> : null}
          {badge ? <Badge count={badge} label={badgeLabel} /> : null}
          {meta ? <span className="aw-item__meta">{meta}</span> : null}
        </span>
      ) : null}
    </>
  )
  return (
    <li data-attention={dataAttention} {...row}>
      {/* NavLink only marks its own path current, so a row that holds other pages marks itself. */}
      {active === undefined ? (
        <NavLink className={({ isActive }) => rowClass(isActive)} end={end} onClick={onNavigate} onFocus={onIntent} onPointerEnter={onIntent} ref={link} to={to}>
          {content}
        </NavLink>
      ) : (
        <Link aria-current={active ? 'page' : undefined} className={rowClass(active)} onClick={onNavigate} onFocus={onIntent} onPointerEnter={onIntent} ref={link} to={to}>
          {content}
        </Link>
      )}
    </li>
  )
}
