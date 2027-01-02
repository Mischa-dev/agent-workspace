import { useContext, useState, type CSSProperties, type ReactNode } from 'react'

import { AgentFace } from './AgentFace'
import { faceColor, type FaceMood } from './faceModel'
import { Icon, type IconName } from './icons'
import { AgentMarks, AgentMoods, AvatarPresence, AvatarSources, initials, swatchFor, type ActorKind } from './identityModel'


const TAGS: Record<ActorKind, string | null> = {
  person: null,
  agent: 'Agent',
  worker: 'Worker',
  app: 'App',
}

/** What a face says, in words, for a reader who doesn't see it. */
const MOOD_WORDS: Record<FaceMood, string> = { awake: 'online', working: 'working', asleep: 'asleep', off: 'offline' }

export function Avatar({
  className,
  kind = 'person',
  label,
  name,
  presence,
  seed,
  showPresence = false,
  size = 36,
  src,
  working = false,
}: {
  className?: string
  kind?: ActorKind
  /** Expose the avatar to assistive technology with this name. */
  label?: boolean
  name: string
  presence?: 'online' | 'away'
  /** Id used for the swatch, so renames keep the color. */
  seed?: string
  /** Show whether the account (its `seed`) is online now. */
  showPresence?: boolean
  size?: number
  src?: string | null
  working?: boolean
}) {
  const sources = useContext(AvatarSources)
  const useLivePresence = useContext(AvatarPresence)
  const useAgentMood = useContext(AgentMoods)
  const live = useLivePresence(showPresence ? seed : undefined)
  const shown = presence ?? live
  const imageSource = src || (seed ? sources(seed) : undefined)
  const [failedImage, setFailedImage] = useState<string>()
  const image = imageSource === failedImage ? undefined : imageSource
  const square = kind !== 'person'
  const face = !image && (kind === 'agent' || kind === 'worker')
  const character = useContext(AgentMarks) === 'characters'
  const doing = useAgentMood(showPresence && (kind === 'agent' || kind === 'worker') ? seed : undefined)
  const mood: FaceMood = working ? 'working' : (doing ?? 'awake')
  const classes = [
    'aw-avatar',
    square ? 'aw-avatar--square' : 'aw-avatar--round',
    size <= 24 ? 'is-small' : '',
    size >= 56 ? 'is-large' : '',
    working ? 'is-working' : '',
    image ? 'has-image' : '',
    face ? (character ? 'is-face' : 'is-mark') : '',
    className ?? '',
  ].filter(Boolean).join(' ')
  const described = [name, face ? (working || doing ? MOOD_WORDS[mood] : '') : shown, !face && working ? 'working' : ''].filter(Boolean).join(', ')
  return (
    <span
      aria-hidden={label ? undefined : true}
      aria-label={label ? described : undefined}
      className={classes}
      role={label ? 'img' : undefined}
      style={{
        '--av-size': `${size}px`,
        '--av-bg': `var(--swatch-${swatchFor(seed ?? name)})`,
        ...(face ? { '--who': faceColor(seed ?? name) } : {}),
      } as CSSProperties}
    >
      {image ? (
        <img alt="" onError={() => setFailedImage(image)} onLoad={() => setFailedImage(undefined)} src={image} />
      ) : face && character ? (
        <AgentFace mood={mood} seed={seed ?? name} />
      ) : (
        <span className="aw-avatar__initials">{face ? initials(name).slice(0, 1) : initials(name)}</span>
      )}
      {doing && !character ? <span className={`aw-mood aw-mood--${mood}`} /> : null}
      {shown && !square ? <span className={`aw-presence aw-presence--${shown}`} /> : null}
    </span>
  )
}

export function AvatarStack({
  max = 3,
  people,
  size = 24,
}: {
  max?: number
  people: { id?: string; name: string; kind?: ActorKind }[]
  size?: number
}) {
  return (
    <span aria-hidden="true" className="aw-stack">
      {people.slice(0, max).map((person) => (
        <Avatar key={person.id ?? person.name} kind={person.kind} name={person.name} seed={person.id} size={size} />
      ))}
    </span>
  )
}

export function ActorTag({ kind }: { kind: ActorKind }) {
  const tag = TAGS[kind]
  return tag ? <span className={`aw-tag aw-tag--${kind}`}>{tag}</span> : null
}

export function Badge({
  className,
  count,
  dot = false,
  label,
  max = 99,
  tone = 'mention',
}: {
  className?: string
  count?: number
  dot?: boolean
  label?: string
  max?: number
  tone?: 'mention' | 'neutral'
}) {
  const classes = ['aw-badge', `aw-badge--${tone}`, dot ? 'aw-badge--dot' : '', className ?? ''].filter(Boolean).join(' ')
  if (dot) return <span aria-label={label} className={classes} role={label ? 'img' : undefined} />
  if (!count) return null
  return (
    <span aria-label={label} className={classes} role={label ? 'img' : undefined}>
      {count > max ? `${max}+` : count}
    </span>
  )
}

/** Three dots in the agent-working color: something is being written or run right now. */
export function Dots({ label }: { label?: string }) {
  return (
    <span aria-hidden={label ? undefined : true} aria-label={label} className="aw-dots" role={label ? 'img' : undefined}>
      <i />
      <i />
      <i />
    </span>
  )
}

export type ChipTone = 'muted' | 'agent' | 'warning' | 'success' | 'danger'

export function StatusChip({
  children,
  dots = false,
  icon,
  spin = false,
  tone = 'muted',
}: {
  children: ReactNode
  dots?: boolean
  icon?: IconName
  spin?: boolean
  tone?: ChipTone
}) {
  return (
    <span className={`aw-chip aw-chip--${tone}`}>
      {dots ? <Dots /> : icon ? <Icon className={spin ? 'aw-spin' : undefined} name={icon} size={12} /> : null}
      {children}
    </span>
  )
}
