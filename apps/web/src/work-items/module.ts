import type { WebModule } from '../modules/define'

export default {
  id: 'tasks',
  shell: 'project',
  routes: [
    { path: '/new-task', space: 'workspace', page: () => import('../quick-add/QuickAddPage').then((module) => ({ default: module.QuickAddPage })) },
    { path: '/share', space: 'workspace', page: () => import('../quick-add/QuickAddPage').then((module) => ({ default: module.QuickAddPage })) },
    { path: '/my-work', space: 'home', page: () => import('../views/MyWorkPage').then((module) => ({ default: module.MyWorkPage })) },
    { path: '/initiatives', space: 'home', page: () => import('./InitiativesPage').then((module) => ({ default: module.InitiativesPage })) },
    {
      path: '/projects/:projectId/work-items',
      space: 'project',
      page: () => {
        // A remembered board is only known after opening the project.
        // Start its chunk beside the task page instead of waiting for all
        // that page's imports. The page owns retries and error UI.
        const page = import('./WorkItemsPage')
        void import('./WorkItemBoard').catch(() => undefined)
        return page.then((module) => ({ default: module.WorkItemsPage }))
      },
    },
    {
      path: '/projects/:projectId/work-items/:workItemId',
      space: 'project',
      page: () => import('./WorkItemDetailPage').then((module) => ({ default: module.WorkItemDetailPage })),
    },
    {
      path: '/projects/:projectId/milestones',
      space: 'project',
      page: () => import('./MilestonesPage').then((module) => ({ default: module.MilestonesPage })),
    },
    { path: '/projects/:projectId/next', space: 'project', page: () => import('../ai/PlanningPages').then((module) => ({ default: module.NextPage })) },
    { path: '/projects/:projectId/graph', space: 'project', page: () => import('../ai/GraphPage').then((module) => ({ default: module.GraphPage })) },
    {
      path: '/projects/:projectId/plan-import',
      space: 'project',
      page: () => import('../ai/PlanImportPage').then((module) => ({ default: module.PlanImportPage })),
    },
    {
      path: '/projects/:projectId/timeline',
      space: 'project',
      page: () => import('../views/TimelinePage').then((module) => ({ default: module.TimelinePage })),
    },
    // A task by its key, such as /AWD-1. The router ranks it below every fixed address.
    { path: '/:taskKey', space: 'workspace', page: () => import('../app/TaskKeyRedirect').then((module) => ({ default: module.TaskKeyRedirect })) },
  ],
  sidebar: [
    { id: 'tasks', space: 'project', rank: 10, part: 'area.tasks', icon: 'work', label: { noun: 'task' }, path: '/work-items', section: 'work' },
    { id: 'my-work', space: 'home', rank: 20, part: 'workspace.my_work', icon: 'checklist', label: 'My tasks', path: '/my-work' },
    { id: 'initiatives', space: 'home', rank: 25, part: 'workspace.initiatives', icon: 'branch', label: 'Initiatives', path: '/initiatives' },
  ],
  palette: [
    { id: 'p:tasks', space: 'project', rank: 10, label: 'Tasks', icon: 'checklist', shortcut: 'G T', keywords: ['list'], path: '/work-items' },
    { id: 'p:board', space: 'project', rank: 20, label: 'Board', icon: 'board', shortcut: 'G B', path: '/work-items?view=board' },
    { id: 'p:milestones', space: 'project', rank: 60, label: 'Milestones', icon: 'checklist', keywords: ['releases', 'goals'], path: '/milestones' },
    {
      id: 'p:timeline',
      space: 'project',
      rank: 70,
      label: 'Timeline',
      icon: 'clock',
      keywords: ['gantt', 'roadmap', 'schedule', 'milestones'],
      path: '/timeline',
    },
    {
      id: 'p:next',
      space: 'project',
      rank: 80,
      label: 'Planning',
      icon: 'branch',
      keywords: ['up next', 'ready', 'what to do', 'ranking', 'priorities'],
      path: '/next',
    },
    {
      id: 'p:ready',
      space: 'project',
      rank: 90,
      label: 'Ready for agents',
      icon: 'bot',
      keywords: ['view', 'unclaimed'],
      path: '/work-items?ready=true&claimed=false&sort=priority',
    },
    {
      id: 'p:graph',
      space: 'project',
      rank: 120,
      label: 'Dependency graph',
      icon: 'branch',
      keywords: ['blocked', 'critical path', 'dependencies'],
      path: '/graph',
    },
    {
      id: 'p:plan-import',
      space: 'project',
      rank: 130,
      label: 'Import a plan',
      icon: 'list',
      keywords: ['roadmap', 'spec', 'plan to tasks'],
      path: '/plan-import',
    },
    {
      id: 'g:my-work',
      space: 'workspace',
      rank: 20,
      label: 'My tasks',
      icon: 'checklist',
      shortcut: 'G W',
      keywords: ['assigned', 'tasks', 'review', 'claimed'],
      path: '/my-work',
    },
    {
      id: 'g:initiatives',
      space: 'workspace',
      rank: 25,
      label: 'Initiatives',
      icon: 'branch',
      keywords: ['goals', 'roadmap', 'across projects', 'milestones'],
      path: '/initiatives',
    },
  ],
  shortcuts: [
    { action: 'go-my-work', key: 'w', label: 'My tasks', path: '/my-work', rank: 30 },
    { action: 'go-tasks', key: 't', label: 'Tasks', path: '/work-items', inProject: true, rank: 60 },
    { action: 'go-board', key: 'b', label: 'Board', path: '/work-items?view=board', inProject: true, rank: 70 },
  ],
  things: [{ kind: 'task', label: 'Task', icon: 'checklist' }],
  embeds: [
    {
      // One task: /projects/{projectId}/work-items/{id}, drawn with the card the manifest declares.
      id: 'task',
      match: (path) => {
        const found = /^\/projects\/[^/]+\/work-items\/([^/]+)\/?$/.exec(path)
        return found ? { kind: 'task', id: decodeURIComponent(found[1]) } : null
      },
      view: () => import('../pieces/embeds/ThingEmbedView'),
      loading: 'the task',
    },
    {
      // A space's tasks: the task list's address with its filters, sort and ?view=board.
      id: 'task-list',
      match: (path, search) => {
        const found = /^\/projects\/([^/]+)\/work-items\/?$/.exec(path)
        return found ? { projectId: decodeURIComponent(found[1]), query: search.toString() } : null
      },
      view: () => import('./TasksEmbedView'),
      loading: 'the tasks',
      label: 'Tasks',
    },
  ],
  capture: [{ id: 'task', label: 'New task', icon: 'checklist', path: '/new-task' }],
} satisfies WebModule
