import { QueryCache, QueryClient } from '@tanstack/react-query'

import { isUnavailable } from '../api/errors'

/** How long what a page read is kept after you leave it. */
const KEPT_MS = 30 * 60_000
/** How long one part's read serves the others on the page. */
const SHARED_MS = 5_000

export function createQueryClient() {
  return new QueryClient({
    // A refusal invalidates that exact cached answer, including when a
    // prefetch finishes with no mounted observer. A later outage must not
    // bring it back. Leave the error in place for the page's own retry UI.
    queryCache: new QueryCache({
      onError(error, query) {
        if (isUnavailable(error) && query.state.error === error && query.state.data !== undefined) {
          query.setState({ data: undefined, dataUpdatedAt: 0 })
        }
      },
    }),
    defaultOptions: {
      queries: {
        // A page you come back to shows what it last had at once, and reads it again behind that.
        gcTime: KEPT_MS,
        // Several parts of a page read the same thing as each appears; live
        // changes mark it out of date whatever its age.
        staleTime: SHARED_MS,
        refetchOnWindowFocus: true,
        // A second failure can mask a first refusal.
        retry: (failures, error) => failures < 1 && !isUnavailable(error),
      },
      mutations: {
        retry: false,
      },
    },
  })
}
