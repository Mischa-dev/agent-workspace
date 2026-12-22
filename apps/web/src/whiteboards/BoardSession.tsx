import { useState, type FormEvent } from 'react'
import { useQueryClient } from '@tanstack/react-query'

import { callOp, newRequestId, opKey } from '../api/ops'
import type { WhiteboardVoting } from '../api/generated/operations'
import { Banner, Button, Dialog, EmptyState, Icon, Row, RowList, SelectField, SidePanel, TextField, describeError } from '../ui'
import type { Box } from './cards'
import { clockText, timerLeft, useSeconds, votersText, votesText, type FacilitationRead } from './facilitation'
import { toScreen, type BoardSelection, type BoardViewport } from './pins'

/**
 * What is going on at the board (AWD-340), under its bar: the timer
 * counting down, and the voting session with this person's votes left.
 * Nothing shows when neither is on.
 */
export function SessionStrip({
  onEndVoting,
  onResults,
  onStopTimer,
  read,
}: {
  onEndVoting: () => void
  onResults: () => void
  onStopTimer: () => void
  read: FacilitationRead
}) {
  const facilitation = read.data
  const timer = facilitation?.timer ?? null
  const voting = facilitation?.voting ?? null
  const now = useSeconds(Boolean(timer))
  if (!facilitation || (!timer && !voting)) return null
  const left = timer ? timerLeft(timer.remainingSeconds, read.readAt, now) : 0
  return (
    <div className="aw-wb__session">
      {timer ? (
        <span className={left > 0 ? 'aw-wb__timer' : 'aw-wb__timer is-up'} role="timer">
          <Icon name="clock" size={14} />
          {left > 0 ? (
            <>
              <span className="aw-sr-only">Time left: </span>
              <strong>{clockText(left)}</strong>
            </>
          ) : (
            <strong>Time’s up</strong>
          )}
          {facilitation.canRun ? (
            <Button onClick={onStopTimer} size="sm" variant="ghost">
              {left > 0 ? 'Stop' : 'Clear'}
            </Button>
          ) : null}
        </span>
      ) : null}
      {voting?.open ? (
        <span className="aw-wb__voting">
          <strong>Voting: {voting.title}</strong>
          {facilitation.canVote ? (
            <span>
              {votesText(voting.votesLeft, voting.votesEach)}. {voting.votesLeft ? 'Select something on the board to vote for it.' : 'Take one back to move it.'}
            </span>
          ) : (
            <span>You can watch here; voting is for people who can comment.</span>
          )}
          <span className="aw-wb__voting-count">{votersText(voting.voters)}</span>
          {facilitation.canRun ? (
            <Button onClick={onEndVoting} size="sm">
              End voting
            </Button>
          ) : null}
        </span>
      ) : voting ? (
        <span className="aw-wb__voting">
          <strong>Voting ended: {voting.title}</strong>
          <span className="aw-wb__voting-count">{votersText(voting.voters).replace('has voted', 'voted').replace('have voted', 'voted')}</span>
          <Button onClick={onResults} size="sm">
            Results
          </Button>
        </span>
      ) : null}
    </div>
  )
}

/**
 * Votes over the board: while voting is open, a mark on each element this
 * person voted for (press it to take the vote back) and a Vote button
 * beside the one selected; once it has ended, each element's count.
 */
export function VoteMarks({
  boxes,
  busy,
  canVote,
  onVote,
  selection,
  viewport,
  voting,
}: {
  boxes: Record<string, Box>
  busy: boolean
  canVote: boolean
  onVote: (elementId: string, on: boolean) => void
  selection: BoardSelection | null
  viewport: BoardViewport | null
  voting: WhiteboardVoting | null
}) {
  if (!viewport || !voting) return null
  const selected = selection?.ids.length === 1 ? selection.ids[0] : null
  const votable = voting.open && canVote && selected && !voting.mine.includes(selected)
  return (
    <div className="aw-wb__overlay">
      {voting.open
        ? voting.mine.map((id) => {
            const box = boxes[id]
            if (!box) return null
            const { left, top } = toScreen({ x: box.x, y: box.y }, viewport)
            return (
              <button aria-label="Take your vote back" className="aw-wb__vote is-mine" disabled={busy || !canVote} key={id} onClick={() => onVote(id, false)} style={{ left, top }} title="Your vote. Press to take it back." type="button">
                <Icon name="check" size={12} />
                <span>Your vote</span>
              </button>
            )
          })
        : (voting.tally ?? []).map((line) => {
            const box = boxes[line.elementId]
            if (!box) return null
            const { left, top } = toScreen({ x: box.x, y: box.y }, viewport)
            return (
              <span className="aw-wb__vote is-count" key={line.elementId} style={{ left, top }}>
                {line.votes === 1 ? '1 vote' : `${line.votes} votes`}
              </span>
            )
          })}
      {votable && selection ? (
        <div className="aw-wb__selection-actions aw-wb__vote-action" style={under(selection, viewport)}>
          <Button busy={busy} disabled={voting.votesLeft === 0} icon="check" onClick={() => onVote(selected, true)} size="sm" variant="primary">
            {voting.votesLeft === 0 ? 'No votes left' : 'Vote for this'}
          </Button>
        </div>
      ) : null}
    </div>
  )
}

/** Under the selection's left corner: the comment actions have the corner above its right. */
function under(selection: BoardSelection, viewport: BoardViewport) {
  const { left, top } = toScreen({ x: selection.x, y: selection.y + selection.height }, viewport)
  return { left: Math.max(8, left), top: Math.max(8, top + 8) }
}

/** The results of a session that has ended: each element's votes, most first. */
export function ResultsPanel({ onClose, onShow, voting }: { onClose: () => void; onShow: (elementId: string) => void; voting: WhiteboardVoting }) {
  const tally = voting.tally ?? []
  return (
    <SidePanel className="aw-wb__results" onClose={onClose} title={`Results: ${voting.title}`}>
      <p className="aw-wb__results-note">
        {votersText(voting.voters).replace('has voted', 'voted').replace('have voted', 'voted')}, with {voting.votesEach === 1 ? 'one vote' : `${voting.votesEach} votes`} each. Nobody is shown who voted for what.
      </p>
      {tally.length ? (
        <RowList flat label="Votes">
          {tally.map((line) => (
            <Row
              aside={<span className="aw-wb__results-votes">{line.votes}</span>}
              key={line.elementId}
              meta={line.gone ? 'Removed from the board since' : undefined}
              title={
                line.gone ? (
                  line.label || 'An element without words'
                ) : (
                  <button className="aw-wb__frame-name" onClick={() => onShow(line.elementId)} type="button">
                    {line.label || 'An element without words'}
                  </button>
                )
              }
            />
          ))}
        </RowList>
      ) : (
        <EmptyState icon="checklist" title="Nobody voted" />
      )}
    </SidePanel>
  )
}

/** Asks what the vote is about and how many votes each person gets. */
export function StartVotingDialog({ onClose, whiteboardId }: { onClose: () => void; whiteboardId: string }) {
  const queryClient = useQueryClient()
  const [title, setTitle] = useState('')
  const [votes, setVotes] = useState('3')
  const [busy, setBusy] = useState(false)
  const [error, setError] = useState<string | null>(null)
  const submit = (event: FormEvent) => {
    event.preventDefault()
    if (busy) return
    setBusy(true)
    setError(null)
    callOp('whiteboard_voting_start', { whiteboardId, title: title.trim() || null, votesEach: Number(votes) }, { requestId: newRequestId() })
      .then((seen) => {
        queryClient.setQueryData(opKey('whiteboard_facilitation_get', { whiteboardId }), seen)
        onClose()
      })
      .catch((reason: unknown) => setError(describeError(reason).message))
      .finally(() => setBusy(false))
  }
  return (
    <Dialog
      description="Everyone who can comment on this board gets the same number of votes, one on any element. Votes stay private until you end the voting; then the board shows each element’s count, never who voted."
      footer={
        <>
          <Button onClick={onClose} variant="secondary">
            Cancel
          </Button>
          <Button busy={busy} type="submit" variant="primary">
            Start voting
          </Button>
        </>
      }
      onClose={onClose}
      onSubmit={submit}
      open
      title="Start voting"
    >
      <TextField autoFocus label="What are you voting on?" maxLength={120} onChange={(event) => setTitle(event.target.value)} placeholder="What should we do next?" value={title} />
      <SelectField label="Votes each" onChange={(event) => setVotes(event.target.value)} value={votes}>
        {[1, 2, 3, 5, 10].map((count) => (
          <option key={count} value={count}>
            {count}
          </option>
        ))}
      </SelectField>
      {error ? <Banner tone="danger">{error}</Banner> : null}
    </Dialog>
  )
}
