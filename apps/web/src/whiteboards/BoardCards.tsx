import { lazy, Suspense, useState, type FormEvent } from 'react'
import { useQuery } from '@tanstack/react-query'
import { Link } from 'react-router-dom'

import { opQuery } from '../api/ops'
import { useReferenceShown } from '../modules/references/referenceModules'
import { thingIcon, thingQuery } from '../modules/references/thingQuery'
import { declOf, switchedOff } from '../pieces/embeds/embedParts'
import { Banner, Button, Dialog, EmptyState, Icon, ListSkeleton, Row, RowList, TextField, describeError } from '../ui'
import type { BoardCard } from './cards'
import { toScreen, type BoardViewport } from './pins'

const ModuleWord = lazy(() => import('../pieces/embeds/ModuleWord'))

/** The kinds a card can stand for, as the workspace search names them. */
const CARD_KINDS = ['pages', 'tasks', 'sheets', 'whiteboards', 'artifacts'] as const
const KIND_OF_RESULT = new Set(['page', 'task', 'sheet', 'whiteboard', 'artifact'])

const kindName = (kind: string) => declOf(kind)?.one ?? kind.replace(/_/g, ' ')

/**
 * The board's cards (AWD-340), drawn over their boxes. Each card reads the
 * thing it stands for as whoever looks: its name and where it lives when
 * they can open it, and otherwise only that a card is there. Presses fall
 * through to the board, so a card is selected and moved like any shape;
 * only its Open link takes them.
 */
export function BoardCards({ cards, viewport }: { cards: readonly BoardCard[]; viewport: BoardViewport | null }) {
  if (!viewport || !cards.length) return null
  return (
    <div className="aw-wb__overlay aw-wb__cards">
      {cards.map((card) => {
        // One unit wider than the box all round, so the box's own line doesn't show past the face.
        const { left, top } = toScreen({ x: card.x - 1, y: card.y - 1 }, viewport)
        const width = card.width + 2
        const height = card.height + 2
        return (
          <div
            className="aw-wb-card"
            key={card.id}
            style={{
              left,
              top,
              width,
              height,
              // Drawn at the board's own size and scaled with it, so its words zoom like the drawing.
              // Turned about its middle, as the board turns the box under it.
              transform: `scale(${viewport.zoom}) translate(${width / 2}px, ${height / 2}px) rotate(${card.angle}rad) translate(${-width / 2}px, ${-height / 2}px)`,
            }}
          >
            <CardFace kind={card.kind} thingId={card.thingId} />
          </div>
        )
      })}
    </div>
  )
}

function CardFace({ kind, thingId }: { kind: string; thingId: string }) {
  const shown = useReferenceShown(kind)
  const query = useQuery({ ...thingQuery(kind, thingId), enabled: shown })
  const thing = shown ? query.data?.thing : undefined
  if (!thing) {
    const one = kindName(kind).toLowerCase()
    const waiting = query.isPending && shown
    // Its module switched off where it lives isn't a refusal of this reader: the card comes back with the module.
    const off = switchedOff(query.error)
    return (
      <>
        <span className="aw-wb-card__icon">
          <Icon name={waiting || off ? thingIcon(kind) : 'lock'} size={16} />
        </span>
        <span className="aw-wb-card__words">
          <strong>{waiting ? `Loading the ${one}…` : off ? `A ${one}` : `A ${one} you can’t open`}</strong>
          {waiting ? null : off ? (
            <span>
              Not shown while{' '}
              <Suspense fallback={null}>
                <ModuleWord module={off} />
              </Suspense>{' '}
              is switched off here.
            </span>
          ) : (
            <span>It isn’t here any more, or it isn’t shared with you.</span>
          )}
        </span>
      </>
    )
  }
  return (
    <>
      <span className="aw-wb-card__icon">
        <Icon name={thingIcon(kind)} size={16} />
      </span>
      <span className="aw-wb-card__words">
        <strong>{thing.title}</strong>
        <span>{kindName(kind)}</span>
      </span>
      {thing.href.startsWith('/') ? (
        <Link aria-label={`Open ${thing.title}`} className="aw-wb-card__open" to={thing.href}>
          Open
        </Link>
      ) : null}
    </>
  )
}

/**
 * Finds a page, task, sheet, whiteboard or artifact to put on the board as
 * a card. The search runs as the person searching, so it offers only what
 * they can open.
 */
export function AddCardDialog({ onAdd, onClose, whiteboardId }: { onAdd: (thing: { kind: string; id: string }) => void; onClose: () => void; whiteboardId: string }) {
  const [typed, setTyped] = useState('')
  const [asked, setAsked] = useState('')
  const search = useQuery({
    ...opQuery('workspace_search', { query: asked, kinds: [...CARD_KINDS], limit: 12 }),
    enabled: asked.length > 0,
    staleTime: 30_000,
  })
  const submit = (event: FormEvent) => {
    event.preventDefault()
    setAsked(typed.trim())
  }
  const results = (search.data?.results ?? []).filter((result) => KIND_OF_RESULT.has(result.kind) && result.id !== whiteboardId)
  return (
    <Dialog
      description="A card shows the thing’s name to people who can open it, and follows it when it’s renamed. Someone who can’t open it sees only that a card is there."
      footer={
        <Button onClick={onClose} variant="secondary">
          Close
        </Button>
      }
      onClose={onClose}
      onSubmit={submit}
      open
      title="Add a card"
    >
      <div className="aw-wb-card-search">
        <TextField autoFocus label="Find a page, task, sheet, whiteboard or artifact" onChange={(event) => setTyped(event.target.value)} placeholder="Launch plan" value={typed} />
        <Button disabled={!typed.trim()} icon="search" type="submit">
          Search
        </Button>
      </div>
      {search.isError ? <Banner tone="danger">{describeError(search.error).message}</Banner> : null}
      {asked && search.isPending ? <ListSkeleton label="Searching" rows={3} /> : null}
      {search.data && !results.length ? <EmptyState icon="search" title={`Nothing found for “${asked}”`} /> : null}
      {results.length ? (
        <RowList flat label="Found">
          {results.map((result) => (
            <Row
              actions={
                <Button
                  onClick={() => {
                    onAdd({ kind: result.kind, id: result.id })
                    onClose()
                  }}
                  size="sm"
                >
                  Add
                </Button>
              }
              key={`${result.kind}:${result.id}`}
              leading={<Icon name={thingIcon(result.kind)} size={16} />}
              meta={`${kindName(result.kind)} · ${result.project}`}
              title={result.title}
            />
          ))}
        </RowList>
      ) : null}
    </Dialog>
  )
}
