import { fireEvent, render } from '@testing-library/react'
import { describe, expect, it } from 'vitest'

import { Avatar } from './identity'

const transparent = 'data:image/png;base64,iVBORw0KGgoAAAANSUhEUgAAAAIAAAACCAYAAABytg0kAAAAEElEQVR4nGN4yMDwnwEZAAAc9QHhUkQl5wAAAABJRU5ErkJggg=='

describe('uploaded avatars', () => {
  it('clears the backing swatch for an uploaded picture without changing shape or presence', () => {
    const { container } = render(<Avatar name="Ada Lovelace" presence="online" src={transparent} />)
    const avatar = container.querySelector('.aw-avatar')
    expect(avatar?.classList.contains('has-image')).toBe(true)
    expect(avatar?.classList.contains('aw-avatar--round')).toBe(true)
    expect(avatar?.querySelector('img')?.getAttribute('src')).toBe(transparent)
    expect(avatar?.querySelector('.aw-presence--online')).not.toBeNull()
    expect(avatar?.querySelector('.aw-avatar__initials')).toBeNull()
  })

  it('keeps the initials swatch when missing or broken and accepts a new image', () => {
    const { container, rerender } = render(<Avatar name="Ada Lovelace" />)
    const avatar = () => container.querySelector('.aw-avatar')
    expect(avatar()?.classList.contains('has-image')).toBe(false)
    expect(avatar()?.querySelector('.aw-avatar__initials')?.textContent).toBe('AL')
    rerender(<Avatar name="Ada Lovelace" src="/missing.png" />)
    const img = avatar()?.querySelector('img')
    expect(img).not.toBeNull()
    fireEvent.error(img!)
    expect(avatar()?.querySelector('img')).toBeNull()
    expect(avatar()?.classList.contains('has-image')).toBe(false)
    expect(avatar()?.querySelector('.aw-avatar__initials')?.textContent).toBe('AL')
    rerender(<Avatar name="Ada Lovelace" src={transparent} />)
    expect(avatar()?.classList.contains('has-image')).toBe(true)
    expect(avatar()?.querySelector('img')?.getAttribute('src')).toBe(transparent)
  })
})
