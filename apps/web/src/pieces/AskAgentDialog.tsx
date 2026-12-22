import { useState, type FormEvent } from 'react'
import { useMutation } from '@tanstack/react-query'

import { useNavigate } from 'react-router-dom'

import { newRequestId } from '../api/ops'
import { here } from '../app/href'
import { useWorkspaceId } from '../app/workspace'
import { sendConversationMessage } from '../conversations/api'
import { openDm, useDirectOverview } from '../direct/api'
import { Banner, Button, Dialog, SelectField, TextArea, actorKind, describeError, showToast } from '../ui'

/**
 * Asks an agent for one thing in your DM with it: the words are written, the
 * person picks who and may change them. Used wherever a page knows something
 * needs doing and an agent could do it.
 */
export function AskAgentDialog({ onClose, prefer, text: written, title }: { onClose: () => void; prefer?: string | null; text: string; title: string }) {
  const workspaceId = useWorkspaceId()
  const navigate = useNavigate()
  const overview = useDirectOverview()
  const agents = (overview.data?.people ?? []).filter((person) => actorKind(person.kind) === 'agent')
  const [chosen, setChosen] = useState(prefer ?? '')
  const [text, setText] = useState(written)
  // Kept across a retry, so asking twice after a dropped connection asks once.
  const [requestId] = useState(newRequestId)
  const agent = agents.find((person) => person.id === chosen) ?? agents[0]
  const ask = useMutation({
    mutationFn: async () => {
      const conversationId = await openDm(agent.id, workspaceId)
      await sendConversationMessage({ conversationId, kind: 'dm', content: { version: 1, nodes: [{ type: 'text', text: text.trim() }] }, idempotencyKey: requestId })
      return conversationId
    },
    onSuccess: (conversationId) => {
      showToast({
        title: `Asked ${agent.displayName}`,
        tone: 'success',
        action: { label: 'Open', onSelect: () => void navigate(here(`/messages/${encodeURIComponent(conversationId)}`)) },
      })
      onClose()
    },
  })
  const submit = (event: FormEvent<HTMLFormElement>) => {
    event.preventDefault()
    if (agent && text.trim() && !ask.isPending) ask.mutate()
  }
  return (
    <Dialog
      dirty={text !== written}
      footer={
        <>
          <Button onClick={onClose} variant="secondary">
            Cancel
          </Button>
          <Button busy={ask.isPending} disabled={!agent || !text.trim()} type="submit" variant="primary">
            {agent ? `Ask ${agent.displayName}` : 'Ask'}
          </Button>
        </>
      }
      onClose={onClose}
      onSubmit={submit}
      open
      title={title}
    >
      {overview.isSuccess && !agents.length ? <Banner tone="info">There’s no agent you can message yet. Connect one from Agents first.</Banner> : null}
      {overview.isError ? (
        <Banner onRetry={() => void overview.refetch()} tone="danger">
          Your agents didn’t load.
        </Banner>
      ) : null}
      {agents.length > 1 ? (
        <SelectField label="Who" onChange={(event) => setChosen(event.target.value)} value={agent?.id ?? ''}>
          {agents.map((person) => (
            <option key={person.id} value={person.id}>
              {person.displayName}
            </option>
          ))}
        </SelectField>
      ) : null}
      <TextArea data-autofocus hint="It’s sent in your direct messages." label="What to ask" maxLength={4000} onChange={(event) => setText(event.target.value)} required rows={6} value={text} />
      {ask.error ? <Banner tone="danger">{describeError(ask.error).message}</Banner> : null}
    </Dialog>
  )
}
