import { cleanup, fireEvent, render, screen, waitFor, within } from '@testing-library/react'
import { afterEach, expect, it, vi } from 'vitest'

import { Dialog } from '../ui'
import { Attachments } from './Attachments'
import { normalizeFiles } from './model'

// Browser Back is covered by the phone flow. Keep this test on the two
// stacked dialogs and the original keyboard target.
vi.mock('../shell/BackCloses', () => ({ default: () => null }))

afterEach(cleanup)

it('views a second picture above a task and returns to the picture that opened it', async () => {
  const files = normalizeFiles(['before.png', 'after.png'].map((name, index) => ({
    id: `019fb8b0-0000-7000-8000-00000000000${index}`, name, contentType: 'image/png', width: 200, height: 150,
  })))
  const closeTask = vi.fn()
  render(
    <Dialog detail onClose={closeTask} open title="Task">
      <Attachments files={files} />
    </Dialog>,
  )
  const task = screen.getByRole('dialog', { name: 'Task' })
  const opener = screen.getByRole('button', { name: 'Open before.png' })
  fireEvent.click(opener)
  const viewer = screen.getByRole('dialog', { name: 'before.png' })
  const close = within(viewer).getByRole('button', { name: 'Close' })
  expect(close).toHaveFocus()
  expect(task).toHaveAttribute('inert')
  fireEvent.keyDown(close, { key: 'ArrowRight' })
  expect(viewer).toHaveAccessibleName('after.png')
  expect(within(viewer).getByRole('link', { name: 'Download after.png' })).toHaveAttribute('download', 'after.png')
  expect(close).toHaveFocus()
  fireEvent.keyDown(close, { key: 'Escape' })
  await waitFor(() => expect(opener).toHaveFocus())
  expect(task).not.toHaveAttribute('inert')
  expect(closeTask).not.toHaveBeenCalled()
})

it('plays a video in place, keeps its download, and falls back to the download card when it cannot play', () => {
  const [video, notes] = normalizeFiles([
    { id: '019fb8b0-0000-7000-8000-000000000010', name: 'clip.mp4', contentType: 'video/mp4', size: 2048, media: 'video' },
    { id: '019fb8b0-0000-7000-8000-000000000011', name: 'notes.txt', contentType: 'text/plain', size: 12 },
  ])
  expect(video?.media).toBe('video')
  expect(notes?.media).toBeNull()
  const { container } = render(<Attachments files={[video!, notes!]} />)
  const player = container.querySelector('video')
  expect(player).not.toBeNull()
  expect(player).toHaveAttribute('controls')
  expect(player).toHaveAttribute('playsinline')
  expect(player).toHaveAttribute('aria-label', 'clip.mp4')
  expect(player?.getAttribute('src')).toMatch(/\/api\/v1\/files\/019fb8b0-0000-7000-8000-000000000010\/content$/)
  expect(screen.getByRole('link', { name: 'Download clip.mp4' }).getAttribute('href')).toMatch(/content\?download=1$/)
  // Only the video plays; the text file stays a card.
  expect(container.querySelectorAll('video, audio')).toHaveLength(1)

  fireEvent.error(player!)
  expect(container.querySelector('video')).toBeNull()
  expect(screen.getByText('2.0 KB · Can’t play here, download to watch')).toBeInTheDocument()
  expect(screen.getByRole('link', { name: 'Download clip.mp4' })).toHaveAttribute('download', 'clip.mp4')
})

it('ignores a media kind the server never sends', () => {
  const [file] = normalizeFiles([{ id: '019fb8b0-0000-7000-8000-000000000012', name: 'x.bin', contentType: 'application/octet-stream', media: 'script' }])
  expect(file?.media).toBeNull()
})
