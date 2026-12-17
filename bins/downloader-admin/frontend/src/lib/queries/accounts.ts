import { mutationOptions, queryOptions } from "@tanstack/react-query";
import {
  request,
  type AccountPlaceInfo,
  type AccountPlacePatchBody,
  type AccountUserInfo,
  type AccountUserPatchBody,
} from "@/lib/api";
import { liveQueries } from "@/lib/queries/live";
import { requestQueries } from "@/lib/queries/requests";

interface Patch<Body> {
  id: string;
  body: Body;
}

const keys = {
  all: ["accounts"] as const,
  users: ["accounts", "users"] as const,
  places: ["accounts", "places"] as const,
};

function accountPath(kind: "users" | "places", id: string, action?: string): string {
  const base = `/accounts/${kind}/${encodeURIComponent(id)}`;
  return action ? `${base}/${action}` : base;
}

const invalidatesAccounts = {
  invalidates: [keys.all, liveQueries.accountNames().queryKey],
};
const invalidatesRequests = { invalidates: [requestQueries.all()] };

export const accountQueries = {
  users: () =>
    queryOptions({
      queryKey: keys.users,
      queryFn: () => request<AccountUserInfo[]>("GET", "/accounts/users"),
    }),
  places: () =>
    queryOptions({
      queryKey: keys.places,
      queryFn: () => request<AccountPlaceInfo[]>("GET", "/accounts/places"),
    }),
};

export const accountMutations = {
  updateUser: () =>
    mutationOptions({
      mutationFn: ({ id, body }: Patch<AccountUserPatchBody>) =>
        request<{ ok: boolean }>("PATCH", accountPath("users", id), body),
      meta: invalidatesAccounts,
    }),
  updatePlace: () =>
    mutationOptions({
      mutationFn: ({ id, body }: Patch<AccountPlacePatchBody>) =>
        request<{ ok: boolean }>("PATCH", accountPath("places", id), body),
      meta: invalidatesAccounts,
    }),
  refreshUser: () =>
    mutationOptions({
      mutationFn: (id: string) =>
        request<{ requestId: string }>("POST", accountPath("users", id, "refresh")),
      meta: invalidatesRequests,
    }),
  refreshPlace: () =>
    mutationOptions({
      mutationFn: (id: string) =>
        request<{ requestId: string }>("POST", accountPath("places", id, "refresh")),
      meta: invalidatesRequests,
    }),
  refreshStale: () =>
    mutationOptions({
      mutationFn: () => request<{ enqueued: number }>("POST", "/accounts/refresh-stale"),
      meta: invalidatesRequests,
    }),
};
