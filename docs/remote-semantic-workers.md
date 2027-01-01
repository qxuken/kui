# Folio in a worker

This describes the earlier ABI 2 experiment. The launcher now defaults to the [shared document experiment](remote-folio-document.md).

**Decision for the next prototype.** Keep the native text buffer, selection, focus, scrolling and IME integration in the viewer. Let either a Lua or a Rust Wasm guest propose state changes behind the same interface. A slow guest can delay the word count, merge and outgoing writes. The next keystroke should still reach the native editor immediately.

## Run the pair

From the repository root, use a Rust toolchain with the wasm32-unknown-unknown target, Python 3 and OpenSSL. The launcher generates a fresh local certificate and ephemeral ports. No system trust, network settings or URL handlers change.

```sh
python3 scripts/folio.py --abi 2
```

Alice runs a standalone Lua worker. Bob runs a Rust Wasm worker inside the Fieldwork page. Both load the same [control tree](../examples/lua/folio/client/controls.json). Use `--runtime swap` to exchange them, `--runtime lua` or `--runtime wasm` to run matching workers, and `--only standalone` to run without a document server. Local storage defaults to `${CARGO_TARGET_DIR:-target}/folio-workers`, separate from the [previous in-process demo](remote-folio.md). Each user and pack digest has a separate draft. Switching runtimes or modifying a pack changes that digest. Use a fresh `--state PATH` for a new shared workspace.

1. Choose **Allow sync** in both windows. The speed button cycles the viewer's simulated link profiles. The initial profile is 350 ± 35 ms one way at 256 kbps.
2. Click **Worker** to delay every worker request by 120 ms. Type a paragraph. Text stays local while computed fields catch up. Click **Delay 120 ms** to restore normal speed.
3. Choose **Revoke sync** on Bob. Edit the same line differently on both sides. Restore access and choose **Keep both**. The app concatenates both complete notes. Edits on different fixed-position lines merge automatically.
4. **Cut 12s** simulates an editor connection failure. **Ctrl+4** on Bob disconnects the enclosing page independently. Revoke disables automatic reconnect and invalidates outstanding effects. A write already received by the server can still commit.

In the release trial Bob disconnected at revision 1. Alice committed revision 2. After regrant, the delayed Wasm guest exposed three native resolution buttons. Both clients reached revision 3 with both drafts while the surrounding page was offline. The page subsequently reattached.

## The local contract

- The viewer reads a limited data-only template from the installed archive. Its renderer accepts columns, rows, labels, spaces, scroll areas, buttons and one multiline field. No executable guest code is loaded in the viewer. Its own trusted Lua adapter still runs there.
- The [Lua guest](../examples/lua/folio/client/main.lua) and [Rust guest](../examples/wasm/folio/guest.rs) execute in separate child processes. Each implements the editor protocol, revision checks, debounce, conflict resolution and derived fields. No pack code travels over the network.
- A turn gets the last accepted checkpoint, volatile session state, current time, link flags, and any local edit, action or incoming record. Its proposed result contains a new checkpoint, volatile state, optional outgoing record, timer, action version and named string bindings. There is one in-flight turn. New input supersedes older proposals. The viewer retains the pending incoming record for replay and applies an effect only after checking the input generation and current grant.
- A background writer atomically replaces one recovery file containing the accepted checkpoint and any newer unprocessed local text. On reopen it replays the pending edit without restoring the network grant. The launcher supplies a private directory. The viewer reports when a save finishes. A crash before that point can still lose the latest edit.
- The [service adapter](../crates/kui-cli/src/remote/document/service.rs) isolates transport setup from ordered record delivery. Folio uses TCP with rustls, a per-launch local trust anchor and an IP subject alternative name. No fallback to cleartext. The viewer owns the socket. Only the Folio service uses this new adapter. The outer DOC1 demonstration is still a separate plain loopback connection. This is not an Internet deployment or an OS sandbox.

The current design trades some copying for a simple retry rule. Very large documents would need incremental text changes and checkpoint deltas. Continuous input faster than the worker can postpone proposal acceptance until a pause. An operation journal or independently versioned bindings should be evaluated before promising live synchronization under overload.

## Runtime policy and limits

Treat both languages as supported implementations of the same semantic contract. Negotiate ABI, supported controls, capabilities and budgets independently from runtime. Wasm support still requires the build feature. Its semantic module exports ABI 2, memory, inbox, outbox and tick, with no imports. The Lua worker receives a limited environment. Neither guest receives raw paths, network credentials or the parent connection.

Use capabilities for **additional resource budgets**. A pack could request a larger private store or sustained CPU while foregrounded. The viewer should return the granted budget, scope and expiry, and expose revocation. An unmetered product tier can remove a billing or soft usage limit. Keep hard allocation, queue and time bounds even there. These higher-budget grants are design proposals. This demo enforces fixed bounds, including a 500 ms worker watchdog, 512 KiB semantic input, 256 KiB checkpoint, 128 KiB local edit recovery and 60,000-byte shared text. The Lua heap limit is 24 MiB. Wasm linear memory is limited to 8 MiB and each semantic turn gets 40 million fuel units. They measure different resources.

## Addresses and transport

The following was a proposal for public addresses. The [implemented private LAN protocol](document-sessions.md) requires an explicit port and supports no resource path.

Use `kui://notes.example.org/workspaces/team` for an application entry point, with an explicit port override for development. Treat the origin as scheme, host and effective port. The path locates a resource within that origin. A link grants neither execution nor a service connection. The document service, guest pack publisher and sync service can be three different identities. Do not put bearer secrets in links.

For an initial public deployment I would try TLS on 443 with a dedicated, negotiated application protocol where the operator controls the listener. [RFC 7301](https://www.rfc-editor.org/rfc/rfc7301) describes the ALPN mechanism. Test proxy compatibility separately. Keep explicit ports for private deployments. Defer a dedicated port and OS registration. The [IANA URI scheme registry](https://www.iana.org/assignments/uri-schemes/uri-schemes.xhtml) had no Kui entry at review time. Review [RFC 7595](https://www.rfc-editor.org/rfc/rfc7595) before distributing links and [RFC 6335](https://www.rfc-editor.org/rfc/rfc6335) before requesting a port. The prototype does not implement URI resolution or ALPN negotiation.

## Measurements on the editor

```sh
export CARGO_TARGET_DIR="$PWD/target"
cargo build --locked --release -p kui-cli --features surface-wasm
python3 scripts/probe-folio.py
uv run scripts/bench-folio.py 3
```

The [protocol probe](../scripts/probe-folio.py) compared 25 proposals byte for byte across real worker pipes, covering lost acknowledgement, newer typing, stale write, conflict, Unicode and the 60,000-byte boundary. It also terminated each test viewer with an edit saved ahead of its delayed worker. Reopening recovered that edit into the native text control in both cases.

The [benchmark](../scripts/bench-folio.py) drives the actual Folio component at 60 Hz. It commits an initial 1,984-byte note, focuses the native multiline control and sends 90 mixed ASCII, accented and CJK inputs over three seconds. It checks the native text and viewer binding on every frame, then waits for the final 2,107-byte note, 343-word count and local save. Three alternating trials per runtime, each repeated with a 120 ms delay on the worker request path. All 1,080 edits appeared in the immediately following CPU frame. A separate interactive run exercised the two network connections. These timings exclude server, network, OS dispatch, GPU presentation and display scanout.

The figures below summarize the [12 raw trials](remote-folio-results.jsonl) as medians of each run's median / p95, in milliseconds, on macOS arm64. Input includes dispatch through the end of CPU frame construction, while frame time alone covers all 180 frames including those without an edit. The two columns overlap. IPC is elapsed time to a worker response, including scheduling, crossing both pipes and computing the proposal. The worker is not on the critical path to showing the edit.

| Runtime | Input to CPU frame | Frame work | Worker round trip | Input with 120 ms delay |
| --- | ---: | ---: | ---: | ---: |
| Lua | 0.354 / 0.526 | 0.266 / 0.500 | 0.146 / 1.478 | 0.278 / 0.464 |
| Rust Wasm | 0.366 / 0.570 | 0.285 / 0.470 | 0.143 / 2.297 | 0.290 / 0.478 |

| Runtime | Worker RSS | Viewer RSS | Worker CPU | Viewer CPU | Pack |
| --- | ---: | ---: | ---: | ---: | ---: |
| Lua | 8.16 MiB | 15.84 MiB | 0.261% | 5.437% | 2,511 B |
| Rust Wasm | 13.12 MiB | 15.91 MiB | 0.268% | 5.881% | 14,094 B |

CPU is the process user + system time as a percentage of one logical core during the trace, including instrumentation in the viewer. RSS is median resident memory sampled at 100 ms intervals. It includes shared mappings. The small differences in CPU and frame work do not justify choosing a runtime. Lua used about 5 MiB less worker memory and produced a smaller pack here.

With the worker delay, each three-second burst discarded 23 superseded proposals and accepted one final update. Less worker output explains some of the lower viewer cost. Delaying a worker does not make typing faster. The important property is that the text remained current throughout and both final drafts matched. In normal trials Lua accepted all 270 proposals and Wasm accepted 268, with no missing text in either case.
