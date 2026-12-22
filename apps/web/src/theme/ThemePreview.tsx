import { ActorTag, Avatar, Badge, Dots, Icon, formatTime } from '../ui'
import type { Choices } from './looks'

/** A built-in theme in miniature: the frame and the page in its colours, arranged as its look is. */
export function PresetMini({ id, look = {} }: { id: string; look?: Choices }) {
  if (look.shell === 'desk') {
    return (
      <span aria-hidden="true" className="aw-mini aw-mini--desk" data-theme={id}>
        {['top', 'left', 'main', 'side', 'low'].map((pane) => (
          <span className={`aw-mini__pane aw-mini__pane--${pane}`} key={pane}>
            <i />
            <i />
          </span>
        ))}
      </span>
    )
  }
  return (
    <span aria-hidden="true" className="aw-mini" data-corners={look.corners} data-gap={look.gap} data-theme={id} data-vivid={look.color === 'vivid' || undefined}>
      <span className="aw-mini__side">
        <i />
        <i />
        <i />
        <i />
      </span>
      <span className="aw-mini__main">
        <i />
        <i />
        <b />
      </span>
    </span>
  )
}

/** A time today, as the clock on this device shows it: "10:24 AM" or "10:24". */
function todayAt(hours: number, minutes: number) {
  const date = new Date()
  date.setHours(hours, minutes, 0, 0)
  return formatTime(date.toISOString())
}

/** A small, real rendering of the shell so the sidebar's colours show on this page too. */
export function ThemePreview({ name, seed }: { name: string; seed: string }) {
  return (
    <div className="aw-themepreview" inert>
      <div className="aw-themepreview__side" data-region="sidebar">
        <div className="aw-themepreview__title">Agent Workspace</div>
        <span className="aw-item">
          <span className="aw-item__lead">
            <Icon name="hash" />
          </span>
          <span className="aw-item__label">general</span>
        </span>
        <span className="aw-item is-active">
          <span className="aw-item__lead">
            <Icon name="hash" />
          </span>
          <span className="aw-item__label">design</span>
        </span>
        <span className="aw-item is-unread">
          <span className="aw-item__lead">
            <Icon name="hash" />
          </span>
          <span className="aw-item__label">deploys</span>
          <span className="aw-item__trail">
            <Badge count={3} />
          </span>
        </span>
        <span className="aw-item">
          <span className="aw-item__lead">
            <Avatar kind="agent" name="Muse" size={20} working />
          </span>
          <span className="aw-item__label">Muse</span>
          <span className="aw-item__trail">
            <Dots />
          </span>
        </span>
      </div>
      <div className="aw-themepreview__main" data-region="content">
        <div className="aw-themepreview__msg">
          <Avatar name={name} seed={seed} size={28} />
          <div>
            <div className="aw-msg__meta">
              <span className="aw-msg__author">{name}</span>
              <span className="aw-msg__time">{todayAt(10, 24)}</span>
            </div>
            <p className="aw-themepreview__text">
              <span className="aw-mention">@Muse</span> can you check the new colors? <a href="#preview">Link</a>
            </p>
          </div>
        </div>
        <div className="aw-themepreview__msg is-highlighted">
          <Avatar kind="agent" name="Muse" size={28} />
          <div>
            <div className="aw-msg__meta">
              <span className="aw-msg__author">Muse</span>
              <ActorTag kind="agent" />
              <span className="aw-msg__time">{todayAt(10, 27)}</span>
            </div>
            <p className="aw-themepreview__text">
              Looks good. <span className="aw-mention is-you">@you</span>, the unread badge reads clearly.
            </p>
          </div>
        </div>
        <div className="aw-themepreview__composer">
          <span>Message #design</span>
          <span className="aw-composer__send">
            <Icon name="send" />
          </span>
        </div>
      </div>
    </div>
  )
}
