import type { Doc, Id } from "../_generated/dataModel";
import type { MutationCtx } from "../_generated/server";
import { authedId, requestsId } from "../schema";

/**
 * Fails a request that has not finished yet. Returns false, changing
 * nothing, when it already finished.
 */
export async function markCancelled(
  ctx: MutationCtx,
  row: Doc<typeof requestsId>,
  by: Id<typeof authedId>,
  reason: string,
): Promise<boolean> {
  const status = row.status;
  if (status.Type === "done" || status.Type === "failed") {
    return false;
  }

  const now = BigInt(Date.now());
  const ops: Promise<unknown>[] = [
    ctx.db.patch(row._id, {
      status: { Type: "failed", at: now, by, reason },
      lastModified: now,
    }),
  ];
  if (status.Type !== "pending" && status.CleanupId) {
    ops.push(ctx.scheduler.cancel(status.CleanupId));
  }
  await Promise.all(ops);
  return true;
}
