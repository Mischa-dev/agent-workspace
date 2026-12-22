import { useId } from 'react'

import { Attachments } from '../files/Attachments'
import { LinkAttachments } from '../files/LinkAttachments'
import { Icon } from '../ui'
import { Markdown } from '../ui/markdown'
import type { HandedIn } from './resultModel'

/** What changed, a line each: enough to judge the work without a report. */
export function ResultChanges({ changes }: { changes: readonly string[] }) {
  const label = useId()
  if (!changes.length) return null
  return (
    <div className="aw-result__changes" data-part="result-changes">
      <h4 id={label}>What changed</h4>
      <ul aria-labelledby={label}>
        {changes.map((change, index) => (
          <li key={index}>
            <Icon name="check" size={14} />
            <span>{change}</span>
          </li>
        ))}
      </ul>
    </div>
  )
}

/** A look at the work itself, where the message that holds it isn't on screen. */
export function ResultPreview({ title, work }: { title: string; work: HandedIn }) {
  // Words that only repeat the title say nothing more.
  const words = work.text.trim() === title.trim() ? '' : work.text
  if (!words && !work.files.length && !work.links.length) return null
  return (
    <div className="aw-result__work" data-part="result-preview">
      <Attachments files={work.files} />
      <LinkAttachments label="Links to the work" links={work.links} />
      {words ? <Markdown className="aw-request__detail" source={words} /> : null}
    </div>
  )
}
