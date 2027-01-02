import type { CSSProperties, ReactNode } from 'react'

import { started } from '../app/clientConfig'

/** The product mark: a person (round) and an agent (square), side by side. */
export function BrandMark({ size = 40 }: { size?: number }) {
  return (
    <span aria-hidden="true" className="aw-logo" style={{ '--logo-size': `${size}px` } as CSSProperties}>
      <span className="aw-logo__person" />
      <span className="aw-logo__agent" />
    </span>
  )
}

/**
 * Sign-in, setup and invitation pages: the product's name, then the form.
 * Nothing else is on the page; someone here came to sign in. The one thing
 * below it is the source code, where the server's operator says where it is:
 * its licence has it offered to everyone using the app.
 */
export function AuthLayout({
  children,
  footer,
  intro,
  title,
  titleId,
}: {
  children: ReactNode
  footer?: ReactNode
  intro?: ReactNode
  title: string
  titleId: string
}) {
  return (
    <main className="aw-auth">
      <section aria-labelledby={titleId} className="aw-auth__card">
        <div className="aw-auth__brand">
          <BrandMark size={32} />
          <span>Agent Workspace</span>
        </div>
        <h1 className="aw-auth__title" id={titleId}>
          {title}
        </h1>
        {intro ? <p className="aw-auth__intro">{intro}</p> : null}
        {children}
        {footer ? <div className="aw-auth__footer">{footer}</div> : null}
        {started.sourceUrl ? (
          <p className="aw-auth__source">
            <a href={started.sourceUrl} rel="noreferrer" target="_blank">
              Source code
            </a>
          </p>
        ) : null}
      </section>
    </main>
  )
}
