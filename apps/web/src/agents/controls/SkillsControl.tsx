import { useState } from 'react'

import { EmptyState, Switch, TextField } from '../../ui'
import { useChangeControl, useControl } from './ask'
import { Answered, NotSaved } from './ControlPart'
import { skillGroups, type Skills } from './model'

/** What it knows how to do, each on or off. */
export function SkillsControl({ account, name, readOnly }: { account: string; name: string; readOnly: boolean }) {
  const asked = useControl(account, 'skills')
  return (
    <Answered asked={asked} label="Asking its computer for its skills">
      {(part) => <SkillList account={account} name={name} part={part} readOnly={readOnly} />}
    </Answered>
  )
}

function SkillList({ account, name, part, readOnly }: { account: string; name: string; part: Skills; readOnly: boolean }) {
  const [query, setQuery] = useState('')
  const change = useChangeControl(account, 'skills', (now, answer) => {
    const { id, on } = answer as { id: string; on: boolean }
    return now ? { ...now, skills: now.skills.map((skill) => (skill.id === id ? { ...skill, on } : skill)) } : now
  })
  if (!part.skills.length) return <EmptyState icon="checklist" title={`${name} has no skills yet`}>Skills added on its computer show up here.</EmptyState>
  const groups = skillGroups(part.skills, query)
  const turning = change.isPending ? (change.variables as { id: string; on: boolean }) : null
  return (
    <div className="aw-control__form">
      {part.skills.length > 8 ? (
        <TextField compact aria-label="Find a skill" onChange={(event) => setQuery(event.target.value)} placeholder="Find a skill" type="search" value={query} />
      ) : null}
      <NotSaved error={change.error} />
      {groups.length ? null : <p className="aw-quiet">No skill matches “{query.trim()}”.</p>}
      {groups.map((group) => (
        <section aria-label={group.name || 'Other skills'} className="aw-control__group" key={group.name}>
          {groups.length > 1 || group.name ? <h4>{group.name || 'Other'}</h4> : null}
          {group.skills.map((skill) => (
            <Switch
              checked={turning?.id === skill.id ? turning.on : skill.on}
              description={skill.about}
              disabled={readOnly || change.isPending}
              key={skill.id}
              label={skill.id}
              onChange={(on) => change.mutate({ id: skill.id, on })}
            />
          ))}
        </section>
      ))}
      {part.more ? <p className="aw-quiet">There are more on its computer than fit here.</p> : null}
    </div>
  )
}
