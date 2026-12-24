import { queryOptions } from '@tanstack/react-query'

import { requestJson } from '../api/client'

// The account's saved appearance, read by AppearanceSync (which keeps it and
// this browser in step) and CustomThemeSync (which waits for it before
// turning old colour overrides into a theme). One query key, so both share
// one cached copy: AppearanceSync fetches it, CustomThemeSync only reads it.

export type StoredAppearance = { appearance: unknown; version: number }

export const appearanceQueryKey = ['account', 'appearance'] as const

// Both readers pass the same way to fetch it. A reader without one (a
// skipToken) would leave the shared query unable to fetch again when a save
// is refused because another device changed it first.
export const appearanceQuery = queryOptions({
  queryKey: appearanceQueryKey,
  queryFn: () => requestJson<StoredAppearance>('/api/v1/account/appearance'),
  retry: false,
  staleTime: 60_000,
})
