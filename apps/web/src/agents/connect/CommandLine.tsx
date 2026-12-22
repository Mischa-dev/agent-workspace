import { useEffect, useRef, useState } from 'react'

import { Button } from '../../ui'

/** One thing to paste somewhere else, with the button that copies it. */
export function CommandLine({ copyLabel = 'Copy', label, value, wrap = false }: { copyLabel?: string; label: string; value: string; wrap?: boolean }) {
  const [copied, setCopied] = useState<'yes' | 'failed' | null>(null)
  const timer = useRef<number | undefined>(undefined)
  const line = useRef<HTMLElement>(null)
  useEffect(() => () => window.clearTimeout(timer.current), [])
  // Without a clipboard (an insecure page, a refused permission) select it, so it can be copied by hand.
  const failed = () => {
    setCopied('failed')
    if (line.current) window.getSelection()?.selectAllChildren(line.current)
  }
  const copy = () => {
    if (!navigator.clipboard) return failed()
    navigator.clipboard.writeText(value).then(() => {
      setCopied('yes')
      window.clearTimeout(timer.current)
      timer.current = window.setTimeout(() => setCopied(null), 2000)
    }, failed)
  }
  return (
    <div className="aw-pasteline" data-part="paste-line">
      <code aria-label={label} className={wrap ? 'aw-pasteline__value is-wrapped' : 'aw-pasteline__value'} ref={line} tabIndex={0}>
        {value}
      </code>
      <Button icon={copied === 'yes' ? 'check' : 'copy'} onClick={copy} variant="primary">
        {copied === 'yes' ? 'Copied' : copyLabel}
      </Button>
      <span aria-live="polite" className={copied === 'failed' ? 'aw-pasteline__note' : 'aw-sr-only'}>
        {copied === 'failed' ? 'It’s selected: copy it with your keyboard.' : copied === 'yes' ? 'Copied' : ''}
      </span>
    </div>
  )
}
