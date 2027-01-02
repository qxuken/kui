# Authenticated document sessions

This private LAN prototype connects an installed native viewer to one trusted app on another machine. The server runs the app. The viewer receives declarative DOC1 controls and sends actions. No Lua travels with the document. Both endpoints must run compatible builds. Use disposable data.

For a trusted app reached through an Internet hostname, see the separate [public guest gateway](public-documents.md). The private enrollment, DNS and device rules on this page do not change.

## Release boundary

The packaged runner includes the experimental session transport. Use it only with trusted private hosts, trusted links and matching builds. A public website, arbitrary third-party app, shared tenant or hostile endpoint is outside this prototype. The shop, identity adapter, development providers, demo accounts and simulated links are separate fixtures. Desktop never installs them for a user. Running the original bare loopback commands does not enable authentication.

| Compatibility boundary | Behavior |
|---|---|
| Transport | A private peer must select `kui-document/1-mtls`. A guest document uses `kui-visitor/1`. An optional asset-only socket uses `kui-bulk/1`. A different TLS protocol or principal cannot start a document. No plaintext retry. |
| Document | The stream requires `KUI-DOC1`. An unknown preface closes the stream. The first request fixes the codec for this connection. Use matching builds because there is no general schema negotiation. |
| Interaction | A matching viewer ignores unknown method versions and offers recognized alternatives. If none is usable, cancel the request. A viewer that predates the panel cannot complete the generic flow. Explicit operator requests on delegated hosts offer only their configured browser route. |
| Liveness | When waiting for an echo, native sign-in and document commands pause together. A delayed browser launch is discarded. An already dispatched browser may still complete through its separate connection. |

## Try it

The desktop release build enables `document-sessions` on macOS, Linux and Windows. Install a [matching desktop package](releasing.md) for browser links. A source checkout can run the same UI from the CLI. The following shell commands and the Python exercise assume macOS or Linux. Use matching runner versions on both ends.

```sh
cargo build --release --locked --target-dir target -p kui-cli --features document-sessions
export PATH="$PWD/target/release:$PATH"
```

### Guest shop and checkout

You can open Port Roast, pick quantities and review a server quote without an account. Sign-in adds permission for that quote to the current visit. Placing the demo order requires a separate click. No payment, shipping or customer data is involved.

```sh
python3 -B experiments/watch-fleet/documents.py --shop --desktop --demo-device
```

1. Select **Browse as guest**, change a quantity and choose **Review order**. F3 changes the link profile. F4 cuts the document connection. Wait for a saved change before testing recovery.
2. Choose **Sign in**, then **Use this device as Viewer**. Verify the signed-in account, quote and total in the shop. Only **Place demo order** creates a purchase.
3. Sign out. The visitor can still see the basket and the fact that the order was saved. Sign back in with the original account to see the receipt. **Order again** returns to the basket with the same quantities. **Review order** creates a new quote that requires fresh approval.

The optional `--demo-device` provisions a temporary test account outside the visitor session before launch. To start with no device, omit that flag. Ask the operator to approve the displayed request or add `--invite-out /private/path/Viewer.kui-invite` with a fresh writable destination. In Desktop, choose this file and select **Enroll device** while the viewer stays open. The viewer checks local enrollment before offering device approval. Cancel and retry sign-in if the offer has not refreshed. Closing the trial Desktop removes its private session directory. Remove any external invitation yourself.

For the installed app, run `python3 -B experiments/watch-fleet/documents.py --shop --browser` and open the printed HTTP address. This page contains only a public link. The installed app uses its regular session store. For a persistent server on a private LAN, use the following setup with your own address, an app-private database path and an optional DNS name that resolves to that address.

```sh
kui session init store
kui session host store addons/kit/samples/shop 192.168.1.20:43979 --visitors Alice Bob
kui session link store shop.lan
kui serve addons/kit/samples/shop --mode document --session store -- --visitors --db "$HOME/visitors.sqlite"
```

The first `--visitors` selects the host policy. The second selects the shop's visitor ledger. Share the entire printed `kui://shop.lan:43979#sha256=…` link through a trusted channel. The 64 lowercase hex characters pin the server certificate. Anyone can copy the link and start a separate visit. Someone who substitutes the whole link can choose another server. Keep the pin in the URL and never put an invitation or sign-in request code there.

**Operator approval.** A trusted operator verifies the person and intended account independently. On the host run `kui session approve store CODE Alice` for a request the visitor initiated with **Sign in**. The code locates a request. It cannot establish who is asking. This path requires access to the host identity and deliberately delegates account selection to the operator. It is suitable for a supervised demo.

**Device approval.** Issue `kui session invite store Alice "$HOME/Alice.kui-invite" --host shop.lan` on the host. Transfer the private file to Alice separately as described below. The device can enroll before or during the visit. Use the full pinned link for both commands on Alice's machine. Replace CODE with the viewer's request.

```sh
kui session enroll "$SHOP_URL" "$HOME/Alice.kui-invite"
kui session approve "$SHOP_URL" CODE
```

Use `kui session approve "$SHOP_URL" CODE 2` to simulate the poor link on the device approval request and response. F3 controls the viewer connection independently. Desktop's separate approval process uses its ordinary network connection.

A device can approve only its own visitor request as its enrolled account. A request and its resulting approval each last up to five minutes on the server clock. Editing the basket cancels approval. The server checks revocation again on each action. A restart discards outstanding requests and approvals. The saved basket, quote, device registration and committed order survive. Reopen the same link from the same session store and reauthorize as needed. A different pin, hostname, port or store starts a separate visit. There is no account-wide basket merge or recovery of a lost visitor key.

### Where authentication belongs

Guest sessions separate admission, proof and authorization.

- **Admission** selects the visitor or private listener. A guest sends `KUI-PUB1` and receives a two-byte big-endian length and at most 2048 public certificate bytes. The native client compares the certificate digest to the link, connects with pinned TLS 1.3 and ALPN `kui-visitor/1`, then presents a random 32-byte secret from its private `.visitors` directory. A stable pseudonym derived from it owns the action registry and basket. This is remembered, pseudonymous browsing. Treat the secret like a persistent cookie. No account certificate is sent on this connection. Private servers reject the visitor route.
- **Guest startup** can send `KUI-DOC1` and a read-only JSON `Join` for that exact pseudonym alongside the visitor secret after TLS. The server still checks admission before handling the join. The client requires the 24-byte principal binding before consuming frames or sending actions. Private clients and collection resumes keep their existing ordering. See the [public trial](public-documents.md) for TLS ticket lifetime and measurements.
- **Proof** runs separately from DOC1. The shop's `session_update(context, message)` returns `{interaction="sign-in", scope=operation_id}` or `{method="cancel"}`. The native viewer renders host offers and checks available local methods. The older explicit `operator/1` and `enrolled-device/1` requests remain supported. Operator and enrolled-device approvals use a fresh mutually authenticated TLS connection with ALPN `kui-approval/1`. The record is a 12-byte ASCII hex code, 24-byte zero-padded account and 32-byte visitor credential (zero field for the host operator). The server checks the exact peer certificate, method, account and live request, derives the visitor from the device credential and returns a single byte indicating success or refusal. Credentials stay in native code. DOC1 carries the request ID and method offers.
- **Authorization** belongs to the app. The native host supplies `visitor`, `can_sign_in`, `methods`, `busy` and optional `pending` or `grant` to `session_view(context)` and the update callback. The grant names the account, method, scope and a request correlation value. The shop binds scope to an immutable quote and checks the current grant and action template at confirmation. It inserts a snapshot under a unique operation ID in one SQLite transaction. It never accepts a client-supplied account. A grant authorizes no other quote.

This is a small negotiation between host and viewer. The viewer has no checkout knowledge. The two built-ins still share one approval protocol. The [browser sign-in experiment](document-auth-pipe.md) replaces the operator with a pinned adapter. It verifies an external OIDC identity and presents a one-use ticket and subject. The host owns account mapping and binds the requested scope. For `browser/2`, the native viewer opens the system browser after an explicit gesture. The adapter exchanges a single-use launch handle with the pinned server. No launcher or manual code entry is required. This keeps identity assertions out of ordinary writable data pipes. There is no downloadable provider or generic on-wire mechanism negotiation.

**Limits.** At most eight active visitors, 16 cached projections, 64 active requests or grants and 256 persistent baskets. New visitors see a capacity message when the basket store fills. Starting over reuses a row. There is no automatic eviction of saved baskets or purchase history. The host checks for changed authorization about every 150 ms and on actions. It also refreshes on parent document revisions. Server-side SQLite commits run synchronously and can hold up other visitors. The visitor ledger uses WAL and full synchronization. It has no rollback witness, external payment deduplication or durable client outbox. A disconnected viewer can retain already delivered content. Keep this prototype on a trusted LAN.

### First private connection in Desktop

For a disposable chat server on this computer run the following command from the checkout.

```sh
python3 -B experiments/watch-fleet/documents.py --direct --desktop
```

The harness opens Desktop with the address filled in and prints the path to a temporary invitation. Select **Choose invitation…**, pick that file, then **Enroll and connect**. On macOS press Command-Shift-G in the picker to paste the path. Closing Desktop ends the trial and removes the temporary profiles. For a file outside the temporary directory, add `--invite-out "$HOME/Downloads/Trial.kui-invite"`. Use a new filename and delete this copy yourself.

### On separate machines

Choose a private IPv4 address and an available port on the server. Replace `192.168.1.20:43965` on both ends. For a single machine use `127.0.0.1:43965`. On the server reserve a slot for each person and issue Alice an invitation.

```sh
kui session init chat-host
kui session host chat-host addons/kit/samples/chat 192.168.1.20:43965 --shared Alice Bob
kui session invite chat-host Alice "$HOME/Alice.kui-invite"
kui serve addons/kit/samples/chat --mode document --session chat-host
```

Transfer the **private invitation** to Alice through a confidential, authenticated channel such as an existing SSH connection with verified host keys. Anyone with the file can claim the slot first. Verify the sender and the intended server independently. A malicious invitation can identify a different server as trusted. Keep invitations out of source control, logs and URLs. Delete both copies after successful enrollment.

On Alice's machine run `kui desktop kui://192.168.1.20:43965` or enter that address in **Document URL**. Opening the form only fills the field. Choose Alice's invitation and approve enrollment as above. Desktop generates and stores a local device key and starts a separate viewer when enrollment succeeds. Next time, enter the same address and press **Connect**. F3 cycles link profiles and F4 cuts the socket. The field keeps no browsing history.

Equivalent terminal commands on Alice's machine are

```sh
kui session enroll kui://192.168.1.20:43965 "$HOME/Alice.kui-invite"
kui connect kui://192.168.1.20:43965
```

An optional trailing `0`, `1` or `2` on the enrollment command selects the simulated link for pairing only. The first claim must arrive within 15 minutes of issue by the server clock. If the response is lost, retry with the same file and device store. The server can confirm that exact committed binding even after expiry. For an unused slot, issuing a fresh invitation to a new file invalidates the earlier one. Issue Bob's file independently while the server runs. Use `kui session revoke chat-host Alice` to cancel an invitation or revoke the enrolled device. A used slot cannot be reassigned in place.

### Browser links and DNS

Keep the server listener on a numeric address. Arrange DNS so the client can resolve a name such as `chat.lan` to that server. On the host from the previous example, issue a name-bound invitation for the unused Bob slot.

```sh
kui session invite chat-host Bob "$HOME/Bob.kui-invite" --host chat.lan
```

Give Bob the private file separately. Publish only the ordinary address in the page.

```html
<a href="kui://chat.lan:43965">Open chat in Kui Desktop</a>
```

1. Click the link and allow the browser to open Kui Desktop. Check the prefilled address. The link itself does no DNS lookup or document dial in Kui.
2. Select the administrator's file and press **Enroll and connect**. If the OS asks for local network access, the connection needs it. If the first attempt fails, check DNS and permissions, then retry with the same file.
3. Close the viewer and click the same link again. Press **Connect**. Keep the device store intact. No invitation is needed again.

An invitation is a short-lived, single-device credential. The host operator is responsible for verifying the recipient and delivering it. A team could offer it as a private download after sign-in to an existing authenticated portal. Kui has no such portal, automatic email delivery, password login or public sign-up service. For anonymous browsing use the [guest shop](#guest-shop-and-checkout).

The harness can serve a local test page with a single public link. It never serves the invitation or any other file.

```sh
python3 -B experiments/watch-fleet/documents.py --direct --dns localhost --browser
```

Use the printed HTTP URL and file path. Stop the harness with Ctrl-C. Unlike `--desktop`, a browser opens the installed app with its regular device store. The temporary server goes away while the saved binding remains. Each local run uses an ephemeral port. Reusing the same endpoint with a new server key will fail closed.

| System | Desktop registration |
|---|---|
| macOS arm64 | `CFBundleURLTypes` in Kui.app. AppKit queues cold and warm opens for the Desktop form. A trace already in use stays open. |
| Linux x64 and arm64 | A separate hidden `x-scheme-handler/kui` entry passes `--open-url %u`. The visible entry continues to use `%f` for files. |
| Windows x64 | The per-user NSIS installer adds a URL ProgID and application capabilities. It registers the scheme command when unclaimed and preserves a different selected handler. |

These registrations belong to Kui Desktop. Packaged user apps and CLI-only installs do not register the scheme. Browser and OS handler choices still apply. Only server addresses with ports are eligible for external activation. Saved aliases remain available in the app and CLI.

### Alternative manual certificate exchange

Use fresh profile names if you already ran the invitation example. Names on the two machines are independent.

1. On the server run `kui session init chat-host`. On the client run `kui session init studio`. Each prints the path of its public `cert.der`.
2. Exchange **only those two public certificates** through an independently authenticated channel such as an existing SSH connection with verified host keys. Save the client certificate as `alice.der` on the server and the server certificate as `server.der` on the client. Verify the intended person and app before enrolling. Keep each `key.der` on the machine that created it.
3. On the server, from the checkout root, run the following commands.

```sh
kui session host chat-host addons/kit/samples/chat 192.168.1.20:43965 --shared Alice=alice.der
kui serve addons/kit/samples/chat --mode document --session chat-host
```

4. On the client, run these commands.

```sh
kui session trust studio 192.168.1.20:43965 Alice server.der
kui connect kui://studio --latency 100 --jitter 35 --kbps 256
```

Alternatively run `kui desktop`, enter `kui://studio` in **Document URL**, then press Enter or select **Connect**. F3 cycles link profiles and F4 cuts the socket. The title shows the local profile and actor. The launcher opens a separate viewer. The field does not save a history.

To add Bob, generate a separate device identity and include `Bob=bob.der` when first configuring the host. For an ordinary single-user document such as Preferences, omit `--shared` and enroll exactly one owner. Use a dedicated app directory, account and app data. An enrolled client can operate every action exposed to that actor. The sample chat lets either writer edit any message with the matching revision.

Revoke Alice on the server with `kui session revoke chat-host Alice`. This records a persistent local marker. Live delivery stops, and subsequent dials by that enrolled certificate receive a denial. The viewer can retain what it already received. Restoring access requires fresh provisioning on both ends. Stopping the server stops all connections.

## Resuming a guest view

The JSON guest viewer keeps the last applied authoritative tree visible during a cut. Native controls use the offline state, including draft handling and the existing connection notice. Local presentation and edits are reapplied over the authoritative tree. They never become a patch base. This cache lives in one viewer process. A new viewer starts with a full document.

### Wire contract

A personal snapshot can carry a positive `revision`. Its `session` is a random 64-bit epoch for this cached visitor projection. Treat both numbers as unsigned 64-bit integers. A reconnecting viewer can include the pair in its ordinary batched join.

```json
{"Join":{"client":"example","cursor":[93571,7]}}
```

The cursor is a hint. Native admission selects the visitor and verifies the principal as usual. The host checks the current grant and renders the current projection before choosing the first response. Only the matching visitor's own cache is eligible. A cursor cannot select a different projection or authorize an action. Each socket still starts at frame ID 1 and action acknowledgement 0. The guest cannot invoke controls before publication.

| First response | Meaning |
|---|---|
| Ordinary root | Replace the cached base. This also works with older peers. |
| `{"from":7,"change":null}` | The authoritative tree is unchanged. The returned revision must be 7. |
| `{"from":7,"change":{"Properties":{"value":"3"}}}` | Apply the edit to revision 7. The returned revision must be newer. |

These examples show the snapshot's `root` field. The decoder accepts a retained edit only on the first frame for the exact requested epoch and revision. It reconstructs the authoritative tree on the link thread, checks the expansion budget and uses it as the base for ordinary socket-local deltas. The viewer then remounts controls and reconciles drafts. A failed dial preserves the cursor. If an admitted connection fails before applying its first view, the next attempt asks for a full root. This prevents a bad patch from causing an endless sequence of cursor retries.

### Retention and limits

- The host already caches 16 visitor projections. Each now keeps at most one displaced root as JSON, up to 256 KiB each or 4 MiB total retained payload. A change of native grant discards that history. Refreshing a changed root adds serialization on the host. A historical hit adds parsing and diff work. The bound excludes live trees, temporary encoding buffers and active sockets.
- A missing, stale, foreign or future cursor falls back to the current full root. So do eviction, restart, an oversized historical base and an edit that would replace the whole root. A nested edit can still cost more than a compressed full view. No history is fetched from the client.
- A restart or eviction changes the epoch, so drafts tied to the old projection are discarded with the existing warning. Unchanged and changed views in the same epoch retain compatible drafts. A conflicting authoritative value rejects the draft. Already displayed information can remain visible offline after revocation.
- This prototype targets the default JSON visitor path. Binary joins, private mTLS, workers and collection `Resume` keep their previous behavior. After reconciliation the viewer resends eligible draft values. It does not queue offline commands such as checkout. The cursor adds no round trip, persistent viewer cache or implicit receipt. TLS resumption and view resumption are independent.

See the [public measurements](public-documents.md#document-resumption) for bytes, timing and reproduction steps.

The [shared guest connection experiment](document-origin.md) adds independent cursors for concurrent views and latest-value subscriptions.


## Private session contract and boundaries

- `kui://HOST:PORT` accepts a private or loopback IPv4 address or ASCII DNS labels, a nonzero decimal port and an optional terminating slash. No public IP, IPv6, credentials, extra path, query or fragment on a private link. LAN guest links permit only the fingerprint fragment described above. Hostnames are lowercase in storage. Numeric and named endpoints have separate bindings.
- Each named dial uses the system resolver off the GUI thread. At most four OS lookups per process can be outstanding. Only IPv4 answers in the invitation's network class (loopback or private LAN) qualify. Prefer the original address when present, otherwise try the first eligible address. Connect to the checked address and verify the enrolled certificate. A changed DNS answer cannot authorize a new server key. There is no failover across all returned addresses within a single dial.
- The address alone grants nothing. One actor and one server pin can be saved per endpoint in the session root's `.addresses` directory. Enrollment refuses to overwrite a different binding. Use a separate session root and fresh provisioning to change identities. There is no automatic key rotation.
- A version 1 JSON invitation contains the address, actor, server certificate and 32 random bytes. Version 2 adds a required canonical DNS hostname. An IP invitation cannot enroll a DNS name or vice versa. The server ticket stores a SHA-256 digest of the token, expiration and eventual client certificate. Hosts with invitation slots accept a separate server-authenticated TLS 1.3 handshake on the document port with the sole offered ALPN `kui-document-enroll/1`. The client pins the invitation's server certificate. A two-byte big-endian length precedes a JSON claim with `actor`, `token` and public certificate `der` (16 KiB claim limit, 2048 bytes of DER). A one-byte 1 confirms registration and 0 indicates refusal. Errors can close the connection without a reply. At most four blocking registration jobs can run at once. The client saves its key before claiming and the server persists the binding before acknowledgment. This channel accepts no document actions. A fresh mutual TLS handshake proves possession of the enrolled key.
- The legacy `kui://studio` form names a local client profile under `$HOME/.config/kui/sessions` on Unix or `%LOCALAPPDATA%/Kui/sessions` on Windows. An absolute `KUI_SESSION_DIR` overrides either location. Windows protects private keys with per-user DPAPI and flushes files without the Unix directory sync guarantee. Use a private directory on all platforms. Names match `[a-z][a-z0-9-]{0,47}`. Profiles are create-once and pin one role. Use a new profile and new pins to replace one. The runner checks the canonical server app directory before loading project code. This binds a location, not the contents of the app. Local app code runs with the user's permissions and must be trusted.
- The [watch implementation](watch-protocol.md) supplies the native identities, TLS configurations, client verifier, LAN address policy, exact certificate checks and server clock. Both peers use rustls with [TLS 1.3](https://www.rfc-editor.org/rfc/rfc8446.html), client certificates and the dedicated [ALPN](https://www.rfc-editor.org/rfc/rfc7301.html) identifier `kui-document/1-mtls`. The generated certificates use a fixed localhost name. The server identity comes from the enrolled leaf, independent of DNS. Private mTLS disables resumption and sends no tickets. Every new connection repeats admission.
- A watch grants read access to selected latest values. A document can issue ordered actions and receive revision-dependent patches. There is no shared live KM01 socket, automatic conversion of read grants, fleet registrar, lease renewal service or registry rollback protection here. Both enrollment paths trust the local profile store. Restoring old files can restore revoked access. Keep profile directories private. Credentials remain valid until revocation or certificate expiry. No password login or OS keychain integration.
- The server matches the exact client certificate to an actor of 1–24 ASCII letters, digits, underscores or hyphens. Actor names are case-sensitive. It sends 24 bytes containing the actor padded with zero bytes, or all zero bytes to reject a revoked certificate. The private client verifies the binding before writing `KUI-DOC1`. The first request must be Join or Resume for that actor. Anonymous attachment and legacy witness requests are rejected. Subsequent messages use existing DOC1 framing, action validation and credit. A private Unix socket pair or a bounded Windows in-process duplex pipe joins the async TLS pump to the blocking reader and writer.
- Limits are 16 concurrent accepted transports including handshakes, five seconds for setup, at most eight shared actors and one primary document connection per actor. A visitor origin can also have one [asset-only connection](split-transfers.md), limited to two across the host. A busy actor may have to wait for its old socket to time out. A regular connection lasts at most 15 minutes of server elapsed time under normal scheduling, then the viewer reconnects. The opt-in [guest workspace](document-workspace.md) can renew a live admission in place. A live viewer sends a probe each second. The server closes a silent attached session after eight seconds without a probe. The viewer warns after two seconds without progress and retries after 30 seconds plus simulated propagation margin. Slow links can still time out. The server samples revocation markers every 200 ms and the transport checks the grant independently of UI progress. A cutoff cannot retract buffered bytes or cancel an already executing app operation.
- A bare address without the scheme, such as `kui connect 127.0.0.1:43965`, still selects the unencrypted loopback demo. Neither URL form falls back to plaintext. Quads, installed guests, durable viewer outboxes, downloaded resource options, UDP adapters and demo history relays are outside this profile. Reconnect preserves the running app and its own receipts. Restarting the volatile chat sample resets its data. Persistent enrollment alone gives no persistence or exactly-once guarantees for app writes.
- This trial assumes trusted endpoints and matching applications. It does not establish safe execution of arbitrary internet documents. Before public deployment address credential lifecycle and recovery, per-app authorization, isolation of stored state, hostile-input and load budgets, user consent, version negotiation and a supported distribution path.

## Reproduce the measurements

Build the runner as above and run the loopback exercise. Omit `--viewer` on machines without a display.

```sh
cargo build --release --locked --target-dir target -p kui-watch-fleet
python3 -B experiments/watch-fleet/documents.py --direct --viewer
```

The three-machine exercise uses the [watch lab](../experiments/watch-fleet/README.md) SSH aliases. It expects a matching Linux runner at `target/x86_64-unknown-linux-gnu/release/kui`, plus the two architecture-specific musl fleet binaries under `target`. Build on the target or use a matching Linux sysroot. The server needs the runner's Linux runtime libraries. Use `--server-lib-dir` for a private library directory on the server if necessary. The harness uses temporary directories, copies the chat sample and binaries, transfers private invitations over the lab control channel, and stops the processes on completion.

```sh
python3 -B experiments/watch-fleet/documents.py --direct --ssh-config /path/to/ssh.conf --ip 192.168.1.20 --samples 5 --viewer
```

The release trials used an x86-64 Ubuntu VM as the real Kui server, a macOS client and an arm64 Ubuntu VM client on the Mac. Those are three OS instances on two physical machines. A separate native viewer on the Mac joined, cut the connection and rejoined using the binary codec. The two timed clients used JSON and zlib without rendering. Each table reports one run, pooling five paired joins for ten observations per column. Each pair starts from the coordinator, with SSH process startup outside the measurements. Overlap varies. These are small-sample medians in milliseconds.

### Visitor shop run

Build the same runner and fleet binaries. Run `python3 -B experiments/watch-fleet/documents.py --shop --samples 5` locally. On the three OS instances above use the following command, substituting your server's DNS name and address. Use `--server-lib-dir` if necessary.

```sh
python3 -B experiments/watch-fleet/documents.py --shop --ssh-config /path/to/ssh.conf --ip 192.168.1.20 --dns shop.lan --bob-ip --samples 5
```

[The driver](../experiments/watch-fleet/shop.py) selects controls from the received document and applies patches. The Rust probe has no shop logic. The Mac used multicast DNS. Bob used numeric IPv4. The following medians pool ten observations per profile. First document includes the dial and admission. Edit includes the initial Applied, quantity change, durable save and decoded response. Neither measures painting or local prediction.

| Added one-way delay and throughput | First document (ms) | Cart edit (ms) |
|---|---:|---:|
| None | 63.62 | 281.21 |
| 40 ± 10 ms, 5 Mbps | 132.20 | 353.30 |
| 100 ± 35 ms, 256 kbps | 317.54 | 533.44 |

A poor-link device approval took 414 ms from starting the approval command until the coordinator saw the updated document. In a follow-up run the device option appeared on the open anonymous quote when enrollment finished. Approval took 447 ms. This includes process startup and sequential probe handling. Pairing, device proof and document payloads were shaped. DNS, transport setup, TLS and the operator control channel ran on the real LAN. A separate native binary viewer received a 3,095-byte initial document and rejoined after a 500 ms simulated cut before enrolling.

Storage was a source of variation. An earlier rollback-journal run measured 376, 720 and 576 ms per edit. The first WAL run measured 136, 306 and 588 ms with the same three profiles. Both used full synchronization. These short sequential trials include other machine load and concurrent visitors. They do not isolate storage cost or demonstrate a reliable poor-link speedup. A useful next experiment would move durable writes off the UI thread and report commit time separately.

The exercise checked separate remembered baskets, cancellation, sign-out, wrong-account receipt hiding, wrong visitor and method refusal, mismatched invitation pin, and one purchase per account. Bob dropped the final Applied **after receiving the receipt**, rejoined and replayed a stale control. Alice placed an order via device proof, requested a second quote and lost confirmation rights on revocation. After restarting the server, Bob had to reauthorize to see the original receipt. SQLite still contained exactly two purchases. The runner did not simulate a power failure or a payment processor.

Review covered identity and consent, checkout reliability and protocol composition. It led to checking the visitor secret on device approval, removing account-wide purchase counts, separating enrollment from opening a viewer, pruning unavailable offers and handling capacity without detaching. Versioned methods currently originate at the host. Account eligibility on a specific device is established only when its proof succeeds.

### Browser and DNS run

To repeat, add `--dns chat.lan` to the three-machine command and supply a name that resolves to your server. Add `--bob-ip` if the second guest has isolated name resolution. The example below uses synthetic application delay and bandwidth settings. The harness does not impose delay or packet loss on DNS, TCP or TLS.

| Added one-way delay and throughput | Dial through admission (ms) | First decoded document (ms) | Watch response (ms) |
|---|---:|---:|---:|
| None | 20.39 | 33.56 | 9.71 |
| 40 ± 10 ms, 5 Mbps | 19.10 | 131.79 | 97.30 |
| 100 ± 35 ms, 256 kbps | 33.04 | 454.38 | 266.92 |

The Mac probe and native viewer used a local multicast DNS name for the x64 Ubuntu host. Bob's arm64 guest could not resolve that announcement and used its numeric address. The table pools the probes and cannot isolate DNS overhead. One profile-2 enrollment took 550 ms on Alice and 546 ms on Bob. The native viewer rejoined after a simulated cut. The probes checked receipt isolation, a server restart, silent expiry and independent revocation. Alice observed revocation after 0.497 s including command transport and scheduling. Bob completed 20 echoes and rejoined.

A separate Safari trial used a locally signed preview with a distinct bundle ID to avoid replacing the installed app. The browser prompted for a launch and the new window showed the expected DNS address. The first GUI enrollment attempt failed after creating a key. The error was generic and the cause remains unknown. A retry with the same file succeeded. A second click replaced an edited field in the open launcher. After terminating the viewer, the same link and **Connect** established a new connection with no invitation. This trial used the real LAN without application shaping.

### Earlier direct addresses and invitations


| Added one-way delay and throughput | TCP through authenticated admission | Start through decoded first chat document | Watch action through decoded response |
|---|---:|---:|---:|
| None | 18.09 | 37.58 | 9.86 |
| 40 ± 10 ms, 5 Mbps | 73.14 | 186.82 | 94.96 |
| 100 ± 35 ms, 256 kbps | 15.40 | 416.13 | 266.71 |

The table starts with enrolled devices. On profile 2, one initial enrollment per platform took 2112 ms on macOS and 1091 ms on arm64 Ubuntu, including local identity creation, storage and the pairing exchange. The simulator shaped the claim and response. The invitation transfer and user interaction were outside the measurement. Alice recovered her receipt after reconnect and Bob could not retrieve it. Enrollment survived a server restart while chat state reset. A silent viewer expired. Alice observed revocation after 1.891 s including SSH and scheduling, then failed to reconnect. Bob completed 20 echoes and rejoined. A shorter repeat with server lifetime tied to the SSH control pipe also passed and measured 1.348 s for revocation.

### Earlier manual pairing runs

Omit `--direct` to run the original certificate exchange. These timings illustrate run-to-run variation. Both modes use the same document handshake once paired.

| Added one-way delay and throughput | TCP through authenticated admission | Start through decoded first chat document | Watch action through decoded response |
|---|---:|---:|---:|
| None | 41.72 | 58.78 | 12.24 |
| 40 ± 10 ms, 5 Mbps | 27.75 | 166.74 | 102.35 |
| 100 ± 35 ms, 256 kbps | 25.40 | 440.00 | 275.35 |

In the first run, poor-link first document and action medians were 425 and 266 ms. Admission includes the host polling for a new peer. Expect variation from scheduler load and the host waiting up to 40 ms between turns with no peers.

For these private mTLS measurements the simulator shapes ordered application records after admission. The guest benchmark also shapes the batched join during admission. It adds no loss, bandwidth limit or latency to TCP setup or the TLS handshake. Action timing starts after acknowledging the initial document. Results exclude painting, keyboard latency and process startup. The probe serializes completed exchanges. These numbers cannot predict internet handshake latency or establish TLS overhead relative to plaintext.

Alice wrote an edit, disconnected and recovered its receipt. Bob could not retrieve Alice's receipt. Both profiles worked after restarting the server with empty chat state. A silent client expired. During two active probe streams Alice's client detected revocation within 0.74 seconds of starting the remote command on the final run, including SSH and probe scheduling. A fresh dial returned denial. The earlier run took 1.27 seconds and did not shape the downlink of the small probe echoes. Bob completed all 20 echoes and rejoined. The initial attempt with the Mac as listener timed out. No firewall changes were made.

## Review and verification

Three reviewers examined the implementation and rechecked changes in their area.

| Review focus | Change and evidence |
|---|---|
| Identity and authority | The host prepares the canonical app path and validated profile before app startup, then starts the listener after environment setup. The TLS pump checks grant expiry and revocation even if the app stalls. An independent rustls test exercises mismatched Join and Resume, anonymous attachment, correct binding, active revocation and denial on redial. Legacy history signals are excluded on this route. |
| Transport and performance | Cancellation stops blocked pumps and simulated writer waits. The server handles silent clients and the viewer checks echoes. A second review found that echoes behind a large document could overflow the pending queue before timeout. They now have their own bounded allowance. A timing test covers the 600 KiB case and the viewer silence threshold. The VM run exercised actual server-side silence expiry. |
| Desktop and developer experience | The launcher originally gated the field on a private watch API that the inspector never installs. The runner now supplies a distinct startup argument. A release screenshot verified the form. A Kit test types a URL, presses Enter, checks the child arguments and verifies sanitized errors. The test mocks the child process. Separate release viewer trials verified chat on the LAN and single-owner Preferences over loopback. |

The reviewers reported no remaining material findings in those rechecks. The trials do not cover an internet deployment, a full 15-minute connection rollover, crash recovery of enrollment files or a full viewer-side network black hole. The setup is a prototype, without an independent security audit.

### Invitation review and recheck

| Reviewer hat | Change and evidence |
|---|---|
| Admission and durability | Same-device retry survives a lost confirmation across restart and expiry. Tests also cover an expired unused slot, a different device, reissue and revocation. Pending device directories are synced before claiming. |
| Platform and lifecycle | Server startup serializes registry loading with updates, registration work retains its permit through cancellation, and file handling rejects nonregular inputs. Checked the installer entry points and repeated the VM trial. |
| Onboarding and consent | Added private IPv4 validation, file filtering and explicit approval. Exercised the real picker and approval in a staged macOS Desktop build against a disposable loopback host. The LAN trial separately exercised the native viewer and command-line enrollment. |

All three reviewers rechecked the changes. The lost-confirmation test reconstructs the missing local profile with the original key retained. It does not simulate a power cut. The enrollment tests do not establish recovery after local key loss, server rollback or a compromised invitation channel.

### Scheme registration review

| Reviewer hat | Resolution and evidence |
|---|---|
| Desktop lifecycle and packaging | The release build enables document support independently of the private watch API. Packaging rejects an unsupported runner. Native URL entry is separate from file handling. Tested Safari cold and warm launches, Linux GIO argument dispatch to a test executable and real Linux x64 tarball installation and removal. |
| DNS and consent | The invitation and saved identity bind a canonical name and port. Lookup is bounded and repeated. Tests exercise rejected authorities, DNS filtering, mismatched invitations, clearing stale file selection and equivalent URL spellings. |
| Windows portability | Implemented a private duplex bridge, user-scoped key storage and dedicated registration lock. Cross-checked the Windows build and test targets and compiled the NSIS script with placeholder payloads. Release CI now runs enrollment and installer checks on Windows. No live Windows browser, DPAPI or Windows installer execution was available in this lab. |

The reviewers rechecked the changes and reported no remaining material issues in their areas. Linux arm64 ran the probe. Its graphical desktop and browser were not exercised. The Mac trial preceded the improved enrollment error copy and local network usage description.
