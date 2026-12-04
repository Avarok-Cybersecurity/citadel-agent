# The in-page agent

Desktop keeps the installed agent: `citadel-internal-service` on `wss://127.0.0.1`, reached by
the page's WASM client over a loopback WebSocket. A phone cannot install it. On mobile, the
same agent is compiled to `wasm32-unknown-unknown` and runs in a dedicated Web Worker that
the page owns. This note says what was split, what is cfg'd or abstracted, how the worker
speaks the agent protocol, and what is still missing before mobile ships.

Status: spike (owner approval 2026-12-03). Proven end to end in Chromium and WebKit (see
"Evidence"); not wired into the UI.

## Shape

```
page (main thread)                         dedicated Worker
------------------                         ----------------
UI -> WASM client  --AgentTransport-->     agent-worker.js -> wasm agent
      (citadel-internal-service-              CitadelWorkspaceService<WorkerPortInterface>
       wasm-client)                           + citadel_sdk node (no default features)
                                              C2S: WebSocket from the worker
                                              P2P: server relay (see "WebRTC")
```

The page never sees a different protocol. The WASM client sends the same JSON
`InternalServicePayload` frames it sends over the loopback socket. Only the carrier changes.

## 1. The target-independent core

The request handlers, the kernel (`CitadelWorkspaceService<T: IOInterface, R>`), the
supervisor and the response routing are the same code on both targets. They were already
generic over `IOInterface`. What made them native-only was the runtime they called directly.
That now goes through one seam, `citadel-internal-service/src/rt.rs`:

| Use | native | wasm32 |
|-----|--------|--------|
| `spawn` | `citadel_io::spawn` (tokio) | the same, `spawn_local` |
| `spawn_blocking` | tokio's blocking pool | runs inline, in a spawned task |
| `spawn_into(JoinSet)` | `set.spawn` | `set.spawn_local` |
| timers (`time::*`, `timeout_at`) | tokio | wasmtimer, via `citadel_io::time` |
| wall clock | `std::time` | `web_time` (std panics on wasm32) |
| `lookup_host` | tokio DNS | IP literals only; a name is refused with `Unsupported` |
| `fs::{read, remove_*}` | tokio fs | `Unsupported` ("the in-page agent has no filesystem") |
| `fs::path_source` | the path (SDK opens it) | a source whose open fails |

About 100 files changed mechanically, from `tokio::{spawn,time}` / `std::time` to these.
Nothing else in a handler changed. `agent_node::configure` is now the single source of the
node's settings (vault, P2P key identity, STUN, backend, `NodeType::Peer`, maximum security
level, link mode). Native `main` and the worker both call it.

### Build

- `citadel-internal-service/Cargo.toml` splits dependencies by target.
  - Native: tokio net/fs/process, if-watch, the updater (reqwest, sigstore,
    citadel-release-signature, tempfile), and the SDK with `std`, `filesystem` and
    `multi-threaded`.
  - wasm32: tokio rt/macros/sync, wasmtimer, and the SDK **without default features**.
- The workspace `citadel_sdk` dependency is now `default-features = false`. Every native
  member names `std` and `filesystem` itself, so native builds resolve the same SDK features
  as before. This change was needed because the SDK's `std` puts Argon2 in parallel mode,
  which spawns threads; in the worker the first registration panicked with "failed to spawn
  scoped thread". The SDK's own browser build (`ci/wasm-clippy.sh`) uses
  `--no-default-features` for the same reason.
- The new crate `citadel-internal-service-wasm-agent` is a cdylib for wasm32 and an rlib
  natively. Its configuration and envelope are pure and tested natively. Its Worker glue is
  wasm32-only.

```
wasm-pack build citadel-internal-service-wasm-agent --target web --release
```

## 2. What is cfg'd or abstracted

| Native piece | In the worker | Production follow-up |
|--------------|---------------|----------------------|
| Network monitor (`if-watch`, supervisor `NetworkWatch`) | `network_watch` warns and returns `NoWatch` | the page forwards `online`/`offline` and `navigator.connection` changes as a watch |
| Account store (SDK filesystem backend) | SDK `BackendType::Opfs` or `IndexedDb` (see Storage); `in_memory` for a session nothing should outlive | none |
| Agent's own on-disk records: RE-VFS vault, peer key pins | `kernel/browser_records.rs`, beside the accounts in the same store | none |
| Browser upload staging | `rt::fs` returns `Unsupported`; uploads by path fail cleanly | an OPFS staging area |
| Process spawning: updater, `updates_handoff`, app host ports | not compiled; `updates_in_page.rs` never fires, and `UpdateGetStatus` reports "updated with the page that serves it" | none: the deploy is the update |
| App egress (`apps/net/system`) and well-known identity fetch (`HttpsWellKnownFetch`) | not compiled | browser `fetch` behind the existing traits |
| `wss://` URL endpoints in Register/Recover | refused with an explicit message (`requests/in_page.rs`); SDK `register_to_endpoint_admitted` and `recover_at_endpoint` are native-only | SDK: dial a URL on wasm |
| DNS | IP literals only (`rt::address_literal`) | resolve through the URL dial above |
| Logs | `tracing` to `console.log` (`wasm-agent/src/console.rs`) | level from config |

## 3. The worker protocol

It is the same `InternalServiceRequest`/`Response` protocol, carried by `postMessage`. Each
frame is the JSON text of one `InternalServicePayload`, exactly as on the WebSocket. Around
the frames is an envelope (`wasm-agent/src/envelope.rs` and `typescript-client
src/transport/agent-envelope.ts`):

```
page  -> agent  {kind:'start', config:{stun_servers:[3],
                   backend:{kind:'opfs',root}|{kind:'indexeddb',database}|{kind:'in_memory'},
                   server_certificate:'required'|'self_signed_accepted', store_lock_wait_ms}}
page  -> agent  {kind:'frame', data:'<InternalServicePayload JSON>'}
agent -> page   {kind:'ready'} | {kind:'frame', data} | {kind:'fatal', reason}
              | {kind:'store_held', store}
```

## Storage

A desktop agent keeps its accounts, ratchets, conversations, ILM queues, peer key pins and
RE-VFS vault on disk, and its sessions in one long-lived process. The in-page agent keeps the
same things in the browser, so a reload, a closed tab or a killed PWA reopens signed in.

- **Where.** The page chooses with `probeAgentStore` (typescript-client
  `transport/agent-store.ts`): OPFS where a file in it can be written, IndexedDB where it cannot
  (WebKit refuses OPFS in some contexts, private windows among them), and `null` where neither
  exists. The SDK's `citadel_user::backend::browser` implements its `FileIO` over both, in a
  window or a Worker. Everything the account backend persists, including LocalDB (and so the
  conversation store and ILM queues) and the R1 client resume token, lands there.
- **The agent's own records** (`kernel/browser_records.rs`) sit under `agent/` in the same
  store: peer key pins, the RE-VFS vault key, and kept sessions.
- **Kept sessions** (`kernel/kept_sessions`). The installed agent keeps a resume credential in
  memory only. The in-page agent cannot: its process ends with the tab. It therefore stores, per
  full session holding a resume credential, the credential (`ResumeCredential::to_stored`, SDK)
  and the connect parameters. At start it signs each one in again with `SignInFactors::resume`,
  with no password and nobody to ask, and records the session with no window attached. The page
  claims it with `ClaimSession`, as it claims any orphan. The shelf follows the session map: a
  session is put on it after a sign-in or a reauth change, and taken off when it ends
  (`prune_cid_scoped_state`). An expired or refused credential is dropped. One writer applies
  changes in order.
- **One agent per store.** Before it builds the node, the worker takes the Web Lock
  `citadel-agent-store/<kind>/<name>` (`src/store_lock.rs`) and holds it until it ends. A
  second tab's worker over the same store waits `store_lock_wait_ms` (a reloading tab lets go
  as its old worker ends), then answers `store_held` and never starts. The page reaches the
  existing agent through the leader tab instead (`AgentStoreHeldError`).
- **Eviction.** `storagePersistence` reports whether the store is persistent, and
  `requestPersistentStorage` asks for it. Call that only on a user's decision, such as "keep me
  signed in on this device", because some browsers prompt or grant only on a gesture. The answer
  `may_be_evicted` is the UI's cue to say the device may clear the account.

### Worker side

- `worker/agent-worker.js` queues messages while the module loads. It then calls
  `attach(queue)`, which replays the queue and takes over `onmessage`. `start` is honoured
  once; a second `start` is fatal.
- The node and service run inside one `LocalSet`, because the service spawns tasks before
  the node exists.
- `WorkerPortInterface` is the `IOInterface`. It yields exactly one connection: the owning
  page.
  - `CALLER_CAN_ALREADY_READ_LOCAL_FILES = false`, the same as the loopback socket.
  - `handshake_origin` is the worker's own `location.origin`. Nothing the page posts can set
    it.
- Panics and the node ending are posted as `fatal`.

### Page side

`typescript-client src/transport` holds `AgentTransport`, and selection is explicit (PCND).
`createAgentTransport` throws on a missing or unknown `kind`, an empty URL, or a
non-positive or non-finite `readyTimeoutMs`. `InternalServiceWasmClient` now takes
`transport` instead of `websocketUrl`. There are two transports:

- `loopback-websocket`: `wasm.init(url)` and `wasm.restart(url)`. Behaviour is unchanged.
- `worker`:
  - It creates the worker, sends `start`, and waits for `ready` within the bound. Otherwise
    it terminates the worker and rejects.
  - It then calls `wasm.init_with_port(port)`.
  - The port holds frames until the client attaches, and again while it is detached for a
    restart.
  - After `ready`, it closes on `fatal`, on a worker error, or on anything outside the
    envelope.
  - `reconnect` re-binds the live worker, which holds the sessions, and starts a fresh one
    only if the worker died.

The WASM client (`citadel-internal-service-wasm-client`) gained a carrier module.
`carrier/ws.rs` is the WebSocket pump, moved unchanged from `init_inner`. `carrier/port.rs`
calls the page's `AgentFramePort` (`send` / `attach` / `detach`). The two share frame
decoding and the death report (`carrier/mod.rs`), so either carrier reaches the same
connector and the same `onWasmWebSocketDisconnected`.

## WebRTC: the P2P blocker

`RTCPeerConnection` does not exist in a dedicated worker in Chromium or WebKit. The SDK's
hole punch (`wasm_rtc::create_peer_connection`) throws `ReferenceError`. The P2P campaign
records `Direct: PunchFailed` and attaches **ServerRelay**. Messages flow, end to end
encrypted between the two agents, through the server. Direct P2P needs the RTC objects to
live on the page:

- **Option a:** the page hosts `RTCPeerConnection` for the worker, as a signalling proxy
  over the same envelope (`{kind:'rtc', ...}`), and hands each open `RTCDataChannel` to the
  worker where the engine can transfer an `RTCDataChannel` (WebKit can; Chromium's support
  is not verified here), and pumps bytes over the envelope where it cannot.
- **Option b:** the SDK gains an `RtcHost` trait (SBIO) with a page implementation.

Either way the change belongs in the SDK's `wasm_io` and is outside this spike.

## Evidence (2026-12-03, macOS, Playwright 1.59.1)

No Docker, no tilt, all on loopback, on ports the spike owns:

```
# STUN answers for the browsers' ICE (SDK example; it also binds 25521/25522, unused)
cargo run --example wasm_test_server --features localhost-testing      # Citadel-Protocol 89c713bc
# A post-quantum sign-in server with a WebSocket listener (issues recovery phrases;
# wasm_test_server does not, and the agent refuses such a registration)
cargo run -p citadel-internal-service-wasm-agent --example e2e_server -- 127.0.0.1:25621 127.0.0.1:25622
node citadel-internal-service-wasm-agent/e2e/serve.mjs <root> 18741     # static page + pkgs
PLAYWRIGHT_FROM=<dir with playwright>/package.json \
  node citadel-internal-service-wasm-agent/e2e/run.mjs http://127.0.0.1:18741 127.0.0.1:25622 chromium   # then webkit
```

`run.mjs` opens two pages. Each page has its own worker agent and its own WASM client bound
through the production `WorkerAgentTransport`. The steps:

1. Register and connect alice and bob over C2S WebSocket, from inside the workers.
2. PeerRegister, with bob accepting.
3. PeerConnect, with bob accepting.
4. alice sends a message to bob, and bob replies.
5. Watch for 30 seconds for a path upgrade.

Both engines exit 0. Chromium: Register at +0.8 s, `PeerConnectSuccess` with path
`server_relay` at +1.5 s, bob receives "hello from a worker agent" at +1.5 s, and alice
receives "and back". WebKit: the same, by +2.4 s.

Negative control: the transport's `send` was changed to drop frames. The run failed ("no
RegisterSuccess within 90000 ms"). With `send` restored, the run passed again.

## Assumptions

- A dedicated worker per page. A shared worker would let tabs share one agent, as the
  loopback agent is shared, but SharedWorker support on iOS is recent and its lifetime in the
  background is not something this spike tested.
- `self_signed_accepted` is only for loopback test servers. Production uses `required`,
  which means `wss://` only; the SDK refuses `ws://` under `required`.
- A resume credential stored at rest in origin storage is as strong as the browser's
  protection of that origin's data. It is bound to the device key inside it, lasts at most the
  server's resume lifetime, and is revocable server-side.

## Remaining for production mobile

- Direct P2P via page-hosted WebRTC (above).
- Web Push to wake the agent: a closed tab has no worker.
- iOS Add to Home Screen onboarding, which push and persistent storage need.
- Cross-signing a new device by QR from an existing one (approved as next).
- The network watch, egress and well-known fetch, wss URL dialling and DNS listed in §2.
- UI wiring: choose `worker` on mobile and `loopback-websocket` on desktop, explicitly.
