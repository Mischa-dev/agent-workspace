import type { MouseEventHandler, ReactNode } from 'react'

import { Avatar, Icon, RowLabel, actorKind, countLabel } from '../ui'
import { formatDateLabel } from '../ui/pickers'
import type { PickerField } from './FieldPicker'
import { workItemHref } from './links'
import type { ListRow } from './listRows'
import { TaskGlyph } from './TaskGlyph'
import type { WorkItemCard, WorkItemGroupBy } from './types'
import { PriorityIcon, StatusIcon } from './WorkItemIcons'
import { WorkItemLabels } from './WorkItemLabels'
import { isOverdue } from './taskDisplay'
import { ALL_FIELDS, type CardFields } from './cardFields'
import { WaitingMark } from './WaitingOn'
import { isWaitingCategory } from './waitingModel'
import '../styles/work.css'

/** Use the same selection gesture and key label on a card and in a row. */
export function TaskCheck({ card, onClick, selected }: {
  card: WorkItemCard
  onClick: MouseEventHandler<HTMLInputElement>
  selected: boolean
}) {
  return (
    <label className="aw-tasks__check">
      <input
        aria-label={`Select ${card.key}`}
        checked={selected}
        className="aw-check__input"
        onChange={() => undefined}
        onClick={onClick}
        tabIndex={-1}
        type="checkbox"
      />
      <span aria-hidden className="aw-check__box">
        <Icon name="check" size={12} />
      </span>
    </label>
  )
}

/** When the details column is gone, keep a blocker or active claim beside the title. */
export function TaskLink({ card, fields, layout, onClick }: {
  card: WorkItemCard
  fields: CardFields
  layout: 'board' | 'phone' | 'row'
  onClick: MouseEventHandler<HTMLAnchorElement>
}) {
  const board = layout === 'board'
  const phone = layout === 'phone'
  const blocker = card.blockedReason
    ? `Blocked · ${card.blockedReason}`
    : card.openBlockerCount > 0 ? `Blocked by ${countLabel(card.openBlockerCount, 'task')}` : null
  const context = blocker ?? (card.claimedBy ? `${card.claimedBy.displayName} is working on this` : null)
  const detail = phone ? [context ?? card.status.name, fields.keys ? card.key : null].filter(Boolean).join(' · ') : board ? context : null
  const title = layout === 'row' && fields.keys ? <><span className="aw-tasks__phonekey">{card.key} </span>{card.title}</> : card.title
  return (
    <a
      className={board ? 'aw-tcard__title' : phone ? 'aw-tasks__title is-twoline' : 'aw-tasks__title'}
      draggable={board ? false : undefined}
      href={workItemHref(card.projectId, card.id)}
      onClick={onClick}
      tabIndex={-1}
      title={card.title}
    >
      <RowLabel detail={detail ? <span className={blocker ? 'aw-tasks__blocked' : undefined}>{detail}</span> : null} title={title} wrap={board || phone} />
    </a>
  )
}

/** Small marks for what else is true of a task: blocked, subtasks, milestone, labels. */
export function TaskBadges({ card, compact = false, fields = ALL_FIELDS }: { card: WorkItemCard; compact?: boolean; fields?: CardFields }) {
  const blocked = Boolean(card.blockedReason) || card.openBlockerCount > 0
  return (
    <span className="aw-taskmeta">
      {fields.waiting && !compact && isWaitingCategory(card.status.semanticCategory) ? <WaitingMark card={card} /> : null}
      {blocked && !compact ? (
        <span className="aw-taskmeta__item is-blocked" title={card.blockedReason ?? `Waiting on ${countLabel(card.openBlockerCount, 'open task')}`}>
          <TaskGlyph name="blocked" />
          <span className="aw-taskmeta__text">{card.blockedReason ? 'Blocked' : `Blocked by ${card.openBlockerCount}`}</span>
        </span>
      ) : null}
      {card.claimedBy && (!compact || blocked) ? (
        <span className={actorKind(card.claimedBy.kind) === 'person' ? 'aw-taskmeta__item' : 'aw-taskmeta__item is-claimed'} title={`${card.claimedBy.displayName} is working on this`}>
          {actorKind(card.claimedBy.kind) === 'person' ? (
            <Avatar kind="person" name={card.claimedBy.displayName} seed={card.claimedBy.id} size={14} />
          ) : (
            <Icon name="bot" size={14} />
          )}
          <span className="visually-hidden">Claimed by {card.claimedBy.displayName}</span>
        </span>
      ) : null}
      {card.subtaskCount > 0 ? (
        <span className="aw-taskmeta__item" title={`${card.subtasksDone} of ${card.subtaskCount} subtasks done`}>
          <TaskGlyph name="subtasks" />
          <span className="aw-taskmeta__text">
            {card.subtasksDone}/{card.subtaskCount}
          </span>
        </span>
      ) : null}
      {card.milestone && fields.milestone && !compact ? (
        <span className="aw-taskmeta__item" title={`Milestone: ${card.milestone.name}`}>
          <TaskGlyph name="milestone" />
          <span className="aw-taskmeta__text aw-taskmeta__name">{card.milestone.name}</span>
        </span>
      ) : null}
      {fields.labels ? <WorkItemLabels fit labels={card.labels} /> : null}
    </span>
  )
}

export function DueDate({ card }: { card: Pick<WorkItemCard, 'dueDate' | 'status'> }) {
  if (!card.dueDate) return null
  const overdue = isOverdue(card)
  const full = formatDateLabel(card.dueDate, { weekday: 'long', month: 'long', day: 'numeric', year: 'numeric' })
  return (
    <span className={overdue ? 'aw-due is-overdue' : 'aw-due'} title={overdue ? `Overdue since ${full}` : `Due ${full}`}>
      {overdue ? <span className="visually-hidden">Overdue, </span> : null}
      {formatDateLabel(card.dueDate)}
    </span>
  )
}

export function AssigneeMark({ card, size = 22 }: { card: Pick<WorkItemCard, 'assignee'>; size?: number }) {
  return card.assignee ? (
    <Avatar kind={actorKind(card.assignee.kind)} label name={card.assignee.displayName} seed={card.assignee.actorId} size={size} />
  ) : (
    <span aria-label="Unassigned" className="aw-tasks__nobody" role="img">
      <Icon name="unassigned" size={16} />
    </span>
  )
}

/** A cell button that opens a picker. It isn't a tab stop: the row is, and its letter keys open the same pickers. */
export function PickerCell({
  children,
  field,
  label,
  onPick,
}: {
  children: ReactNode
  field: PickerField
  label: string
  onPick: (field: PickerField, anchor: HTMLElement) => void
}) {
  return (
    <button aria-label={label} className="aw-tasks__cellbtn" onClick={(event) => onPick(field, event.currentTarget)} tabIndex={-1} type="button">
      {children}
    </button>
  )
}

export function GroupHeader({
  groupBy,
  onToggle,
  row,
  statusCategory,
}: {
  groupBy: WorkItemGroupBy | null
  onToggle: () => void
  row: Extract<ListRow, { kind: 'group' }>
  statusCategory?: string
}) {
  return (
    <button aria-expanded={!row.collapsed} className="aw-tasks__group" onClick={onToggle} tabIndex={-1} type="button">
      <Icon className={row.collapsed ? 'aw-tasks__chevron' : 'aw-tasks__chevron is-open'} name="chevron-right" size={14} />
      {row.color ? <span aria-hidden="true" className="aw-label__dot" style={{ backgroundColor: row.color }} /> : null}
      {groupBy === 'status' && statusCategory ? <StatusIcon category={statusCategory} /> : null}
      {groupBy === 'priority' && row.groupKey !== 'none' ? <PriorityIcon decorative priority={row.groupKey as WorkItemCard['priority']} /> : null}
      <span className="aw-tasks__grouplabel">{row.label || 'None'}</span>
      <span className="aw-tasks__groupcount">{row.count ?? row.loaded}</span>
    </button>
  )
}

/** The row at the bottom of the list that opens and closes the done section. */
export function DoneToggle({ count, onToggle, open }: { count: number; onToggle: () => void; open: boolean }) {
  return (
    <button aria-expanded={open} className="aw-tasks__group aw-tasks__donetoggle" onClick={onToggle} tabIndex={-1} type="button">
      <Icon className={open ? 'aw-tasks__chevron is-open' : 'aw-tasks__chevron'} name="chevron-right" size={14} />
      <StatusIcon category="completed" />
      <span className="aw-tasks__grouplabel">
        {open ? 'Hide done' : 'Show done'} ({count.toLocaleString()})
      </span>
    </button>
  )
}
