import { useState, type FormEvent } from 'react'

import { opQuery } from '../../api/ops'
import { useQuery } from '@tanstack/react-query'
import { useWorkspaceId } from '../../app/workspace'
import { useHomeExperience } from '../../experience/layout'
import { Banner, Button, Section, SelectField, TextField, describeError, showToast } from '../../ui'
import { saidBy, useChangeControl, useControl } from './ask'
import { Answered, ControlPart, NotSaved } from './ControlPart'
import { JobsControl } from './JobsControl'
import { MemoryControl, PersonalityControl } from './MemoryControls'
import { gatewayTrouble, type Overview } from './model'
import { ModelControl } from './ModelControl'
import { SkillsControl } from './SkillsControl'
import './controls.css'

/**
 * How an agent on a linked computer thinks and works (AWD-351): its model,
 * and, where its program has them, its personality, memory, skills and
 * scheduled jobs. Read from the computer when opened and changed there;
 * nothing here is a copy. Not drawn for an agent whose settings live
 * somewhere this can't reach.
 */
export function AgentBrain({ accountId }: { accountId: string }) {
  const workspaceId = useWorkspaceId() ?? undefined
  const settings = useQuery(opQuery('agent_settings_get', { agent: accountId }, { workspaceId }))
  const shown = useHomeExperience().shows('workspace.agent_controls')
  const on = settings.data?.runsOn
  const reachable = Boolean(shown && on?.hasControls && on.inTouch)
  const overview = useControl(accountId, 'overview', reachable)
  if (!shown || !settings.data || !on?.hasControls) return null
  const name = settings.data.displayName
  if (!on.inTouch) {
    return (
      <Section title="How it works">
        <p className="aw-quiet">
          {name}’s model and other settings are kept on {on.name}, which isn’t in touch. They show up here once it is.
        </p>
      </Section>
    )
  }
  return (
    <Section title="How it works">
      <Answered asked={overview} label={`Asking ${on.name ?? 'its computer'}`}>
        {(value) => <Parts account={accountId} name={name} overview={value} />}
      </Answered>
    </Section>
  )
}

function Parts({ account, name, overview }: { account: string; name: string; overview: Overview }) {
  const has = (part: string) => overview.parts.includes(part)
  // Its configuration is written by something else, which would undo a change made here.
  const managed = Boolean(overview.managedBy)
  return (
    <div className="aw-controls" data-part="agent-brain">
      <Upkeep account={account} name={name} overview={overview} />
      {managed ? (
        <Banner tone="info">
          {overview.managedBy} manages {name}’s configuration, so its model and skills are changed there.
        </Banner>
      ) : null}
      {has('model') ? (
        <ControlPart id="model" now={overview.model?.model || 'The program’s own choice'} title="Model">
          {() => <ModelControl account={account} name={name} readOnly={managed} />}
        </ControlPart>
      ) : null}
      {has('permission') && overview.permissions ? <PermissionPart account={account} name={name} overview={overview} /> : null}
      {has('folder') ? <FolderPart account={account} overview={overview} /> : null}
      {has('personality') ? (
        <ControlPart id="personality" title="Personality">
          {() => <PersonalityControl account={account} name={name} readOnly={false} />}
        </ControlPart>
      ) : null}
      {has('memory') ? (
        <ControlPart id="memory" title="Memory">
          {() => <MemoryControl account={account} name={name} readOnly={false} />}
        </ControlPart>
      ) : null}
      {has('skills') ? (
        <ControlPart id="skills" title="Skills">
          {() => <SkillsControl account={account} name={name} readOnly={managed} />}
        </ControlPart>
      ) : null}
      {has('jobs') ? (
        <ControlPart id="jobs" title="Scheduled jobs">
          {() => <JobsControl account={account} name={name} readOnly={false} />}
        </ControlPart>
      ) : null}
    </div>
  )
}

/** What is out of order with its program, and an update when there is one. Nothing while all is well. */
function Upkeep({ account, name, overview }: { account: string; name: string; overview: Overview }) {
  const change = useChangeControl(account, 'overview')
  const trouble = gatewayTrouble(name, overview)
  const update = !trouble && overview.plugin?.state === 'old'
  const mend = (part: 'plugin' | 'gateway', what?: 'start' | 'restart') =>
    change.mutate(
      { part, ...(what ? { do: what } : {}) },
      { onSuccess: () => showToast({ tone: 'success', title: part === 'plugin' ? `${name}’s plugin is up to date` : `${name} is running` }) },
    )
  if (!trouble && !update) return <NotSaved error={change.error} />
  const fix = trouble?.fix
  return (
    <>
      <Banner
        action={
          update || fix === 'plugin' ? (
            <Button busy={change.isPending} onClick={() => mend('plugin')} size="sm">
              {update ? 'Update' : 'Install it'}
            </Button>
          ) : fix ? (
            <Button busy={change.isPending} onClick={() => mend('gateway', fix)} size="sm">
              {fix === 'start' ? 'Start it' : 'Restart it'}
            </Button>
          ) : null
        }
        tone={trouble ? 'warning' : 'info'}
      >
        {trouble?.words ?? `There is a newer plugin for ${name}. Updating restarts it, which takes a few seconds.`}
      </Banner>
      {change.isError ? <Banner tone="danger">{saidBy(change.error, describeError)}</Banner> : null}
    </>
  )
}

function PermissionPart({ account, name, overview }: { account: string; name: string; overview: Overview }) {
  const choices = overview.permissions ?? []
  const now = choices.find((choice) => choice.id === overview.permission)
  const change = useChangeControl(account, 'overview', (_now, answer) => answer as Overview)
  return (
    <ControlPart id="permission" now={now?.title} title="What it may do on the computer">
      {() => (
        <div className="aw-control__form">
          <SelectField
            disabled={change.isPending}
            hint={now?.summary}
            id={`${account}-permission`}
            label="Files and commands"
            onChange={(event) =>
              change.mutate({ part: 'permission', permission: event.target.value }, { onSuccess: () => showToast({ tone: 'success', title: `Saved for ${name}` }) })
            }
            value={overview.permission}
          >
            {choices.map((choice) => (
              <option key={choice.id} value={choice.id}>
                {choice.title}
              </option>
            ))}
          </SelectField>
          <NotSaved error={change.error} />
        </div>
      )}
    </ControlPart>
  )
}

function FolderPart({ account, overview }: { account: string; overview: Overview }) {
  const [draft, setDraft] = useState<string | null>(null)
  const change = useChangeControl(account, 'overview', (_now, answer) => answer as Overview)
  const folder = overview.folder ?? ''
  const submit = (event: FormEvent) => {
    event.preventDefault()
    change.mutate(
      { part: 'folder', folder: draft ?? folder },
      {
        onSuccess: () => {
          setDraft(null)
          showToast({ tone: 'success', title: 'Folder saved' })
        },
      },
    )
  }
  return (
    <ControlPart id="folder" now={<code className="aw-inline-code">{folder}</code>} title="Folder it works in">
      {() => (
        <form className="aw-control__form" onSubmit={submit}>
          <TextField
            disabled={change.isPending}
            hint="A folder on its computer, such as ~/code/website. Leave it empty for a folder of its own."
            id={`${account}-folder`}
            label="Folder"
            mono
            onChange={(event) => setDraft(event.target.value)}
            spellCheck={false}
            value={draft ?? folder}
          />
          <NotSaved error={change.error} />
          {draft !== null && draft !== folder ? (
            <div className="aw-card__actions">
              <Button busy={change.isPending} type="submit" variant="primary">
                Save
              </Button>
            </div>
          ) : null}
        </form>
      )}
    </ControlPart>
  )
}
