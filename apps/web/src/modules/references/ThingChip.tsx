import { Link } from 'react-router-dom'

import { Icon } from '../../ui'
import type { ThingLinkProps } from './ThingLink'
import { thingIcon, useReferencedThing } from './thingQuery'
import './references.css'

/**
 * A link to a task, page, whiteboard or conversation, with its title and
 * status as the reader can see them now. Until it loads, or where the reader
 * can't see it, it stays the plain link that was written.
 */
export default function ThingChip({ address, bare, children, previewed }: ThingLinkProps) {
  const thing = useReferencedThing(address.kind, address.id)
  if (!thing) return <Link to={address.path}>{children}</Link>
  if (previewed) return <Link title={thing.title} to={address.path}>{thing.key || thing.title}</Link>
  return (
    <Link className="aw-thingchip aw-thingchip--reference" data-linked-kind={thing.kind} title={thing.title} to={address.path}>
      <Icon className="aw-thingchip__icon" name={thingIcon(thing.kind)} size={14} />
      <span className="aw-thingchip__title">{bare ? thing.title : children}</span>
      {thing.status ? <span className="aw-thingchip__status">· {thing.status}</span> : null}
    </Link>
  )
}
