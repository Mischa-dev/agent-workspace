import { useQuery, useQueryClient } from '@tanstack/react-query'
import { useState } from 'react'
import { Link } from 'react-router-dom'

import { isApiError } from '../api/errors'
import { callOp, opQuery } from '../api/ops'
import { queryKeys } from '../api/queryKeys'
import { thingQuery } from '../modules/references/thingQuery'
import { Banner, Dialog, Icon, IconButton, Row, RowList, Section, StatusChip, describeError } from '../ui'
import { ComboboxList, type ComboboxOption } from '../ui/pickers'
import { codeLinksOf, kindWords, outside, stateTone, stateWords, type CodeLink } from './codeLinks'
import './codeLinks.css'

type Linked = { kind: string; id: string; title: string }

function CodeTitle({ link }: { link: CodeLink }) {
  if (outside(link.href)) {
    return (
      <a href={link.href} rel="noreferrer" target="_blank">
        {link.title}
        <Icon className="aw-codelinks__out" name="external" size={12} />
      </a>
    )
  }
  return link.href.startsWith('/') ? <Link to={link.href}>{link.title}</Link> : <>{link.title}</>
}

function CodeRows({ links, onRemove, busy }: { links: CodeLink[]; onRemove?: (link: CodeLink) => void; busy?: boolean }) {
  return (
    <RowList label="Repositories and pull requests">
      {links.map((link) => {
        const state = stateWords(link.status)
        return (
          <Row
            actions={onRemove ? <IconButton disabled={busy} icon="x" label={`Unlink ${link.title}`} onClick={() => onRemove(link)} size="sm" /> : undefined}
            aside={state ? <StatusChip tone={stateTone(link.status)}>{state}</StatusChip> : undefined}
            key={link.id}
            leading={<Icon name="branch" size={16} />}
            meta={kindWords(link.kind)}
            title={<CodeTitle link={link} />}
          />
        )
      })}
    </RowList>
  )
}

/**
 * The repositories and pull requests a page is about, under the page. It
 * shows nothing until there is one the reader may see.
 */
export function CodeLinksSection({ thing }: { thing: Linked }) {
  const query = useQuery({ ...thingQuery(thing.kind, thing.id), queryKey: queryKeys.thingReferences(thing.kind, thing.id) })
  const links = codeLinksOf(query.data?.links)
  if (links.length === 0) return null
  return (
    <Section id={`code-links-${thing.id}`} title="Code">
      <CodeRows links={links} />
    </Section>
  )
}

/** Links a page, sheet, whiteboard or artifact to the repositories and pull requests it is about. */
export function CodeLinksDialog({ canEdit, onClose, thing }: { canEdit: boolean; onClose: () => void; thing: Linked }) {
  const client = useQueryClient()
  const linked = useQuery({ ...thingQuery(thing.kind, thing.id), queryKey: queryKeys.thingReferences(thing.kind, thing.id) })
  const links = codeLinksOf(linked.data?.links)
  // Every space whose code the reader may see: a draft in one space can be about another's pull request.
  const repositories = useQuery({ ...opQuery('repository_list', {}), enabled: canEdit, retry: false })
  const pullRequests = useQuery({ ...opQuery('pull_request_list', { state: 'all', limit: 100 }), enabled: canEdit, retry: false })
  const [busy, setBusy] = useState(false)
  const [failed, setFailed] = useState<string | null>(null)

  const change = async (op: 'thing_link' | 'thing_unlink', to: string, wasnt: string) => {
    if (busy) return
    setBusy(true)
    setFailed(null)
    try {
      await callOp(op, { from: thing.id, to, kind: 'about' })
      await client.invalidateQueries({ queryKey: queryKeys.thing(thing.kind, thing.id) })
    } catch (error) {
      setFailed(`${wasnt} ${describeError(error).message}`)
    } finally {
      setBusy(false)
    }
  }

  const taken = new Set(links.map((link) => link.id))
  const options: ComboboxOption[] = [
    ...(pullRequests.data?.pullRequests ?? []).map((pull) => ({
      value: pull.id,
      label: `${pull.repository}#${pull.number} ${pull.title}`,
      description: `Pull request · ${stateWords(pull.draft && pull.state === 'open' ? 'draft' : pull.state) ?? pull.state} · ${pull.project}`,
      keywords: pull.projectKey,
    })),
    ...(repositories.data?.repositories ?? []).map((repository) => ({
      value: repository.id,
      label: repository.name,
      description: `Repository · ${repository.project}`,
      keywords: repository.projectKey,
    })),
  ].filter((option) => !taken.has(option.value))
  const refused = [repositories.error, pullRequests.error].some((error) => isApiError(error) && (error.status === 403 || error.status === 404))
  const broken = !refused && (repositories.isError || pullRequests.isError)
  const more = (pullRequests.data?.total ?? 0) > (pullRequests.data?.pullRequests.length ?? 0)

  return (
    <Dialog
      description={`What “${thing.title}” is about in the code. Whoever may see a space’s code sees its links here; nobody else does.`}
      onClose={onClose}
      open
      title="Repositories and pull requests"
      width={560}
    >
      <div className="aw-codelinks">
        {linked.isPending ? null : links.length ? (
          <CodeRows busy={busy} links={links} onRemove={canEdit ? (link) => void change('thing_unlink', link.id, 'The link wasn’t taken away.') : undefined} />
        ) : (
          <p className="aw-codelinks__empty">Nothing is linked yet.</p>
        )}
        {failed ? <Banner tone="danger">{failed}</Banner> : null}
        {canEdit && refused ? <Banner tone="info">You can’t see code in your spaces, so there is nothing to link.</Banner> : null}
        {canEdit && broken ? <Banner tone="danger">The repositories and pull requests didn’t load. Close this and try again.</Banner> : null}
        {canEdit && !refused && !broken ? (
          <div className="aw-codelinks__pick">
            <ComboboxList
              emptyText={repositories.isSuccess && pullRequests.isSuccess && options.length === 0 && taken.size === 0 ? 'No repository is connected to a space you can see.' : 'No matches'}
              label="Link a repository or pull request"
              loading={repositories.isPending || pullRequests.isPending}
              onSelect={(value) => void change('thing_link', value, 'The link wasn’t made.')}
              options={options}
              placeholder="Find a repository or pull request"
              selected={[]}
            />
            {more ? <p className="aw-codelinks__note">The 100 pull requests changed most recently are listed.</p> : null}
          </div>
        ) : null}
      </div>
    </Dialog>
  )
}
