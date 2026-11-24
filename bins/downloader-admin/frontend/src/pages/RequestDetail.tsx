import { useQuery } from "@tanstack/react-query";
import type { AccountRef, RequestInfoResponse } from "@/lib/api";
import { api } from "@/lib/api";
import { isRequestParked } from "@/lib/requestParked";
import { requestKindFromInfo, requestKindLabel } from "@/lib/requestKind";
import { useAccountNames } from "@/lib/useAccountNames";
import { useAuthStore } from "@/stores/auth-store";
import { Badge } from "@/components/ui/badge";
import { Button } from "@/components/ui/button";
import { Card, CardContent, CardHeader, CardTitle } from "@/components/ui/card";
import { StatusBadge } from "@/components/StatusBadge";
import { cn } from "@/lib/utils";
import { ClassValue } from "clsx";

interface Props {
  request: RequestInfoResponse | null;
  onClose: () => void;
  authedLabel: (id: string | undefined) => string;
  onRetry: (id: string) => void;
  onCancel: (id: string) => void;
  onClearRefusals: (id: string) => void;
  onDelete: (id: string) => void;
  embedded?: boolean;
  className?: ClassValue | ClassValue[];
}

function formatTime(ms: string | number): string {
  const n = typeof ms === "number" ? ms : Number(ms);
  if (!Number.isFinite(n) || n <= 0) return "\u2014";
  return new Date(n).toLocaleString();
}

export function RequestDetail({
  request,
  onClose,
  authedLabel,
  onRetry,
  onCancel,
  onClearRefusals,
  onDelete,
  embedded = false,
  className,
}: Props) {
  const readonly = useAuthStore((s) => s.me?.readonly ?? false);
  const accounts = useAccountNames();
  const classNames = Array.isArray(className) ? className : [className];

  // Refetch the request by id while the detail is open, so status transitions
  // (pending -> inProgress -> done) appear without re-clicking. The prop is the
  // initial snapshot (from the list row); the query keeps it fresh.
  const { data } = useQuery({
    queryKey: ["request", request?.requestId],
    queryFn: () => api.getRequest(request!.requestId),
    enabled: !!request?.requestId,
    refetchInterval: 5_000,
    initialData: request ?? undefined,
  });

  const parkedWorkers = useQuery({
    queryKey: ["central-parked"],
    queryFn: () => api.centralParkedWorkers(),
    refetchInterval: 5_000,
    retry: false,
  });

  if (!data) {
    if (embedded) {
      return (
        <p className={cn("text-sm text-muted-foreground", ...classNames)}>
          Select a request to see its details.
        </p>
      );
    }
    return (
      <Card className={cn(...classNames)}>
        <CardContent className="p-6 text-sm text-muted-foreground">
          Select a request to see its details.
        </CardContent>
      </Card>
    );
  }

  // `data` is the live-fetched request; alias back to `request` so the rest of
  // the component reads the fresh value rather than the stale prop.
  const req = data;
  const status = req.status;
  const kind = requestKindFromInfo(req.info);
  const parked =
    kind === "downloadAndFix" &&
    !parkedWorkers.isError &&
    isRequestParked(req, parkedWorkers.data);

  function refFieldLabel(ref: AccountRef | null | undefined): string {
    if (!ref) return "\u2014";
    return ref.platform === "telegram"
      ? `telegram:${ref.id}`
      : `discord:${ref.id}`;
  }

  const body = (
    <div className={cn("space-y-4 text-sm", ...(embedded ? classNames : []))}>
      <div>
        <div className="mb-1 text-muted-foreground">ID</div>
        <code className="break-all text-xs">{req.requestId}</code>
      </div>
      <div className="flex items-center gap-2">
        <span className="text-muted-foreground">Status</span>
        <StatusBadge status={status.Type} />
        <Badge variant="secondary">{requestKindLabel(kind)}</Badge>
        {parked && <Badge variant="warning">Parked</Badge>}
      </div>
      {parked && (
        <p className="text-xs text-muted-foreground">
          All workers currently waiting for work have refused this request. A
          new worker or a worker that has not tried yet may still take it.
        </p>
      )}
      <Field label="From" value={authedLabel(req.requester)} />
      <Field
        label="Ordered by"
        value={
          req.orderedBy
            ? `${accounts.userLabelWithFallback(req.orderedBy)} (${refFieldLabel(req.orderedBy)})`
            : "\u2014"
        }
      />
      <Field
        label="Ordered in"
        value={
          req.orderedIn
            ? `${accounts.placeLabelWithFallback(req.orderedIn)} (${refFieldLabel(req.orderedIn)})`
            : "\u2014"
        }
      />
      {status.by && <Field label="By" value={authedLabel(status.by)} />}
      {status.deliveredBy && (
        <Field label="Delivered by" value={authedLabel(status.deliveredBy)} />
      )}
      {status.reason && <Field label="Reason" value={status.reason} />}
      {status.message && <Field label="Message" value={status.message} />}
      {req.idempotencyKey && (
        <Field label="Idempotency key" value={req.idempotencyKey} mono />
      )}
      <Field label="Created" value={formatTime(req.createdAt)} />
      <Field label="Modified" value={formatTime(req.lastModified)} />
      <Field
        label="Refused by"
        value={
          req.refusedBy.length > 0
            ? req.refusedBy.map(authedLabel).join(", ")
            : "\u2014"
        }
      />

      <div className="space-y-1">
        <div className="text-muted-foreground">
          Refusals ({req.refusals?.length ?? 0})
        </div>
        {req.refusals && req.refusals.length > 0 ? (
          <ul className="max-h-60 space-y-2 overflow-auto rounded-md bg-muted p-2 text-xs">
            {[...req.refusals].reverse().map((r, i) => (
              <li key={i} className="space-y-0.5">
                <div className="flex flex-wrap gap-x-2">
                  <span className="font-medium">{authedLabel(r.by)}</span>
                  <span className="text-muted-foreground">
                    {formatTime(r.at)}
                  </span>
                </div>
                <div className="break-all">{r.reason}</div>
                {r.details.length > 0 && (
                  <ul className="list-disc space-y-0.5 pl-4 font-mono">
                    {r.details.map((d, j) => (
                      <li key={j} className="break-all">
                        {d}
                      </li>
                    ))}
                  </ul>
                )}
              </li>
            ))}
          </ul>
        ) : (
          <p className="text-xs text-muted-foreground">
            No refusals recorded.
          </p>
        )}
      </div>

      <div className="space-y-1">
        <div className="text-muted-foreground">Info</div>
        <pre className="max-h-40 overflow-auto rounded-md bg-muted p-2 text-xs whitespace-pre-wrap">
          {(() => {
            try {
              return JSON.stringify(req.info, null, 2);
            } catch {
              return String(req.info);
            }
          })()}
        </pre>
      </div>

      <div className="space-y-1">
        <div className="text-muted-foreground">
          Errors ({req.errors.length})
        </div>
        {req.errors.length > 0 ? (
          <ul className="max-h-40 space-y-1 overflow-auto rounded-md bg-muted p-2 text-xs">
            {req.errors.map((e, i) => (
              <li key={i} className="break-all font-mono">
                {e}
              </li>
            ))}
          </ul>
        ) : (
          <p className="text-xs text-muted-foreground">No errors recorded.</p>
        )}
      </div>

      <div className="flex flex-wrap gap-2 pt-2">
        {(status.Type === "failed" || status.Type === "done") && (
          <Button
            size="sm"
            disabled={readonly}
            onClick={() => onRetry(req.requestId)}
          >
            Retry
          </Button>
        )}
        {(status.Type === "pending" ||
          status.Type === "inProgress" ||
          status.Type === "delivering") && (
          <Button
            size="sm"
            variant="outline"
            disabled={readonly}
            onClick={() => onCancel(req.requestId)}
          >
            Cancel
          </Button>
        )}
        <Button
          size="sm"
          variant="outline"
          disabled={readonly}
          onClick={() => onClearRefusals(req.requestId)}
        >
          Clear refusals
        </Button>
        <Button
          size="sm"
          variant="destructive"
          disabled={readonly}
          onClick={() => onDelete(req.requestId)}
        >
          Delete
        </Button>
      </div>
    </div>
  );

  if (embedded) {
    return body;
  }

  return (
    <Card className={cn(...classNames)}>
      <CardHeader>
        <CardTitle className="flex items-center justify-between text-sm">
          <span>Request detail</span>
          <Button size="sm" variant="ghost" onClick={onClose}>
            Close
          </Button>
        </CardTitle>
      </CardHeader>
      <CardContent>{body}</CardContent>
    </Card>
  );
}

function Field({
  label,
  value,
  mono,
}: {
  label: string;
  value: string;
  mono?: boolean;
}) {
  return (
    <div>
      <div className="text-muted-foreground">{label}</div>
      <div
        className={mono ? "break-all font-mono text-xs" : "break-all text-xs"}
      >
        {value}
      </div>
    </div>
  );
}
