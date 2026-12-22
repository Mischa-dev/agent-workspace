import { useQuery } from '@tanstack/react-query'
import { Link } from 'react-router-dom'

import { queryKeys } from '../../api/queryKeys'
import { Icon, Row, RowList, Section } from '../../ui'
import { linkWords } from './linkParts'
import { thingIcon, thingQuery } from './thingQuery'
import './references.css'

const KIND_WORDS: Record<string, string> = {
  task: 'Task',
  page: 'Page',
  decision: 'Decision',
  whiteboard: 'Whiteboard',
  thread: 'Thread',
  channel: 'Channel',
  conversation: 'Conversation',
  project: 'Project',
  record: 'Record',
  sheet: 'Sheet',
  collection: 'Collection',
  artifact: 'Artifact',
}

/**
 * Where a task, page, whiteboard or record is mentioned (AWD-58, AWD-112): the conversations,
 * pages and tasks that link to it, as far as the reader can see them. It
 * shows nothing until there's something to list.
 */
export default function ReferencedIn({ kind, id }: { kind: string; id: string }) {
  // Its own key, under the thing's: realtime refetches every list like this
  // when any message, page or task changes, as any of them may link here.
  const query = useQuery({ ...thingQuery(kind, id), queryKey: queryKeys.thingReferences(kind, id) })
  // Embeds count too: a page showing a sheet inside it references it.
  // A pull request that delivers a task is on the task's own list of them.
  const references = (query.data?.links ?? []).filter(
    (link) => (link.kind === 'about' || link.kind === 'embeds') && link.direction === 'incoming' && link.other.kind !== 'pull_request' && link.other.kind !== 'repository',
  )
  if (references.length === 0) return null
  return (
    <Section id={`referenced-in-${id}`} title="Referenced in">
      <RowList label="Referenced in">
        {references.map((link) => {
          const { kind, other } = link
          // Which part of this it shows or reads, such as a sheet's chart.
          const words = linkWords(link)
          return (
            <Row
              key={`${kind}:${other.kind}:${other.id}`}
              leading={<Icon name={thingIcon(other.kind)} size={16} />}
              meta={
                <span className="aw-references__kind">
                  {KIND_WORDS[other.kind] ?? 'Link'}
                  {words ? ` · ${words}` : ''}
                  {other.status ? ` · ${other.status}` : ''}
                </span>
              }
              title={<Link to={other.href}>{other.title}</Link>}
            />
          )
        })}
      </RowList>
    </Section>
  )
}
