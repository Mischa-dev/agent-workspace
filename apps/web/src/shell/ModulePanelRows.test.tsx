import { cleanup, screen } from '@testing-library/react'
import { afterEach, describe, expect, it, vi } from 'vitest'

import { renderPiece } from '../pieces/testing'
import type { Project } from '../projects/types'
import ModulePanelRows from './ModulePanelRows'

const listed = vi.fn()
vi.mock('../modules/panels/usePanels', () => ({
  useModulePanels: (slot: string, options: unknown) => listed(slot, options),
}))
vi.mock('../experience/layout', () => ({ useProjectExperience: () => ({ shows: () => true }) }))

afterEach(() => {
  cleanup()
  listed.mockReset()
})

const project = { id: 'space-1', organizationId: 'ws-1' } as Project

describe('ModulePanelRows', () => {
  it('draws one sidebar row per space tab, leading to its page in this space', () => {
    listed.mockReturnValue({
      panels: [
        { moduleId: 'mod-1', moduleKey: 'me.assistant', panel: 'now', slot: 'space.tab', title: 'Now', part: 'panel.me.assistant.now' },
        { moduleId: 'mod-1', moduleKey: 'me.assistant', panel: 'work', slot: 'space.tab', title: 'Work', part: 'panel.me.assistant.work' },
      ],
    })
    renderPiece(
      <ul>
        <ModulePanelRows onNavigate={() => undefined} project={project} />
      </ul>,
    )
    expect(listed).toHaveBeenCalledWith('space.tab', expect.objectContaining({ spaceId: 'space-1', workspaceId: 'ws-1' }))
    expect(screen.getByRole('link', { name: 'Now' }).getAttribute('href')).toMatch(/\/s\/space-1\/apps\/mod-1\/now$/)
    expect(screen.getByRole('link', { name: 'Work' }).getAttribute('href')).toMatch(/\/s\/space-1\/apps\/mod-1\/work$/)
  })

  it('draws nothing when no app draws here', () => {
    listed.mockReturnValue({ panels: [] })
    const { container } = renderPiece(<ModulePanelRows onNavigate={() => undefined} project={project} />)
    expect(container).toBeEmptyDOMElement()
  })
})
