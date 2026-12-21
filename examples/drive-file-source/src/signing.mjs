// The signature Agent Workspace puts on every call to a connected module
// (Standard Webhooks): `webhook-signature` holds `v1,` and the base64
// HMAC-SHA256 of `{webhook-id}.{webhook-timestamp}.{body}`, keyed with the
// bytes the signing secret encodes after its `whsec_` prefix.

import { createHmac, timingSafeEqual } from 'node:crypto'

/** How far a call's time may be from now, in seconds. */
export const TOLERANCE_SECONDS = 300

function keyOf(secret) {
  const key = Buffer.from(secret.startsWith('whsec_') ? secret.slice(6) : secret, 'base64')
  return key.length ? key : null
}

/** The `webhook-signature` value for a body. */
export function sign(secret, id, timestamp, body) {
  const key = keyOf(secret)
  if (!key) return null
  return `v1,${createHmac('sha256', key).update(`${id}.${timestamp}.${body}`).digest('base64')}`
}

/**
 * Whether a call is the workspace's: one of the space-separated signatures
 * matches, and its time is within five minutes of now.
 */
export function verify(secret, headers, body, now = Date.now()) {
  const id = headers['webhook-id']
  const timestamp = Number(headers['webhook-timestamp'])
  const given = headers['webhook-signature']
  if (typeof id !== 'string' || typeof given !== 'string' || !Number.isFinite(timestamp)) return false
  if (Math.abs(now / 1000 - timestamp) > TOLERANCE_SECONDS) return false
  const expected = sign(secret, id, timestamp, body)
  if (!expected) return false
  const want = Buffer.from(expected)
  return given.split(' ').some((signature) => {
    const have = Buffer.from(signature)
    return have.length === want.length && timingSafeEqual(have, want)
  })
}
