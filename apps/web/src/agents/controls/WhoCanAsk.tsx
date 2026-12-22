import { useState } from 'react'
import { useQuery } from '@tanstack/react-query'

import { opQuery } from '../../api/ops'
import { useWorkspaceId } from '../../app/workspace'
import { profileKind } from '../../profiles/api'
import { ActorTag, Avatar, Button, IconButton } from '../../ui'
import { ComboboxList } from '../../ui/Combobox'
import { Popover } from '../../ui/Popover'
import type { Asker } from './model'
import './controls.css'

/**
 * Exactly who may ask the agent, people and agents alike. It only holds the
 * choice: the settings around it are saved together.
 */
export function Askers({
  agentId,
  agentName,
  askers,
  disabled,
  onChange,
}: {
  agentId: string
  agentName: string
  askers: Asker[]
  disabled: boolean
  onChange: (askers: Asker[]) => void
}) {
  const workspaceId = useWorkspaceId() ?? undefined
  const [anchor, setAnchor] = useState<HTMLElement | null>(null)
  const [open, setOpen] = useState(false)
  const [query, setQuery] = useState('')
  const found = useQuery({
    ...opQuery('people_search', { limit: 50, ...(query.trim() ? { query: query.trim() } : {}) }, { workspaceId }),
    enabled: open,
    placeholderData: (before) => before,
  })
  const people = (found.data?.people ?? []).filter((person) => person.id !== agentId)
  const toggle = (id: string) => {
    if (askers.some((asker) => asker.accountId === id)) {
      onChange(askers.filter((asker) => asker.accountId !== id))
      return
    }
    const person = people.find((candidate) => candidate.id === id)
    if (person) onChange([...askers, { accountId: person.id, name: person.name, handle: person.handle, kind: person.kind }])
  }
  return (
    <div className="aw-askers" data-part="agent-askers">
      {askers.length ? (
        <ul aria-label={`Who may ask ${agentName}`} className="aw-askers__chosen">
          {askers.map((asker) => (
            <li className="aw-askers__one" key={asker.accountId}>
              <Avatar kind={profileKind(asker.kind)} name={asker.name} seed={asker.accountId} size={20} />
              <span title={`@${asker.handle}`}>{asker.name}</span>
              <ActorTag kind={profileKind(asker.kind)} />
              <IconButton
                disabled={disabled}
                icon="x"
                label={`Remove ${asker.name}`}
                onClick={() => onChange(askers.filter((known) => known.accountId !== asker.accountId))}
                size="sm"
              />
            </li>
          ))}
        </ul>
      ) : (
        <p className="aw-quiet">Nobody yet, so only whoever manages it can ask.</p>
      )}
      <div ref={setAnchor}>
        <Button aria-expanded={open} disabled={disabled} icon="plus" onClick={() => setOpen((shown) => !shown)} size="sm">
          Choose people and agents
        </Button>
      </div>
      <Popover anchor={anchor} label="Choose people and agents" onClose={() => setOpen(false)} open={open} width={320}>
        <ComboboxList
          emptyText={found.isError ? 'The list didn’t load. Type to try again.' : 'Nobody here matches'}
          label="People and agents"
          loading={found.isPending}
          multiple
          onQueryChange={setQuery}
          onSelect={toggle}
          options={people.map((person) => ({
            value: person.id,
            label: person.name,
            description: `@${person.handle}`,
            leading: <Avatar kind={profileKind(person.kind)} name={person.name} seed={person.id} size={24} />,
          }))}
          placeholder="Find someone"
          selected={askers.map((asker) => asker.accountId)}
        />
      </Popover>
    </div>
  )
}
