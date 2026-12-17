import { queryOptions } from "@tanstack/react-query";

export interface AccountNameMap {
  users: Record<string, string>;
  places: Record<string, string>;
}

// Caches filled by `useLiveStream` via `setQueryData`; the `queryFn` is a
// placeholder, so a refetch (e.g. on resync) resets them to `null` and the
// readers fall back to fetching the full lists.
export const liveQueries = {
  authedNames: () =>
    queryOptions({
      queryKey: ["authed-names"] as const,
      queryFn: (): Record<string, string> | null => null,
      staleTime: Infinity,
    }),
  accountNames: () =>
    queryOptions({
      queryKey: ["account-names"] as const,
      queryFn: (): AccountNameMap | null => null,
      staleTime: Infinity,
    }),
};
