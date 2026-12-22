import type { WebModule } from '../modules/define'

export default {
  id: 'automations',
  shell: 'home',
  routes: [{ path: '/jobs', space: 'home', page: () => import('../jobs/JobsPage').then((module) => ({ default: module.JobsPage })) }],
  sidebar: [{ id: 'jobs', space: 'home', rank: 35, part: 'workspace.jobs', icon: 'clock', label: 'Standing jobs', path: '/jobs' }],
  palette: [
    {
      id: 'g:jobs',
      space: 'workspace',
      rank: 45,
      part: 'workspace.jobs',
      label: 'Standing jobs',
      icon: 'clock',
      keywords: ['schedule', 'every morning', 'daily', 'weekly', 'recurring', 'automation', 'cron', 'routine'],
      path: '/jobs',
    },
  ],
} satisfies WebModule
