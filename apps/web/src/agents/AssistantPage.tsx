import { useEffect, useRef, useState } from 'react'
import { useLocation, useNavigate } from 'react-router-dom'

import { here } from '../app/href'
import { useWorkspace, useWorkspaceId } from '../app/workspace'
import { can } from '../auth/can'
import { workspaceSettingsHref } from '../settings/paths'
import { useShellPage } from '../shell/shellStore'
import { Button, ButtonLink, EmptyState, ErrorState, PageHeader, PageSkeleton, Section, describeError } from '../ui'
import { askAssistant, useAssistant } from './assistant'
import { AssistantTurnOn } from './AssistantTurnOn'

/**
 * The Home sidebar's Assistant: your DM with the workspace's assistant,
 * opened at once when it's on. Otherwise what it takes to turn it on, for
 * the person who can, and who to ask for everyone else. The command menu's
 * "Ask" passes its words in history state, and they're sent there first.
 */
export function AssistantPage() {
  useShellPage({ home: true, mainClassName: 'aw-main--page' })
  const navigate = useNavigate()
  // Words from the command menu come in history state, which a link can't
  // set, so nothing is sent as you unless you typed it here.
  const location = useLocation()
  const asked = typeof (location.state as { ask?: unknown } | null)?.ask === 'string' ? (location.state as { ask: string }).ask : ''
  const workspaceId = useWorkspaceId()
  const workspace = useWorkspace()
  const status = useAssistant()
  const canAddAgents = can(workspace, 'agents.create')
  const canSetUpModel = can(workspace, 'settings.manage')
  const [failure, setFailure] = useState<unknown>(null)
  // One question, one send: Try again reuses it.
  const [requestId] = useState(() => crypto.randomUUID())
  const opening = useRef(false)
  const open = (accountId: string) => {
    if (opening.current) return
    opening.current = true
    setFailure(null)
    askAssistant(accountId, asked, workspaceId, requestId)
      .then((conversationId) => navigate(here(`/messages/${encodeURIComponent(conversationId)}`), { replace: true }))
      .catch((reason: unknown) => {
        opening.current = false
        setFailure(reason)
      })
  }
  const accountId = status.data?.assistant?.accountId
  useEffect(() => {
    if (accountId) open(accountId)
    // Opens once, when the assistant is known.
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, [accountId])

  if (failure && accountId) {
    return (
      <div className="aw-page">
        <ErrorState action={<Button onClick={() => open(accountId)}>Try again</Button>} title="Your conversation with the assistant didn’t open">
          {describeError(failure).message}
        </ErrorState>
      </div>
    )
  }
  if (status.isError) {
    return (
      <div className="aw-page">
        <ErrorState action={<Button onClick={() => void status.refetch()}>Try again</Button>} title="The assistant didn’t load">
          Check your connection and try again.
        </ErrorState>
      </div>
    )
  }
  if (!status.data || accountId) return <PageSkeleton label="Opening the assistant" />
  const settings = workspaceSettingsHref('runs')
  return (
    <div className="aw-page">
      <PageHeader icon="bot" title="Assistant" />
      {!status.data.ready ? (
        <EmptyState
          action={
            canSetUpModel ? (
              <ButtonLink to={`${settings}#suggestions`} variant="primary">
                Set up the workspace model
              </ButtonLink>
            ) : null
          }
          icon="bot"
          title="The assistant needs the workspace’s model"
        >
          {canSetUpModel
            ? 'Add a provider and its key once, in Runs and models. The assistant, Write it up on new tasks, suggestions and summaries all use it.'
            : 'Ask a workspace admin to set up the workspace model in Runs and models.'}
        </EmptyState>
      ) : canAddAgents ? (
        <Section description="A teammate on the workspace’s model. Message it here, mention it anywhere, or assign it a task." title="Turn it on">
          <AssistantTurnOn onDone={open} status={status.data} />
        </Section>
      ) : (
        <EmptyState icon="bot" title="The assistant isn’t on yet">
          Ask a workspace admin to turn it on. Then it’s here, ready for your questions.
        </EmptyState>
      )}
    </div>
  )
}
