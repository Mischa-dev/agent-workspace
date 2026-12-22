import { useNavigate } from 'react-router-dom'

import { Button } from '../ui'
import { WatchWork } from './WatchWork'
import { answersWhere, type WorkingAnswer } from './working'

/** One agent's work opened as the thing you are looking at: Home's pane, its card, or the tile beside a page. */
export function WatchedAnswer({ answer, back, onBack }: { answer: WorkingAnswer; back?: string; onBack?: () => void }) {
  const navigate = useNavigate()
  const where = answersWhere(answer)
  return (
    <article aria-labelledby={`watched-${answer.requestId}`} className="aw-watched">
      {onBack ? (
        <div className="aw-inbox__return">
          <Button className="aw-inbox__back" icon="arrow-left" onClick={onBack} variant="ghost">
            {back}
          </Button>
        </div>
      ) : null}
      <header className="aw-watched__head">
        <h2 id={`watched-${answer.requestId}`}>
          {answer.agent.name}’s answer {answer.conversationKind === 'dm' ? 'to you' : where}
        </h2>
        <Button iconEnd="arrow-right" onClick={() => void navigate(answer.href)} size="sm">
          Open
        </Button>
      </header>
      <WatchWork answer={answer} opens={false} />
    </article>
  )
}
