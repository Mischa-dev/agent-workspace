import { ConnectedAppsSection } from '../../auth/ConnectedApps'
import { PageHeader } from '../../ui'

/** Account › Connected apps: apps you connected through the MCP server, and who each works as. */
export default function ConnectedAppsPage() {
  return (
    <>
      <PageHeader icon="link" title="Connected apps">
        Apps you let in. Each works as an agent of its own, or as you if you chose that.
      </PageHeader>
      <ConnectedAppsSection />
    </>
  )
}
