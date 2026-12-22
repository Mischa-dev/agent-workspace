import { Button, Checkbox, ErrorState, ListSkeleton, Row, RowList, TextField, formatRelative } from '../../ui'
import { placeKey, type Computer, type Place } from './model'
import './connect.css'

/** One agent about to be added: where it runs and what it is called. */
export type Pick = { place: Place; name: string; handle: string; error?: string | null }

/** The one line that says what a place is, beside its name. */
function about(place: Place): string {
  const program = place.program === place.name ? null : place.program
  return [program, place.version].filter(Boolean).join(' ')
}

/**
 * What the linked computers have that can be an agent here. Choosing one
 * asks for its name right there, so several (every profile of a program,
 * say) are named and added in one go.
 */
export function PlacePicker({
  busy,
  computers,
  onChange,
  picks,
  single = false,
}: {
  busy: boolean
  computers: Computer[]
  onChange: (place: Place, change: Partial<Omit<Pick, 'place'>> | null) => void
  picks: Pick[]
  /** One place for one agent that already has its name. */
  single?: boolean
}) {
  const chosen = new Map(picks.map((pick) => [placeKey(pick.place), pick]))
  return (
    <div className="aw-connect__computers" data-part="agent-places">
      {computers.map((computer) => {
        const ready = computer.free.filter((place) => !place.problem)
        const rest = ready.filter((place) => !chosen.has(placeKey(place)))
        return (
          <fieldset className="aw-connect__computer" disabled={busy} key={computer.id}>
            <legend>
              <strong>{computer.name}</strong>
              {computer.inTouch ? null : (
                <span className="aw-quiet">
                  {computer.lastSeenAt ? ` isn’t in touch, last seen ${formatRelative(computer.lastSeenAt)}` : ' isn’t in touch'}
                </span>
              )}
            </legend>
            {computer.free.length === 0 ? (
              <p className="aw-quiet">
                {computer.agents.length
                  ? 'Everything found there is already an agent here.'
                  : 'No agent program was found there. Install one and it shows up here by itself.'}
              </p>
            ) : null}
            {computer.free.map((place) => {
              const key = placeKey(place)
              const pick = chosen.get(key)
              const id = `place-${key}`
              return (
                <div className="aw-connect__place" key={key}>
                  <Checkbox
                    checked={Boolean(pick)}
                    description={place.problem ?? about(place)}
                    disabled={busy || Boolean(place.problem)}
                    id={id}
                    label={place.name}
                    onChange={(checked) => onChange(place, checked ? {} : null)}
                  />
                  {pick && !single ? (
                    <div className="aw-connect__names">
                      <TextField
                        autoComplete="off"
                        id={`${id}-name`}
                        label="Name"
                        maxLength={80}
                        onChange={(event) => onChange(place, { name: event.target.value })}
                        required
                        value={pick.name}
                      />
                      <TextField
                        autoComplete="off"
                        error={pick.error}
                        id={`${id}-handle`}
                        label="Handle"
                        maxLength={32}
                        onChange={(event) => onChange(place, { handle: event.target.value })}
                        prefix="@"
                        required
                        spellCheck={false}
                        value={pick.handle}
                      />
                    </div>
                  ) : null}
                </div>
              )
            })}
            {!single && ready.length > 2 && rest.length ? (
              <div>
                <Button onClick={() => rest.forEach((place) => onChange(place, {}))} size="sm" variant="ghost">
                  Choose all {ready.length}
                </Button>
              </div>
            ) : null}
          </fieldset>
        )
      })}
    </div>
  )
}

/** The two other ways in: a computer that isn't linked yet, and an app elsewhere. */
export function OtherWays({ first, onApp, onLink }: { first: boolean; onApp: () => void; onLink: () => void }) {
  return (
    <RowList flat={!first} label="Where it runs">
      <Row
        actions={
          <Button onClick={onLink} variant={first ? 'primary' : 'secondary'}>
            Link a computer
          </Button>
        }
        meta="Paste one line. It finds the agents installed there and keeps them awake."
        title={first ? 'On your computer' : 'On another computer'}
      />
      <Row
        actions={<Button onClick={onApp}>Choose the app</Button>}
        meta="For one that runs in the cloud, or that you start yourself. Paste one message to it."
        title="In another app"
      />
    </RowList>
  )
}

export function PlacesLoading({ error, onRetry }: { error: unknown; onRetry: () => void }) {
  return error ? (
    <ErrorState error={error} onRetry={onRetry} title="Your computers didn’t load" />
  ) : (
    <ListSkeleton label="Looking at your computers" rows={2} />
  )
}
