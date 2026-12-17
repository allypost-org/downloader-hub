import { queryOptions } from "@tanstack/react-query";
import {
  request,
  requestText,
  type AdminParkedWorker,
  type AdminSessionInfo,
} from "@/lib/api";

// Central's Prometheus scrape is proxied and can be slow; give it longer than
// the default request timeout.
const METRICS_TIMEOUT_MS = 35_000;

export const centralQueries = {
  sessions: () =>
    queryOptions({
      queryKey: ["central-sessions"] as const,
      queryFn: () => request<AdminSessionInfo[]>("GET", "/central/sessions"),
    }),
  parkedWorkers: () =>
    queryOptions({
      queryKey: ["central-parked"] as const,
      queryFn: () => request<AdminParkedWorker[]>("GET", "/central/parked-workers"),
    }),
  metrics: () =>
    queryOptions({
      queryKey: ["metrics"] as const,
      queryFn: () => requestText("/metrics", METRICS_TIMEOUT_MS),
    }),
};
