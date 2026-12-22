import type { WebModule } from '../modules/define'

export default {
  id: 'agents',
  shell: 'none',
  routes: [
    { path: '/messages/agents', space: 'direct', page: () => import('../direct/MessagesPage').then((module) => ({ default: module.AgentsPage })) },
    // AWD-338: one page per agent, with everything about how it is asked.
    { path: '/messages/agents/new', space: 'direct', page: () => import('./connect/AddAgentPage') },
    { path: '/messages/agents/:accountId', space: 'direct', page: () => import('./AgentPage').then((module) => ({ default: module.AgentPage })) },
    // AWD-57: your DM with the workspace's assistant, or what it takes to turn it on.
    { path: '/assistant', space: 'home', page: () => import('./AssistantPage').then((module) => ({ default: module.AssistantPage })) },
  ],
  sidebar: [{ id: 'assistant', space: 'home', rank: 15, part: 'workspace.assistant', icon: 'bot', label: 'Assistant', path: '/assistant' }],
  // The Machine view: what any agent reports about a machine it runs on (machine_report).
  agentHome: [{ id: 'machine', label: 'Machine', icon: 'terminal', part: 'agent_home.machine', rank: 40, view: () => import('./MachineView') }],
  palette: [
    { id: 'g:agents', space: 'workspace', rank: 80, label: 'Agents', icon: 'bot', path: '/messages/agents' },
    { id: 'g:assistant', space: 'workspace', rank: 15, part: 'workspace.assistant', label: 'Assistant', icon: 'bot', keywords: ['ask', 'help', 'question', 'chat'], path: '/assistant' },
  ],
} satisfies WebModule
