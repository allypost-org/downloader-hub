# downloader-central

iroh coordination node - the entrypoint peers connect to over QUIC. Serves the irpc control protocol (`CentralProtocol`), publishes broadcasts on iroh-gossip, and runs a minimal axum HTTP surface (bootstrap/metrics/health). See root `AGENTS.md` for toolchain/build commands.

## Layout

- `src/main.rs` - crypto provider -> dotenv -> `Config::init_parsed()` -> `app_logger::init_with_options()` -> `cmd::run`. Canonical boot sequence; copy this when adding a new binary.
- `src/cmd/central/components/rpc/` - the irpc server. `CentralRpcServer` implements `iroh::protocol::ProtocolHandler` directly (per-connection auth state). Under `components/state/`: `session.rs` is the connection-scoped session registry; `distributor.rs` is the `WorkDistributor` actor that parks workers on `getWorkItem` and pre-takes an item (one the worker hasn't refused) the moment the Convex stream reports work. Auth is API-key-at-connect (the `Auth` call -> `Database::authed_get_info_by_token`).
- `src/cmd/central/components/database/` - Convex watcher: feeds the `WorkDistributor` (`set_available`) on each `getAllAvailable` emission and runs the revocation watcher (`revocation.rs`, tears down revoked/expired sessions) and the restrictions watcher (`restrictions.rs`).
- `src/cmd/central/components/peers/` - subscribes to iroh-gossip (kept for neighbor presence / future use; inbound is drained - work distribution is via `getWorkItem`).
- `src/cmd/central/components/worker_api/` - minimal axum: `/api/v1/join-ticket` (HTTPS bootstrap - validates API key, returns the iroh ticket), `/api/v1/metrics`, `/health`.
- `src/cmd/central/config.rs` - clap `CentralConfig` (database + peer + worker-api/HTTP bind).

## Startup contract (`async_run` in `src/cmd/central/mod.rs`)

1. `CentralState::shared()` - builds the `Arc<CentralState>` (`components/state/`, which also owns the `SessionRegistry`, `WorkDistributor` and `Restrictions` types; `rpc` and `database` depend on `state`, never the reverse): the connection-scoped session registry, the `ArcSwapOption` slots for the work distributor and restrictions manager, `RwLock` caches for log settings/secrets, and `OnceLock` slots for the `Arc<Database>`, peering endpoint, and central id.
2. `Arc::new(Database::new(config.database))` - connects to Convex; stored on `state.db`.
3. `components::spawn(config, state)`:
   - spawns the `WorkDistributor` (stored on `state.distributor`) and creates the `Restrictions`.
   - `init_peering(...)` - builds the `PeeringEndpoint`, registering the irpc `CentralRpcServer` (which captures the `Arc<CentralState>`) on the iroh `Router` via `.with_router_hook(|b| b.accept(RPC_ALPN, CentralRpcServer::new()))`; sets `state.peering` + `state.central_id`.
   - spawns the `Database`, `Peers`, and `Worker API` components (each in `keep_running`).

On shutdown, calls `state.peering.get().router.shutdown()`.

There are no JWTs on central anymore - `/join-ticket` returns only the iroh ticket.
