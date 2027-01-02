import { cleanup, fireEvent, screen, waitFor } from '@testing-library/react'
import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest'

import { ApiError } from '../../api/errors'
import type { WorkspaceLayoutView } from '../../experience/api'
import { layoutShape, type Layout } from '../../experience/registry'
import { renderPiece } from '../../pieces/testing'
import { FeatureList } from './FeatureList'
import { layoutWithPart, type ModuleView } from './featureModel'

const callOp = vi.fn()
vi.mock('../../api/ops', async (original) => ({
  ...(await original<typeof import('../../api/ops')>()),
  callOp: (name: string, input: unknown, options: unknown) => callOp(name, input, options),
}))
const showToast = vi.fn()
vi.mock('../../ui', async (original) => ({
  ...(await original<typeof import('../../ui')>()),
  showToast: (toast: unknown) => showToast(toast),
}))

const sheets: ModuleView = { id: 'sheets', name: 'Sheets', description: 'Tables.', switchable: true, on: false, switchedOn: false, needs: [] }
const hidden = layoutWithPart(null, [], 'area.sheets', false)
const conflict = () => new ApiError({ status: 409, code: 'conflict', message: 'Changed', details: { reason: 'version' } })

/** The server's layout, as the next GET answers it. */
let stored: { layout: Layout | null; version: number }

const view = (layout: Layout | null, version: number) =>
  ({ organizationId: 'w1', effective: {}, layout, version, savedPresets: [], capabilities: { manage: true, manageWorkspace: true } }) as unknown as WorkspaceLayoutView

/** `layout_update` runs `onLayout` instead of saving. */
function server(onLayout: (attempt: number) => void = () => undefined) {
  let attempt = 0
  callOp.mockImplementation(async (name: string) => {
    if (name === 'workspace_update') return { linksEnded: 0, modulesOff: [] }
    attempt += 1
    onLayout(attempt)
    return {}
  })
}

const layoutSaves = () => callOp.mock.calls.filter(([name]) => name === 'layout_update').map(([, input, options]) => ({ input, options }))

function turnOn(layout: WorkspaceLayoutView | undefined) {
  renderPiece(<FeatureList layout={layout} manage modules={[sheets]} organizationId="w1" />)
  fireEvent.click(screen.getByLabelText('Sheets'))
}

beforeEach(() => {
  stored = { layout: hidden, version: 3 }
  vi.stubGlobal(
    'fetch',
    vi.fn(async () => new Response(JSON.stringify(view(stored.layout, stored.version)), { headers: { 'content-type': 'application/json' } })),
  )
})

afterEach(() => {
  cleanup()
  callOp.mockReset()
  showToast.mockReset()
  vi.unstubAllGlobals()
})

describe('FeatureList, turning on a feature the layout hides', () => {
  it('shows it while the layout on screen is still loading', async () => {
    server()
    turnOn(undefined)
    await waitFor(() => expect(showToast).toHaveBeenCalledWith(expect.objectContaining({ tone: 'success', title: 'Sheets is on' })))
    expect(layoutSaves()).toHaveLength(1)
    expect(layoutSaves()[0]).toMatchObject({ input: { wholeWorkspace: true }, options: { expectedVersion: 3 } })
    expect(visibleIn(layoutSaves()[0].input).has('area.sheets')).toBe(true)
  })

  it('works from the newest layout, not the older one on screen', async () => {
    server()
    stored = { layout: layoutWithPart(hidden, [], 'area.milestones', false), version: 7 }
    turnOn(view(hidden, 3))
    await waitFor(() => expect(showToast).toHaveBeenCalled())
    expect(layoutSaves()).toHaveLength(1)
    expect(layoutSaves()[0].options).toMatchObject({ expectedVersion: 7 })
    expectOnlySheetsAdded(layoutSaves()[0].input)
  })

  it('keeps a layout someone saves in between, and shows the feature in it', async () => {
    server((attempt) => {
      if (attempt > 1) return
      stored = { layout: layoutWithPart(hidden, [], 'area.milestones', false), version: 4 }
      throw conflict()
    })
    turnOn(view(hidden, 3))
    await waitFor(() => expect(showToast).toHaveBeenCalledWith(expect.objectContaining({ tone: 'success' })))
    expect(layoutSaves().map((save) => save.options.expectedVersion)).toEqual([3, 4])
    expectOnlySheetsAdded(layoutSaves()[1].input)
  })

  it.each([
    ['conflicts again', conflict],
    ['fails', () => new ApiError({ status: 500, code: 'internal', message: 'Broken' })],
  ])('says the feature is on when saving the layout %s', async (_how, error) => {
    server(() => {
      throw error()
    })
    turnOn(view(hidden, 3))
    await waitFor(() => expect(showToast).toHaveBeenCalledTimes(1))
    expect(showToast.mock.calls[0][0]).toMatchObject({ tone: 'danger', title: 'Sheets is on, but projects may not show it yet' })
  })

  it('says nothing changed, and leaves the layout alone, when the switch itself fails', async () => {
    callOp.mockRejectedValue(new ApiError({ status: 500, code: 'internal', message: 'Broken' }))
    turnOn(view(hidden, 3))
    await waitFor(() => expect(showToast).toHaveBeenCalledTimes(1))
    expect(showToast.mock.calls[0][0]).toMatchObject({ tone: 'danger', title: 'The feature didn’t change' })
    expect(layoutSaves()).toHaveLength(0)
  })
})

const code: ModuleView = { id: 'code', name: 'Code', description: 'Repositories.', switchable: true, on: false, switchedOn: false, needs: [] }
const runs: ModuleView = { id: 'runs', name: 'Runs', description: 'Agents at work.', switchable: true, on: false, switchedOn: false, needs: ['code'] }
const switches = () => callOp.mock.calls.filter(([name]) => name === 'workspace_update').map(([, input]) => input.modules)

describe('FeatureList, turning on a feature that needs one that is off', () => {
  const show = (modules: ModuleView[]) => renderPiece(<FeatureList layout={view(null, 3)} manage modules={modules} organizationId="w1" />)

  it('asks first, then turns on both in one save', async () => {
    server()
    show([code, runs])
    fireEvent.click(screen.getByLabelText('Runs'))
    expect(screen.getByText(/Runs needs Code, which is off/)).toBeTruthy()
    expect(switches()).toEqual([])
    fireEvent.click(screen.getByRole('button', { name: 'Turn on both' }))
    await waitFor(() => expect(showToast).toHaveBeenCalledWith(expect.objectContaining({ tone: 'success', title: 'Code and Runs are on' })))
    expect(switches()).toEqual([{ code: true, runs: true }])
  })

  it('changes nothing when you cancel', () => {
    server()
    show([code, runs])
    fireEvent.click(screen.getByLabelText('Runs'))
    fireEvent.click(screen.getByRole('button', { name: 'Cancel' }))
    expect(switches()).toEqual([])
    expect(showToast).not.toHaveBeenCalled()
  })

  it('doesn’t show a feature as on while what it needs is off', () => {
    show([code, { ...runs, switchedOn: true }])
    expect(screen.getByLabelText('Runs').getAttribute('aria-checked')).toBe('false')
  })

  it('says so when someone turned off what it needs in the meantime', async () => {
    callOp.mockResolvedValue({ linksEnded: 0, modulesOff: ['code'] })
    show([{ ...code, on: true, switchedOn: true }, runs])
    fireEvent.click(screen.getByLabelText('Runs'))
    await waitFor(() => expect(showToast).toHaveBeenCalledTimes(1))
    expect(showToast.mock.calls[0][0]).toMatchObject({ tone: 'danger', title: 'Runs isn’t working yet' })
  })
})

const visibleIn = (input: { preset: string; show?: Record<string, boolean> }) =>
  layoutShape({ preset: input.preset, changes: input.show ?? {} } as Layout, []).visible

/** The save is the newer layout (milestones hidden by someone else) with Sheets shown. */
function expectOnlySheetsAdded(input: { preset: string; show?: Record<string, boolean> }) {
  const visible = visibleIn(input)
  expect(visible.has('area.sheets')).toBe(true)
  expect(visible.has('area.milestones')).toBe(false)
}
