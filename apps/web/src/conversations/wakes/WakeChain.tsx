import { lazy, Suspense, type ComponentProps } from 'react'

// The steps load when someone asks to see them.
const WakeChainDialog = lazy(() => import('./WakeChainDialog').then((module) => ({ default: module.WakeChainDialog })))

/** What led to a message, or who woke whom in a chain. */
export function WakeChain(props: ComponentProps<typeof WakeChainDialog>) {
  return (
    <Suspense fallback={null}>
      <WakeChainDialog {...props} />
    </Suspense>
  )
}
