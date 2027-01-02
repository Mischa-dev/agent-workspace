import type { WebModule } from '../modules/define'

export default {
  id: 'opportunities',
  shell: 'project',
  routes: [
    {
      path: '/projects/:projectId/opportunities',
      space: 'project',
      page: () => import('./OpportunitiesPage').then((module) => ({ default: module.OpportunitiesPage })),
    },
  ],
  sidebar: [{ id: 'opportunities', space: 'project', rank: 55, part: 'area.opportunities', icon: 'star', label: 'Opportunities', path: '/opportunities' }],
  palette: [
    {
      id: 'p:opportunities',
      space: 'project',
      rank: 105,
      label: 'Opportunities',
      icon: 'star',
      keywords: ['agenda', 'teach', 'ideas', 'noticed', 'feedback', 'initiative'],
      path: '/opportunities',
      part: 'area.opportunities',
    },
  ],
} satisfies WebModule
