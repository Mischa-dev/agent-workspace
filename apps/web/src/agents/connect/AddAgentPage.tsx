import { useSearchParams } from 'react-router-dom'

import { here } from '../../app/href'
import { useWorkspaceId } from '../../app/workspace'
import { useDirectOverview } from '../../direct/api'
import { useHostOffers, useJoinableAccounts } from '../../external-agents/addPaths'
import { HostOfferList } from '../../external-agents/HostOfferList'
import { JoinAgentList } from '../../external-agents/JoinAgentList'
import { useShellPage } from '../../shell/shellStore'
import { ButtonLink, EmptyState, PageHeader, PageSkeleton, Section } from '../../ui'
import { AddAgent } from './AddAgent'

/** Add an agent to the workspace, or with `?project=` to a project in it too. */
export default function AddAgentPage() {
  useShellPage({ direct: true, mainClassName: 'aw-main--page' })
  const workspaceId = useWorkspaceId()
  const [params] = useSearchParams()
  const spaceId = params.get('project') ?? undefined
  const overview = useDirectOverview()
  const joinable = useJoinableAccounts()
  const offers = useHostOffers()
  if (overview.isPending) {
    return (
      <div className="aw-page aw-page--reading">
        <PageSkeleton />
      </div>
    )
  }
  return (
    <div className="aw-page aw-page--reading">
      <PageHeader
        actions={
          <ButtonLink icon="arrow-left" to={here('/messages/agents')} variant="ghost">
            Agents
          </ButtonLink>
        }
        icon="bot"
        title="Add an agent"
      />
      {overview.data && !overview.data.capabilities.manageAgents ? (
        <EmptyState icon="bot" title="You can’t add agents here">
          Ask someone who runs this workspace to add it, or to let you.
        </EmptyState>
      ) : (
        <AddAgent
          key={workspaceId}
          others={
            <>
              {offers.length ? (
                <Section title="Start a new one here">
                  <HostOfferList />
                </Section>
              ) : null}
              {joinable.length ? (
                <Section description="Each keeps its identity and how it connects." title="Yours in another workspace">
                  <JoinAgentList projectId={spaceId ?? overview.data?.workspaceSpaceId ?? ''} />
                </Section>
              ) : null}
            </>
          }
          spaceId={spaceId}
        />
      )}
    </div>
  )
}
