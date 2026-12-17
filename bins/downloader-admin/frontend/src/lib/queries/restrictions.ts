import { mutationOptions, queryOptions } from "@tanstack/react-query";
import { request, type CreateRestrictionBody, type RestrictionInfo } from "@/lib/api";

export type RestrictionType = "ban" | "limit";

const keys = {
  all: ["restrictions"] as const,
  list: (type: RestrictionType) => [...keys.all, type] as const,
};

function restrictionPath(id: string): string {
  return `/restrictions/${encodeURIComponent(id)}`;
}

const invalidatesAll = { invalidates: [keys.all] };

export const restrictionQueries = {
  list: (type: RestrictionType) =>
    queryOptions({
      queryKey: keys.list(type),
      queryFn: () => request<RestrictionInfo[]>("GET", `/restrictions?type=${type}`),
    }),
};

export const restrictionMutations = {
  create: () =>
    mutationOptions({
      mutationFn: (body: CreateRestrictionBody) =>
        request<{ id: string }>("POST", "/restrictions", body),
      meta: invalidatesAll,
    }),
  update: () =>
    mutationOptions({
      mutationFn: ({ id, body }: { id: string; body: CreateRestrictionBody }) =>
        request<{ updated: boolean }>("PUT", restrictionPath(id), body),
      meta: invalidatesAll,
    }),
  remove: () =>
    mutationOptions({
      mutationFn: (id: string) => request<{ removed: boolean }>("DELETE", restrictionPath(id)),
      meta: invalidatesAll,
    }),
};
