import type { ReactNode } from 'react'

import { useRovingButtons } from './useRovingButtons'

export function FormattingToolbar({ children, className, controls }: { children: ReactNode; className?: string; controls: string }) {
  const navigation = useRovingButtons('toolbar')
  return (
    <div
      {...navigation}
      aria-controls={controls}
      aria-label="Formatting"
      className={['aw-format', className].filter(Boolean).join(' ')}
      role="toolbar"
    >
      {children}
    </div>
  )
}
