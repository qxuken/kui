# Internet guest documents over HTTPS

This prototype connects Kui to a **trusted** app through an Internet hostname. Public guests can open the main document and the app’s exported secondary documents, subscriptions and named assets. The same site handles native browser launches and browser sign-in pages. **Every guest can read every entry in `session_assets`.** Keep private files out of that table and restrict document and subscription content to the current visitor’s permissions. Use disposable data. Treat the gateway, connector, identity adapter and DNS administrators as trusted operators.

## What crosses the network

1. The operator distributes a complete `kui://shop.example.org:443#wss=SHA256` link through a trusted channel. SHA256 is the 64 lowercase hex digits of the private Kui host's **public** certificate digest. The pin selects the app host. It grants no account rights. Someone who can replace the entire link can substitute a different site. The URL fills in Desktop's form. **Browse as guest** starts the connection.
2. For this link type the client accepts an ASCII DNS name on port 443. It resolves an absolute name off the UI thread, keeps up to three distinct public IPv4 answers and tries alternate addresses on TCP setup failure within the ten-second public client dial deadline. TLS 1.3 checks the DNS name against the compiled Web PKI roots. An HTTP/1.1 upgrade opens `wss://shop.example.org/kui/v1/SHA256`. No redirect, browser cookie, client certificate, raw TCP fallback or private DNS fallback is involved. Ordinary private and pinned LAN links retain their own resolver.
3. The gateway connects to its fixed backend and writes `KUI-PUB1` before forwarding binary WebSocket messages. The server sends its certificate. Kui checks the link pin, negotiates **another** TLS session and verifies the exact leaf and protocol before sending the visitor credential. The proxy sees the public pin, timing and ciphertext. It cannot route that stream to enrollment or the assertion protocol. Native guest TLS uses `kui-visitor/1` or `kui-browser/1`. The visitor store is separate from LAN visits and keyed by authority, transport and pin.
4. **Continue in browser** obtains a single-use launch handle over the native channel. Desktop opens the launch URL on the same HTTPS hostname. The browser visits the configured identity provider and returns to the gateway callback. The relying party exchanges the handle with the host over a separate pinned mutual TLS connection, runs authorization code with S256 PKCE, state, nonce and signed ID token checks, then asks for explicit consent. The host maps the exact issuer and subject to an allowed account. The app still checks the quote and authority when placing an order. See the [interaction contract](document-auth-pipe.md) for expiry, cancellation and revocation.

The browser flow is ordinary HTTPS. A TLS-terminating proxy can see browser URLs, codes, cookies and consent pages. Keep access logs, traces, analytics, caches and error reporting off sensitive paths. The inner document TLS does not protect browser traffic. Do not serve unrelated content, scripts or service workers on this origin.

## Run with a confidential OIDC provider

Use a dedicated test tenant with HTTPS discovery, an exact issuer, signed ID tokens, `client_secret_basic`, authorization code, PKCE S256 and scope `openid`. Register exactly `https://shop.example.org/callback` after replacing the example hostname. Use the subject for **this client**. Email, username and display name are not account identifiers. Keep the issuer's MFA, lifecycle and account recovery policies under the provider administrator's control.

The following example runs a single shop and adapter on a private Unix host. Use Node 24 and a matching [session-enabled runner](document-sessions.md#try-it). The scripts under `experiments/watch-fleet/oidc` are experimental. The production dependency set excludes the test provider and browser driver. Provision in a separate service directory with restrictive permissions.

```sh
umask 077
export HOST=shop.example.org
export KUI_SESSION_DIR="$HOME/kui-shop"
mkdir -m 700 "$KUI_SESSION_DIR"
npm ci --omit=dev --ignore-scripts --prefix experiments/watch-fleet/oidc
kui session init shop
kui session init adapter
```

Create `$KUI_SESSION_DIR/provider.json` privately with mode 0600. Supply real values through your secret management system. Never put the secret in a URL, shell argument, Git or a viewer profile.

```json
{
  "issuer": "https://identity.example.org/realms/store",
  "client_id": "registered-client",
  "client_secret": "replace-in-private-storage",
  "subject": "exact-provider-subject"
}
```

Use the [site helper](../experiments/watch-fleet/oidc/site.mjs) from the repository root. It reads both public certificates and the provider file, checks the adapter key, and creates a private `site/` directory. It refuses to overwrite a site. Run as the owner of the private directory. The generated policy maps this single subject to Viewer. The provider secret is in `provider.json` and `site/portal.json`. Keep both out of version control and backups without access controls.

```sh
node experiments/watch-fleet/oidc/site.mjs setup "$HOST"
node experiments/watch-fleet/oidc/site.mjs check "$HOST"
kui session host shop addons/kit/samples/shop 127.0.0.1:43982 --visitors \
  --pipe "$KUI_SESSION_DIR/site/policy.json" Viewer
kui session link shop --wss "$HOST"
kui serve addons/kit/samples/shop --mode document --session shop \
  -- --visitors --db "$KUI_SESSION_DIR/visitors.sqlite"
```

In a separate process with the same directory variable set, run the adapter. It reads one line from stdin. Public guest browsing can start while issuer discovery is pending. During a discovery outage a browser launch receives HTTP 503 before claiming the launch. A later request can retry discovery after ten seconds. Existing discovery metadata stays in memory until restart. If your connector is on another machine, set the two origin variables described below in the adapter process **before starting it**. The standard local connector target is `http://127.0.0.1:48296`.

```sh
node experiments/watch-fleet/oidc/portal.mjs < "$KUI_SESSION_DIR/site/portal.json"
```

For the default same-machine setup, open another shell with the same environment and run

```sh
node experiments/watch-fleet/oidc/site.mjs probe "$HOST"
```

`check` compares the generated files with their inputs. `probe` also opens the local WebSocket route and compares the returned host certificate preface with the configured certificate. It sends no visitor credentials and stops before the inner TLS handshake. It does not verify external DNS, public TLS, proof of key possession, provider availability or account mapping. Verify those separately with the full link on a second machine and a disposable sign-in. The probe deliberately uses loopback HTTP and is unavailable with the separate HTTPS connector setup.

For a [locally managed Cloudflare Tunnel](https://developers.cloudflare.com/cloudflare-one/networks/connectors/cloudflare-tunnel/do-more-with-tunnels/local-management/configuration-file/) with a dedicated connector on this machine, use this ingress under the existing tunnel configuration. Replace the example hostname. For a shared connector insert just the hostname rule before the existing catch-all.

```yaml
ingress:
  - hostname: shop.example.org
    service: http://127.0.0.1:48296
  - service: http_status:404
```

Configure a single proxied DNS hostname on the tunnel. Preserve Host and WebSocket upgrades. The trusted reverse proxy must enforce HTTPS and set `X-Forwarded-Proto: https`. Block direct access to the origin except from the connector. Keep the Kui listener private. An HTTP proxy can carry WebSockets without installing a tunnel client on each viewer.

If the connector runs on **another** machine, set `KUI_ORIGIN_DIR` to a protected directory containing `origin.pem` (certificate chain for the public hostname) and `origin.key` and set `KUI_ORIGIN_BIND` to the adapter's private interface address. Use an HTTPS origin target with the matching port. Set the connector's TLS origin server name to the public hostname and require certificate verification. The trial used a short-lived Cloudflare Origin CA certificate for this hop. Browser and native clients verify the public edge certificate separately. Never install the origin CA as a public client trust root.

Check a full sign-in with the printed link. Compare the request reference, issuer and identity before approval. Verify that reconnecting preserves the quote and that an explicit order click is still needed. To stop publication remove or park only this hostname, stop the adapter and stop the host. Revoke the provider client and origin certificate when decommissioning. To withdraw the adapter's approval rights run `kui session revoke-pipe shop` on the host. Restarting the host loses outstanding grants. Replacing the pinned native certificate requires new links and creates a new visitor namespace. Routine edge certificate changes keep the pin and visit unchanged.

### Service operations

- Use a dedicated Unix service account on a trusted single-tenant host. Supervise the runner and adapter separately. Set their working directory to the same immutable release checkout, supply the same absolute `KUI_SESSION_DIR` and use a 0077 umask. Reopen the adapter JSON on every start. Provision identities and host policy once. Do not rerun setup in a restart loop.
- The one-user example trusts both processes with the service directory. For separate accounts, provision offline, grant each service only its own key and configuration and point the adapter identity path at its private directory. The example helper checks the original single-account layout.
- Publish only HTTPS on the dedicated name. Keep ports 43982 and 48296 unreachable from the Internet. Apply traffic limits at ingress. Monitor process exits, connection counts and latency without recording browser URLs or guest credentials. The host requires a persistent writable directory for state. Back up identities, policy and shop data consistently while stopped. Rehearse restoration before using durable data.
- During maintenance remove the public route, stop both processes, preserve the old release and data together, and verify the new pair privately. Changing a provider secret requires updating both private inputs and restarting the adapter. Changing the issuer, subject or adapter identity also requires reprovisioning host policy. A new host certificate requires new trusted links. Verify browser sign-in, a forced reconnect and the existing receipt state before reopening. Never roll back a live order database just to revert a binary.

## Reproduce the two-client test

The automated fixture uses a private HTTPS Keycloak issuer, its production runtime profile and a **development file database**. It uses a generated client secret and fictional accounts. No personal account or production tenant is used. The callback and WSS both go through the public hostname. Only the disposable browser container and the adapter process receive the temporary issuer CA. Keep the issuer local. No HTTP lab override is written on either guest.

Use Docker, OpenSSL 3 or newer on PATH, Node 24 and release binaries. Provision the tunnel as above. For a connector on another machine export the two origin variables in the shell running the test. Use a new private directory and available ports. Stop the standalone portal on 48296 before starting this fixture. Replace the example hostname with the dedicated tunnel hostname.

```sh
export HOST=shop.example.org
cargo build --release --locked --target-dir target -p kui-cli -p kui-watch-fleet --features document-sessions
npm ci --ignore-scripts --prefix experiments/watch-fleet/oidc
docker build -t kui-edge-browser - < experiments/watch-fleet/oidc/Dockerfile.browser
LAB=$(mktemp -d)
python3 -B experiments/watch-fleet/oidc/keycloak.py --port 48293 --callback-port 48296 \
  --gateway-host "$HOST" --config "$LAB/provider.json"
python3 -B experiments/watch-fleet/documents.py --shop --oidc \
  --gateway-host "$HOST" --keycloak-config "$LAB/provider.json"
docker stop kui-demo-48293
rm "$LAB/provider.json"
rmdir "$LAB"
```

For the three-OS run add the existing [remote harness](document-sessions.md) arguments `--ssh-config FILE --ip SERVER_PRIVATE_IPV4 --server-lib-dir DIR --port PORT` to the documents command. Use matching cross-built Linux binaries. The harness uses different visit keys on each client, runs concurrent browser contexts on the controller and cleans up the temporary shop. The automated login driver only accepts the disposable provider configuration.

Networks with DNS proxies may return synthetic benchmarking addresses. The native resolver rejects them. For a controlled trial only, `KUI_PUBLIC_RESOLVE=shop.example.org=PUBLIC_IPV4` supplies one independently resolved A record for that hostname on both clients. Public address filtering, SNI, certificate, ALPN and host pin checks still apply. Chromium and the replay check use their own DNS. Unset the override afterwards.

## Measured trial

Two full release runs reached a real proxied hostname on port 443 through an existing Cloudflare Tunnel. A new independent connector had timed out during registration despite successful network prechecks on macOS and Ubuntu. The working connector verified an Origin CA certificate on the Mac gateway. The adapter used pinned mTLS to the x86-64 Ubuntu host. Alice ran on macOS and Bob ran in an arm64 Ubuntu VM on that Mac. Both native clients used an independently resolved public A record because the lab DNS proxy supplied benchmark addresses. Chromium ran in two isolated contexts in a disposable Linux container alongside the private HTTPS issuer. This exercises the native client library and browser, not OS URL activation or a public identity tenant.

Both runs rejected a cross-visitor launch, repeated launch, cancelled approval, unmapped subject, stale confirmation after account revocation and unfinished consent across host restart. The original visitor could recover the receipt by signing back in. Adapter revocation withdrew approval. Each database contained one order.

In the second run the harness also measured three fresh DOC1 joins per path and client, on the same server before checkout. These are medians in milliseconds from the start of the native connect call through the first decoded document, excluding process startup, rendering and SSH launch. Pinned LAN used the private IPv4 address. The public route includes a round trip out through Cloudflare and a private gateway hop. Profile 2 delays DOC1 and native handoff payloads by 100 ± 35 ms one way at 256 kbps. Browser, TLS and tunnel traffic otherwise use the real network.

| Client | Direct LAN | Public WSS | LAN profile 2 | Public WSS profile 2 |
|---|---:|---:|---:|---:|
| Alice | 47 | 1304 | 320 | 1553 |
| Bob | 66 | 1326 | 312 | 2014 |

Time from starting a native browser request to getting the launch URL ranged from 805 to 1993 ms over six calls in the measured run. Successful approval clicks to browser success took 277, 370 and 553 ms. These measurements exclude the next viewer refresh. They do not isolate WebSocket overhead from geography, gateway latency or the additional handshakes. The largest visible cost is opening new connections. The follow-up below measures reuse.

A local TLS test accepted two independently trusted certificates for the same name and rejected an untrusted replacement and wrong hostname. No live Cloudflare renewal was forced. A separate WebSocket test kept eight viewers connected and drained a two MiB reply to a paused reader through a ninth connection.

## Guest reconnect and browser handoff

A new connection can batch a read-only JSON guest join with admission after TLS. A live document can also carry [browser launch requests](document-auth-pipe.md). Approval and checkout remain separate. A slow queue or connection cut can still delay or interrupt a click.

The viewer keeps separate [rustls session caches](https://docs.rs/rustls/latest/rustls/client/struct.Resumption.html) for HTTPS and pinned visitor TLS in the loaded guest client. A new client starts cold. The visitor server retains up to 64 TLS sessions in memory and issues one ticket per handshake. A server restart loses these tickets. The outer edge has its own policy. Each reconnect still checks the public certificate preface against the approved pin, negotiates TLS, checks the inner peer and protocol, presents the visitor secret, and verifies the binding. A resumed handshake relies on the previously authenticated peer identity. There is no [TLS early data](https://www.rfc-editor.org/rfc/rfc8446.html#section-2.3) or persisted TLS cache. Resumption can save bytes and computation but still requires a handshake round trip. It grants no extra time on a pending approval. The public client allows ten seconds for setup including the upgrade. The host still limits admission to five seconds.

### How to compare

Run the gateway trial above with release binaries. For a public checkout check without the timing loops, append `--skip-timings` to the driver command. The [driver](../experiments/watch-fleet/oidc_lab.py) starts two native [probes](../experiments/watch-fleet/src/document.rs). On each route and profile, each client joins once to warm up, then rotates the order of three modes over three cycles. All three open a fresh connection with the same stored visitor identity.

- `serial` uses a fresh TLS configuration and waits for the binding before sending the join. It reproduces the former ordering on the updated server.
- `cold` uses a fresh TLS configuration and batches the join. This estimates transport startup with a known visitor and a warmed host.
- `resume` reuses the original guest client's TLS caches and batches the join. The probe checks the rustls handshake result. The driver requires guest TLS resumption during the steady-state comparison. Edge resumption is measured independently.

The timer runs from native connect through decoding the first document. It excludes visitor file lookup, process startup, retry backoff, a 350 ms socket retirement pause and painting. A UI reconnect can take longer. There is no simulated loss or delay on handshake records. Profile 2 shapes the application records. Fresh lanes use the same deterministic first jitter sample for both directions in each comparison.

For handoffs each client alternates the order of three pairs under profile 2. `separate` makes a separate pinned browser connection, eligible to reuse the edge TLS cache. `channel` sends a control message on the existing document connection. The probe keeps one document unacknowledged and refreshes its lease before each timed exchange. It measures request to validated native launch URL, excluding the probe, browser, approval and next render. Only the public site runs the full browser flow in this comparison. Do not interpret the handoff result as time to sign in.

### Follow-up measurements

The [raw timings](../experiments/watch-fleet/traces/guest-reuse.csv) cover three release trials with the same three operating systems, public DNS override, Cloudflare Tunnel and disposable HTTPS Keycloak setup described above. Each startup cell shows the median in milliseconds and the observed range for 18 samples, three per client per trial. These are repeated trials on the same network. The first document includes neither browser sign-in nor painting.

| Route and profile | Serial join | Batched cold join | Batched resumed join |
|---|---:|---:|---:|
| LAN 0 | 43 (30–64) | 43 (34–83) | 41 (34–63) |
| Public 0 | 1274 (849–3411) | 693 (583–1389) | 765 (552–1447) |
| LAN 2 | 318 (300–357) | 311 (298–334) | 311 (300–343) |
| Public 2 | 1212 (994–2318) | 1060 (872–1551) | 958 (846–1958) |

The public path saved the most time by sending the guest join without waiting for a separate binding round trip. All 36 public resumed samples reused TLS at both layers, yet the median compared with cold batching was 72 ms slower on profile 0 and 103 ms faster on profile 2. The ranges overlap. Keep the batching optimization. Treat ticket reuse as opportunistic. A TCP connection, HTTPS negotiation, a fresh WebSocket upgrade, the gateway hop, the certificate preface, inner TLS, admission and the first view still separate this route from LAN.

For 16 complete public handoff pairs, median time fell from **901 ms** (704–1816) on a separate connection to **326 ms** (313–707) on the document connection. For 12 LAN pairs the corresponding medians were 181 ms (178–196) and 176 ms (168–185). Both comparisons used profile 2. Reusing a live connection narrowed the gap to LAN but did not remove the public round trip.

Trial one completed browser sign-in, cancellation, stale and cross-visitor rejection, and one checkout. Bob resumed guest TLS after losing account access and still could not confirm an order. Restarting the host discarded the guest TLS session and pending consent. A new full handshake allowed Alice to sign in again and recover the existing receipt.

Trial two stopped during Bob’s second pair. The separate path produced no usable launch URL. That probe collapsed errors into a missing result, so the cause is unknown. The updated probe reports the error category and elapsed time without printing handles. All completed startup samples remain in the table. The trace records the failed attempt with no time and retains its unpaired channel observation. Handshake fields apply only to startup samples. The LAN handoff comparison was added in trial two.

Trial three completed all timed comparisons. Later, Bob received a valid launch URL in 320 ms but the browser automation timed out waiting for the sign-in flow. The idle headless probe also exceeded the eight-second viewer lease. The log does not identify which browser step failed or establish causality. This trial did not complete checkout.

A final public check used `--skip-timings`. Both clients timed out on the first attempt. The lab override still pointed to an address absent from a fresh public DNS answer. After refreshing the override the two-client check passed, including revocation after resumption, host restart, sign-in and exactly one order. This does not isolate DNS as the cause. The trial route was removed and the origin certificate revoked.

Two earlier runs informed the setup and are excluded from the table. Both clients hit the original five-second public dial limit during the first attempt. A subsequent complete trial exposed inconsistent simulator jitter between handoff paths and interleaved measurement output. The matched runs use the revised deadline, equal jitter seeds and one formatted record per sample. These small samples do not estimate timeout rates or sustained performance under contention.

## Document resumption

This follow-up measures how much [keeping the last applied view](document-sessions.md#resuming-a-guest-view) saves after a real socket cut. It compares against the **batched guest join with warm TLS**, so the only wire change in the timed comparison is whether the guest supplies a cursor and how the host answers. The full view remains the fallback.

For a local smoke test, build the debug CLI and fleet probe with document sessions and install the OIDC fixture dependencies as above. Run the following from the repository root.

```sh
python3 -B experiments/watch-fleet/documents.py --debug --shop --oidc --document-resume --samples 2
```

For the release comparison, append `--document-resume --samples 3` to the three-machine gateway command above. Run the checkout checks separately with `--skip-timings`. The comparison does not submit orders. It uses two independent shop visitors, Mac and arm64 Linux, against the x86-64 Linux host, over private IPv4 and the same public tunnel. The lab uses a public IPv4 override and the real TLS and WebSocket handshakes. Profile 2 applies the existing 100 ± 35 ms one-way, 256 kbps simulator to application records only.

Each client edits a quantity and keeps both the old tree and the live response as a reference. It rotates the order of three fresh connections to the same updated basket. For `full` the probe omits the cursor. For `same` it supplies the current revision. For `changed` it uses the previous revision to model a commit whose result never reached the display. The harness deliberately selects the older copy after reading the reference. It does not simulate an actual mid-packet cut. Every result must reconstruct the complete reference tree and revision. An additional untimed reconnect from an older base must return a full root.

The native timer covers connect through receipt, decompression and JSON parsing of the first reply. The 350 ms socket retirement pause, retries, Python tree comparison, native remount and painting are outside the timer. The [trace](../experiments/watch-fleet/traces/document-resume.csv) reports compressed DOC1 reply bytes including the four-byte length and the added cursor bytes in the JSON request. It excludes common request bytes and transport headers. Guest TLS resumption is asserted on every measured connection. Edge TLS resumption is recorded separately.

### Reconnect results

Two release runs completed all 144 timed reconnects. Each cell below is the median in milliseconds for 12 samples, three per client per run. Each triplet shares a client, route, profile, cycle and target revision. All 72 public connections also resumed edge TLS. These measurements use the guest shop in its cart state, with a single quantity edit.

| Route and profile | Full | Unchanged | One edit |
|---|---:|---:|---:|
| LAN 0 | 64 | 28 | 64 |
| LAN 2 | 313 | 208 | 201 |
| Public 0 | 1019 | 739 | 851 |
| Public 2 | 1096 | 875 | 1142 |

The median full reply was 3,524.5 bytes. Unchanged replies took 98 bytes and edited replies 210 bytes. Including the added 32–34 request bytes, the medians were **131 bytes unchanged** and **243 bytes changed**. That saved 96% and 93% of the variable DOC1 traffic respectively. A 256 kbps bottleneck takes about 100 ms to transmit the avoided bytes.

The bandwidth benefit was repeatable. Latency depended on the route. On shaped LAN the edited view arrived sooner in 11 of 12 pairs. On shaped public connections it arrived sooner in 8 of 12, yet the overall edited median was 46 ms slower. The full replies ranged from 849 to 1,624 ms and the edited replies from 771 to 2,090 ms. Connection setup and network variation can dominate this small document. Keeping the existing view on screen does not mean it is already current or authorized.

The separate public checkout run completed with the cursor enabled. The pending sign-in survived an unchanged reconnect. A cursor from before account revocation triggered a full replacement without purchase authority. Host restart also forced a full replacement and new sign-in before receipt recovery. The database contained one order. Native tests cover malformed and stale bases, resuming into ordinary deltas, grant changes, eviction and draft reconciliation. Timings do not include an interactive OS window or measure first paint.

## Limits before wider deployment

- Transport identity does not make a downloaded document safe. Treat the native renderer, resource decoding, local effects, accessibility, origin UI and cross-origin isolation as separate release work. Use matching versions and trusted apps.
- One gateway accepts 12 simultaneous upgraded sockets, including room for browser requests alongside eight viewers and up to two optional [bulk connections](split-transfers.md). The private listener has 16 slots shared with other admission work. The adapter has 32 HTTP connections and 32 pending flows per process. These bounds do not provide tenant quotas or fair admission. Add request and connection limits at ingress, storage budgets, privacy-preserving observability and overload tests. WebSocket messages are binary, uncompressed and bounded at 64 KiB.
- Visitor storage, quotes, account mapping and receipts belong to one host. There is no replicated flow store, distributed revocation or transparent failover. Plan backup, restore, rolling upgrades, credential rotation, logout, audit, data deletion and reconciliation. Test provider outages and signing-key changes. Do not collect real orders or payments.
- WebSocket proxies can drop idle connections. The gateway uses a 30-second upstream idle timeout. Session renewal, retry and pending actions use the existing document client. Dialling anew pays DNS, TLS, an HTTP upgrade, the certificate preface, inner TLS, admission and the first document exchange. Keep an established connection for interactions. No claim of production availability or load capacity follows from two clients.

The design follows the [OAuth security BCP](https://www.rfc-editor.org/rfc/rfc9700.html), [OIDC Core](https://openid.net/specs/openid-connect-core-1_0.html) and [TLS service identity rules](https://www.rfc-editor.org/rfc/rfc9525.html) for this flow. See [Cloudflare WebSockets](https://developers.cloudflare.com/network/websockets/), [origin parameters](https://developers.cloudflare.com/cloudflare-one/networks/connectors/cloudflare-tunnel/configure-tunnels/cloudflared-parameters/origin-parameters/) and [Keycloak TLS](https://www.keycloak.org/server/enabletls) for the infrastructure assumptions.

## Shared guest connection

See the [multiplexing experiment](document-origin.md) for independent document and subscription cursors and browser launches on a live guest connection.

The [retained-estimate trial](retained-scheduling.md) tests repeated transfers and sudden slowdowns. The [native workspace trial](document-workspace.md) measures foreground edits during a competing asset download over the same gateway.
