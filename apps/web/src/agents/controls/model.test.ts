import { describe, expect, it } from 'vitest'

import { changeWords, gatewayTrouble, modelGroups, skillGroups, type Overview } from './model'
import { scheduleWords } from './schedule'

const overview = (change: Partial<Overview>): Overview => ({
  kind: 'hermes',
  parts: [],
  plugin: { state: 'current' },
  gateway: { running: true, connected: true },
  ...change,
})

describe('models', () => {
  it('always hold the one in use', () => {
    expect(modelGroups({ model: 'big', choices: ['small'] })[0].models.map((model) => model.id)).toEqual(['big', 'small'])
    const providers = [{ id: 'one', name: 'One', models: ['a'] }, { id: 'two', name: 'Two', models: [] }]
    expect(modelGroups({ model: 'b', provider: 'one', providers })).toEqual([
      { id: 'one', name: 'One', models: [{ id: 'b', title: 'b' }, { id: 'a', title: 'a' }] },
    ])
    expect(modelGroups({ model: 'c', provider: 'three', providers })[0].name).toBe('three')
  })
})

describe('skills', () => {
  it('are found by what they are about and grouped by name', () => {
    const skills = [
      { id: 'alone', about: '', on: true },
      { id: 'mail', about: 'Answer letters', group: 'Office', on: true },
      { id: 'draw', about: 'Pictures', group: 'Art', on: false },
    ]
    expect(skillGroups(skills, '').map((group) => group.name)).toEqual(['Art', 'Office', ''])
    expect(skillGroups(skills, ' LETTERS ').flatMap((group) => group.skills.map((skill) => skill.id))).toEqual(['mail'])
  })
})

describe('what is wrong with it', () => {
  it('is one thing, with what fixes it', () => {
    expect(gatewayTrouble('Rook', overview({}))).toBeNull()
    expect(gatewayTrouble('Rook', overview({ plugin: { state: 'missing' }, gateway: { running: false } }))?.fix).toBe('plugin')
    expect(gatewayTrouble('Rook', overview({ plugin: { state: 'missing' }, managedBy: 'Nix' }))).toMatchObject({ fix: null })
    expect(gatewayTrouble('Rook', overview({ gateway: { running: false } }))?.fix).toBe('start')
    expect(gatewayTrouble('Rook', overview({ gateway: { running: true, connected: false } }))?.fix).toBe('restart')
    // Not known isn't wrong.
    expect(gatewayTrouble('Rook', overview({ gateway: { running: null, connected: null } }))).toBeNull()
  })
})

describe('schedules', () => {
  it('read as words when they are plain', () => {
    expect(scheduleWords('0 9 * * 1-5')).toBe('Every weekday at 9 AM')
    expect(scheduleWords('30 14 * * 2')).toMatch(/^Every Tuesday at /)
    expect(scheduleWords('every 20m')).toBe('Every 20m')
    expect(scheduleWords('*/5 1,2 * * *')).toBe('*/5 1,2 * * *')
  })
})

describe('what was changed about an agent', () => {
  const renamed = { fromName: 'Rook', toName: 'Tide', fromHandle: 'rook', toHandle: 'tide' }
  it('says a rename from what to what', () => {
    expect(changeWords({ action: 'profile_update', renamed })).toBe('Renamed from Rook to Tide, and from @rook to @tide')
    expect(changeWords({ action: 'profile_update', renamed: { ...renamed, toName: 'Rook' } })).toBe('Handle changed from @rook to @tide')
  })

  it('leaves out what isn’t a change to it', () => {
    expect(changeWords({ action: 'profile_update' })).toBe('Name or face changed')
    expect(changeWords({ action: 'agent_hello_ask' })).toBeNull()
  })
})
