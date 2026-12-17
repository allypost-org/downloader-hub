import { mutationOptions, queryOptions } from "@tanstack/react-query";
import {
  request,
  type LogSettings,
  type LogSettingsBody,
  type LogSettingsScope,
} from "@/lib/api";

const keys = {
  list: ["log-settings"] as const,
};

export const logSettingsQueries = {
  list: () =>
    queryOptions({
      queryKey: keys.list,
      queryFn: () => request<LogSettings[]>("GET", "/log-settings"),
    }),
};

export const logSettingsMutations = {
  set: () =>
    mutationOptions({
      mutationFn: ({ scope, body }: { scope: LogSettingsScope; body: LogSettingsBody }) =>
        request<LogSettings>("PUT", `/log-settings/${scope}`, body),
      meta: { invalidates: [keys.list] },
    }),
};
