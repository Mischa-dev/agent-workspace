import { Component, useLayoutEffect, type ReactNode } from 'react'
import { act, cleanup, render, screen } from '@testing-library/react'
import { afterEach, describe, expect, it, vi } from 'vitest'

import { lazyPart } from './lazyPart'

const Hello = ({ name }: { name: string }) => <p>Hello {name}</p>

class Boundary extends Component<{ children: ReactNode }, { failed: boolean }> {
  state = { failed: false }
  static getDerivedStateFromError = () => ({ failed: true })
  render() {
    return this.state.failed ? <p>That didn’t load</p> : this.props.children
  }
}

describe('a part that loads when it is shown', () => {
  afterEach(() => {
    cleanup()
    vi.restoreAllMocks()
  })

  it('shows what waits in its place, then itself, and loads once', async () => {
    let arrive!: (module: { default: typeof Hello }) => void
    const load = vi.fn(() => new Promise<{ default: typeof Hello }>((resolve) => (arrive = resolve)))
    const Part = lazyPart(load)
    render(<Part name="Ada" waiting={<p>Loading</p>} />)
    expect(screen.getByText('Loading')).toBeInTheDocument()
    await act(async () => arrive({ default: Hello }))
    expect(screen.getByText('Hello Ada')).toBeInTheDocument()
    render(<Part name="Grace" />)
    expect(screen.getByText('Hello Grace')).toBeInTheDocument()
    expect(load).toHaveBeenCalledTimes(1)
  })

  it('shows itself when its code arrives between drawing and settling', async () => {
    const arrived = { then: (resolve: (module: { default: typeof Hello }) => void) => Promise.resolve(resolve({ default: Hello })) }
    const Part = lazyPart(() => arrived as unknown as Promise<{ default: typeof Hello }>)
    const Beside = () => {
      useLayoutEffect(() => void Part.load(), [])
      return null
    }
    render(<><Part name="Ada" waiting={<p>Loading</p>} /><Beside /></>)
    expect(await screen.findByText('Hello Ada')).toBeInTheDocument()
  })

  it('is there at once when it was loaded ahead', async () => {
    const Part = lazyPart(() => Promise.resolve({ default: Hello }))
    await Part.load()
    render(<Part name="Ada" waiting={<p>Loading</p>} />)
    expect(screen.getByText('Hello Ada')).toBeInTheDocument()
  })

  it('asks again after loading ahead failed, and tells its error boundary when it can’t be shown', async () => {
    vi.spyOn(console, 'error').mockImplementation(() => {})
    const load = vi.fn<() => Promise<{ default: typeof Hello }>>().mockRejectedValue(new Error('offline'))
    const Part = lazyPart(load)
    await Part.load()
    const first = render(<Boundary><Part name="Ada" /></Boundary>)
    expect(await screen.findByText('That didn’t load')).toBeInTheDocument()
    first.unmount()
    load.mockResolvedValue({ default: Hello })
    render(<Boundary><Part name="Ada" /></Boundary>)
    expect(await screen.findByText('Hello Ada')).toBeInTheDocument()
    expect(load).toHaveBeenCalledTimes(3)
  })
})
