import { ArrowLeftRight } from 'lucide-react'
import { useState } from 'react'
import { Navigate, useNavigate, useParams, useSearchParams } from 'react-router-dom'

import { ProjectPageError, ProjectPageLoading } from '../projects/ProjectPageStates'
import { useProject } from '../projects/hooks'
import { useShellPage } from '../shell/shellStore'
import { Button, PageHeader, SegmentedControl } from '../ui'
import { usePhoneWidth } from '../ui/useCoarsePointer'
import { artifactHref, compareHref, designIn, EVEN_SHARE, leftSlotAfter, otherSide, otherSlot, type Compared, type Pair, type Side, type Slot } from './compare'
import { CompareDivider } from './CompareDivider'
import { ComparePane } from './ComparePane'
import { ComparePicker } from './ComparePicker'
import { outOfReach, useCompared, type ComparedRead } from './useCompared'

const IDS: Record<Slot, string> = { a: 'aw-compare-a', b: 'aw-compare-b' }

/**
 * Two artifacts, or two designs of one, next to each other. The address
 * holds both, so a reload or a link opens the same pair, and each side is
 * read as the person looking: whoever can open only one sees that one, and
 * nothing about the other.
 */
export function ArtifactComparePage() {
  const { projectId = '', artifactId = '', otherId = '' } = useParams()
  const [search] = useSearchParams()
  const navigate = useNavigate()
  const phone = usePhoneWidth()
  const project = useProject(projectId)
  useShellPage({ project: project.data })
  const pair: Pair = {
    left: { artifactId, design: designIn(search.get('design')) },
    right: { artifactId: otherId, design: designIn(search.get('otherDesign')) },
  }
  const reads: Record<Side, ComparedRead> = { left: useCompared(pair.left), right: useCompared(pair.right) }

  // The frames stay where they are in the document; which one is on the left is decided here.
  const address = compareHref(projectId, pair)
  const [placed, setPlaced] = useState<{ address: string; leftIn: Slot; pair: Pair }>({ address, leftIn: 'a', pair })
  if (placed.address !== address) setPlaced({ address, leftIn: leftSlotAfter(placed.pair, pair, placed.leftIn), pair })
  const sideIn = (slot: Slot): Side => (slot === placed.leftIn ? 'left' : 'right')

  // How wide the one in slot a is: it keeps its width when the two trade places.
  const [share, setShare] = useState(EVEN_SHARE)
  const [dragging, setDragging] = useState(false)
  // On a phone, the one on screen.
  const [front, setFront] = useState<Slot>('a')
  const [changing, setChanging] = useState<Side | null>(null)
  const [said, setSaid] = useState('')

  if (project.isError && outOfReach(project.error)) {
    // The address names a space the reader can't open. The one they can see leads to where it is.
    const home = (reads.left.found ?? reads.right.found)?.artifact.spaceId
    if (home && home !== projectId) return <Navigate replace to={compareHref(home, pair)} />
    if (reads.left.detail.isPending || reads.right.detail.isPending) return <ProjectPageLoading label="Loading the comparison" />
  }
  if (project.isPending) return <ProjectPageLoading label="Loading the comparison" />
  // A refresh that only failed leaves both running.
  if (project.isError && (!project.data || outOfReach(project.error))) return <ProjectPageError error={project.error} onRetry={() => void project.refetch()} />

  const words: Record<Side, string> = phone ? { left: 'first', right: 'second' } : { left: 'left', right: 'right' }
  const show = (next: Pair) => void navigate(compareHref(projectId, next), { replace: true })
  const put = (side: Side, compared: Compared) => show({ ...pair, [side]: compared })
  const nameOf = (side: Side) => {
    const { found, hidden, shown } = reads[side]
    if (!found) return hidden ? 'Not available' : 'Loading…'
    return pair.left.artifactId === pair.right.artifactId ? `Design ${shown}` : found.artifact.title
  }
  const swap = () => {
    setSaid(`${nameOf('right')} is on the left now, and ${nameOf('left')} on the right`)
    show({ left: pair.right, right: pair.left })
  }
  const spaces = new Set([reads.left.found?.artifact.spaceId, reads.right.found?.artifact.spaceId].filter(Boolean))

  const pane = (slot: Slot) => {
    const side = sideIn(slot)
    const other = reads[otherSide(side)].found
    return (
      <ComparePane
        away={phone && front !== slot}
        compared={pair[side]}
        id={IDS[slot]}
        key={slot}
        onChange={() => setChanging(side)}
        onClose={other ? () => void navigate(artifactHref(other.artifact.spaceId, pair[otherSide(side)])) : undefined}
        onDesign={(design) => put(side, { ...pair[side], design })}
        read={reads[side]}
        spaceName={spaces.size > 1 ? (reads[side].found?.audience.spaceName ?? null) : null}
        style={{ order: side === 'left' ? 0 : 2, flexGrow: slot === 'a' ? share : 100 - share }}
        word={words[side]}
      />
    )
  }
  const aIsLeft = placed.leftIn === 'a'

  return (
    <>
      <div className="aw-page aw-page--full aw-compare">
        <PageHeader
          actions={
            phone ? undefined : (
              <Button icon={ArrowLeftRight} onClick={swap}>
                Swap sides
              </Button>
            )
          }
          icon="artifact"
          title="Compare"
        />
        {phone ? (
          <div className="aw-compare__switch">
            <SegmentedControl<Slot>
              label="Which one to show"
              onChange={setFront}
              options={[placed.leftIn, otherSlot(placed.leftIn)].map((slot) => ({ value: slot, label: nameOf(sideIn(slot)) }))}
              value={front}
            />
          </div>
        ) : null}
        <div className={`aw-compare__stage${phone ? ' is-single' : ''}${dragging ? ' is-dragging' : ''}`}>
          {pane('a')}
          {phone ? null : (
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
          {said}
        </p>
      </div>
      {changing ? (
        <ComparePicker
          beside={pair[otherSide(changing)]}
          now={pair[changing]}
          onClose={() => setChanging(null)}
          onPick={(picked) => put(changing, picked)}
          spaceId={projectId}
        />
      ) : null}
    </>
  )
}
