import { useMemo } from "react";
import { type ColumnDef } from "@tanstack/react-table";
import type { UseMutationResult } from "@tanstack/react-query";
import type { RequestInfoResponse } from "@/lib/api";
import {
  accountRefKey as refKeyOf,
  isSameRef,
  type useAccountNames,
} from "@/lib/useAccountNames";
import { requestKindFromInfo, requestKindLabel } from "@/lib/requestKind";
import { Button } from "@/components/ui/button";
import { Badge } from "@/components/ui/badge";
import { StatusBadge } from "@/components/StatusBadge";
import { formatTime } from "@/lib/utils";

interface UseRequestColumnsOptions {
  accounts: ReturnType<typeof useAccountNames>;
  authedLabel: (id: string | undefined) => string;
  readonly: boolean;
  retry: UseMutationResult<{ retried: boolean }, Error, string>;
  cancel: UseMutationResult<{ cancelled: boolean }, Error, string>;
  remove: UseMutationResult<{ removed: boolean }, Error, string>;
  confirmAction: (action: string, fn: () => void) => void;
  showStatus?: boolean;
}

interface RequestActionsProps {
  r: RequestInfoResponse;
  readonly: boolean;
  retry: UseMutationResult<{ retried: boolean }, Error, string>;
  cancel: UseMutationResult<{ cancelled: boolean }, Error, string>;
  remove: UseMutationResult<{ removed: boolean }, Error, string>;
  confirmAction: (action: string, fn: () => void) => void;
}

function RequestActions({
  r,
  readonly,
  retry,
  cancel,
  remove,
  confirmAction,
}: RequestActionsProps) {
  function retryRequest(): void {
    retry.mutate(r.requestId);
  }

  function cancelRequest(): void {
    cancel.mutate(r.requestId);
  }

  function removeRequest(): void {
    remove.mutate(r.requestId);
  }

  function confirmRemove(): void {
    confirmAction("Delete request", removeRequest);
  }

  return (
    <div
      className="flex justify-end gap-1 text-right"
      onClick={(e) => e.stopPropagation()}
    >
      {(r.status.Type === "failed" || r.status.Type === "done") && (
        <Button
          size="sm"
          variant="outline"
          disabled={readonly || retry.isPending}
          onClick={retryRequest}
        >
          Retry
        </Button>
      )}
      {(r.status.Type === "pending" ||
        r.status.Type === "inProgress" ||
        r.status.Type === "delivering") && (
        <Button
          size="sm"
          variant="outline"
          disabled={readonly || cancel.isPending}
          onClick={cancelRequest}
        >
          Cancel
        </Button>
      )}
      <Button
        size="sm"
        variant="destructive"
        disabled={readonly || remove.isPending}
        onClick={confirmRemove}
      >
        Delete
      </Button>
    </div>
  );
}

export function useRequestColumns({
  accounts,
  authedLabel,
  readonly,
  retry,
  cancel,
  remove,
  confirmAction,
  showStatus = false,
}: UseRequestColumnsOptions): ColumnDef<RequestInfoResponse>[] {
  return useMemo(
    () => [
      {
        accessorFn: (r) => r.requestId.slice(-8),
        id: "id",
        header: "ID",
        cell: ({ row }) => (
          <span className="font-mono text-xs">
            {row.original.requestId.slice(-8)}
          </span>
        ),
      },
      {
        id: "kind",
        header: "Type",
        accessorFn: (r) => requestKindLabel(requestKindFromInfo(r.info)),
        cell: ({ row }) => (
          <Badge variant="secondary" className="text-xs">
            {requestKindLabel(requestKindFromInfo(row.original.info))}
          </Badge>
        ),
      },
      {
        accessorKey: "requester",
        header: "From",
        cell: ({ row }) => (
          <span className="text-xs">
            {row.original.requesterName ?? authedLabel(row.original.requester)}
          </span>
        ),
      },
      {
        id: "orderedBy",
        header: "Ordered by",
        accessorFn: (r) => {
          const parts: string[] = [];
          if (r.orderedBy) {
            parts.push(
              accounts.userLabelWithFallback(r.orderedBy),
              refKeyOf(r.orderedBy),
            );
          }
          if (r.orderedIn && !isSameRef(r.orderedIn, r.orderedBy)) {
            parts.push(
              accounts.placeLabelWithFallback(r.orderedIn),
              refKeyOf(r.orderedIn),
            );
          }
          return parts.join(" ");
        },
        cell: ({ row }) => {
          const r = row.original;
          // Private chats store the user and the place under one platform id;
          // repeating the place name next to the user name adds nothing.
          const showPlace = !!r.orderedIn && !isSameRef(r.orderedIn, r.orderedBy);
          return (
            <div className="flex flex-col text-xs">
              <span>
                {r.orderedBy
                  ? accounts.userLabelWithFallback(r.orderedBy)
                  : "\u2014"}
              </span>
              {r.orderedBy && (
                <span className="text-muted-foreground">
                  {r.orderedBy.platform}
                </span>
              )}
              {showPlace && r.orderedIn && (
                <span className="text-muted-foreground">
                  in {accounts.placeLabelWithFallback(r.orderedIn)} (
                  {r.orderedIn.platform})
                </span>
              )}
            </div>
          );
        },
      },
      ...(showStatus
        ? [
            {
              accessorKey: "status.Type",
              header: "Status",
              enableSorting: false,
              cell: ({ row }: { row: { original: RequestInfoResponse } }) => (
                <StatusBadge status={row.original.status.Type} />
              ),
            } satisfies ColumnDef<RequestInfoResponse>,
          ]
        : []),
      {
        accessorKey: "lastModified",
        header: "Modified",
        cell: ({ row }) => (
          <span className="text-xs text-muted-foreground">
            {formatTime(row.original.lastModified)}
          </span>
        ),
      },
      {
        id: "actions",
        header: () => <div className="text-right">Actions</div>,
        enableSorting: false,
        cell: ({ row }) => (
          <RequestActions
            r={row.original}
            readonly={readonly}
            retry={retry}
            cancel={cancel}
            remove={remove}
            confirmAction={confirmAction}
          />
        ),
      },
    ],
    [
      accounts,
      authedLabel,
      readonly,
      retry,
      cancel,
      remove,
      confirmAction,
      showStatus,
    ],
  );
}
