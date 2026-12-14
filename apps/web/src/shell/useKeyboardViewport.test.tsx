import { act, cleanup, render, screen } from '@testing-library/react'
import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest'

import { useKeyboardViewport } from './useKeyboardViewport'

function Editor() {
  useKeyboardViewport()
  return (
    <>
      <textarea aria-label="Composer" />
      <button type="button">Send</button>
      <input aria-label="Read-only field" readOnly />
    </>
  )
}

describe('the touch keyboard viewport', () => {
  const root = document.documentElement
  const viewport = new EventTarget()
  let frame: FrameRequestCallback | undefined
  let layoutWidth: number
  let layoutHeight: number
  const view = { height: 0, offsetTop: 0, scale: 1 }

  function flushFrame() {
    const callback = frame
    frame = undefined
    callback?.(0)
  }

  function resize(layout: number, visual: number, event = viewport) {
    act(() => {
      layoutHeight = layout
      view.height = visual
      event.dispatchEvent(new Event('resize'))
      flushFrame()
    })
  }

  beforeEach(() => {
    layoutWidth = 390
    layoutHeight = 800
    Object.assign(view, { height: 800, offsetTop: 0, scale: 1 })
    vi.spyOn(root, 'clientWidth', 'get').mockImplementation(() => layoutWidth)
    vi.spyOn(root, 'clientHeight', 'get').mockImplementation(() => layoutHeight)
    Object.defineProperties(viewport, {
      height: { configurable: true, get: () => view.height },
      offsetTop: { configurable: true, get: () => view.offsetTop },
      scale: { configurable: true, get: () => view.scale },
    })
    vi.stubGlobal('visualViewport', viewport)
    vi.stubGlobal('matchMedia', () => ({ matches: true }))
    vi.stubGlobal('requestAnimationFrame', (callback: FrameRequestCallback) => {
      frame = callback
      return 1
    })
    vi.stubGlobal('cancelAnimationFrame', () => {
      frame = undefined
    })
    render(<Editor />)
    flushFrame()
  })

  afterEach(() => {
    cleanup()
    vi.unstubAllGlobals()
    vi.restoreAllMocks()
  })

  it('recognizes simultaneous Android layout and visual shrink, and reopens the tab space without a blur', () => {
    const composer = screen.getByRole('textbox', { name: 'Composer' })
    composer.focus()
    resize(490, 490, window)
    expect(root.dataset.keyboard).toBe('open')
    expect(root.style.getPropertyValue('--app-inset-bottom')).toBe('0px')

    resize(800, 800, window)
    expect(composer).toHaveFocus()
    expect(root.dataset.keyboard).toBeUndefined()
    expect(root.style.getPropertyValue('--app-inset-bottom')).toBe('')

    resize(490, 490)
    expect(root.dataset.keyboard).toBe('open')
  })

  it('keeps tabs off Send between a focus change and the end of the keyboard resize', () => {
    screen.getByRole('textbox', { name: 'Composer' }).focus()
    resize(490, 490, window)
    screen.getByRole('button', { name: 'Send' }).focus()
    flushFrame()
    expect(root.dataset.keyboard).toBe('open')
    resize(550, 550)
    expect(root.dataset.keyboard).toBe('open')
    resize(800, 800)
    expect(root.dataset.keyboard).toBeUndefined()
    resize(490, 490)
    expect(root.dataset.keyboard).toBeUndefined()
  })

  it('follows the iOS pan without requiring a layout resize', () => {
    screen.getByRole('textbox', { name: 'Composer' }).focus()
    view.offsetTop = 97
    resize(800, 490)

    expect(root.dataset.keyboard).toBe('open')
    expect(root.style.getPropertyValue('--app-height')).toBe('490px')
    expect(root.style.getPropertyValue('--app-top')).toBe('97px')
    expect(root.style.getPropertyValue('--app-inset-bottom')).toBe('0px')

    view.offsetTop = 0
    resize(800, 800)
    expect(root.dataset.keyboard).toBeUndefined()
    expect(root.style.getPropertyValue('--app-top')).toBe('0px')
  })

  it('does not confuse a non-editable resize, browser chrome, rotation, or pinch zoom with a keyboard', () => {
    screen.getByRole('textbox', { name: 'Read-only field' }).focus()
    resize(570, 570)
    expect(root.dataset.keyboard).toBeUndefined()
    resize(800, 800)

    screen.getByRole('textbox', { name: 'Composer' }).focus()
    resize(730, 730)
    expect(root.dataset.keyboard).toBeUndefined()

    layoutWidth = 780
    resize(370, 370)
    expect(root.dataset.keyboard).toBeUndefined()
    resize(190, 190)
    expect(root.dataset.keyboard).toBe('open')

    view.scale = 1.4
    resize(370, 220)
    expect(root.dataset.keyboard).toBeUndefined()
    expect(root.style.getPropertyValue('--app-height')).toBe('')
    view.scale = 1
    resize(370, 370)
    expect(root.dataset.keyboard).toBeUndefined()
  })
})
