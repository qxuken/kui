# Native watches over one connection

**Status.** Same-build, same-host developer preview on macOS and Linux. The [lab](../experiments/watch-mux/README.md) includes release measurements on macOS. The [book walkthrough](book/src/watch.md) contains an executable example. See the [networking proposal](kui-networking.md) for broader design goals. This document describes only the read path implemented here.

The separate [three-machine experiment](../experiments/watch-fleet/README.md) exercises the same scheduler with an explicit native host, persistent mTLS enrollment and relative session budgets. Its ALPN is `kui-watch/2-mtls`. Only that profile interprets admission as remaining milliseconds and requires zero in the Open deadline field. The private runner constructors described below still require loopback and a shared clock.

The [rolling credentials trial](../experiments/watch-fleet/ROTATION.md) adds separate pairing and lease endpoints in the headless host. Its watch frames still use /2. The reader establishes a second pool with the new identity, checks application revisions and switches the visible set. A pinned registrar remains the recovery authority for offline devices.

The [registrar recovery experiment](../experiments/watch-fleet/RECOVERY.md) gives the same headless readers an independent witness pin. A planned registrar change keeps active watches. An emergency closes old admissions and requires fresh watch leases. Protected startup compares the registry with a separately retained checkpoint. Restoring both stores together can fool readers that missed the newer state. The witness endpoints are experimental and leave the watch frames unchanged.

[Authenticated documents](document-sessions.md) reuse native identity and TLS code with a distinct protocol identifier. An enrolled read-only watch cannot operate a document. The [local replica experiment](local-replicas.md) uses DOC1 subscriptions alongside an independently authorized request export.

## Choose a boundary

Use one pool per endpoint, pinned server identity, client identity, simulation profile and trust domain. A chart and a log panel can use separate watches over that pool. Either can stop requesting data. A shared connection also shares congestion, failure and a scheduling budget. The source of truth remains with the publisher.

| Requirement | Current fit |
|---|---|
| Latest gauge, view projection, selection, status | One opaque value per watch, with skipped revisions allowed |
| Many independent reads by one enrolled client | Session mode with a source subset and per-source grants |
| Separate accounts or unrelated trust domains | Separate identities and pools. Budget any common physical link separately |
| Every event, durable writes, receipts, offline reconciliation | Outside this protocol. Use an application log or operation protocol |
| Untrusted Lua, sandboxing, internet deployment, persistent sign-in | Outside the preview |

### Decide who may read

The application owns enrollment and authorization. The native transport verifies the enrolled credential and enforces the supplied policy. It has no concept of accounts, roles or passwords. An app can use its own sign-in process to decide enrollment. There is no built-in account or certificate distribution service.

| Lab mode | Lua entry points | Connection |
|---|---|---|
| `session` (default) | `net.listen_authenticated(grants, link, peers)`, `identity:pool(addr, serverDer, link)` | Mutual TLS 1.3, ALPN `kui-watch/1-mtls`, admission required |
| `mux` | `net.listen_many(grants, link)`, `net.pool(addr, serverDer, link)` | TLS with server authentication, ALPN `kui-watch/1`, grant-only access |
| `current` | `net.listen({grant})`, `net.open(options, serverDer, bandwidth)` | KW02, two sockets with separate data and control in the comparison |

Use the same `link` on listener, pool and reader. Choose 0 for unshaped loopback, 1 for 5 Mbps with 40 ± 10 ms each way or 2 for 256 kbps with 100 ± 35 ms each way. The native listener and client pool choose their profiles independently.

Here `net` means the private `kui.__watch` module. A main Lua app must opt in with `.kui-network-watch` and a runner built with `watch-preview`. The lab selects the constructor explicitly. The authenticated constructor requires a nonempty peer table. Failed authentication never triggers a retry in a weaker mode. These endpoints require a matching build, including after the addition of ALPN to the grant-only mode.

1. Create a client identity with `net.identity()`. Its ephemeral signing key stays in a native resolver shared by its pools. Enroll its public DER certificate with the issuer using a trusted path. Both sides of the example live in the same trusted process.
2. Supply one to eight peer entries. Each has `der`, a nonempty list of distinct one-based `sources` indices into this listener's immutable grant array, and `until_ms` on the shared elapsed clock. Pin the server using the returned certificate as the client's trust anchor. Dial only a loopback IP socket address. TLS verifies the server name `localhost`. The issuer requires a verified client chain and matches the exact leaf to an enrollment.
3. The authenticated server sends an admission record after TLS. `Accepted(until_ms)` caps every read, including renewals. A revoked or expired enrollment receives `Denied` on a new authenticated connection. The client sends no grant before admission. Client TLS resumption is disabled. A reconnect requires verification again.
4. A reader must also present the matching grant secret and exact scope. Each source has one unique secret per listener. Generate 32 random bytes and encode as URL-safe base64. The validator checks length and uniqueness, not randomness. Scope binds issuer, dataset, epoch, meaning, recipient and `until`. Names are nonempty and at most 128 UTF-8 bytes. Both enrollment and grant lifetimes must be positive and at most 15 minutes at creation.
5. Revoke one source via `pubs[i]:revoke(recipient)`. This removes its grant for **every** peer sharing it. To end one identity across sources and pools on that listener, call `server:end_session(clientDer)`. The first revocation of a known entry returns true. Other listeners that enrolled the same certificate require separate calls. Grant and enrollment lists cannot be replenished in place. Create a new listener and distribute its new trust information to start over.

The authenticated listener returns a server handle, one publisher per grant, address and server certificate. A publisher's `withdraw()` makes the source unavailable. `server:shutdown()` signals asynchronous listener teardown. Closing a pool connection alone leaves authorization intact. The dashboard's End session action also closes local reads, withdraws all its demo sources and stops that entire demo server.

[Implementation of enrollment](../crates/kui-cli/src/modules/watch/mux/auth.rs) · [Session isolation test](../experiments/watch-mux/auth_check.lua). Background on [TLS 1.3 certificate authentication](https://www.rfc-editor.org/rfc/rfc8446.html#section-4.4), [ALPN](https://www.rfc-editor.org/rfc/rfc7301.html) and [bearer credential disclosure](https://www.rfc-editor.org/rfc/rfc6750.html#section-5). The watch grant is private to this protocol. It is not an OAuth token.

## Wire and lifecycle

[Transport](../crates/kui-cli/src/modules/watch/mux.rs) · [Shared codec and baseline](../crates/kui-cli/src/modules/watch.rs) · [Reader helper](../experiments/pulse/session.lua)

Each multiplexed frame starts with four ASCII bytes `KM01`, then a four-byte unsigned big-endian body length and one MessagePack body of 1–2048 bytes. Decode depth is limited to 12. Reject extra bytes. The authenticated admission uses this framing too. The names below describe the Rust Serde variants and field order. This is a same-build encoding. Do not infer a stable external schema.

| Direction | Record | Rule |
|---|---|---|
| Client | Open(id, grant) | Strictly increasing positive connection-local ID. Gives ticket 1 |
| Client | Next(id, ticket) | Exactly one more than the completed ticket, after acceptance |
| Client | Close(id) | Retire the read. IDs are never recycled on this connection |
| Server | Part(id, ticket, ordinal, total, offset, bytes) | Up to 1 KiB, contiguous, one immutable revision until complete |
| Server | Confirm(id, ticket, ordinal) | No change. Requires a previously completed value |
| Server | End(id, reason) | Denied, Incompatible, Withdrawn or Invalid. Zero with Denied ends the session |

A sample of 1–131,008 bytes becomes the source's latest value. Identical samples refresh a two-second source deadline. A changed sample advances the ordinal. An in-flight revision remains pinned while newer publications replace one another. The next credit sees the latest eligible revision. Confirmation is scheduled after roughly 900 ms of unchanged state with credit. A reader withholding credit receives no new value. Revocation checks are independent of credit.

The server drains up to eight queued requests before scheduling a fragment. It checks termination first and rotates over a bounded round of ready IDs. A new arrival cannot continually extend the round. This is an opportunity per fragment, without a reserved bit rate. No preemption is possible once data is queued in the writer or TCP. The lab shapes framed requests and responses with a separate serialization budget in each direction on one pool. TLS and admission bypass shaping. Distinct pools have independent budgets.

The viewer reassembles one value for each watch and dispatches an opaque wake with a local generation and registration. A terminal replaces unread data. The application accepts bytes and only then returns credit. Keep callbacks short. Withholding credit models a slow reader without blocking Lua. A synchronous callback that blocks the event loop can still freeze all panels.

### Failure and time

- A data lease runs from the request for up to five seconds and is clipped by both deadlines. For a renewal to extend the native deadline, the worker must process the reader’s acknowledgement before the previous lease expires. Waiting four seconds to return credit can leave only one second to receive, accept and acknowledge the next response. `net.now()` is elapsed milliseconds, including sleep on supported targets. Never compare these absolute deadlines between machines. Use `reader.check()` before returning values and feed the helper clock events. A stopped UI can leave old pixels visible.
- A terminal denial, withdrawal, incompatible scope or invalid data stops that reader. Invalid framing or reused stream IDs can end the whole connection. A lost socket or lease expiry can trigger retry starting at 750 ms plus 0–250 ms jitter, with capped exponential backoff. The client uses five seconds without progress as a threshold for retiring an active connection. Waiting for queue space or a turn on the worker can delay teardown. One active sibling can keep it alive while another expires. An idle pool can close sooner. Opening at that boundary can cost a retry.
- The reader gets a fresh registration and snapshot after reconnect. Lost terminal records may lead to another admission attempt. A denial can overtake unscheduled data. Ending a session queues one connection-wide denial and allows a one-second drain after enqueue. Neither delivery time nor remote erasure is guaranteed. Data already copied by trusted code stays outside the transport's control.
- Each multiplexed listener permits up to eight concurrent TLS handlers, including handshakes, with up to 64 active watches per connection. The separate KW02 comparison listener allows 32 simultaneous handlers across its data and control sockets. Transport channels are bounded per connection. The separate app dispatch queue has no overall bound on wakes across registration churn. Memory still grows with viewers, queued frames and retained revisions. These caps are not process-wide quotas. Overload can prevent large values from completing before their leases expire.

## Extend deliberately

A new payload meaning can use a new versioned meaning label with its own locally installed decoder. Keep old readers on explicitly compatible meanings. A change to framing, required authorization, credit or admission requires an explicitly selected new protocol profile. There is no feature-discovery or automatic downgrade mechanism here. Keep app policy out of the transport and test two unrelated payloads before promoting any shared schema.

For a broader release, resolve enrollment and credential renewal across processes, clock-independent deadlines, isolation of slow callbacks, overload admission and transport loss. Set budgets for frame/input latency and resource use under hostile or faulty peers before considering any public listener. The current preview establishes none of those guarantees.
