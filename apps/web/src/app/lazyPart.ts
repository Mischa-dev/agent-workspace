import { createElement, useEffect, useState, type ComponentProps, type ComponentType, type FunctionComponent, type ReactNode } from 'react'

/**
 * A page, or a large part of one, whose code loads when it is first shown or
 * sooner (`load`). While it does, `waiting` shows in its place.
 *
 * React's own `lazy` suspends, and once a `Suspense` fallback has shown, React
 * holds everything else that was waiting back for 300 ms after it, however
 * soon the code came. A part someone is waiting to see uses this instead;
 * `lazy` stays right for dialogs, menus and extras.
 */
// eslint-disable-next-line @typescript-eslint/no-explicit-any -- as React types `lazy`: any component, with its own props
export function lazyPart<T extends ComponentType<any>>(
  load: () => Promise<{ default: T }>,
): FunctionComponent<ComponentProps<T> & { waiting?: ReactNode }> & { load: () => Promise<void> } {
  let Part: T | undefined
  let loading: Promise<void> | undefined
  const start = () =>
    (loading ??= load().then(
      (module) => {
        Part = module.default
      },
      (reason: unknown) => {
        // The next try asks again: this one may have been a guess, made offline.
        loading = undefined
        throw reason
      },
    ))
  function LazyPart({ waiting = null, ...props }: ComponentProps<T> & { waiting?: ReactNode }) {
    const [settled, settle] = useState<{ failure?: unknown }>()
    // As it was when this drew: the code may arrive before the effect runs.
    const drawn = Part !== undefined
    useEffect(() => {
      if (drawn) return
      let shown = true
      start().then(
        () => shown && settle({}),
        (failure: unknown) => shown && settle({ failure }),
      )
      return () => {
        shown = false
      }
    }, [drawn])
    if (Part) return createElement(Part, props as ComponentProps<T>)
    // The nearest error boundary says so, as it does for `lazy`.
    if (settled) throw settled.failure
    return waiting
  }
  return Object.assign(LazyPart, { load: () => start().catch(() => undefined) })
}
