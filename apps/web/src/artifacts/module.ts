import type { WebModule } from '../modules/define'

export default {
  id: 'artifacts',
  shell: 'project',
  routes: [{ path: '/projects/:projectId/artifacts/*', space: 'project', page: () => import('./ArtifactsArea') }],
  sidebar: [{ id: 'artifacts', space: 'project', rank: 45, part: 'area.artifacts', icon: 'artifact', label: 'Artifacts', path: '/artifacts' }],
  palette: [
    {
      id: 'p:artifacts',
      space: 'project',
      rank: 55,
      label: 'Artifacts',
      icon: 'artifact',
      keywords: ['interactive', 'prototype', 'poll', 'form', 'calculator', 'preview'],
      path: '/artifacts',
      part: 'area.artifacts',
    },
  ],
  things: [{ kind: 'artifact', label: 'Artifact', icon: 'artifact' }],
  embeds: [
    {
      // An artifact shown in a page: /projects/{projectId}/artifacts/{artifactId}, with ?design= to stay on
      // one saved design instead of following the newest.
      id: 'artifact',
      match: (path, search) => {
        const found = /^\/projects\/([^/]+)\/artifacts\/([^/]+)\/?$/.exec(path)
        return found ? { projectId: decodeURIComponent(found[1]), artifactId: decodeURIComponent(found[2]), design: /^[1-9][0-9]{0,8}$/.test(search.get('design') ?? '') ? search.get('design') : null } : null
      },
      view: () => import('./ArtifactEmbedView'),
      loading: 'the artifact',
      // Under a message too: how long it lasts and a way to keep it, and its design only when asked for.
      card: true,
      pin: {
        held: (params) => (params.design ? `design ${params.design}` : null),
        follows: 'the newest design',
        follow: (href) => {
          const address = new URL(href, 'https://app.invalid')
          address.searchParams.delete('design')
          return `${address.pathname}${address.search}`
        },
        stay: () => import('./embedPin'),
      },
    },
  ],
  live: [
    {
      events: [
        'artifact.created',
        'artifact.revised',
        'artifact.updated',
        'artifact.response_received',
        'artifact.response_reviewed',
        'artifact.votes_changed',
        'sheet.updated',
        'sheet.ranges_changed',
      ],
      handler: () => import('./live'),
    },
  ],
} satisfies WebModule
