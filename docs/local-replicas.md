# A local replica over authenticated watches

A locally installed app can edit a cached object immediately, persist a draft offline, and reconcile with a trusted host later. Two pieces can be used independently.

- The [Lua checkpoint and outbox](../experiments/replica/local_replica.lua) knows about a scope, a JSON snapshot, operation IDs and a queue. It has no networking dependency.
- The [native local app bridge](../crates/kui-cli/src/session/exchange.rs) combines a latest-value subscription and a separately authorized request on the [authenticated guest origin](document-origin.md). A client can use the bridge without saving a replica. The bridge has no tables, operation IDs or conflict policy.

This experiment uses DOC1 `watch/NAME` streams. The read-only [KM01 watch protocol](watch-protocol.md) stays unchanged. Use matching experimental builds and trusted, locally installed apps. No script or handler travels over the wire.

## Try the counter

On macOS or Linux with the [native build prerequisites](book/src/setup.md), run from the repository root.

```sh
cargo build --locked --target-dir target -p kui-cli -p kui-watch-fleet --features document-sessions
target/debug/kui run experiments/replica --headless -- --checks
python3 -Bu experiments/watch-fleet/replicas.py --debug --link 2
```

The [counter](../experiments/replica/main.lua) queues two identical increments offline. Both commit. The app deliberately ignores their reply. Another client sees the revision advance, then fetches the total. Restarting the host and submitting the same operations again must still give two. Both clients run the installed Lua and SQLite code in headless Kui. The test separately withholds read and sync grants. The driver opens fresh processes at phase boundaries. Discarding a reply exercises retry semantics, without simulating an OS crash inside a SQLite commit.

## Choose the smallest useful piece

Copy the single Lua module into a trusted app. Pick a separate file for each scope and include the app's workspace and schema identity. The native scope includes the exact link, visitor actor and export names. Changing one fails closed on an existing file. Keep it possible to open local state when disconnected. The initial identity provisioning still needs a trusted link and a writable profile directory.

```lua
local r = require("local_replica").open(path, kui.__origin.scope.."/counter-v1", {visible=0})
r:update(function(state, tx)
  tx:enqueue({add=1})
  state.visible = state.visible + 1
end)
local ops = r:batch(12000)
-- Send using the application's envelope. After checking the reply:
r:update(function(state, tx)
  for _,id in ipairs(reply.ids) do tx:settle(id) end
  state.confirmed = reply.value
end)
```

`read()` returns a copy. `update` publishes the snapshot and queue in one generation-checked SQLite statement. Keep callbacks short and synchronous. A failed callback publishes nothing from that update. A concurrent or nested commit invalidates an older draft. Reopen on a stale writer or uncertain storage error. Keep one writer per local file.

`enqueue` gives a JSON object a new ID. The caller can explicitly discard an unsent operation. `batch` returns an ordered prefix, marks those IDs as possibly sent before returning, and counts encoded JSON array bytes. Use `tx:sent(id)` to decide whether to coalesce an edit or preserve it behind an in-flight operation. `tx:settle(id)` requires a sent ID. Only settle after verifying an application receipt. Operations can be retried after a lost reply. Durable deduplication on the authority is essential. Handle a single oversized edit at input time, reserve space for the outer envelope, and enforce application quotas. A nonempty queue with a first operation larger than the batch limit raises an error.

This is a prototype for small datasets. Full JSON copies, synchronous SQLite writes and a linear scan of pending items cost time on the UI thread. Restrict inputs to round-trippable Kui JSON, including explicit `kui.json.array({})` for empty lists. Store precise large IDs as strings. The library supplies no migrations, compaction, at-rest encryption, rollback witness, merge algorithm, or retry policy.

## Connect a local app

Use a `document-sessions` runner, an empty `.kui-app-origin` marker at the app root and the following environment for the trusted main app. Use a private, separate `KUI_SESSION_DIR` per local profile.

```sh
export KUI_APP_ORIGIN="$TRUSTED_PINNED_GUEST_LINK"
export KUI_APP_WATCH=revision KUI_APP_CALL=sync
target/debug/kui session visitor-id "$KUI_APP_ORIGIN"
```

The command creates or reuses the native visitor credential and prints only its public actor ID. The operator independently verifies the owner and installs the ID in the app's grant file. The [sample site](../experiments/replica/site.lua) uses a JSON object keyed by those IDs. `read` permits a revision signal. `sync` together with `read` permits the app request. Anyone can obtain a guest identity. Possession of the pinned link alone confers neither of these app grants. This is manual provisioning of a pseudonymous device, separate from browser account sign-in. The environment and marker enable an API in a trusted runner. They do not sandbox local code.

`kui.__origin.connect(profile)` starts native work off the UI thread. Profile 0 is unshaped, 1 models 5 Mbit/s with 40 ± 10 ms each way, and 2 models 256 kbit/s with 100 ± 35 ms each way. Handle `origin_ready` by draining `port:take()` until the first return value is nil. The pair contains a kind and JSON text.

- `watch` carries the latest exported value. Use it as a hint to pull from an application cursor. Earlier revisions can be skipped. Pull on first open and reconnect even if the revision looks familiar.
- `port:send(json)` permits one outstanding request of at most 15 KiB. `reply` carries its JSON result. Do not let a watch notification clear an outbox entry.
- `closed` is terminal. Stop consuming that handle. The caller chooses backoff, reconnect, permission recovery and whether to resubmit. An unavailable export and a lost transport can both close the handle. `port:close()` discards remaining deliveries. Ignore delayed application callbacks from earlier generations.

The reader and request worker share an origin. There are four queued events and one pending request per handle. Queue overflow closes the channel, requiring a fresh pull. Each handle allocates native threads and a connection. Open one per active workspace. The bridge expects a watch and a call export. A failed watch ends the bridge. The two logical stream kinds remain independently addressable in DOC1.

## Wire and authority

A named `call/NAME` stream accepts one JSON `{"Call": payload}` command. Opening the stream alone has no application effect. The host rechecks the live guest and calls `session_calls[NAME](ctx, jsonText)`. The app checks its grant and returns a JSON string. A routed `KRP1` payload carries up to 128 KiB of reply bytes. There is one active call stream per primary, subject to the existing five-stream budget and a 30-second timeout. The bulk role cannot open it. The old host rejects an unknown target. A disconnect or invalid response after execution is an uncertain outcome. The transport never retries a mutation by itself.

A sync handler runs on the host application thread. Check authority and input before work, keep transactions bounded, and publish a changed parent view after commit to invalidate projections across peers. The example reads the grant file on each call and subscription evaluation. Changes to the file alone do not advance the parent revision. Do not promise instant watch revocation or retraction of data already delivered. The counter stores receipts without expiry and accepts only increments. Before general hosting, add app admission quotas, bounded storage with explicit forgotten-receipt semantics, authenticated account mapping where required, and tests for sustained load and restore.

## Reproduce the three-machine experiment

Use the [fleet host setup](../experiments/watch-fleet/README.md) and [public gateway recipe](public-documents.md#reproduce-the-two-client-test). Stage release binaries before connecting. The driver expects `kui` with `document-sessions` in `target/release` and `target/<arch>-unknown-linux-gnu/release` for both guest architectures. Build on matching Linux hosts or cross-compile with their native libraries. The shared lab helper also stages the fleet executables described in the fleet setup. Use dedicated hosts and verified SSH keys.

```sh
python3 -Bu experiments/watch-fleet/replicas.py --ssh-config "$SSH_CONFIG" \
  --ip "$SERVER_IP" --port 43982 --link 2 \
  --gateway-host "$HOST" --keycloak-config "$LAB/provider.json"
```

Add `--server-lib-dir` or `--bob-lib-dir` for private Linux library directories. Omit both gateway flags for LAN only. The gateway fixture uses the existing HTTPS issuer policy and TLS route. The trial provisions public visitor IDs through SSH and local processes. It exercises no browser login. The driver installs top-level Lua files from the example on all three hosts before running. Use only a trusted, purpose-built lab directory with `--app`. Protect the terminal logs and follow the gateway teardown instructions.

## Is the interface reusable?

The second client application was an independent native build planner outside this repo. Its SQLite cache holds a versioned catalog, authoritative fields, drafts and pending decisions. A later unsent field edit replaces an earlier one. After sending, another edit becomes a local tail. A receipt for an older write followed by another writer's replacement opens a conflict. Choosing the local draft emits a **new** operation against the reviewed field revision. A change to a different field merges directly. All those rules live in the planner. The counter intentionally preserves both equal increments. Both used the same Lua module, bridge and installed site adapter.

The Ubuntu x86-64 host, macOS Alice and Ubuntu arm64 Bob used fresh profiles. Alice restarted after drafting, sent the note and discarded the committed reply. Bob observed the revision, replaced the note and edited another field. After a server restart Alice retried the original ID, retained her local note for review and accepted Bob's other field. She resolved the note, and Bob verified the final value and cursor 4. Removing membership prevented another open. The driver tested each stage once per route and profile. Times below are milliseconds from submission to a reply visible in the headless app, excluding connection and initial watch setup. The trial checks its inbox every 5 ms. These are illustrative observations.

| Route | Simulation | First write | Retry | Resolution | Bob final pull |
| --- | --- | ---: | ---: | ---: | ---: |
| LAN | Off | 521 | 8 | 615 | 11 |
| Public WSS | Off | 227 | 123 | 638 | 113 |
| LAN | Profile 2 | 759 | 371 | 545 | 234 |
| Public WSS | Profile 2 | 1577 | 481 | 1031 | 336 |

On the local Mac with an additional 900 ms reply delay, six headless note edits had a median 1.30 ms from dispatch through optimistic Lua view construction and 1,212 ms through confirmation, including a 300 ms debounce. Layout, GPU and presentation are excluded. Eight 4 KiB notes drained in four bounded batches. The evidence covers a small roster and synthetic content. It does not establish large-list performance or production durability.
