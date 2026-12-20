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
      // An artifact shown in a page: /projects/{projectId}/artifacts/{artifactId}.
      id: 'artifact',
      match: (path) => {
        const found = /^\/projects\/([^/]+)\/artifacts\/([^/]+)\/?$/.exec(path)
        return found ? { projectId: decodeURIComponent(found[1]), artifactId: decodeURIComponent(found[2]) } : null
      },
      view: () => import('./ArtifactEmbedView'),
      loading: 'the artifact',
    },
  ],
  live: [
    {
      events: [
        'artifact.created',
        'artifact.revised',
        'artifact.updated',
        'artifact.response_received',
        'artifact.votes_changed',
        'sheet.updated',
      ],
      handler: () => import('./live'),
    },
  ],
} satisfies WebModule
