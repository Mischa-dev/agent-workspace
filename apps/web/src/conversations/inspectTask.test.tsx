import { cleanup, fireEvent, render, screen } from '@testing-library/react'
import { afterEach, describe, expect, it, vi } from 'vitest'

import { spaceHref, workspaceHref } from '../app/href'
import { latestTaskLink, taskTarget } from './inspectTask'

const space = '73000000-0000-4000-8000-000000000001'
const id = '73000000-0000-4000-8000-000000000002'
const task = spaceHref(space, `/tasks/${id}`, 'ledger')

afterEach(cleanup)

function open(href: string, click: MouseEventInit = {}, props: { target?: string; download?: string } = {}) {
  const inspect = vi.fn()
  const view = render(
    <div
      onClickCapture={(event) => {
        const hit = taskTarget(event, 'ledger', 'workspace-id')
        if (hit) inspect(hit.target)
      }}
    >
      <a {...props} href={href} onClick={(event) => event.preventDefault()}><span>Inspect</span></a>
    </div>,
  )
  fireEvent.click(screen.getByText('Inspect'), click)
  view.unmount()
  return inspect
}

describe('task links in a conversation', () => {
  it('jumps only to the most recent resolved task in the requested timeline', () => {
    render(
      <>
        <div role="log">
          <article className="aw-msg">
            <a data-linked-kind="task" href={task}>Earlier mention</a>
            <a data-linked-kind="task" href={task}>Latest preview</a>
          </article>
          <article className="aw-msg">
            <a data-linked-kind="page" href="#page">Page</a>
            <a href={task}>Link without a visible preview</a>
          </article>
        </div>
        <aside className="aw-msg"><a data-linked-kind="task" href={task}>Thread</a></aside>
      </>,
    )
    const messages = screen.getByRole('log')
    expect(latestTaskLink(messages)).toBe(screen.getByText('Latest preview'))
    expect(latestTaskLink(messages.lastElementChild)).toBeNull()
    expect(latestTaskLink(null)).toBeNull()
  })

  it('follows a normal click on the title or its icon in place, including server and short addresses', () => {
    expect(open(task)).toHaveBeenCalledWith({ kind: 'task', projectId: space, id, path: task })
    const permanent = workspaceHref('workspace-id', `/t/task/${id}`)
    expect(open(permanent)).toHaveBeenCalledWith({ kind: 'task', projectId: null, id, path: permanent })
    expect(open('/QA-14')).toHaveBeenCalledWith({ kind: 'key', key: 'QA-14', path: '/QA-14' })
  })

  it('leaves ordinary browser and router behavior intact for other destinations and explicit navigation', () => {
    for (const href of [`${task}#comment`, `${task}?edit=1`, `https://outside.test${task}`, spaceHref(space, `/tasks/${id}`, 'other'), spaceHref(space, `/pages/${id}`, 'ledger')]) {
      expect(open(href)).not.toHaveBeenCalled()
    }
    expect(open(task, { metaKey: true })).not.toHaveBeenCalled()
    expect(open(task, { ctrlKey: true })).not.toHaveBeenCalled()
    expect(open(task, { button: 1 })).not.toHaveBeenCalled()
    expect(open(task, {}, { target: '_blank' })).not.toHaveBeenCalled()
    expect(open(task, {}, { download: '' })).not.toHaveBeenCalled()
  })
})
