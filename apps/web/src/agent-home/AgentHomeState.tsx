import { useShellPage } from '../shell/shellStore'
import { ErrorState, MessageSkeleton } from '../ui'

/** What an agent's home page shows while it loads or when it can't. */
export function AgentHomeState({
  error,
  loading,
  onRetry,
  title,
}: {
  error?: unknown
  loading?: boolean
  onRetry?: () => void
  title: string
}) {
  useShellPage({ direct: true, mainClassName: 'aw-main--conversation' })
  if (loading) return <MessageSkeleton label={title} />
  return <ErrorState error={error} onRetry={onRetry} title={title} />
}
