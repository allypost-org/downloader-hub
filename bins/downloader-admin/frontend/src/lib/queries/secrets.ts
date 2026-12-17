import { mutationOptions, queryOptions } from "@tanstack/react-query";
import { request, type SecretEntry, type SetSecretBody } from "@/lib/api";

const keys = {
  list: ["secrets"] as const,
};

const invalidatesList = { invalidates: [keys.list] };

export const secretQueries = {
  list: () =>
    queryOptions({
      queryKey: keys.list,
      queryFn: () => request<SecretEntry[]>("GET", "/secrets"),
    }),
};

export const secretMutations = {
  set: () =>
    mutationOptions({
      mutationFn: (body: SetSecretBody) => request<SecretEntry>("POST", "/secrets", body),
      meta: invalidatesList,
    }),
  remove: () =>
    mutationOptions({
      mutationFn: (name: string) =>
        request<{ removed: boolean }>("DELETE", `/secrets/${encodeURIComponent(name)}`),
      meta: invalidatesList,
    }),
};
