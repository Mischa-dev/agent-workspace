import { useState } from 'react'
import { Navigate, useNavigate, useParams } from 'react-router-dom'

import { useShellPage } from '../shell/shellStore'
import { Button, EmptyState, ErrorState, PageSkeleton } from '../ui'
import { useTaskByKey } from '../work-items/useTaskByKey'
import { CURRENT_WORKSPACE, spaceHref, workspaceHref } from './href'

/** `/AWD-12` opens task 12 of the project whose key is AWD. */
export function TaskKeyRedirect() {
  const navigate = useNavigate()
  const { taskKey = '' } = useParams()
  // Keys repeat across organizations: when they do, the person picks one.
  const [chosenId, setChosenId] = useState<string | null>(null)
  const { parsed, byKey, project, lookup, loading } = useTaskByKey(taskKey, chosenId)
  useShellPage({ mainClassName: 'aw-main--page', project: project ?? undefined })

  if (lookup.data) return <Navigate replace to={lookup.data.href} />

  const failed = Boolean(parsed) && !loading && Boolean(byKey.error || lookup.isError)
  const choosing = Boolean(parsed) && !loading && !failed && !project && byKey.matches.length > 1
  const retry = () => {
    byKey.retry()
    if (project) void lookup.refetch()
  }
  return (
    <div className="aw-page" role={loading || failed ? undefined : 'alert'}>
      {loading ? (
        <PageSkeleton label={`Opening ${parsed?.key ?? 'task'}`} />
      ) : failed ? (
        <ErrorState error={byKey.error ?? lookup.error} onRetry={retry} title={`${parsed?.key ?? 'The task'} didn’t open`} />
      ) : choosing ? (
        <EmptyState
          action={
            <div className="aw-empty-choices">
              {byKey.matches.map((match) => (
                <Button key={match.id} onClick={() => setChosenId(match.id)}>
                  {`Open ${parsed?.key} in ${match.name}`}
                </Button>
              ))}
            </div>
          }
          icon="search"
          title={`Which ${parsed?.projectKey} project?`}
        >
          More than one project you can see uses this key.
        </EmptyState>
      ) : (
        <EmptyState
          action={
            <div className="aw-empty-choices">
              <Button onClick={() => navigate(project ? spaceHref(project.id, `/work-items`) : workspaceHref(CURRENT_WORKSPACE))} variant="primary">
                {project ? `Go to ${project.name} tasks` : 'Go to Home'}
              </Button>
              {project
                ? byKey.matches
                    .filter((match) => match.id !== project.id)
                    .map((match) => (
                      <Button key={match.id} onClick={() => setChosenId(match.id)}>
                        {`Try ${match.name}`}
                      </Button>
                    ))
                : null}
            </div>
          }
          icon="search"
          title={parsed ? `${parsed.key} wasn’t found` : 'Page not found'}
        >
          {parsed
            ? project
              ? 'That task may have been removed, or you may not have access to it.'
              : 'No project you can see uses that key.'
            : 'That address isn’t part of this workspace. It may have moved, or the link may be old.'}
        </EmptyState>
      )}
    </div>
  )
}
