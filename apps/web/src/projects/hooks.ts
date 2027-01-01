import {
  queryOptions,
  useMutation,
  useQuery,
  useQueryClient,
  type QueryClient,
} from '@tanstack/react-query'

import { previewQuery } from '../api/errors'
import { useMemo } from 'react'

import { queryKeys } from '../api/queryKeys'
import { useWorkspaceId } from '../app/workspace'
import {
  archiveProject,
  createProject,
  getProject,
  getProjectNavigation,
  listProjects,
  restoreProject,
  setRailOrder,
} from './api'
import {
  enqueueProjectNavigationUpdate,
  enqueueProjectSwitch,
} from './navigationQueue'
import type {
  ProjectListResponse,
  ProjectNavigation,
} from './types'

export function useProjects() {
  return useQuery({
    queryKey: queryKeys.projects,
    queryFn: () => listProjects(),
    staleTime: 30_000,
  })
}

/** One workspace's spaces; with none known, everything the person is in. */
export const workspaceProjectsQuery = (workspaceId: string | null) =>
  queryOptions({
    ...previewQuery,
    queryKey: workspaceId ? queryKeys.projectsIn(workspaceId) : queryKeys.projects,
    queryFn: () => listProjects(undefined, workspaceId ? { workspaceId } : {}),
    staleTime: 30_000,
  })

/**
 * The same list for a part of the sidebar: what the sidebar has already read.
 * Visiting a project marks the list stale, so a menu or a folded row that
 * mounts just after would otherwise read all of it again.
 */
export function useListedProjects() {
  return useQuery({ queryKey: queryKeys.projects, queryFn: () => listProjects(), staleTime: 30_000, refetchOnMount: false })
}

/**
 * The open projects of the workspace the person is in. The project list is
 * the person's across every workspace; Home, pickers and "first project"
 * choices keep to this one, as the rail does. The server lists this
 * workspace's alone, so someone in many workspaces still gets all of them.
 */
export function useWorkspaceProjects() {
  const workspaceId = useWorkspaceId()
  const query = useQuery(workspaceProjectsQuery(workspaceId))
  const projects = useMemo(
    () =>
      (query.data?.projects ?? []).filter(
        (project) => !project.archivedAt && (!workspaceId || project.organizationId === workspaceId),
      ),
    [query.data, workspaceId],
  )
  return { query, projects }
}

export function useProjectSearch(query: string) {
  const normalized = query.trim()
  return useQuery({
    queryKey: queryKeys.projectSearch(normalized),
    queryFn: () => listProjects(normalized),
    enabled: Boolean(normalized),
    staleTime: 15_000,
  })
}

/** Archived projects you still belong to, most recently archived first. */
export function useArchivedProjects() {
  return useQuery({
    queryKey: queryKeys.projectsArchived,
    queryFn: () => listProjects(undefined, { archived: true }),
    staleTime: 30_000,
  })
}

export function useProject(projectId: string) {
  return useQuery({
    queryKey: queryKeys.project(projectId),
    queryFn: () => getProject(projectId),
    enabled: Boolean(projectId),
  })
}

export function useProjectNavigation(projectId: string) {
  return useQuery({
    queryKey: queryKeys.navigation(projectId),
    queryFn: () => getProjectNavigation(projectId),
    enabled: Boolean(projectId),
  })
}

export function useCreateProject() {
  const queryClient = useQueryClient()
  return useMutation({
    mutationFn: createProject,
    onSuccess: (project) => {
      queryClient.setQueryData(queryKeys.project(project.id), project)
      void queryClient.invalidateQueries({ queryKey: queryKeys.projects })
    },
  })
}

export function useArchiveProject() {
  const queryClient = useQueryClient()
  return useMutation({
    mutationFn: ({
      projectId,
      expectedVersion,
    }: {
      projectId: string
      expectedVersion: number
    }) => archiveProject(projectId, expectedVersion),
    onSuccess: (project) => {
      queryClient.setQueryData(queryKeys.project(project.id), project)
      removeProjectFromListCaches(queryClient, project.id)
      void queryClient.invalidateQueries({ queryKey: queryKeys.projectLists })
      void queryClient.invalidateQueries({ queryKey: queryKeys.projectTrees })
    },
  })
}

export function useRestoreProject() {
  const queryClient = useQueryClient()
  return useMutation({
    mutationFn: ({
      projectId,
      expectedVersion,
    }: {
      projectId: string
      expectedVersion: number
    }) => restoreProject(projectId, expectedVersion),
    onSuccess: (project) => {
      queryClient.setQueryData(queryKeys.project(project.id), project)
      removeProjectFromListCaches(queryClient, project.id)
      void queryClient.invalidateQueries({ queryKey: queryKeys.projectLists })
      void queryClient.invalidateQueries({ queryKey: queryKeys.projectTrees })
    },
  })
}

export function removeProjectFromListCaches(
  queryClient: QueryClient,
  projectId: string,
) {
  queryClient.setQueriesData<ProjectListResponse>(
    { queryKey: queryKeys.projectLists },
    (current) =>
      current
        ? {
            ...current,
            projects: current.projects.filter(
              (project) => project.id !== projectId,
            ),
          }
        : current,
  )
}

/**
 * Saves your rail's order from a drag. The rail moves at once; if the save
 * fails it goes back to what the server has.
 */
export function useSetRailOrder() {
  const queryClient = useQueryClient()
  return useMutation({
    mutationFn: (projectIds: string[]) => setRailOrder(projectIds),
    onMutate: async (projectIds) => {
      await queryClient.cancelQueries({ queryKey: queryKeys.projects })
      const place = new Map(projectIds.map((id, index) => [id, index]))
      queryClient.setQueryData<ProjectListResponse>(queryKeys.projects, (current) =>
        current
          ? {
              ...current,
              projects: current.projects.map((project) => {
                const position = place.get(project.id)
                if (position === undefined && project.navigation.railPosition == null) return project
                return {
                  ...project,
                  navigation: {
                    ...project.navigation,
                    pinned: position === undefined ? project.navigation.pinned : true,
                    railPosition: position ?? null,
                  },
                }
              }),
            }
          : current,
      )
    },
    onSettled: () => queryClient.invalidateQueries({ queryKey: queryKeys.projectLists }),
  })
}

export function useSwitchProject() {
  const queryClient = useQueryClient()
  return useMutation({
    mutationFn: ({
      projectId,
      expectedVersion,
      navigation,
    }: {
      projectId: string
      expectedVersion: number
      navigation?: ProjectNavigation
    }) =>
      enqueueProjectSwitch(queryClient, {
        projectId,
        expectedVersion,
        navigation,
      }),
  })
}

export function useUpdateProjectNavigation() {
  const queryClient = useQueryClient()
  return useMutation({
    mutationFn: (
      input: Parameters<typeof enqueueProjectNavigationUpdate>[1],
    ) => enqueueProjectNavigationUpdate(queryClient, input),
  })
}
