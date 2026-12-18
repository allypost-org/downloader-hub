/* eslint-disable */
/**
 * Generated `api` utility.
 *
 * THIS CODE IS AUTOMATICALLY GENERATED.
 *
 * To regenerate, run `npx convex dev`.
 * @module
 */

import type * as accounts from "../accounts.js";
import type * as authed from "../authed.js";
import type * as helpers_auth from "../helpers/auth.js";
import type * as helpers_cancel from "../helpers/cancel.js";
import type * as helpers_delivery from "../helpers/delivery.js";
import type * as lib_requestCounts from "../lib/requestCounts.js";
import type * as lib_triggers from "../lib/triggers.js";
import type * as logSettings from "../logSettings.js";
import type * as requestControl from "../requestControl.js";
import type * as requests from "../requests.js";
import type * as restrictions from "../restrictions.js";
import type * as secrets from "../secrets.js";

import type {
  ApiFromModules,
  FilterApi,
  FunctionReference,
} from "convex/server";

declare const fullApi: ApiFromModules<{
  accounts: typeof accounts;
  authed: typeof authed;
  "helpers/auth": typeof helpers_auth;
  "helpers/cancel": typeof helpers_cancel;
  "helpers/delivery": typeof helpers_delivery;
  "lib/requestCounts": typeof lib_requestCounts;
  "lib/triggers": typeof lib_triggers;
  logSettings: typeof logSettings;
  requestControl: typeof requestControl;
  requests: typeof requests;
  restrictions: typeof restrictions;
  secrets: typeof secrets;
}>;

/**
 * A utility for referencing Convex functions in your app's public API.
 *
 * Usage:
 * ```js
 * const myFunctionReference = api.myModule.myFunction;
 * ```
 */
export declare const api: FilterApi<
  typeof fullApi,
  FunctionReference<any, "public">
>;

/**
 * A utility for referencing Convex functions in your app's internal API.
 *
 * Usage:
 * ```js
 * const myFunctionReference = internal.myModule.myFunction;
 * ```
 */
export declare const internal: FilterApi<
  typeof fullApi,
  FunctionReference<any, "internal">
>;

export declare const components: {
  requestCounts: import("@convex-dev/aggregate/_generated/component.js").ComponentApi<"requestCounts">;
};
