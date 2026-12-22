import { describe, expect, it } from 'vitest'

import type { FileItem, FileStore } from '../api/generated/operations'
import { readyStores, storesTakingFiles } from '../pieces/resourceActions'
import { becomes, cannotBring, sorted } from './model'

const file = (name: string, extra: Partial<FileItem> = {}): FileItem => ({ ref: name, name, kind: 'file', modifiedAt: '2026-12-01T08:00:00Z', ...extra })

describe('what a file becomes', () => {
  it('reads the name first, then what the store says the file is', () => {
    expect(becomes(file('Plan.DOCX'))).toBe('page')
    expect(becomes(file('notes.md'))).toBe('page')
    expect(becomes(file('budget.xlsx'))).toBe('sheet')
    expect(becomes(file('rows.csv', { mime: 'text/plain' }))).toBe('sheet')
    // A store's own document has no extension: the store says what its content call answers.
    expect(becomes(file('Plan for Q3', { mime: 'application/vnd.openxmlformats-officedocument.wordprocessingml.document' }))).toBe('page')
    expect(becomes(file('Budget v1.2', { mime: 'text/csv; charset=utf-8' }))).toBe('sheet')
    expect(becomes(file('photo.png', { mime: 'image/png' }))).toBeNull()
    expect(becomes({ ...file('Plans'), kind: 'folder' })).toBeNull()
  })

  it('says why a file can’t be brought in', () => {
    const both = new Set(['page', 'sheet'] as const)
    expect(cannotBring(file('plan.md', { size: 100 }), both)).toBeNull()
    expect(cannotBring(file('photo.png'), both)).toBe('Not a document or a spreadsheet')
    expect(cannotBring(file('budget.csv'), new Set(['page'] as const))).toBe('You can’t make sheets here')
    expect(cannotBring(file('budget.xlsx', { size: 6 * 1024 * 1024 }), both)).toBe('Larger than 5 MB')
    expect(cannotBring(file('plan.docx', { size: 6 * 1024 * 1024 }), both)).toBeNull()
  })
})

describe('stores and folders', () => {
  const store = (name: string, extra: Partial<FileStore> = {}): FileStore => ({ moduleId: name, name, description: '', takesFiles: false, ...extra })

  it('offers only stores that answer, and for sending only those that take files', () => {
    const stores = [store('Reads'), store('Takes', { takesFiles: true }), store('Broken', { takesFiles: true, problem: 'list: it answered 500' })]
    expect(readyStores(stores).map((one) => one.name)).toEqual(['Reads', 'Takes'])
    expect(storesTakingFiles(stores).map((one) => one.name)).toEqual(['Takes'])
    expect(readyStores(undefined)).toEqual([])
  })

  it('lists folders first, then files, by name', () => {
    const items = [file('b.md'), { ...file('Zeta'), kind: 'folder' as const }, file('a10.md'), file('a2.md'), { ...file('Alpha'), kind: 'folder' as const }]
    expect(sorted(items).map((item) => item.name)).toEqual(['Alpha', 'Zeta', 'a2.md', 'a10.md', 'b.md'])
  })
})
