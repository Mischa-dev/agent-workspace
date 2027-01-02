import { ArrowLeftRight, Columns2 } from 'lucide-react'
import { useState } from 'react'
import { Navigate, useLocation, useNavigate, useParams, useSearchParams } from 'react-router-dom'

import { useProjectExperience } from '../experience/layout'
import { ProjectPageError, ProjectPageLoading } from '../projects/ProjectPageStates'
import { useProject } from '../projects/hooks'
import { useShellPage } from '../shell/shellStore'
import { Button, PageHeader, SegmentedControl } from '../ui'
import { usePhoneWidth } from '../ui/useCoarsePointer'
import { capital, compareHref, designIn, EVEN_SHARE, leftSlotAfter, otherSide, otherSlot, type Compared, type Pair, type Side, type Slot } from './compare'
import { CompareDivider } from './CompareDivider'
import { ComparePane } from './ComparePane'
import { ComparePicker } from './ComparePicker'
import { outOfReach, useCompared, type ComparedRead } from './useCompared'

const IDS: Record<Slot, string> = { a: 'aw-compare-a', b: 'aw-compare-b' }

/**
 * Two artifacts, or two designs of one, next to each other. The address
 * holds both, so a reload or a link opens the same pair, and each side is
 * read as the person looking: whoever can open only one sees that one, and
 * nothing about the other. Closing one leaves the other here, running, with
 * room for another beside it.
 */
export function ArtifactComparePage() {
  const { projectId = '', artifactId = '', otherId } = useParams()
  const [search] = useSearchParams()
  const location = useLocation()
  const navigate = useNavigate()
  const phone = usePhoneWidth()
  const project = useProject(projectId)
  useShellPage({ project: project.data })
  const pair: Pair = {
    left: { artifactId, design: designIn(search.get('design')) },
    right: otherId ? { artifactId: otherId, design: designIn(search.get('otherDesign')) } : null,
  }
  const reads: Record<Side, ComparedRead> = { left: useCompared(pair.left), right: useCompared(pair.right) }

  // The frames stay where they are in the document; which one is on the left is decided here.
  const address = compareHref(projectId, pair)
  const [placed, setPlaced] = useState<{ address: string; leftIn: Slot; pair: Pair }>({ address, leftIn: 'a', pair })
  if (placed.address !== address) {
    const closed = (location.state as { closed?: Slot } | null)?.closed
    setPlaced({ address, leftIn: leftSlotAfter(placed.pair, pair, placed.leftIn, closed), pair })
  }
  const sideIn = (slot: Slot): Side => (slot === placed.leftIn ? 'left' : 'right')

  // How wide the one in slot a is: it keeps its width when the two trade places.
  const [share, setShare] = useState(EVEN_SHARE)
  const [dragging, setDragging] = useState(false)
  // On a phone, the one on screen.
  const [front, setFront] = useState<Slot>('a')
  const [changing, setChanging] = useState<Side | null>(null)
  const [said, setSaid] = useState('')

  // An address kept from before one of them moved, or one that names a space the reader can't open, leads
  // to where the ones they can see are. Both go on running while it changes.
  const loading = reads.left.loading || reads.right.loading
  const homes = [reads.left.found, reads.right.found].flatMap((found) => (found ? [found.artifact.spaceId] : []))
  const home = loading || homes.includes(projectId) ? undefined : homes[0]
  // Any page of a space waits for that space's settings, so they are read first: nothing here is taken down for it.
  const ready = useProjectExperience(home).modules !== 'loading'
  if (!home) {
    const refused = outOfReach(project.error)
    if (project.isPending || (refused && loading)) return <ProjectPageLoading label="Loading the comparison" />
    // A refresh that only failed leaves both running.
    if (project.isError && (refused || !project.data)) return <ProjectPageError error={project.error} onRetry={() => void project.refetch()} />
  }

  const words: Record<Side, string> = phone ? { left: 'first', right: 'second' } : { left: 'left', right: 'right' }
  const show = (next: Pair) => void navigate(compareHref(projectId, next), { replace: true })
  const put = (side: Side, compared: Compared) => show({ ...pair, [side]: compared })
  const nameOf = (side: Side) => {
    const { found, hidden, shown } = reads[side]
    if (!found) return hidden ? 'Not available' : 'Loading…'
    return pair.left.artifactId === pair.right?.artifactId ? `Design ${shown}` : found.artifact.title
  }
  /** What the phone's switch calls a side: its name, and which one it is where both have the same. */
  const switchName = (side: Side) => (nameOf(side) === nameOf(otherSide(side)) ? `${capital(words[side])}: ${nameOf(side)}` : nameOf(side))
  const swap = () => {
    if (!pair.right) return
    setSaid(`${nameOf('right')} is on the left now, and ${nameOf('left')} on the right`)
    show({ left: pair.right, right: pair.left })
  }
  const close = (slot: Slot, kept: Compared) => {
    setSaid('')
    // The button just pressed goes away with its side, so the keyboard goes on from the one that stays.
    document.getElementById(IDS[otherSlot(slot)])?.focus()
    void navigate(compareHref(projectId, { left: kept, right: null }), { state: { closed: slot } })
  }

  const pane = (slot: Slot) => {
    const side = sideIn(slot)
    const compared = pair[side]
    if (!compared) return null
    const other = pair[otherSide(side)]
    return (
      <ComparePane
        away={phone && other !== null && front !== slot}
        compared={compared}
        id={IDS[slot]}
        key={slot}
        onChange={other ? () => setChanging(side) : undefined}
        onClose={other && reads[otherSide(side)].found ? () => close(slot, other) : undefined}
        onDesign={(design) => put(side, { ...compared, design })}
        read={reads[side]}
        spaceName={new Set(homes).size > 1 ? (reads[side].found?.audience.spaceName ?? null) : null}
        style={{ order: side === 'left' ? 0 : 2, flexGrow: slot === 'a' ? share : 100 - share }}
        word={other ? words[side] : null}
      />
    )
  }
  const aIsLeft = placed.leftIn === 'a'
  const staying = changing ? pair[otherSide(changing)] : null

  return (
    <>
      <div className="aw-page aw-page--full aw-compare">
        <PageHeader
          actions={
            !pair.right ? (
              <Button icon={Columns2} onClick={() => setChanging('right')}>
                Compare with…
              </Button>
            ) : phone ? undefined : (
              <Button icon={ArrowLeftRight} onClick={swap}>
                Swap sides
              </Button>
            )
          }
          icon="artifact"
          title="Compare"
        />
        {phone && pair.right ? (
          <div className="aw-compare__switch">
            <SegmentedControl<Slot>
              label="Which one to show"
              onChange={setFront}
              options={[placed.leftIn, otherSlot(placed.leftIn)].map((slot) => ({ value: slot, label: switchName(sideIn(slot)) }))}
              value={front}
            />
          </div>
        ) : null}
        <div className={`aw-compare__stage${phone ? ' is-single' : ''}${dragging ? ' is-dragging' : ''}`}>
          {pane('a')}
          {phone || !pair.right ? null : (
            <CompareDivider
              controls={IDS[placed.leftIn]}
              onDragging={setDragging}
              onShare={(left) => setShare(aIsLeft ? left : 100 - left)}
              share={aIsLeft ? share : 100 - share}
            />
          )}
          {pane('b')}
        </div>
        <p className="visually-hidden" role="status">
          {/* It names both, so it goes when one can no longer be opened. */}
          {reads.left.found && reads.right.found ? said : null}
        </p>
      </div>
      {staying && changing ? (
        <ComparePicker
          beside={staying}
          now={pair[changing] ?? undefined}
          onClose={() => setChanging(null)}
          onPick={(picked) => put(changing, picked)}
          spaceId={projectId}
        />
      ) : null}
      {home && ready ? <Navigate replace to={compareHref(home, pair)} /> : null}
    </>
  )
}
