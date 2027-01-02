import { useCallback, useEffect, useMemo, useRef, useState, type MouseEvent, type ReactNode } from 'react'

import { useProjectExperience } from '../experience/layout'
import { Button, EmptyState, ErrorState, Icon, ListSkeleton, StatusChip, countLabel } from '../ui'
import { Table, type TableColumn, type TableRow } from '../ui/pickers'
import { useFields } from '../fields/api'
import { FieldValueView } from '../fields/FieldValueView'
import { fieldIdOf } from '../fields/fieldModel'
import { FieldPicker, type PickerField, type PickResult } from './FieldPicker'
import { pickerShown, useCardFields, type CardFields } from './cardFields'
import { AssigneeMark, DoneToggle, DueDate, GroupHeader, PickerCell, TaskBadges, TaskCheck, TaskLink } from './ListCells'
import { LIST_COLUMNS } from './taskDisplay'
import { PriorityIcon, StatusIcon } from './WorkItemIcons'
import { useCoarsePointer, usePhoneWidth } from '../ui/useCoarsePointer'
import { tucksDone, withoutDone } from './doneModel'
import { listQuery, type ListState } from './listModel'
import { buildListRows, DONE_GROUP, DONE_LOADING, visibleTaskIds, withDoneRows, type ListRow } from './listRows'
import type { Notice } from './notice'
import { useWorkItemGroups, useWorkItemPages } from './planningHooks'
import { SelectionBar } from './SelectionBar'
import { useDoneCount, useDoneItems } from './useDoneWork'
import { editableCard, emptySelection, keepLoaded, MAX_BULK, pick, pickerCurrent, pickerTargets, selectableCard, selectAll, toggleOne, type Selection } from './selectionModel'
import { pageHasFocus, useOpenAsYouGo, useTaskShortcuts } from './shortcutKeys'
import { editErrorMessage, useApplyPick } from './taskEdits'
import type { WorkItemCard, WorkItemWorkflow } from './types'
import { useRowHeight } from '../ui/useRowHeight'
import { useWindowedRows } from '../ui/useWindowedRows'
import { PICKER_KEYS } from '../views/viewKeys'
import '../styles/work.css'


/**
 * Custom field columns go just before the assignee, which ends the row, or
 * at the end without it. Beside them the details column gives up some room,
 * so the title keeps enough to read.
 */
function withCustomColumns(columns: TableColumn[], custom: TableColumn[]): TableColumn[] {
  if (!custom.length) return columns
  const narrowed = columns.map((column) => (column.id === 'details' ? { ...column, width: 'minmax(0, min(160px, 15%))' } : column))
  const at = narrowed.findIndex((column) => column.id === 'assignee')
  return at < 0 ? [...narrowed, ...custom] : [...narrowed.slice(0, at), ...custom, ...narrowed.slice(at)]
}

type PickerState = { field: PickerField; anchor: HTMLElement; targets: WorkItemCard[] }

function taskCells({
  card,
  disabled,
  fields,
  twoLine = false,
  onOpen,
  onPick,
  onSelect,
  selected,
}: {
  card: WorkItemCard
  disabled: boolean
  fields: CardFields
  /** Phones: the title on one line, the key and status under it. */
  twoLine?: boolean
  onOpen: (card: WorkItemCard, event: MouseEvent<HTMLAnchorElement>) => void
  onPick: (card: WorkItemCard, field: PickerField, anchor: HTMLElement) => void
  onSelect: (card: WorkItemCard, event: MouseEvent<HTMLInputElement>) => void
  selected: boolean
}): Record<string, ReactNode> {
  const editable = !disabled && editableCard(card)
  const pick = (field: PickerField, anchor: HTMLElement) => onPick(card, field, anchor)
  return {
    select: disabled || !selectableCard(card) ? null : <TaskCheck card={card} onClick={(event) => onSelect(card, event)} selected={selected} />,
    priority: editable ? (
      <PickerCell field="priority" label={`Priority of ${card.key}, change`} onPick={pick}>
        <PriorityIcon priority={card.priority} />
      </PickerCell>
    ) : (
      <PriorityIcon priority={card.priority} />
    ),
    key: <span className="aw-tasks__key">{card.key}</span>,
    status: editable ? (
      <PickerCell field="status" label={`Status of ${card.key}: ${card.status.name}, change`} onPick={pick}>
        <StatusIcon category={card.status.semanticCategory} label={card.status.name} />
      </PickerCell>
    ) : (
      <StatusIcon category={card.status.semanticCategory} label={card.status.name} />
    ),
    title: (
      <>
        <TaskLink card={card} fields={fields} layout={twoLine ? 'phone' : 'row'} onClick={(event) => onOpen(card, event)} />
        {card.archivedAt ? <StatusChip tone="muted">Archived</StatusChip> : null}
      </>
    ),
    details: <TaskBadges card={card} fields={fields} />,
    due: <DueDate card={card} />,
    assignee: editable ? (
      <PickerCell field="assignee" label={card.assignee ? `Assigned to ${card.assignee.displayName}, change` : `Assign ${card.key}`} onPick={pick}>
        <AssigneeMark card={card} />
      </PickerCell>
    ) : (
      <AssigneeMark card={card} />
    ),
  }
}

/**
 * The list view: dense rows, grouped or not, drawn a screenful at a time and
 * loaded page by page as you scroll. Every row's status, priority, assignee,
 * labels and milestone change from a picker, by click or by letter key.
 */
export function WorkItemList({
  disabled,
  emptyAction,
  hasFilters,
  notify,
  onClearFilters,
  onClosePanel,
  onManageLabels,
  onOpenTask,
  onToggleDone,
  openTaskId,
  projectId,
  state,
  workflow,
}: {
  disabled: boolean
  emptyAction: ReactNode
  hasFilters: boolean
  notify: (notice: Notice) => void
  onClearFilters: () => void
  onClosePanel: () => void
  onManageLabels?: () => void
  onOpenTask: (id: string) => void
  onToggleDone: () => void
  openTaskId: string | null
  projectId: string
  state: ListState
  workflow: WorkItemWorkflow
}) {
  // Done and canceled tasks sit in their own section at the bottom, behind the Show done toggle.
  const tucked = tucksDone(state.filters)
  const query = useMemo(() => (tucked ? withoutDone(listQuery(state)) : listQuery(state)), [state, tucked])
  const queryKey = JSON.stringify(query)
  const pages = useWorkItemPages(projectId, query)
  const groups = useWorkItemGroups(projectId, query, Boolean(state.groupBy))
  const fields = useCardFields(projectId)
  const experience = useProjectExperience(projectId)
  // Custom fields (AWD-89) a view shows as columns, by `field:<id>`, before the assignee.
  const projectFields = useFields({ projectId })
  const customColumns = (experience.shows('task.custom_fields') ? (state.fields ?? []) : []).flatMap((key) => {
    const field = projectFields.data?.fields.find((entry) => entry.id === fieldIdOf(key))
    return field ? [{ key, field }] : []
  })
  const doneCount = useDoneCount(projectId, state.filters, workflow, tucked)
  const done = useDoneItems(projectId, query, tucked && state.showDone)
  const [collapsedState, setCollapsedState] = useState<{ groupBy: string | null; keys: Set<string> }>({ groupBy: null, keys: new Set() })
  const collapsed = useMemo(
    () => (collapsedState.groupBy === state.groupBy ? collapsedState.keys : new Set<string>()),
    [collapsedState, state.groupBy],
  )
  const [selectionState, setSelection] = useState<Selection>(emptySelection)
  const [activeKey, setActiveKey] = useState<string | null>(null)
  const [picker, setPicker] = useState<PickerState | null>(null)
  const focusWanted = useRef(false)
  const bodyRef = useRef<HTMLDivElement>(null)
  const applyPick = useApplyPick()
  const coarse = useCoarsePointer()

  const openItems = useMemo(() => pages.data?.pages.flatMap((page) => page.items) ?? [], [pages.data])
  const items = useMemo(() => (done.items.length ? [...openItems, ...done.items] : openItems), [done.items, openItems])
  const total = pages.data?.pages[0]?.total ?? 0
  const rows = useMemo(
    () =>
      withDoneRows(
        buildListRows({
          items: openItems,
          grouped: Boolean(state.groupBy),
          groups: groups.data,
          collapsed,
          hasMore: Boolean(pages.hasNextPage),
        }),
        { count: tucked ? doneCount : 0, open: state.showDone, items: done.items, hasMore: done.hasMore },
      ),
    [collapsed, done.hasMore, done.items, doneCount, groups.data, openItems, pages.hasNextPage, state.groupBy, state.showDone, tucked],
  )
  const cardsById = useMemo(() => new Map(items.map((item) => [item.id, item])), [items])
  const selectable = useMemo(() => new Set(disabled ? [] : items.filter(selectableCard).map((card) => card.id)), [disabled, items])
  const order = useMemo(() => visibleTaskIds(rows).filter((id) => selectable.has(id)), [rows, selectable])
  const selection = useMemo(() => keepLoaded(selectionState, selectable), [selectable, selectionState])
  const phone = usePhoneWidth()
  const [choosing, setChoosing] = useState(false)
  const choosingRows = phone && (choosing || selection.ids.size > 0)
  const clearSelection = () => {
    setChoosing(false)
    setSelection(emptySelection)
  }
  const rowHeight = useRowHeight()
  // Allow a second title line and one status line without upsetting the virtual offsets.
  const taskRowHeight = phone ? 68 : rowHeight
  const heights = useMemo(() => rows.map((row) => (row.kind === 'task' ? taskRowHeight : rowHeight)), [rowHeight, rows, taskRowHeight])
  const windowed = useWindowedRows(bodyRef, heights)
  const statusCategories = useMemo(() => new Map(workflow.statuses.map((status) => [status.id, status.semanticCategory])), [workflow.statuses])

  // Filters changed: the selection and focus belong to the old list.
  const [shownQuery, setShownQuery] = useState(queryKey)
  if (shownQuery !== queryKey) {
    setShownQuery(queryKey)
    clearSelection()
    setActiveKey(null)
  }

  // Load the next page when its placeholder row scrolls into view.
  const shownLoading = rows.slice(windowed.start, windowed.end).filter((row) => row.kind === 'loading').map((row) => row.key)
  const loadingVisible = shownLoading.some((key) => key !== DONE_LOADING)
  const doneLoadingVisible = shownLoading.includes(DONE_LOADING)
  const { fetchNextPage, hasNextPage, isFetchingNextPage, isFetchNextPageError } = pages
  useEffect(() => {
    if (loadingVisible && hasNextPage && !isFetchingNextPage && !isFetchNextPageError) void fetchNextPage()
  }, [fetchNextPage, hasNextPage, isFetchNextPageError, isFetchingNextPage, loadingVisible])
  const fetchMoreDone = done.fetchMore
  useEffect(() => {
    if (doneLoadingVisible) fetchMoreDone()
  }, [doneLoadingVisible, fetchMoreDone])

  const focusable = useMemo(() => rows.filter((row) => row.kind !== 'loading'), [rows])
  const rowKeys = useMemo(() => rows.map((row) => row.kind === 'loading' ? null : row.key), [rows])
  const currentKey = activeKey && rows.some((row) => row.key === activeKey) ? activeKey : null

  useEffect(() => {
    if (!focusWanted.current || !currentKey) return
    focusWanted.current = false
    bodyRef.current?.querySelector<HTMLElement>(`[data-row-key="${CSS.escape(currentKey)}"]`)?.focus({ preventScroll: true })
  })

  const activate = useCallback(
    (key: string, focus: boolean) => {
      setActiveKey(key)
      const index = rows.findIndex((row) => row.key === key)
      if (index >= 0) windowed.scrollToIndex(index)
      focusWanted.current = focus
    },
    [rows, setActiveKey, windowed],
  )

  const toggleGroup = (groupKey: string) => {
    if (groupKey === DONE_GROUP) return onToggleDone()
    const keys = new Set(collapsed)
    if (keys.has(groupKey)) keys.delete(groupKey)
    else keys.add(groupKey)
    setCollapsedState({ groupBy: state.groupBy, keys })
  }

  const rowByKey = (key: string) => rows.find((row) => row.key === key)
  const selectedCards = () => [...selection.ids].flatMap((id) => cardsById.get(id) ?? [])

  const openPicker = (field: PickerField, anchor: HTMLElement, card?: WorkItemCard) => {
    if (disabled) return
    const targets = pickerTargets(selectedCards(), card)
    if (!targets.length) return
    if (targets.length > MAX_BULK) {
      notify({ tone: 'info', title: `Bulk changes take up to ${countLabel(MAX_BULK, 'task')} at a time`, description: 'Select fewer and try again.' })
      return
    }
    setPicker({ field, anchor, targets })
  }

  const onPickResult = (result: PickResult) => {
    if (!picker) return
    const targets = picker.targets
    applyPick.mutate(
      { projectId, result, targets },
      {
        onSuccess: () => {
          if (targets.length > 1) notify({ tone: 'success', title: `Changed ${countLabel(targets.length, 'task')}` })
        },
        onError: (error) =>
          notify({
            tone: 'danger',
            title: targets.length === 1 ? `${targets[0].key} didn’t change` : `${countLabel(targets.length, 'task')} didn’t change`,
            description: editErrorMessage(error),
          }),
      },
    )
  }

  // The side panel follows the keyboard selection; a click or Enter opens at once.
  const following = useOpenAsYouGo((id) => {
    if (id !== openTaskId) onOpenTask(id)
  })
  const openNow = (id: string) => {
    following.cancel()
    onOpenTask(id)
  }
  const follow = (key: string) => {
    const row = rowByKey(key)
    if (row?.kind === 'task') following.follow(row.item.id)
  }

  const onRowSelect = (card: WorkItemCard, event: { shiftKey: boolean; metaKey: boolean; ctrlKey: boolean }) => {
    if (!selectable.has(card.id)) return
    setSelection(pick(selection, card.id, order, { shift: event.shiftKey, toggle: event.metaKey || event.ctrlKey }))
  }

  useTaskShortcuts(!picker, (event) => {
    const key = event.key.toLowerCase()
    if (order.length && (event.metaKey || event.ctrlKey) && key === 'a' && bodyRef.current?.contains(document.activeElement)) {
      setSelection(selectAll(order))
      if (order.length > MAX_BULK) notify({ tone: 'info', title: `Selected the first ${countLabel(MAX_BULK, 'task')}`, description: `Bulk changes take up to ${MAX_BULK} at a time.` })
      return true
    }
    if (event.metaKey || event.ctrlKey) return false
    if (key === 'escape') {
      following.cancel()
      if (openTaskId) onClosePanel()
      else if (selection.ids.size || choosingRows) clearSelection()
      else return false
      return true
    }
    // J and K work from anywhere but a field; the arrows, Home and End once
    // focus is on a row (the table moves it) or nowhere in particular.
    const step = key === 'j' || (key === 'arrowdown' && pageHasFocus()) ? 1 : key === 'k' || (key === 'arrowup' && pageHasFocus()) ? -1 : 0
    const end = (key === 'home' || key === 'end') && pageHasFocus() ? key : null
    if (step || end) {
      if (!focusable.length) return false
      const index = focusable.findIndex((row) => row.key === currentKey)
      const next = end === 'home' ? 0 : end === 'end' ? focusable.length - 1 : index < 0 ? 0 : Math.max(0, Math.min(focusable.length - 1, index + step))
      activate(focusable[next].key, true)
      follow(focusable[next].key)
      return true
    }
    const row = currentKey ? rowByKey(currentKey) : undefined
    if (key === 'x' && row?.kind === 'task' && selectable.has(row.item.id)) {
      setSelection(toggleOne(selection, row.item.id))
      return true
    }
    if (key === 'enter' && row && pageHasFocus()) {
      if (row.kind === 'task') openNow(row.item.id)
      else if (row.kind === 'group') toggleGroup(row.groupKey)
      return true
    }
    const field = PICKER_KEYS[key]
    if (field && !event.shiftKey && pickerShown(field, fields)) {
      const element = currentKey ? bodyRef.current?.querySelector<HTMLElement>(`[data-row-key="${CSS.escape(currentKey)}"]`) : null
      const card = row?.kind === 'task' ? row.item : undefined
      if (!card && !selection.ids.size) return false
      openPicker(field, element ?? bodyRef.current ?? document.body, card)
      return true
    }
    return false
  })

  if (pages.isPending) return <ListSkeleton label={`Loading ${experience.word('task', 'many')}`} rows={6} />
  if (pages.isError && !pages.data) return <ErrorState error={pages.error} onRetry={() => void pages.refetch()} title={`${experience.label('task', 'many')} didn’t load`} />
  if (items.length === 0 && !pages.hasNextPage && !(tucked && doneCount > 0)) {
    return (
      <EmptyState
        action={hasFilters ? <Button onClick={onClearFilters}>Clear filters</Button> : emptyAction}
        icon="work"
        title={hasFilters ? `No matching ${experience.word('task', 'many')}` : `No ${experience.word('task', 'many')} yet`}
      >
        {hasFilters ? 'Try a different search, or clear some filters.' : 'Write down what needs doing, then hand it to a person or an agent.'}
      </EmptyState>
    )
  }

  const tableRows: TableRow[] = rows.slice(windowed.start, windowed.end).map((row, offset) => toTableRow(row, windowed.start + offset + 1))

  function toTableRow(row: ListRow, index: number): TableRow {
    if (row.kind === 'loading') {
      const doneRow = row.key === DONE_LOADING
      return {
        key: row.key,
        index,
        inert: true,
        height: rowHeight,
        full: (doneRow ? done.failed : isFetchNextPageError) ? (
          <span className="aw-tasks__loading">
            More tasks didn’t load.
            <Button onClick={doneRow ? done.retry : () => void fetchNextPage()} size="sm">
              Try again
            </Button>
          </span>
        ) : (
          <span className="aw-tasks__loading" role="status">
            <Icon className="aw-spin" name="loader" size={14} /> Loading more…
          </span>
        ),
      }
    }
    if (row.kind === 'group' && row.groupKey === DONE_GROUP) {
      return {
        key: row.key,
        index,
        height: rowHeight,
        className: 'aw-tasks__grouprow',
        label: `${row.collapsed ? 'Show' : 'Hide'} done and canceled, ${countLabel(row.count ?? row.loaded, 'task')}`,
        full: <DoneToggle count={row.count ?? row.loaded} onToggle={() => toggleGroup(row.groupKey)} open={!row.collapsed} />,
      }
    }
    if (row.kind === 'group') {
      return {
        key: row.key,
        index,
        height: rowHeight,
        className: 'aw-tasks__grouprow',
        label: `${row.label || 'None'}, ${countLabel(row.count ?? row.loaded, 'task')}, ${row.collapsed ? 'collapsed' : 'expanded'}`,
        full: (
          <GroupHeader
            groupBy={state.groupBy}
            onToggle={() => toggleGroup(row.groupKey)}
            row={row}
            statusCategory={state.groupBy === 'status' ? statusCategories.get(row.groupKey) : undefined}
          />
        ),
      }
    }
    const card = row.item
    const selected = selection.ids.has(card.id)
    return {
      key: row.key,
      index,
      height: taskRowHeight,
      selected: selectable.has(card.id) ? selected : undefined,
      className: card.id === openTaskId ? 'is-open' : undefined,
      label: `${card.key} ${card.title}`,
      cells: {
        ...taskCells({
          card,
          disabled,
          fields,
          twoLine: phone,
          selected,
          onOpen: (target, event: MouseEvent<HTMLAnchorElement>) => {
            if (event.metaKey || event.ctrlKey || event.shiftKey || event.button !== 0) return
            event.preventDefault()
            setActiveKey(row.key)
            if (choosingRows) onRowSelect(target, { shiftKey: false, metaKey: true, ctrlKey: false })
            else openNow(target.id)
          },
          onPick: (target, field, anchor) => {
            setActiveKey(row.key)
            openPicker(field, anchor, target)
          },
          onSelect: (target, event) => {
            setActiveKey(row.key)
            onRowSelect(target, { shiftKey: event.shiftKey, metaKey: true, ctrlKey: false })
          },
        }),
        ...Object.fromEntries(
          customColumns.map(({ key, field }) => [
            key,
            <span className="aw-tasks__field" key={key}>
              <FieldValueView field={field} references={card.fieldReferences} value={card.fieldValues[field.id]} />
            </span>,
          ]),
        ),
      },
    }
  }

  return (
    <div className="aw-tasks">
      <p aria-live="polite" className="aw-tasks__summary">
        {countLabel(total, experience.word('task'), experience.word('task', 'many'))}
        {pages.isFetching && !pages.isFetchingNextPage ? <Icon className="aw-spin" name="loader" size={12} /> : null}
        {phone && selectable.size > 0 ? (
          <Button aria-pressed={choosingRows} onClick={() => choosingRows ? clearSelection() : setChoosing(true)} size="sm" variant="ghost">
            {choosingRows ? 'Cancel' : 'Select'}
          </Button>
        ) : null}
      </p>
      <Table
        activeKey={currentKey}
        ariaMultiselectable={selectable.size > 0}
        bodyRef={bodyRef}
        className="aw-tasks__table"
        columns={withCustomColumns(
          LIST_COLUMNS.filter(
            (column) =>
              (column.id !== 'select' || (selectable.size > 0 && (!phone || choosingRows))) &&
              (column.id === 'select' || column.id === 'title' || !state.fields || state.fields.includes(column.id)) &&
              // The layout's hidden fields stay out whatever the view asks for.
              !(column.id === 'priority' && !fields.priority) &&
              !(column.id === 'key' && !fields.keys) &&
              !(column.id === 'due' && !fields.dates),
          ).map((column) => coarse && ['select', 'priority', 'status', 'assignee'].includes(column.id) ? { ...column, width: '44px' } : column),
          customColumns.map(({ key, field }) => ({ id: key, header: field.name, width: 'minmax(0, 120px)', hideOnPhone: true })),
        )}
        label="Tasks"
        onActivate={(key) => {
          const row = rowByKey(key)
          if (row?.kind === 'task') openNow(row.item.id)
          else if (row?.kind === 'group') toggleGroup(row.groupKey)
        }}
        onActiveKeyChange={(key) => activate(key, false)}
        onMove={follow}
        onRowClick={(event, key) => {
          const row = rowByKey(key)
          setActiveKey(key)
          if (row?.kind === 'group') toggleGroup(row.groupKey)
          else if (row?.kind === 'task') {
            if (choosingRows) onRowSelect(row.item, { shiftKey: false, metaKey: true, ctrlKey: false })
            else if (event.shiftKey || event.metaKey || event.ctrlKey) onRowSelect(row.item, event)
            else openNow(row.item.id)
          }
        }}
        rowKeys={rowKeys}
        rows={tableRows}
        spaceAfter={windowed.after}
        spaceBefore={windowed.before}
      />
      {disabled ? null : (
        <SelectionBar
          busy={applyPick.isPending}
          notify={notify}
          onClear={clearSelection}
          onPick={(field, anchor) => openPicker(field, anchor)}
          projectId={projectId}
          selected={selectedCards()}
        />
      )}
      {picker ? (
        <FieldPicker
          anchor={picker.anchor}
          current={pickerCurrent(picker.targets)}
          field={picker.field}
          onClose={() => setPicker(null)}
          onManageLabels={onManageLabels}
          onPick={onPickResult}
          projectId={projectId}
          workflow={workflow}
        />
      ) : null}
    </div>
  )
}
