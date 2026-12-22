import { Link } from 'react-router-dom'

import { spaceHref } from '../app/href'
import { Banner } from '../ui'

/** Said at the top of a thing that is a template, so nobody takes it for a working document. */
export function TemplateBanner({ noun, spaceId }: { noun: string; spaceId: string }) {
  return (
    <Banner tone="info">
      This {noun} is a template. New {noun}s start from a copy of it, so a change here reaches only what is started afterwards.{' '}
      <Link to={spaceHref(spaceId, '/templates')}>All templates</Link>
    </Banner>
  )
}
