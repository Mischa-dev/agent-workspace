import { SlidersHorizontal } from 'lucide-react'
import { useEffect, useRef, useState, type ReactNode } from 'react'

import type { Experience } from '../experience/layout'
import { canGroup, fieldKey, type FieldDefinition } from '../fields/fieldModel'
import { Button, SelectField } from '../ui'
import { Popover } from '../ui/pickers'
import { COLUMN_FIELDS, GROUPINGS, LANE_FIELDS, SORTS, type ListState } from '../work-items/listModel'
import { TaskGlyph } from '../work-items/TaskGlyph'
import type { BoardColumnsBy, WorkItemGroupBy, WorkItemSort } from '../work-items/types'
import type { UpdateListState } from '../work-items/useListState'
import { viewFieldOffered } from './layoutViews'

/** List and board share a toolbar. Show their settings inline when there
 * is space and through one View options button when the pane is narrow. */
export function TaskViewOptions({
  customFields,
  experience,
  state,
  update,
  viewSwitch,
}: {
  customFields: readonly FieldDefinition[]
  experience: Experience
  state: ListState
  update: UpdateListState
  viewSwitch?: ReactNode
}) {
  const [anchor, setAnchor] = useState<HTMLButtonElement | null>(null)
  const trigger = useRef<HTMLButtonElement>(null)
  const inline = useRef<HTMLDivElement>(null)
  const sheet = useRef<HTMLDivElement>(null)

  // Follow the container query. When the button disappears, move the
  // focused choice out of the sheet instead of leaving a floating duplicate.
  useEffect(() => {
    if (!anchor || typeof ResizeObserver === 'undefined') return
    const observer = new ResizeObserver(() => {
      if (anchor.getClientRects().length) return
      const active = document.activeElement
      if (sheet.current?.contains(active)) {
        const choices = inline.current?.querySelectorAll('select')
        const target = active instanceof HTMLSelectElement
          ? Array.from(choices ?? []).find((field) => field.ariaLabel === active.ariaLabel)
          : anchor.closest('.aw-workpage')?.querySelector<HTMLElement>('.aw-workpage__viewswitch [aria-checked="true"]')
        target?.focus({ preventScroll: true })
      }
      setAnchor(null)
    })
    observer.observe(anchor)
    return () => observer.disconnect()
  }, [anchor])

  const viewControls =
    state.view === 'list' ? (
      <>
        <SelectField
          aria-label="Sort"
          className="aw-filterbar__select"
          compact
          onChange={(event) => update((current) => ({ ...current, sort: event.target.value as WorkItemSort }))}
          prefix={<TaskGlyph name="sort" />}
          value={state.sort}
        >
          {SORTS.map((sort) => (
            <option key={sort.value} value={sort.value}>
              {sort.label}
            </option>
          ))}
          {customFields.flatMap((field) => [
            <option key={fieldKey(field.id)} value={fieldKey(field.id)}>
              {field.name}
            </option>,
            <option key={`${fieldKey(field.id)}:desc`} value={`${fieldKey(field.id)}:desc`}>
              {field.name}, reversed
            </option>,
          ])}
        </SelectField>
        <SelectField
          aria-label="Group by"
          className="aw-filterbar__select"
          compact
          onChange={(event) => update((current) => ({ ...current, groupBy: (event.target.value || null) as WorkItemGroupBy | null }))}
          prefix={<TaskGlyph name="group" />}
          value={state.groupBy ?? ''}
        >
          <option value="">No grouping</option>
          {GROUPINGS.filter((grouping) => viewFieldOffered(experience, grouping.value, state.groupBy)).map((grouping) => (
            <option key={grouping.value} value={grouping.value}>
              By {grouping.label.toLocaleLowerCase()}
            </option>
          ))}
          {customFields
            .filter((field) => canGroup(field))
            .map((field) => (
              <option key={fieldKey(field.id)} value={fieldKey(field.id)}>
                By {field.name}
              </option>
            ))}
        </SelectField>
      </>
    ) : (
      <>
        <SelectField
          aria-label="Columns"
          className="aw-filterbar__select"
          compact
          onChange={(event) => {
            const columnsBy = event.target.value as BoardColumnsBy
            // Lanes by the same field as the columns would leave only the diagonal.
            update((current) => ({ ...current, columnsBy, lanes: current.lanes === columnsBy ? 'none' : current.lanes }))
          }}
          prefix={<TaskGlyph name="group" />}
          value={state.columnsBy}
        >
          {COLUMN_FIELDS.filter((field) => viewFieldOffered(experience, field.value, state.columnsBy)).map((field) => (
            <option key={field.value} value={field.value}>
              Columns by {field.label.toLocaleLowerCase()}
            </option>
          ))}
          {customFields
            .filter((field) => field.type === 'single_choice')
            .map((field) => (
              <option key={fieldKey(field.id)} value={fieldKey(field.id)}>
                Columns by {field.name}
              </option>
            ))}
        </SelectField>
        <SelectField
          aria-label="Swimlanes"
          className="aw-filterbar__select"
          compact
          onChange={(event) => update((current) => ({ ...current, lanes: event.target.value as ListState['lanes'] }))}
          prefix={<TaskGlyph name="lanes" />}
          value={state.lanes}
        >
          {LANE_FIELDS.filter((field) => field.value !== state.columnsBy && viewFieldOffered(experience, field.value, state.lanes)).map((field) => (
            <option key={field.value} value={field.value}>
              {field.value === 'none' ? field.label : `Lanes by ${field.label.toLocaleLowerCase()}`}
            </option>
          ))}
        </SelectField>
      </>
    )

  return (
    <>
      <Button
        aria-expanded={Boolean(anchor)}
        aria-haspopup="dialog"
        aria-label="View options"
        className="aw-filterbar__more"
        icon={SlidersHorizontal}
        onClick={(event) => {
          // The command menu can invoke this even with the controls inline.
          if (getComputedStyle(event.currentTarget).display === 'none') inline.current?.querySelector('select')?.focus()
          else setAnchor(anchor ? null : event.currentTarget)
        }}
        ref={trigger}
        title="View options"
      />
      <div
        className="aw-filterbar__view"
        onBlur={(event) => {
          if (!event.relatedTarget && getComputedStyle(event.currentTarget).display === 'none') trigger.current?.focus({ preventScroll: true })
        }}
        ref={inline}
      >
        {viewControls}
      </div>
      {anchor ? (
        <Popover anchor={anchor} label="View options" onClose={() => setAnchor(null)} open placement="bottom-end" width={300}>
          <div className="aw-filterbar__sheet" ref={sheet}>
            {viewSwitch}
            {viewControls}
          </div>
        </Popover>
      ) : null}
    </>
  )
}
