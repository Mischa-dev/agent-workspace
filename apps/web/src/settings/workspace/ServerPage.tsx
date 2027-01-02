import { useQuery } from '@tanstack/react-query'
import { Link } from 'react-router-dom'

import { isApiError } from '../../api/errors'
import {
  Button,
  DetailList,
  ErrorState,
  Icon,
  PageHeader,
  Row,
  RowList,
  Section,
  SettingsSkeleton,
  StatusChip,
  type ChipTone,
  countLabel,
  formatDateTime,
  formatFullDate,
  formatRelative,
} from '../../ui'
import { workspaceSettingsHref } from '../paths'
import type { SettingsPageProps } from '../types'
import { ServerProblems } from './ServerProblems'
import { ServerUpdate } from './ServerUpdate'
import { type BackupState, type CheckLevel, type ServerStatus, getServerStatus, mailKeys } from './mailApi'

const CHECK_TONE: Record<CheckLevel, ChipTone> = { ok: 'success', warn: 'warning', fail: 'danger' }
const CHECK_LABEL: Record<CheckLevel, string> = { ok: 'OK', warn: 'Check', fail: 'Problem' }
const CHECK_ORDER: Record<CheckLevel, number> = { fail: 0, warn: 1, ok: 2 }

const BACKUP: Record<BackupState, { tone: ChipTone; label: string; text: string; detail?: { summary: string; code: string; text: string } }> = {
  never: {
    tone: 'warning',
    label: 'Not set up',
    text: 'No nightly backup has run yet.',
    detail: { summary: 'How to turn it on', code: 'docs/operations/backups.md', text: 'The backup guide in the repository has the steps:' },
  },
  ok: { tone: 'success', label: 'Worked', text: 'The last nightly backup worked.' },
  failed: {
    tone: 'danger',
    label: 'Failed',
    text: 'The last nightly backup failed.',
    detail: { summary: 'Where to find its log', code: 'journalctl -u agent-workspace-daily-backup', text: 'It is in the log of the job that makes it. For the built-in one, run this on the server:' },
  },
  overdue: { tone: 'warning', label: 'Overdue', text: 'The last backup worked, but it ran more than a day and a half ago. Check the backup timer.' },
  unreadable: { tone: 'warning', label: 'Unknown', text: 'The backup’s status file is there but couldn’t be read.' },
}

/** “3 minutes”, “2 hours, 5 minutes”, “4 days, 2 hours”. */
function waitedFor(seconds: number) {
  const minutes = Math.floor(seconds / 60)
  if (minutes < 1) return countLabel(Math.max(0, Math.round(seconds)), 'second')
  if (minutes < 60) return countLabel(minutes, 'minute')
  const hours = Math.floor(minutes / 60)
  if (hours < 24) return minutes % 60 ? `${countLabel(hours, 'hour')}, ${countLabel(minutes % 60, 'minute')}` : countLabel(hours, 'hour')
  const days = Math.floor(hours / 24)
  return hours % 24 ? `${countLabel(days, 'day')}, ${countLabel(hours % 24, 'hour')}` : countLabel(days, 'day')
}

/** Workspace › Server: the running build, the server’s own checks, the nightly backup and email. The problems are for whoever runs the server; the rest is for the workspace’s owners among them. */
export default function ServerPage({ workspace }: SettingsPageProps) {
  const organizationId = workspace?.id ?? ''
  const status = useQuery({
    queryKey: mailKeys.server(organizationId),
    queryFn: () => getServerStatus(organizationId),
    enabled: Boolean(organizationId),
    staleTime: 30_000,
  })
  if (!workspace) return null
  const ownersOnly = isApiError(status.error) && status.error.status === 403
  return (
    <>
      <PageHeader
        actions={
          ownersOnly ? null : (
            <Button busy={status.isFetching} icon="retry" onClick={() => void status.refetch()}>
              Check again
            </Button>
          )
        }
        icon="info"
        title="Server"
      >
        Updates, what’s wrong now, what’s running and when it was last backed up.
      </PageHeader>
      <ServerUpdate workspaceId={organizationId} />
      <ServerProblems workspaceId={organizationId} />
      {status.isPending ? (
        <SettingsSkeleton label="Checking the server" sections={3} />
      ) : ownersOnly ? (
        <Section
          description="These are shown to owners of this workspace who run the server."
          id="server-owners-heading"
          title="Version, checks and backup"
        >
          {null}
        </Section>
      ) : status.isError ? (
        <ErrorState error={status.error} onRetry={() => void status.refetch()} title="The server checks didn’t load" />
      ) : (
        <ServerDetails status={status.data} />
      )}
    </>
  )
}

function ServerDetails({ status }: { status: ServerStatus }) {
  const backup = BACKUP[status.backup.state]
  const last = status.backup.last
  const problems = status.checks.filter((check) => check.level !== 'ok').length
  // What needs looking at comes first and is the only thing marked: a check
  // that passed is the usual case, so it gets a tick, not a badge.
  const checks = [...status.checks].sort((a, b) => CHECK_ORDER[a.level] - CHECK_ORDER[b.level])
  return (
    <>
      <Section id="server-build-heading" title="Running">
        <DetailList
          items={[
            {
              label: 'Version',
              value: status.newerRelease ? (
                <>
                  {status.version} ({status.newerRelease.notesUrl ? (
                    <a href={status.newerRelease.notesUrl} rel="noreferrer" target="_blank">
                      {status.newerRelease.version} is out
                    </a>
                  ) : (
                    `${status.newerRelease.version} is out`
                  )})
                </>
              ) : (
                status.version
              ),
            },
            { label: 'Commit', value: status.commit === 'dev' ? 'Development build' : <code>{status.commit.slice(0, 12)}</code> },
            { label: 'Environment', value: status.environment },
            { label: 'Address', value: status.publicOrigin },
            { label: 'Checked', value: <span title={formatFullDate(status.checkedAt)}>{formatRelative(status.checkedAt)}</span> },
          ]}
        />
      </Section>
      <Section
        description={
          problems
            ? `${countLabel(problems, 'thing')} to look at. These are the checks the deploy runs before switching to a new build.`
            : 'The checks the deploy runs before switching to a new build.'
        }
        id="server-checks-heading"
        title="Checks"
      >
        <RowList label="Server checks">
          {checks.map((check, index) => (
            <Row
              key={`${index}-${check.text}`}
              leading={
                check.level === 'ok' ? (
                  <span aria-label={CHECK_LABEL.ok} className="aw-servercheck__ok" role="img">
                    <Icon name="check" size={16} />
                  </span>
                ) : (
                  <StatusChip tone={CHECK_TONE[check.level]}>{CHECK_LABEL[check.level]}</StatusChip>
                )
              }
              title={check.text}
            />
          ))}
        </RowList>
      </Section>
      <Section id="server-backup-heading" title="Nightly backup">
        <p>
          <StatusChip tone={backup.tone}>{backup.label}</StatusChip> {backup.text}
        </p>
        {backup.detail ? (
          <details className="aw-disclosure">
            <summary>{backup.detail.summary}</summary>
            <p>
              {backup.detail.text} <code>{backup.detail.code}</code>
            </p>
          </details>
        ) : null}
        {last && (
          <DetailList
            items={[
              { label: 'Finished', value: <span title={formatFullDate(last.finishedAt)}>{`${formatDateTime(last.finishedAt)} (${formatRelative(last.finishedAt)})`}</span> },
              ...Object.entries(last.steps).map(([step, result]) => ({ label: stepLabel(step), value: result === 'ok' ? 'Worked' : 'Failed' })),
            ]}
          />
        )}
      </Section>
      <Section id="server-email-heading" title="Email">
        <p>
          {status.mail.configured ? (
            status.mail.enabled ? (
              <>
                <StatusChip tone={status.mail.lastTestOk === false ? 'warning' : 'success'}>{status.mail.lastTestOk === false ? 'Last test failed' : 'Set up'}</StatusChip>{' '}
                {status.mail.lastTestAt ? <span title={formatFullDate(status.mail.lastTestAt)}>Last test {formatRelative(status.mail.lastTestAt)}.</span> : 'Not tested yet.'}
              </>
            ) : (
              <><StatusChip tone="warning">Turned off</StatusChip> Sending is turned off.</>
            )
          ) : (
            <><StatusChip tone="warning">Not set up</StatusChip> Password resets and email notifications need it.</>
          )}{' '}
          <Link to={workspaceSettingsHref('email')}>Email settings</Link>
        </p>
      </Section>
      <Section id="server-jobs-heading" title="Background jobs">
        <DetailList
          items={[
            { label: 'Waiting', value: String(status.jobs.waiting) },
            { label: 'Running', value: String(status.jobs.running) },
            { label: 'Failed in the last day', value: String(status.jobs.failedLastDay) },
            ...(status.jobs.waiting > 0 ? [{ label: 'Oldest waiting', value: waitedFor(status.jobs.oldestWaitingSeconds) }] : []),
          ]}
        />
      </Section>
      {status.eventLog ? (
        <Section id="server-events-heading" title="Event log">
          <DetailList
            items={[
              { label: 'Waiting for a position', value: String(status.eventLog.waiting) },
              ...(status.eventLog.waiting > 0 ? [{ label: 'Oldest waiting', value: waitedFor(status.eventLog.oldestWaitingSeconds) }] : []),
              { label: 'Set aside after failing', value: String(status.eventLog.parked) },
            ]}
          />
        </Section>
      ) : null}
      {status.instances && status.instances.length > 0 ? (
        <Section
          description="The server processes sharing this database. Work that must run in one place at a time goes to whichever holds its lease."
          id="server-instances-heading"
          title={countLabel(status.instances.length, 'process', 'processes')}
        >
          <RowList label="Server processes">
            {status.instances.map((instance) => (
              <Row
                key={instance.id}
                leading={instance.draining ? <StatusChip tone="warning">Stopping</StatusChip> : <StatusChip tone="success">Running</StatusChip>}
                meta={[rolesLabel(instance.roles), `release ${instance.release}`, `heard from ${waitedFor(instance.heartbeatSeconds)} ago`, instance.leases.length > 0 ? `holds ${instance.leases.join(', ')}` : null]
                  .filter(Boolean)
                  .join(' · ')}
                title={instance.label ?? instance.id.slice(0, 8)}
              />
            ))}
          </RowList>
        </Section>
      ) : null}
    </>
  )
}

function rolesLabel(roles: string[]) {
  const names: Record<string, string> = { api: 'requests', live: 'live updates', work: 'background work' }
  return roles.map((role) => names[role] ?? role).join(', ')
}

function stepLabel(step: string) {
  switch (step) {
    case 'key':
      return 'Secrets key'
    case 'database':
      return 'Database and files'
    case 'keyAgain':
      return 'Secrets key, again'
    case 'offHost':
      return 'Copy on another machine'
    case 'secondCopy':
      return 'Second copy'
    default:
      return step
  }
}
