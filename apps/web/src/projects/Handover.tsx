import { useQueryClient } from '@tanstack/react-query'
import { useRef, useState, type FormEvent } from 'react'
import { useNavigate } from 'react-router-dom'

import { callOp } from '../api/ops'
import { here } from '../app/href'
import { readLocal, writeLocal } from '../app/localDrafts'
import { toastError } from '../app/mutations'
import { directQueryKey, useDirectOverview } from '../direct/api'
import { Avatar, Button, Menu, actorKind } from '../ui'
import { useTextareaHeight } from '../ui/useTextareaHeight'

const DRAFT = 'home-handover'
const LAST = 'home-handover-agent'
const READY = { online: 0, asleep: 1, offline: 2, never_connected: 3, off: 4 } as const

/**
 * Hand work over from anywhere: say what you need, pick who does it, and
 * you are in a chat with them. Nothing here without an agent to ask.
 */
export function Handover() {
  const overview = useDirectOverview()
  const navigate = useNavigate()
  const queryClient = useQueryClient()
  const input = useRef<HTMLTextAreaElement>(null)
  const [text, setText] = useState(() => readLocal<string>(DRAFT) ?? '')
  const [chosen, setChosen] = useState(() => readLocal<string>(LAST))
  const [busy, setBusy] = useState(false)
  useTextareaHeight(input, text)
  const reach = overview.data?.agents ?? {}
  const agents = (overview.data?.people ?? [])
    .filter((person) => reach[person.id] && reach[person.id].reach !== 'off')
    .sort((left, right) => READY[reach[left.id].reach] - READY[reach[right.id].reach])
  const agent = agents.find((candidate) => candidate.id === chosen) ?? agents[0]
  if (!agent) return null

  const send = (event?: FormEvent) => {
    event?.preventDefault()
    const message = text.trim()
    if (!message || busy) return
    setBusy(true)
    callOp('conversation_start', { people: [agent.id], text: message })
      .then((started) => {
        writeLocal(DRAFT, null)
        void queryClient.invalidateQueries({ queryKey: directQueryKey })
        navigate(here(`/messages/${encodeURIComponent(started.conversation.id)}`))
      })
      .catch((reason: unknown) => {
        toastError(`${agent.displayName} didn’t get it`, reason)
        setBusy(false)
      })
  }

  return (
    <form className="aw-handover" data-part="handover" onSubmit={send}>
      <textarea
        aria-label="What needs doing?"
        disabled={busy}
        maxLength={8000}
        onChange={(event) => {
          setText(event.target.value)
          writeLocal(DRAFT, event.target.value || null)
        }}
        onKeyDown={(event) => {
          if (event.key === 'Enter' && !event.shiftKey && !event.nativeEvent.isComposing) {
            event.preventDefault()
            send()
          }
        }}
        placeholder="What needs doing?"
        ref={input}
        rows={1}
        value={text}
      />
      <div className="aw-handover__foot">
        <Menu
          items={agents.map((candidate) => ({
            label: candidate.displayName,
            checked: candidate.id === agent.id,
            onSelect: () => {
              setChosen(candidate.id)
              writeLocal(LAST, candidate.id)
              input.current?.focus()
            },
          }))}
          label="Who does it"
          trigger={
            <button aria-label={`Who does it: ${agent.displayName}`} className="aw-handover__who" type="button">
              <Avatar kind={actorKind(agent.kind)} name={agent.displayName} seed={agent.id} showPresence size={20} />
              {agent.displayName}
            </button>
          }
        />
        <Button busy={busy} disabled={!text.trim()} icon="send" size="sm" type="submit" variant="primary">
          Hand it over
        </Button>
      </div>
    </form>
  )
}
