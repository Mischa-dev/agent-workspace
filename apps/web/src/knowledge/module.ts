import type { WebModule } from '../modules/define'

export default {
  id: 'knowledge',
  shell: 'home',
  routes: [
    {
      path: '/knowledge',
      space: 'home',
      page: () => import('./KnowledgePage').then((module) => ({ default: module.KnowledgePage })),
    },
  ],
  sidebar: [
    { id: 'knowledge', space: 'home', rank: 35, part: 'workspace.knowledge', icon: 'lock', label: 'Private notes', path: '/knowledge' },
  ],
  palette: [
    {
      id: 'g:knowledge',
      space: 'workspace',
      rank: 35,
      label: 'Private notes',
      icon: 'lock',
      keywords: ['memory', 'about me', 'what agents know', 'forget', 'personal'],
      path: '/knowledge',
    },
  ],
} satisfies WebModule
