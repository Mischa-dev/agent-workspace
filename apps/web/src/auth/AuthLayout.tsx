import type { CSSProperties, ReactNode } from 'react'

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
 * Nothing else is on the page; someone here came to sign in.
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
      </section>
    </main>
  )
}
