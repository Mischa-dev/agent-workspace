// An artifact shown in a page stays on the design that is current now
// (AWD-340): its address with `?design=<n>`, which the embed and the
// artifact's own page both read.
import { callOp } from '../api/ops'
import type { EmbedParams } from '../modules/define'

export default async function stayOnDesign(href: string, params: EmbedParams) {
  const read = await callOp('artifact_get', { artifactId: params.artifactId ?? '' }, { retries: 0 })
  const address = new URL(href, 'https://app.invalid')
  address.searchParams.set('design', String(read.artifact.revision))
  return { href: `${address.pathname}${address.search}`, held: `design ${read.artifact.revision}` }
}
