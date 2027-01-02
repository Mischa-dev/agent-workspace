import { useId, type ReactNode } from 'react'
import { Link } from 'react-router-dom'

import { Button, DetailList, Menu, StatusChip, formatFullDate } from '../ui'
import type { FieldValue, Piece, Thing, ThingDecl } from '../modules/contract'
import { fieldOf, fieldText, isLink, isMoment, rawValue, words } from './fields'
import type { FormField, FormValues } from './formFields'
import { FormPiece } from './FormPiece'
import { ListPiece as Rows } from './ListPiece'
import { Markdown } from '../ui/markdown'
import './pieces.css'

// Pieces the app draws (AWD-75, principle 5 of the build-out plan). A module
// never draws its own layout: its manifest names a piece (a list, a table, a
// board, a detail view, fields, a form, a card or actions) of one kind of
// thing with some fields, and these draw it, for every width. Each piece is
// its own container: a table turns into cards when it's narrow, a board
// scrolls sideways inside itself, and actions fold into a menu. Fix a piece
// here and every module gets the fix.

export type PieceProps = {
  piece: Piece
  /** The kind of thing it shows, as its module declares it. */
  decl: ThingDecl
  things: Thing[]
  /** What the piece is called, for screen readers and headings. */
  label: string
  /** An action chosen on one thing, such as `open`. */
  onAction?: (action: string, thing: Thing | null) => void
  /** A form's values when it's sent. */
  onSubmit?: (values: Record<string, FieldValue>) => void
}

/** Draws any piece. */
export function PieceView(props: PieceProps) {
  const Draw = DRAW[props.piece.type]
  return (
    <div className={`aw-piece aw-piece--${props.piece.type}`} data-piece={props.piece.type}>
      <Draw {...props} />
    </div>
  )
}

const DRAW: Record<Piece['type'], (props: PieceProps) => ReactNode> = {
  list: ListPiece,
  table: TablePiece,
  board: BoardPiece,
  detail: DetailPiece,
  fields: FieldsPiece,
  form: ModuleFormPiece,
  card: CardPiece,
  actions: ActionsPiece,
}

function FieldValueView({ decl, id, thing }: { decl: ThingDecl; id: string; thing: Thing }) {
  const field = fieldOf(decl, id)
  const value = rawValue(thing, id)
  const text = fieldText(field, value)
  if (text === null) return <span className="aw-piece__none">None</span>
  if (field.type === 'status') return <StatusChip>{text}</StatusChip>
  // Labels are chips, each its own.
  if (field.type === 'labels' && Array.isArray(value)) {
    return (
      <span className="aw-piece__chips">
        {value.map((label) => (
          <StatusChip key={label} tone={field.tones?.[label]}>
            {label}
          </StatusChip>
        ))}
      </span>
    )
  }
  // A link goes where it points; one the reader can't open is just its name.
  if (isLink(value)) {
    if (!value.href) return <span className="aw-piece__value">{text}</span>
    return value.href.startsWith('/') ? (
      <Link className="aw-piece__value" to={value.href}>
        {text}
      </Link>
    ) : (
      <a className="aw-piece__value" href={value.href} rel="noreferrer" target="_blank">
        {text}
      </a>
    )
  }
  if (field.type === 'date' && isMoment(value)) {
    return (
      <time className="aw-piece__value" dateTime={String(value)} title={formatFullDate(String(value))}>
        {text}
      </time>
    )
  }
  return <span className="aw-piece__value">{text}</span>
}

function ThingTitle({ thing, row = false }: { thing: Thing; row?: boolean }) {
  const title = thing.key ? (
    <>
      <span className="aw-piece__key">{thing.key}</span> {thing.title}
    </>
  ) : (
    thing.title
  )
  const className = row ? 'aw-piece__title aw-row__link' : 'aw-piece__title'
  return thing.href.startsWith('/') ? (
    <Link className={className} data-linked-kind={thing.kind} to={thing.href}>
      {title}
    </Link>
  ) : (
    <a className={className} href={thing.href} rel="noreferrer" target="_blank">
      {title}
    </a>
  )
}

/** The piece's fields other than the title, which every piece shows anyway. */
const shownFields = (piece: Piece) => (piece.fields ?? ['status', 'owner']).filter((field) => field !== 'title')

/** Long text reads under the title, as a summary, not among the short values. */
const isSummary = (decl: ThingDecl, id: string) => fieldOf(decl, id).type === 'long_text'

function Meta({ decl, piece, thing, summaries = true }: { decl: ThingDecl; piece: Piece; thing: Thing; summaries?: boolean }) {
  return (
    <dl className="aw-piece__meta">
      {shownFields(piece)
        // ThingTitle already prints the key on lists, boards and cards.
        .filter((id) => id !== 'key' || !thing.key)
        .filter((id) => summaries || !isSummary(decl, id))
        // Join people to dates only when the date is actually shown.
        .filter((id) => fieldText(fieldOf(decl, id), rawValue(thing, id)) !== null)
        .map((id, index, ids) => {
          const field = fieldOf(decl, id)
          // A date or a link says what it is ("Edited 5 min ago", "In #design"); other values speak for themselves.
          const named = field.type === 'date' || field.type === 'link'
          // Who, right after when, reads "Edited 5 min ago by Ana".
          const by = field.type === 'person' && index > 0 && fieldOf(decl, ids[index - 1]).type === 'date'
          return (
            <div className={by ? 'aw-piece__meta-item aw-piece__meta-item--by' : 'aw-piece__meta-item'} key={id}>
              <dt className={named ? 'aw-piece__label' : 'visually-hidden'}>{field.type === 'link' && index > 0 ? field.label.toLocaleLowerCase() : field.label}</dt>
              <dd>
                {by ? <span aria-hidden="true">by </span> : null}
                <FieldValueView decl={decl} id={id} thing={thing} />
              </dd>
            </div>
          )
        })}
    </dl>
  )
}

function Summaries({ decl, piece, thing }: { decl: ThingDecl; piece: Piece; thing: Thing }) {
  return shownFields(piece)
    .filter((id) => isSummary(decl, id))
    .map((id) => {
      const field = fieldOf(decl, id)
      const text = fieldText(field, rawValue(thing, id))
      if (!text) return null
      // Markdown reads in full, formatted; other long text is a two-line summary.
      return field.markdown ? (
        <Markdown className="aw-piece__summary aw-piece__summary--full" key={id} source={text} />
      ) : (
        <p className="aw-piece__summary" key={id}>
          {text}
        </p>
      )
    })
}

function groups(piece: Piece, decl: ThingDecl, things: Thing[]) {
  const by = piece.groupBy
  if (!by) return [{ key: '', title: '', things }]
  const field = fieldOf(decl, by)
  const found = new Map<string, Thing[]>()
  for (const thing of things) {
    const key = fieldText(field, rawValue(thing, by)) ?? 'None'
    found.set(key, [...(found.get(key) ?? []), thing])
  }
  return [...found].map(([key, grouped]) => ({ key, title: key, things: grouped }))
}

function Empty({ decl }: { decl: ThingDecl }) {
  return <p className="aw-piece__empty">No {decl.many.toLowerCase()} yet.</p>
}

// ---------------------------------------------------------------------------
// The pieces

function ListPiece({ decl, label, piece, things }: PieceProps) {
  if (!things.length) return <Empty decl={decl} />
  const grouped = groups(piece, decl, things)
  const metadata = piece.groupBy ? { ...piece, fields: shownFields(piece).filter((id) => id !== piece.groupBy) } : piece
  return (
    <section aria-label={label}>
      {grouped.map((group) => (
        <div className="aw-piece__group" key={group.key}>
          {group.title ? <h3 className="aw-piece__group-title">{group.title}</h3> : null}
          <Rows
            itemKey={(thing) => thing.id}
            items={group.things}
            label={group.title || label}
            meta={(thing) => (
              <>
                <Meta decl={decl} piece={metadata} summaries={false} thing={thing} />
                <Summaries decl={decl} piece={piece} thing={thing} />
              </>
            )}
            // Each row can be linked to, as #<kind>-<id>.
            rowId={(thing) => `${thing.kind}-${thing.id}`}
            title={(thing) => <ThingTitle row thing={thing} />}
            wholeRow
          />
        </div>
      ))}
    </section>
  )
}

function TablePiece({ decl, label, piece, things }: PieceProps) {
  if (!things.length) return <Empty decl={decl} />
  const columns = ['title', ...shownFields(piece)]
  return (
    <table aria-label={label} className="aw-piece__table">
      <thead>
        <tr>
          {columns.map((id) => (
            <th key={id} scope="col">
              {fieldOf(decl, id).label}
            </th>
          ))}
        </tr>
      </thead>
      <tbody>
        {things.map((thing) => (
          <tr key={thing.id}>
            {columns.map((id) => (
              // On a narrow screen each row is a card, and each cell says what it is.
              <td data-label={fieldOf(decl, id).label} key={id}>
                {id === 'title' ? <ThingTitle thing={thing} /> : <FieldValueView decl={decl} id={id} thing={thing} />}
              </td>
            ))}
          </tr>
        ))}
      </tbody>
    </table>
  )
}

function BoardPiece({ decl, label, piece, things }: PieceProps) {
  if (!things.length) return <Empty decl={decl} />
  const columns = groups({ ...piece, groupBy: piece.groupBy ?? 'status' }, decl, things)
  return (
    // Columns scroll sideways inside the board, never the page.
    <section aria-label={label} className="aw-piece__board" data-scroll-x="" tabIndex={0}>
      {columns.map((column) => (
        <div className="aw-piece__column" key={column.key}>
          <h3 className="aw-piece__group-title">
            {column.title} <span className="aw-piece__count">{column.things.length}</span>
          </h3>
          <ul className="aw-piece__cards">
            {column.things.map((thing) => (
              <li className="aw-piece__card" key={thing.id}>
                <ThingTitle thing={thing} />
                <Meta decl={decl} piece={{ ...piece, fields: shownFields(piece).filter((id) => id !== column.key) }} thing={thing} />
              </li>
            ))}
          </ul>
        </div>
      ))}
    </section>
  )
}

function DetailPiece(props: PieceProps) {
  const { decl, piece, things } = props
  const thing = things[0]
  if (!thing) return <Empty decl={decl} />
  const fields = shownFields(piece).filter((id) => id !== 'status')
  return (
    <article aria-label={props.label} className="aw-piece__detail">
      <header className="aw-piece__detail-head">
        <h3 className="aw-piece__detail-title">{thing.title}</h3>
        {thing.status ? <StatusChip>{thing.status}</StatusChip> : null}
      </header>
      <DetailList items={fields.map((id) => ({ label: fieldOf(decl, id).label, value: <FieldValueView decl={decl} id={id} thing={thing} /> }))} />
      {piece.actions?.length ? <ActionsPiece {...props} /> : null}
    </article>
  )
}

function FieldsPiece({ decl, piece, things }: PieceProps) {
  const thing = things[0]
  if (!thing) return <Empty decl={decl} />
  return <DetailList items={shownFields(piece).map((id) => ({ label: fieldOf(decl, id).label, value: <FieldValueView decl={decl} id={id} thing={thing} /> }))} />
}

/** A module's in-app create: the shared form piece, asking for the fields the manifest names. */
function ModuleFormPiece({ decl, label, onSubmit, piece }: PieceProps) {
  const declared = (piece.fields ?? ['title']).map((id) => fieldOf(decl, id))
  const fields: FormField[] = declared.map((field) => ({
    id: field.id,
    label: field.label,
    type: field.type,
    required: field.id === 'title',
    options: field.options?.map((option) => ({ value: option, label: words(option) })),
  }))
  const send = (values: FormValues) => {
    const sent: Record<string, FieldValue> = {}
    for (const field of declared) {
      const value = values[field.id]
      if (value === undefined || value === '') continue
      sent[field.id] = field.type === 'number' && typeof value === 'string' && Number.isFinite(Number(value)) ? Number(value) : value
    }
    return onSubmit?.(sent)
  }
  return <FormPiece fields={fields} label={label} onSubmit={send} submitLabel={`Add ${decl.one.toLowerCase()}`} />
}

function CardPiece({ decl, piece, things }: PieceProps) {
  const thing = things[0]
  if (!thing) return <Empty decl={decl} />
  return (
    <article className="aw-piece__card aw-piece__card--alone">
      <p className="aw-piece__kind">{decl.one}</p>
      <ThingTitle thing={thing} />
      <Meta decl={decl} piece={piece} thing={thing} />
    </article>
  )
}

const ACTION_WORDS: Record<string, string> = { open: 'Open', edit: 'Edit', archive: 'Archive', link: 'Link' }

function ActionsPiece({ decl, label, onAction, piece, things }: PieceProps) {
  const id = useId()
  const actions = piece.actions?.length ? piece.actions : ['open']
  const thing = things[0] ?? null
  const name = (action: string) => ACTION_WORDS[action] ?? words(action)
  return (
    <div aria-label={label} className="aw-piece__actions" id={id} role="group">
      {/* Wide: buttons. Narrow: one menu, so nothing runs off the edge. */}
      <div className="aw-piece__buttons">
        {actions.map((action) => (
          <Button key={action} onClick={() => onAction?.(action, thing)} size="sm">
            {name(action)}
          </Button>
        ))}
      </div>
      <div className="aw-piece__menu">
        <Menu
          items={actions.map((action) => ({ label: name(action), onSelect: () => onAction?.(action, thing) }))}
          label={`${decl.one} actions`}
          trigger={<Button size="sm">Actions</Button>}
        />
      </div>
    </div>
  )
}
