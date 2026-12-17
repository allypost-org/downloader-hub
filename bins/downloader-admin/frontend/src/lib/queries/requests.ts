import { infiniteQueryOptions, mutationOptions, queryOptions } from "@tanstack/react-query";
import {
  request,
  type AccountPlatform,
  type RequestCounts,
  type RequestInfoResponse,
  type RequestsByStatusPage,
  type RequestStatusType,
} from "@/lib/api";

export type AccountKind = "user" | "place";

export interface AccountRequestsFilter {
  kind: AccountKind;
  platform: AccountPlatform;
  id: string;
  status?: RequestStatusType;
}

export type RequestListFilter =
  | { by: "status"; status: RequestStatusType }
  | ({ by: "account" } & AccountRequestsFilter);

interface PageOptions {
  limit: number;
  initialCursor?: string;
}

function listParams(
  params: Record<string, string>,
  limit: number,
  cursor: string,
): URLSearchParams {
  const search = new URLSearchParams(params);
  search.set("limit", String(limit));
  if (cursor) search.set("cursor", cursor);
  return search;
}

function listPath(filter: RequestListFilter, limit: number, cursor: string): string {
  if (filter.by === "status") {
    return `/requests?${listParams({ status: filter.status }, limit, cursor).toString()}`;
  }
  const params: Record<string, string> = { platform: filter.platform, id: filter.id };
  if (filter.status) params.status = filter.status;
  return `/requests/by-${filter.kind}?${listParams(params, limit, cursor).toString()}`;
}

function byIdPath(id: string, action?: string): string {
  const base = `/requests/${encodeURIComponent(id)}`;
  return action ? `${base}/${action}` : base;
}

const keys = {
  all: ["requests"] as const,
  recent: (status: RequestStatusType, limit: number) =>
    [...keys.all, "recent", status, limit] as const,
  list: (f: RequestListFilter): readonly ["requests", ...string[]] =>
    f.by === "status"
      ? [...keys.all, f.status]
      : [...keys.all, "by-account", f.kind, f.platform, f.id, f.status ?? "all"],
  details: ["request"] as const,
  detail: (id: string) => [...keys.details, id] as const,
  counts: ["request-counts"] as const,
};

export const requestQueries = {
  all: () => keys.all,
  details: () => keys.details,
  counts: () =>
    queryOptions({
      queryKey: keys.counts,
      queryFn: () => request<RequestCounts>("GET", "/requests/counts"),
    }),
  list: (filter: RequestListFilter, page: PageOptions) =>
    infiniteQueryOptions({
      queryKey: keys.list(filter),
      queryFn: ({ pageParam }) =>
        request<RequestsByStatusPage>("GET", listPath(filter, page.limit, pageParam)),
      initialPageParam: page.initialCursor ?? "",
      getNextPageParam: (last) => (last.isDone ? undefined : last.continueCursor),
    }),
  recent: (status: RequestStatusType, limit: number) =>
    queryOptions({
      queryKey: keys.recent(status, limit),
      queryFn: async () =>
        (await request<RequestsByStatusPage>("GET", listPath({ by: "status", status }, limit, "")))
          .page,
    }),
  detail: (id: string) =>
    queryOptions({
      queryKey: keys.detail(id),
      queryFn: () => request<RequestInfoResponse>("GET", byIdPath(id)),
    }),
};

export const requestMutations = {
  retry: () =>
    mutationOptions({
      mutationFn: (id: string) => request<{ retried: boolean }>("POST", byIdPath(id, "retry")),
      meta: { invalidates: [keys.all] },
    }),
  cancel: () =>
    mutationOptions({
      mutationFn: (id: string) =>
        request<{ cancelled: boolean }>("POST", byIdPath(id, "cancel")),
      meta: { invalidates: [keys.all] },
    }),
  remove: () =>
    mutationOptions({
      mutationFn: (id: string) => request<{ removed: boolean }>("DELETE", byIdPath(id)),
      meta: { invalidates: [keys.all] },
    }),
  clearRefusals: () =>
    mutationOptions({
      mutationFn: (id: string) => request<unknown>("POST", byIdPath(id, "clear-refusals")),
      meta: { invalidates: [keys.all] },
    }),
  backfillOrderedRefs: () =>
    mutationOptions({
      mutationFn: () =>
        request<{ started: boolean }>("POST", "/requests/backfill-ordered-refs"),
      meta: { invalidates: [keys.all] },
    }),
};
