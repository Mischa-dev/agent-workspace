import { useMemo } from 'react'

import { thingLink } from '../modules/references/thingLinks'
import { EmbedLink } from '../pieces/embeds/parts'
import { countLabel } from '../ui'
import { Markdown } from '../ui/markdown'
import { diffBlocks, foldSame, tally } from './versionDiff'

const WORD: Record<'added' | 'removed' | 'changed', string> = { added: 'Added', removed: 'Removed', changed: 'Rewritten' }

/**
 * What the page gained, lost and reworded since a saved version: the parts
 * that differ, each named for what happened to it, with what stayed the
 * same folded away. Every change says what it is in words, not by colour
 * alone. What a part embeds is shown as a link: this is for reading what
 * changed, not for using the page.
 */
export function VersionChanges({ before, after, version }: { before: string; after: string; version: number }) {
  const changes = useMemo(() => diffBlocks(before, after), [before, after])
  const counts = tally(changes)
  const groups = foldSame(changes)
  const said = [
    counts.added && `${countLabel(counts.added, 'part')} added`,
    counts.removed && `${countLabel(counts.removed, 'part')} removed`,
    counts.changed && `${countLabel(counts.changed, 'part')} rewritten`,
  ].filter(Boolean)
  if (said.length === 0) return <p className="aw-vchanges__summary">The page reads the same as it did at version {version}.</p>
  return (
    <div className="aw-vchanges">
      <p className="aw-vchanges__summary">
        Since version {version}: {said.join(', ')}.
      </p>
      {groups.map((group, index) =>
        group.kind === 'same' ? (
          <p className="aw-vchanges__same" key={`same-${index}`}>
            {countLabel(group.count, 'part')} unchanged
          </p>
        ) : (
          group.changes.map((change, at) => (
            <div className="aw-vchanges__change" data-kind={change.kind} key={`${index}-${at}`}>
              <span className="aw-vchanges__word">{WORD[change.kind]}</span>
              {change.kind === 'changed' ? (
                <p className="aw-vchanges__text">
                  {change.words.map((part, word) =>
                    part.kind === 'same' ? <span key={word}>{part.text}</span> : part.kind === 'added' ? <ins key={word}>{part.text}</ins> : <del key={word}>{part.text}</del>,
                  )}
                </p>
              ) : (
                <Markdown
                  className="aw-vchanges__body"
                  empty=""
                  renderEmbed={(embed) => <EmbedLink href={embed.href} label={embed.label} />}
                  renderLink={thingLink}
                  source={change.text}
                />
              )}
            </div>
          ))
        ),
      )}
    </div>
  )
}
