import type { CSSProperties } from 'react'

import { faceFor, type FaceEyes, type FaceMood } from './faceModel'

/** Where each kind of eye sits: the left one's centre, and its half width and height. */
const EYES: Record<Exclude<FaceEyes, 'specs' | 'wink'>, { x: number; rx: number; ry: number }> = {
  dots: { x: 14.5, rx: 2.4, ry: 2.4 },
  tall: { x: 15, rx: 2, ry: 3.8 },
  wide: { x: 13.6, rx: 3, ry: 2 },
}

function Open({ eyes }: { eyes: FaceEyes }) {
  if (eyes === 'specs') {
    return (
      <>
        <circle className="aw-face__line" cx="13.4" cy="19" r="4.6" />
        <circle className="aw-face__line" cx="26.6" cy="19" r="4.6" />
        <path className="aw-face__line" d="M18 18.6Q20 17.4 22 18.6" />
        <circle className="aw-face__eye" cx="13.4" cy="19" r="1.7" />
        <circle className="aw-face__eye" cx="26.6" cy="19" r="1.7" />
      </>
    )
  }
  if (eyes === 'wink') {
    return (
      <>
        <ellipse className="aw-face__eye" cx="14.5" cy="19" rx="2.3" ry="3" />
        <path className="aw-face__line" d="M22.6 19.4Q25.5 17 28.4 19.4" />
      </>
    )
  }
  const { x, rx, ry } = EYES[eyes]
  return (
    <>
      <ellipse className="aw-face__eye" cx={x} cy="19" rx={rx} ry={ry} />
      <ellipse className="aw-face__eye" cx={40 - x} cy="19" rx={rx} ry={ry} />
    </>
  )
}

/**
 * An agent's face. Working, its eyes move from side to side; asleep or
 * switched off, they are shut, and off it loses its colour. Decorative: the
 * avatar around it carries the words.
 */
export function AgentFace({ mood = 'awake', seed }: { mood?: FaceMood; seed: string }) {
  const face = faceFor(seed)
  const shut = mood === 'asleep' || mood === 'off'
  return (
    <svg
      aria-hidden="true"
      className={`aw-face is-${mood}`}
      focusable="false"
      style={{ '--face': `var(--face-${face.color})` } as CSSProperties}
      viewBox="0 0 40 40"
    >
      <path className="aw-face__body" d={face.body} />
      <g className="aw-face__look">
        {shut ? (
          <>
            <path className="aw-face__line" d="M11.4 19Q14.3 21.8 17.2 19" />
            <path className="aw-face__line" d="M22.8 19Q25.7 21.8 28.6 19" />
          </>
        ) : (
          <Open eyes={face.eyes} />
        )}
        {face.smile && !shut ? <path className="aw-face__line" d="M17.2 26.2Q20 28.6 22.8 26.2" /> : null}
      </g>
    </svg>
  )
}
