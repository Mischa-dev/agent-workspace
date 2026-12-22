import { Link, useLocation } from 'react-router-dom'

import { here, legacyPathOf } from '../app/href'
import { useDirectOverview } from '../direct/api'
import { useHomeExperience } from '../experience/layout'
import { Badge, Icon } from '../ui'
import { needYou, useNeedsYouBadge } from './homeSpace'
import { placeOf, placesFor } from './places'
import './phoneTabs.css'

/**
 * The phone's bottom bar: the same five places the sidebar leads to, in the
 * same order. Only drawn at phone widths; projects are in the menu drawer.
 */
export default function PhoneTabs({ inProject }: { inProject: boolean }) {
  const experience = useHomeExperience()
  const needsYou = useNeedsYouBadge() ?? 0
  const chats = useDirectOverview().data?.conversations ?? []
  const unread = chats.filter((conversation) => conversation.unread && !conversation.muted).length
  const at = placeOf(legacyPathOf(useLocation().pathname))
  return (
    <nav aria-label="Main" className="aw-phonetabs" data-part="phone-tabs">
      {placesFor(experience).map((place) => {
        const count = place.id === 'home' ? needsYou : place.id === 'chats' ? unread : 0
        return (
          <Link aria-current={!inProject && at === place.id ? 'page' : undefined} className="aw-phonetabs__tab" key={place.id} to={here(place.path)}>
            <Icon name={place.icon} size={20} />
            <span>{place.id === 'tasks' ? experience.label('task', 'many') : place.label}</span>
            <Badge className="aw-phonetabs__badge" count={count} label={place.id === 'home' ? needYou(count) : `${count} unread`} />
          </Link>
        )
      })}
    </nav>
  )
}
