import { Suspense, lazy, type ComponentProps } from 'react'

const Dialog = lazy(() => import('./AskAgentDialog').then((module) => ({ default: module.AskAgentDialog })))

/** The "ask an agent" dialog, loaded once someone asks: sending a message brings much of the chat's code along. */
export function AskAgent(props: ComponentProps<typeof Dialog>) {
  return (
    <Suspense fallback={null}>
      <Dialog {...props} />
    </Suspense>
  )
}
