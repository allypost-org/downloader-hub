import { mutationOptions, queryOptions } from "@tanstack/react-query";
import {
  request,
  type AuthedCreateInfo,
  type AuthedFullInfo,
  type CreateAuthedBody,
} from "@/lib/api";

const keys = {
  list: ["authed"] as const,
};

function authedPath(id: string, action?: string): string {
  const base = `/authed/${encodeURIComponent(id)}`;
  return action ? `${base}/${action}` : base;
}

const invalidatesList = { invalidates: [keys.list] };

export const authedQueries = {
  list: () =>
    queryOptions({
      queryKey: keys.list,
      queryFn: () => request<AuthedFullInfo[]>("GET", "/authed"),
    }),
};

export const authedMutations = {
  create: () =>
    mutationOptions({
      mutationFn: (body: CreateAuthedBody) => request<AuthedCreateInfo>("POST", "/authed", body),
      meta: invalidatesList,
    }),
  revoke: () =>
    mutationOptions({
      mutationFn: (id: string) => request<{ revoked: boolean }>("POST", authedPath(id, "revoke")),
      meta: invalidatesList,
    }),
  rotate: () =>
    mutationOptions({
      mutationFn: (id: string) => request<{ token: string }>("POST", authedPath(id, "rotate")),
      meta: invalidatesList,
    }),
  remove: () =>
    mutationOptions({
      mutationFn: (id: string) => request<{ removed: boolean }>("DELETE", authedPath(id)),
      meta: invalidatesList,
    }),
};
