import { ConnectedAppsSection } from '../../auth/ConnectedApps'
import { PageHeader } from '../../ui'

/** Account › Connected apps: apps you connected through the MCP server, and who each works as. */
export default function ConnectedAppsPage() {
  return (
    <>
      <PageHeader icon="link" title="Connected apps">
        Apps you let in, and who each one works as. Revoke one and it stops at once.
      </PageHeader>
      <ConnectedAppsSection />
    </>
  )
}
