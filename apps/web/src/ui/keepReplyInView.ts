/**
 * A reply can scroll with a page, panel or conversation. Reveal the editor
 * and its send action together as the keyboard opens or the text wraps.
 * Only follow the focused field, so a background update can't move a reader.
 */
export function keepReplyInView(input: HTMLTextAreaElement | null, reply: HTMLElement | null = input?.form ?? null) {
  if (!input || !reply) return
  let observer: ResizeObserver | undefined
  const reveal = () => {
    if (document.activeElement === input) reply.scrollIntoView?.({ block: 'nearest', inline: 'nearest' })
  }
  const stop = () => observer?.disconnect()
  const start = () => {
    reveal()
    if (typeof ResizeObserver === 'undefined') return
    observer = new ResizeObserver(reveal)
    observer.observe(reply)
    for (let parent = reply.parentElement; parent; parent = parent.parentElement) {
      if (['auto', 'scroll'].includes(getComputedStyle(parent).overflowY)) observer.observe(parent)
    }
  }
  if (document.activeElement === input) start()
  input.addEventListener('focus', start)
  input.addEventListener('blur', stop)
  return () => {
    stop()
    input.removeEventListener('focus', start)
    input.removeEventListener('blur', stop)
  }
}
