// Answers with sources (C2.27, AWD-348): the search's words as a question,
// answered from what the person can see here, found by what they mean as well
// as by what they say, each statement citing its sources.
import { useCallback, useEffect, useRef, useState, type ReactNode } from 'react'
import { Link } from 'react-router-dom'

import { callOp, type OpOutput } from '../api/ops'
import { Banner, Button, describeError } from '../ui'
import { KIND_LABEL, type SearchKind } from './searchKinds'

type Answer = OpOutput<'search_answer'>
type Source = Answer['sources'][number]

/** A source's address inside the app, so opening it doesn't load the app again. */
function placeOf(url: string) {
  try {
    const at = new URL(url, window.location.origin)
    return at.origin === window.location.origin ? `${at.pathname}${at.search}${at.hash}` : null
  } catch {
    return null
  }
}

function SourceLink({ children, className, source }: { children: ReactNode; className?: string; source: Source }) {
  const place = placeOf(source.url)
  return place ? (
    <Link className={className} title={source.title} to={place}>
      {children}
    </Link>
  ) : (
    <a className={className} href={source.url} title={source.title}>
      {children}
    </a>
  )
}

/** "[2]" in an answer, linked to its source when there is one. */
function withCitations(answer: Answer): ReactNode[] {
  const parts: ReactNode[] = []
  let last = 0
  // A number that names no source (`retries[19]`, quoted from a result) stays as written.
  for (const match of answer.answer.matchAll(/\[(\d{1,2})\]/g)) {
    const at = match.index ?? 0
    if (at > last) parts.push(answer.answer.slice(last, at))
    const source = answer.sources[Number(match[1]) - 1]
    parts.push(
      source ? (
        <SourceLink className="aw-search__cite" key={`${at}`} source={source}>
          {match[1]}
        </SourceLink>
      ) : (
        match[0]
      ),
    )
    last = at + match[0].length
  }
  if (last < answer.answer.length) parts.push(answer.answer.slice(last))
  return parts
}

function about(source: Source) {
  return [KIND_LABEL[source.kind as SearchKind], source.project].filter(Boolean).join(' · ')
}

/**
 * Asks for an answer on demand: a model call costs the workspace, so it
 * never runs by itself. `asking` is someone having asked already, from the
 * quick search window.
 */
export function SearchAnswer({ asking = false, projectId, query }: { asking?: boolean; projectId: string; query: string }) {
  const [answer, setAnswer] = useState<Answer | null>(null)
  const [busy, setBusy] = useState(false)
  const [problem, setProblem] = useState<string | null>(null)
  const ask = useCallback(async () => {
    setBusy(true)
    setProblem(null)
    try {
      setAnswer(await callOp('search_answer', { question: query, ...(projectId ? { projectId } : {}) }))
    } catch (error) {
      setProblem(describeError(error).message)
    } finally {
      setBusy(false)
    }
  }, [projectId, query])
  const asked = useRef(false)
  useEffect(() => {
    if (!asking || asked.current) return
    asked.current = true
    void ask()
  }, [ask, asking])
  if (!answer) {
    return (
      <div className="aw-search__ask">
        <Button busy={busy} icon="message" onClick={() => void ask()} size="sm" variant="secondary">
          {busy ? 'Reading what fits' : 'Answer this, with sources'}
        </Button>
        {problem ? <Banner tone="danger">{problem}</Banner> : null}
      </div>
    )
  }
  return (
    <section aria-label="Answer" aria-live="polite" className="aw-search__answer">
      <p className="aw-search__answertext">{withCitations(answer)}</p>
      {answer.sources.length ? (
        <ol className="aw-search__sources">
          {answer.sources.map((source) => (
            <li key={`${source.kind}:${source.id}`}>
              <SourceLink source={source}>{source.title}</SourceLink>
              <span className="aw-search__sourcemeta"> · {about(source)}</span>
            </li>
          ))}
        </ol>
      ) : null}
      {answer.related.length ? (
        <details className="aw-search__related">
          <summary>Also about this</summary>
          <ul className="aw-search__sources">
            {answer.related.map((source) => (
              <li key={`${source.kind}:${source.id}`}>
                <SourceLink source={source}>{source.title}</SourceLink>
                <span className="aw-search__sourcemeta"> · {about(source)}</span>
              </li>
            ))}
          </ul>
        </details>
      ) : null}
      <p className="aw-search__answernote">Written by a model from what you can see here. Check the sources.</p>
    </section>
  )
}
