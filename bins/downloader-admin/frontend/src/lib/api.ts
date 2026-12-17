export type RequestStatusType = "pending" | "inProgress" | "delivering" | "done" | "failed";

export type AccountPlatform = "telegram" | "discord";

export interface AccountRef {
  platform: AccountPlatform;
  id: string;
}

export interface EnvelopeError extends Error {
  status: number;
}

export interface RequestInfoResponse {
  requestId: string;
  info: unknown;
  metadata: Record<string, string>;
  status: {
    Type: RequestStatusType;
    since?: string;
    by?: string;
    message?: string;
    waitingForRequester?: boolean;
    filesData?: string;
    at?: string;
    reason?: string;
    deliveredBy?: string;
  };
  errors: string[];
  refusedBy: string[];
  refusals?: RequestRefusal[];
  requester: string;
  requesterName?: string;
  idempotencyKey?: string | null;
  lastModified: string;
  createdAt: number;
  orderedBy?: AccountRef | null;
  orderedIn?: AccountRef | null;
}

export interface RequestRefusal {
  by: string;
  at: string;
  reason: string;
  details: string[];
}

export interface RequestCounts {
  pending: string;
  inProgress: string;
  delivering: string;
  done: string;
  failed: string;
}

export interface RequestsByStatusPage {
  page: RequestInfoResponse[];
  isDone: boolean;
  continueCursor: string;
}

export interface MeResponse {
  id: string;
  name: string;
  forRole: string;
  readonly: boolean;
}

export interface AuthedFullInfo {
  id: string;
  name: string;
  for: "worker" | "bot" | "admin";
  readonly: boolean;
  onlyTagged: string[] | null;
  expiresAt: string | null;
}

export interface AuthedCreateInfo {
  id: string;
  token: string;
}

export interface AdminSessionInfo {
  authedId: string;
  role: "worker" | "bot" | "admin";
  version: string | null;
  connectedAt: number;
  expiresAt: number | null;
}

export interface AdminParkedWorker {
  authedId: string;
  since: number;
}

export interface AccountUserInfo {
  id: string;
  platform: AccountPlatform;
  platformId: string;
  username: string | null;
  displayName: string | null;
  isBot: boolean | null;
  lastSeen: string;
}

export interface AccountPlaceInfo {
  id: string;
  platform: AccountPlatform;
  platformId: string;
  kind: string | null;
  name: string | null;
  username: string | null;
  parentPlatformId: string | null;
  lastSeen: string;
}

export type AccountUserPatchBody = {
  username?: string | null;
  displayName?: string | null;
  isBot?: boolean | null;
};

export type AccountPlacePatchBody = {
  kind?: string | null;
  name?: string | null;
  username?: string | null;
  parentPlatformId?: string | null;
};

export interface BanRule {
  Type: "ban";
  reason: string;
  endsAt: string | null;
}

export interface LimitRule {
  Type: "limit";
  count: string;
  timeframeMs: string;
}

export type RestrictionRule = BanRule | LimitRule;

export interface RestrictionInfo {
  id: string;
  user: AccountRef | null;
  place: AccountRef | null;
  rule: RestrictionRule;
}

export type LogSettingsScope =
  | "global"
  | "central"
  | "worker"
  | "bot"
  | "admin";

export interface LogSettings {
  scope: LogSettingsScope;
  console: string | null;
  file: string | null;
}

export interface SecretEntry {
  name: string;
  value: string;
  updatedAt: number;
  allowedUsers: AccountRef[];
  allowedPlaces: AccountRef[];
}

export type CreateRestrictionBody = {
  user?: AccountRef;
  place?: AccountRef;
  rule:
    | {
        Type: "ban";
        reason: string;
        endsAt?: string;
        duration?: string;
      }
    | {
        Type: "limit";
        count: number;
        timeframe: string;
      };
};

const DEFAULT_TIMEOUT_MS = 30_000;

interface SendOptions {
  body?: unknown;
  timeoutMs?: number;
}

// The only `fetch` in the SPA (`no-plain-fetch`): components reach the API
// through the `queryOptions` / `mutationOptions` factories in `@/lib/queries/*`.
function send(method: string, path: string, opts: SendOptions = {}): Promise<Response> {
  const headers: Record<string, string> = { "Content-Type": "application/json" };
  if (method !== "GET") {
    headers["X-Downloader-Hub"] = btoa(String(Math.floor(Date.now() / 1000)));
  }
  return fetch(`/api/admin${path}`, {
    method,
    headers,
    credentials: "same-origin",
    body: opts.body === undefined ? undefined : JSON.stringify(opts.body),
    signal: AbortSignal.timeout(opts.timeoutMs ?? DEFAULT_TIMEOUT_MS),
  });
}

export async function request<T>(
  method: string,
  path: string,
  body?: unknown,
): Promise<T> {
  const res = await send(method, path, { body });
  const text = await res.text();
  let json: unknown = null;
  if (text) {
    try {
      json = JSON.parse(text);
    } catch {
      throw makeError(res.status, text);
    }
  }
  if (!res.ok) {
    const message =
      (json && typeof json === "object" && "error" in json
        ? String((json as Record<string, unknown>).error)
        : res.statusText) || `request failed (${res.status})`;
    throw makeError(res.status, message);
  }
  if (json && typeof json === "object" && "data" in json) {
    return (json as { data: T }).data;
  }
  return json as T;
}

export function isEnvelopeError(e: unknown): e is EnvelopeError {
  return e instanceof Error && typeof (e as Partial<EnvelopeError>).status === "number";
}

function makeError(status: number, message: string): EnvelopeError {
  const err = new Error(message) as EnvelopeError;
  err.status = status;
  return err;
}

export interface SetSecretBody {
  name: string;
  value: string;
  allowedUsers?: AccountRef[];
  allowedPlaces?: AccountRef[];
}

export interface CreateAuthedBody {
  name: string;
  for: "worker" | "bot" | "admin";
  readonly: boolean;
  onlyTagged?: string[];
  expiresAt?: number;
}

export interface LogSettingsBody {
  console: string | null;
  file: string | null;
}

export async function requestText(path: string, timeoutMs?: number): Promise<string> {
  const res = await send("GET", path, { timeoutMs });
  return res.text();
}

// Session calls for the auth store; cached server data goes through `@/lib/queries/*`.
export const auth = {
  login: (token: string) => request<MeResponse>("POST", "/auth/login", { token }),
  logout: () => request<{ loggedOut: boolean }>("POST", "/auth/logout"),
  me: () => request<MeResponse>("GET", "/auth/me"),
};
