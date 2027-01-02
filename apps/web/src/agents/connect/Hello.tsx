import { useEffect, useRef, useState } from 'react'
import { useQuery } from '@tanstack/react-query'

import { opQuery, useOp } from '../../api/ops'
import { useWorkspaceId } from '../../app/workspace'
import { setupMessage } from '../../external-agents/api'
import { StartCallForm } from '../../external-agents/AgentStartCall'
import { Avatar, Banner, Button, Dots, Icon, describeError, formatTime } from '../../ui'
import { CommandLine } from './CommandLine'
import type { Added } from './create'
import { helloStage, LISTEN_MS, tokenSettings, whatHoldsItUp, wroteInstead, type HelloStage } from './model'
import './connect.css'

const STAGE_WORDS: Record<HelloStage, (name: string) => string> = {
  signing_in: () => 'Waiting for it to sign in',
  calling: () => 'Signed in. One step left',
  starting: (name) => `Starting it. Waiting for ${name} to say hello`,
  answering: (name) => `Signed in. Waiting for ${name} to say hello`,
  done: (name) => `${name} said hello`,
}

/**
 * A new agent until it says hello, which is when its setup is done
 * (AWD-351). While it hasn't, this says how far it has come, and once that
 * takes too long, what is in the way and what to press. An app that only
 * runs when it's called gets its start call here, and hears hello again by it.
 */
export function Hello({ added, onDone }: { added: Added; onDone: (accountId: string) => void }) {
  const workspaceId = useWorkspaceId() ?? undefined
  const [since, setSince] = useState(() => Date.now())
  const [link, setLink] = useState(added.link)
  const [hello, setHello] = useState(added.hello)
  const settings = useQuery({
    ...opQuery('agent_settings_get', { agent: added.accountId }, { workspaceId }),
    refetchInterval: ({ state: { data } }) => (helloStage(data) === 'done' ? false : 2000),
  })
  // Its start call was saved and no hello has gone out since: what proved the
  // call before says nothing about the one saved now.
  const [unasked, setUnasked] = useState(false)
  const askAgain = useOp('agent_hello_ask', {
    workspaceId,
    invalidates: ['agent_settings_get'],
    onSuccess: (asked) => {
      setUnasked(false)
      setHello(asked)
      setSince(Date.now())
    },
  })
  const relink = useOp('agent_place_set', {
    workspaceId,
    invalidates: ['agent_settings_get'],
    onSuccess: (again) => {
      setLink(again.link ?? null)
      setSince(Date.now())
    },
  })
  const reached = helloStage(settings.data)
  const [changing, setChanging] = useState(false)
  const startCall = settings.data?.runsOn?.startCall
  // One moved here brings the address of where it ran before: ask about it
  // once it has signed in, whatever the old address answered by then.
  if (reached === 'signing_in' && startCall?.set && !changing) setChanging(true)
  const asksCall = Boolean(startCall) && reached !== 'signing_in' && (reached === 'calling' || changing)
  const stage = asksCall ? 'calling' : reached === 'done' && (unasked || askAgain.isPending) ? 'starting' : reached
  // One that was set before is changed, not added to.
  const connections = useQuery({ ...opQuery('connection_list', { account: added.accountId }, { workspaceId }), enabled: asksCall, retry: false })
  const told = useRef(false)
  useEffect(() => {
    if (stage !== 'done' || told.current) return
    told.current = true
    onDone(added.accountId)
  }, [added.accountId, onDone, stage])

  // Read as each answer arrives, so the words are as old as what they're about.
  const now = settings.dataUpdatedAt || since
  const waitedMs = now - since
  const said = useQuery({
    ...opQuery('conversation_get', { conversationId: hello?.conversationId ?? '', limit: 10, markRead: false }, { workspaceId }),
    enabled: hello !== null && stage !== 'done' && waitedMs >= LISTEN_MS,
    refetchInterval: 5000,
  })
  const wrote = hello && said.data ? wroteInstead(said.data.messages, added.accountId, hello.messageId) : null
  const holdUp = settings.data ? whatHoldsItUp(settings.data, { waitedMs, linkEndsAt: link?.expiresAt ?? null, now, wrote }) : null
  const failure = askAgain.error ?? relink.error
  const offersHello = !changing && (holdUp?.fix === 'ask_again' || holdUp?.fix === 'start_call')
  return (
    <li className="aw-hello" data-part="agent-hello" data-stage={stage}>
      <div className="aw-hello__head">
        <Avatar kind="agent" name={added.name} seed={added.accountId} size={40} working={stage === 'answering' || stage === 'starting'} />
        <div>
          <strong>{added.name}</strong>
          <p className="aw-hello__state" role="status">
            {stage === 'done' ? <Icon name="check" size={16} /> : stage === 'calling' ? null : <Dots />} {STAGE_WORDS[stage](added.name)}
          </p>
        </div>
      </div>
      {added.missing ? <Banner tone="warning">{added.missing}</Banner> : null}
      {stage === 'signing_in' && link && holdUp?.fix !== 'new_message' ? (
        <div className="aw-connect__link">
          <p>Paste this to it in its app:</p>
          <CommandLine copyLabel="Copy message" label="The message to paste" value={setupMessage(added.handle, link.url)} wrap />
          <p className="aw-quiet">It works once, until {formatTime(link.expiresAt)}. The agent signs itself in with it.</p>
        </div>
      ) : null}
      {stage === 'signing_in' && added.token ? (
        <div className="aw-connect__link">
          <p>Keep this somewhere private. It’s how {added.name} signs in, and it isn’t shown again:</p>
          <CommandLine copyLabel="Copy settings" label="Its sign-in" value={tokenSettings(added.handle, added.token)} wrap />
          <p className="aw-quiet">
            <a href="/connect.md" rel="noreferrer" target="_blank">
              How to connect it
            </a>
          </p>
        </div>
      ) : null}
      {startCall && asksCall ? (
        <div className="aw-connect__link" data-part="agent-start-call">
          <p>
            {added.name} only runs when it’s called. Give the workspace the address to call, and it starts whenever someone asks it
            something. {startCall.help}
          </p>
          {connections.data ? (
            <StartCallForm
              accountId={added.accountId}
              call={connections.data.connections.find((connection) => connection.webhookShape === 'call' && connection.webhookUrl)}
              onClose={changing ? () => setChanging(false) : undefined}
              onSaved={() => {
                setUnasked(true)
                askAgain.mutate({ agent: added.accountId })
              }}
              plain
            />
          ) : connections.isError ? (
            <Banner onRetry={() => void connections.refetch()} tone="warning">
              {`We couldn’t look up its start call. ${describeError(connections.error).message}`}
            </Banner>
          ) : null}
          <p className="aw-quiet">
            Each call starts a run there, which may cost something. Its “Speaks up” setting decides how often it’s called.
          </p>
        </div>
      ) : null}
      {holdUp && !changing ? (
        <Banner
          action={
            <>
              {holdUp.fix === 'new_message' && link ? (
                <Button busy={relink.isPending} onClick={() => relink.mutate({ agent: added.accountId, setup: { app: link.app } })} size="sm">
                  Make a new message
                </Button>
              ) : null}
              {holdUp.fix === 'ask_again' ? (
                <Button busy={askAgain.isPending} onClick={() => askAgain.mutate({ agent: added.accountId })} size="sm">
                  Say hello again
                </Button>
              ) : null}
              {holdUp.fix === 'start_call' ? (
                <>
                  <Button onClick={() => setChanging(true)} size="sm">
                    Change the address
                  </Button>
                  <Button busy={askAgain.isPending} onClick={() => askAgain.mutate({ agent: added.accountId })} size="sm" variant="ghost">
                    Say hello again
                  </Button>
                </>
              ) : null}
            </>
          }
          tone="warning"
        >
          {holdUp.words}
        </Banner>
      ) : null}
      {failure ? (
        <Banner
          action={
            askAgain.error && !offersHello ? (
              <Button onClick={() => askAgain.mutate({ agent: added.accountId })} size="sm">
                Say hello again
              </Button>
            ) : undefined
          }
          tone="danger"
        >
          {`That didn’t go through. ${describeError(failure).message}`}
        </Banner>
      ) : null}
      {settings.isError ? (
        <Banner onRetry={() => void settings.refetch()} tone="warning">
          {`We can’t tell yet whether it’s there. ${describeError(settings.error).message}`}
        </Banner>
      ) : null}
    </li>
  )
}
