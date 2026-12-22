import { cleanup, fireEvent, render, screen, waitFor } from '@testing-library/react'
import { afterEach, describe, expect, it, vi } from 'vitest'

import { AddLinkDialog, LinkAttachments } from './LinkAttachments'
import { checkLinkAddress, linkLabel, normalizeLinks } from './model'

afterEach(() => {
  cleanup()
  vi.unstubAllGlobals()
})

describe('checkLinkAddress', () => {
  it('keeps the query and fragment and gives a bare address https', () => {
    expect(checkLinkAddress(' https://docs.example.com/a?b=1&c=two#part ')).toEqual({
      url: 'https://docs.example.com/a?b=1&c=two#part',
      host: 'docs.example.com',
    })
    expect(checkLinkAddress('example.org/status')).toEqual({ url: 'https://example.org/status', host: 'example.org' })
    expect(checkLinkAddress('localhost:3000/x')).toEqual({ url: 'https://localhost:3000/x', host: 'localhost:3000' })
    expect(checkLinkAddress('http://intranet.local:8080/')).toEqual({ url: 'http://intranet.local:8080/', host: 'intranet.local:8080' })
  })

  it('refuses what the server refuses', () => {
    for (const address of ['', 'javascript:alert(1)', 'ftp://example.com', 'mailto:a@example.com', 'https://user:pw@example.com', 'https://exa mple.com']) {
      expect(checkLinkAddress(address)).toHaveProperty('error')
    }
  })
})

const link = {
  id: '019fb8b0-0000-7000-8000-000000000010',
  url: 'https://tracker.example.com/board?id=7#top',
  host: 'tracker.example.com',
  title: 'Release tracker',
  addedBy: '019fb8b0-0000-7000-8000-000000000001',
  createdAt: '2026-12-19 23:00:00+00',
  taskId: '019fb8b0-0000-7000-8000-000000000020',
}

describe('LinkAttachments', () => {
  it('shows the title and real host, opens in a new tab without a referrer, copies and removes', async () => {
    const writeText = vi.fn().mockResolvedValue(undefined)
    vi.stubGlobal('navigator', { ...navigator, clipboard: { writeText } })
    const onRemove = vi.fn()
    const [card] = normalizeLinks([link, { id: 'not-an-id', url: 'https://x.example', host: 'x.example' }, { ...link, id: link.id.replace('10', '11'), url: 'javascript:alert(1)' }])
    expect(normalizeLinks([link]).length).toBe(1)
    render(<LinkAttachments links={[card]} onRemove={onRemove} />)
    const opened = screen.getByRole('link', { name: /Release tracker/ })
    expect(opened).toHaveAttribute('href', link.url)
    expect(opened).toHaveAttribute('target', '_blank')
    expect(opened).toHaveAttribute('rel', 'noopener noreferrer')
    expect(screen.getByText('tracker.example.com')).toBeInTheDocument()
    fireEvent.click(screen.getByRole('button', { name: 'Copy link to Release tracker' }))
    await waitFor(() => expect(writeText).toHaveBeenCalledWith(link.url))
    fireEvent.click(screen.getByRole('button', { name: 'Remove Release tracker' }))
    expect(onRemove).toHaveBeenCalledWith(card)
  })

  it('names an untitled link by its address', () => {
    expect(linkLabel({ url: 'https://example.org/status/', title: null })).toBe('example.org/status')
  })
})

describe('AddLinkDialog', () => {
  it('says what is wrong with an address and hands back a checked one with its title', async () => {
    const onAdd = vi.fn()
    render(<AddLinkDialog onAdd={onAdd} onClose={vi.fn()} open />)
    const address = screen.getByLabelText('Address')
    fireEvent.change(address, { target: { value: 'ftp://files.example.com' } })
    fireEvent.click(screen.getByRole('button', { name: 'Add link' }))
    expect(await screen.findByText('Only http and https links can be attached.')).toBeInTheDocument()
    expect(onAdd).not.toHaveBeenCalled()
    fireEvent.change(address, { target: { value: 'example.com/plan?q=1#top' } })
    fireEvent.change(screen.getByLabelText('Title (optional)'), { target: { value: '  The   plan ' } })
    fireEvent.click(screen.getByRole('button', { name: 'Add link' }))
    await waitFor(() => expect(onAdd).toHaveBeenCalledWith({ url: 'https://example.com/plan?q=1#top', host: 'example.com', title: 'The plan' }))
  })
})
