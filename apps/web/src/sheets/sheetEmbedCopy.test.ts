import { beforeEach, describe, expect, it, vi } from 'vitest'

import { ApiError } from '../api/errors'

const getSheet = vi.fn()
const callOp = vi.fn()
vi.mock('./api', () => ({ getSheet: (...given: unknown[]) => getSheet(...given) as unknown }))
vi.mock('../api/ops', () => ({ callOp: (...given: unknown[]) => callOp(...given) as unknown }))

const { default: sheetEmbedCopy } = await import('./sheetEmbedCopy')

const gone = () => new ApiError({ status: 404, code: 'not_found', message: 'Not found.', details: null, requestId: null })

const body = {
  sheet: { name: 'Budget' },
  tabs: [{ id: 'tab-1', rows: 2, columns: 2, frozenRows: 0 }],
  tab: 'tab-1',
  ranges: [],
  cells: [
    { row: 1, column: 1, kind: 'text', display: 'Rent' },
    { row: 1, column: 2, kind: 'number', display: '1,200' },
  ],
}

describe('keeping a copy of a sheet shown in a page', () => {
  beforeEach(() => {
    getSheet.mockReset()
    callOp.mockReset()
  })

  it('reads a sheet that moved to another space where it is now', async () => {
    getSheet.mockImplementation((projectId: string) => (projectId === 'there' ? Promise.resolve(body) : Promise.reject(gone())))
    callOp.mockResolvedValue({ thing: { spaceId: 'there' } })
    const copy = await sheetEmbedCopy({ projectId: 'here', sheetId: 'sheet-1', range: 'A1:B1' })
    expect(callOp).toHaveBeenCalledWith('thing_get', { kind: 'sheet', id: 'sheet-1' }, { retries: 0 })
    expect(getSheet.mock.calls.map((given) => given[0])).toEqual(['here', 'there'])
    expect(copy).toMatchObject({ kind: 'table', from: 'Budget', rows: [['Rent', '1,200']] })
  })

  it('says a sheet the reader can’t open anywhere is gone', async () => {
    getSheet.mockRejectedValue(gone())
    callOp.mockRejectedValue(gone())
    await expect(sheetEmbedCopy({ projectId: 'here', sheetId: 'sheet-1', range: 'A1:B1' })).rejects.toMatchObject({ status: 404 })
    expect(getSheet).toHaveBeenCalledTimes(1)
  })
})
