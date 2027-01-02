import type { WebModule } from '../modules/define'

// Agent homes (piece 1 of the agent-in-Workspace plan): any agent a person
// pins in Messages opens as its own place. The chat is the DM between them,
// side chats are named threads in it, and Activity, the views the agent
// declares and any module's `agentHome` entries fill its nav.

export default {
  id: 'agent_home',
  shell: 'none',
  routes: [
    {
      path: '/messages/agent/:agentId',
      space: 'direct',
      page: () => import('./AgentChatPage').then((module) => ({ default: module.AgentChatPage })),
    },
    {
      path: '/messages/agent/:agentId/:entry',
      space: 'direct',
      page: () => import('./AgentEntryPage').then((module) => ({ default: module.AgentEntryPage })),
    },
  ],
  live: [{ events: ['agent_home.pins_changed', 'agent_home.views_changed'], handler: () => import('./live') }],
  agentHome: [
    {
      id: 'activity',
      label: 'Activity',
      icon: 'activity',
      part: 'talk.agent_homes',
      rank: 30,
      view: () => import('./AgentActivity'),
    },
    // What any agent reports about a machine it runs on (machine_report).
    { id: 'machine', label: 'Machine', icon: 'terminal', part: 'agent_home.machine', rank: 40, view: () => import('./MachineView') },
  ],
} satisfies WebModule
