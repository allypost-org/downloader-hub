import { v } from "convex/values";
import { mutation as rawMutation, query } from "./_generated/server";
import {
  customCtx,
  customMutation,
} from "convex-helpers/server/customFunctions";
import { markCancelled } from "./helpers/cancel";
import triggers from "./lib/triggers";
import { authedId, requestFailed, requestsId } from "./schema";

// Keep the trigger wrapping consistent with the other tables (see app-database/AGENTS.md).
const mutation = customMutation(rawMutation, customCtx(triggers.wrapDB));

export const cancelOwn = mutation({
  args: {
    requestId: v.id(requestsId),
    requesterId: v.id(authedId),
    reason: requestFailed.reason,
  },
  returns: v.union(
    v.object({ ok: v.literal(false), code: v.literal("RequestNotFound") }),
    v.object({
      ok: v.literal(false),
      code: v.literal("RequestNotSubmittedByYou"),
    }),
    v.object({ ok: v.literal(false), code: v.literal("AlreadyFinished") }),
    v.object({ ok: v.literal(true), code: v.literal("Cancelled") }),
  ),
  handler: async (ctx, args) => {
    const row = await ctx.db.get(args.requestId);

    if (!row) {
      return { ok: false, code: "RequestNotFound" } as const;
    }

    if (row.requester !== args.requesterId) {
      return { ok: false, code: "RequestNotSubmittedByYou" } as const;
    }

    if (!(await markCancelled(ctx, row, args.requesterId, args.reason))) {
      return { ok: false, code: "AlreadyFinished" } as const;
    }

    return { ok: true, code: "Cancelled" } as const;
  },
});

// Deliberately narrow so the worker's subscription only re-emits when the
// assignment flips, not on every status-message update.
export const isAssignedTo = query({
  args: {
    requestId: v.id(requestsId),
    workerId: v.id(authedId),
  },
  returns: v.boolean(),
  handler: async (ctx, args) => {
    const row = await ctx.db.get(args.requestId);
    return (
      row !== null &&
      row.status.Type === "inProgress" &&
      row.status.by === args.workerId
    );
  },
});
