# Browser sign-in for a guest checkout

Port Roast asks for sign-in for one quote. The host offers methods. The native viewer checks which ones it can run locally. The shop learns the account and checks the grant on confirmation. It never handles a browser URL, provider token or device credential.

## Try Desktop with Keycloak

Use the [release session runner](document-sessions.md#try-it), Node 24, Python and a local Docker engine on macOS or Linux. This creates a disposable [Keycloak](https://www.keycloak.org/getting-started/getting-started-docker) realm with password checks and fixed demo accounts. It uses HTTP only on loopback. Never enter personal credentials. The private provider config contains a confidential client secret. Keep it outside your checkout.

```sh
npm ci --ignore-scripts --prefix experiments/watch-fleet/oidc
LAB=$(mktemp -d)
python3 -B experiments/watch-fleet/oidc/keycloak.py \
  --port 48191 --callback-port 48192 --config "$LAB/provider.json"
python3 -B experiments/watch-fleet/documents.py --shop --oidc --desktop --demo-device \
  --keycloak-config "$LAB/provider.json"
```

1. Choose **Browse as guest** in Desktop. Pick a quantity, choose **Review order**, then **Sign in**.
2. Choose **Continue in browser**. Use **alice-demo** and **fictional-demo** only at the local test issuer. Check the account, site and request reference against your viewer before choosing **Approve sign-in**. You never have to type the reference.
3. Check **Viewer**, the quote and total in Kui. Switch back manually if the OS declines focus. Only **Place demo order** creates a purchase.
4. Select **Sign out**, then **Sign in** and **Use this device as Viewer**. Omit `--demo-device` for browser only. F3 cycles profiles. F4 disconnects the document for three seconds. You can finish browser sign-in during a simulated cut because the browser and adapter still have connectivity. Reconnection never starts a browser.

To test an independently launched app, substitute `--desktop-host` for `--desktop`. The harness prints a guest link and a private session directory. Start a matching local Desktop build with `KUI_SESSION_DIR` set to that directory and open the printed link in it. On macOS you can explicitly target a test build with `open -n -a /path/to/Kui.app --env "KUI_SESSION_DIR=$SESSION" -u "$URL"`. The harness only provisions the endpoints and keeps the services alive. Desktop launches the browser without the harness reading viewer output or calling the handoff CLI. Close the viewer and Desktop. Press Enter to stop the separate host if used. Stop the disposable issuer separately.

```sh
docker stop kui-demo-48191
rm "$LAB/provider.json"
rmdir "$LAB"
```

Closing a tab leaves the request pending. **Reopen browser** keeps the same visible request reference but replaces the launch link and invalidates any unfinished approval from the earlier tab. **Cancel sign-in** invalidates the request at the server. The first valid proof wins. A request expires after five minutes, and a successful grant has its own five-minute lifetime.

## Interaction boundary

The app returns `{interaction="sign-in",scope=operation_id}`. The host attaches a reserved root property before revision comparison. It strips app-supplied values. The viewer consumes this property outside Kit. Other DOC1 encodings and actions are unchanged.

```json
{"kui_interaction":{"kind":"sign-in","id":"0123456789ab","offers":["browser/2","enrolled-device/1","browser-channel/1"]}}
```

The same ID with `kind="complete"` and no offers closes the panel. Absence clears it. Unknown methods provide no controls. A matching enrolled device must have the same server pin. The operator method shows a manual request identifier on sites that allow it. Only current native button events can request local effects while online. This is one interaction kind and a small set of installed methods. Viewers predating the panel lack these controls. Existing `browser/2` viewers ignore the optional channel and use a separate connection.

On delegated sites, Lua still sees `operator/1` in `context.methods` and in `grant.method` for a browser approval. Only the native offers distinguish `browser/1` and `browser/2`. Check the account and scope. The method label alone does not imply that a human operator approved the request.

### Native browser route

Desktop derives `https://HOST/open/HANDLE` from the canonical guest hostname or IPv4 address, always on HTTPS port 443. The document cannot specify a path, target URL, issuer, callback or command. The viewer shows the origin before the gesture. A local command, disconnect, replacement or withdrawal discards any outstanding launch reply. Only a matching server completion within 180 seconds of dispatch can request focus, once. OS dispatch cannot guarantee navigation.

The lab writes `.browser-lab.json` inside its disposable session directory. Its `link` must match the entire canonical guest link including port and certificate pin. Its numeric `port` selects a local adapter on `http://127.0.0.1` above port 1023. Desktop labels this as a local test portal. An unreadable or malformed file hides the Desktop browser method without blocking visits or device approval. A well-formed override for a different link or a port below 1024 leaves the normal same-host HTTPS route in effect. Do not deploy this override to end users.

For a separate HTTPS service, set `desktop` to true in the host policy. Run [portal.mjs](../experiments/watch-fleet/oidc/portal.mjs) on a trusted adapter machine. Supply the single private startup JSON shown in [Lab.start](../experiments/watch-fleet/oidc_lab.py) with `desktop: true`, `lab: false`, an HTTPS issuer and an additional `origin` of `https://HOST`. Close stdin after provisioning. Proxy HTTPS to that service's loopback port, preserve the original Host and register `https://HOST/callback` at the provider. Suppress URL logging on launch and callback routes. The [public gateway trial](public-documents.md) exercises the HTTPS callback and native WSS route together with a private TLS issuer. A certificate pinned by the Kui guest link does not establish browser trust for HTTPS.

### Compatibility

The local two-client run without a configuration uses the native route with a synthetic issuer. It accepts made-up passwords and is only for fixtures. Run `python3 -B experiments/watch-fleet/documents.py --debug --shop --oidc` with matching local debug binaries.

The optional channel uses a DOC1 control request such as `{"Browser":{"serial":1,"code":"0123456789ab"}}` after the first view. The length-prefixed binary response contains `KBL1`, the little-endian u64 serial and either a 64-character lowercase hex handle or no handle for refusal. It does not advance the document revision or acknowledge a view. The native panel matches one outstanding click, drops stale replies on disconnect or method change and waits up to five seconds. A refusal or timeout requires another click. It never silently retries via another method. Only the native host constructs the URL using the approved origin. The handle stays out of the app tree, event payloads and Lua.

The previous supervised comparison remains available with `--shop --oidc --viewer`. It uses the synthetic provider, `browser/1`, a private `--interaction-stdio` connection and a companion invoking `kui session handoff`. A host selects exactly one browser method. The Desktop route requires no ongoing process pipe. A browser/2 site rejects the older handoff protocol.

## Supply a different provider

Use a separate test tenant and a **confidential** client. The operator must control the machine running this lab. Register exactly `http://127.0.0.1:49190/callback` for the example below. The provider must support HTTPS discovery, authorization code with PKCE S256, `client_secret_basic`, signed ID tokens and the `openid` scope. It must permit this loopback callback. A plain OAuth access token does not establish an identity in this adapter.

Create a private mode 0600 JSON file outside the checkout. Replace every example value, including the exact case-sensitive subject issued for this client. The issuer must exactly match the provider metadata. The single mapping in this interactive trial grants the local account Viewer.

```json
{
  "issuer": "https://identity.example.org",
  "client_id": "registered-client",
  "client_secret": "replace-in-private-file",
  "subject": "registered-subject",
  "port": 49190
}
```

```sh
python3 -B experiments/watch-fleet/documents.py --shop --desktop --oidc \
  --oidc-config "$HOME/.config/kui-trial/provider.json"
```

This option suppresses the development issuer and requires an interactive viewer or Desktop. The automation never signs into a configured tenant. Choose a trusted test provider. The browser and adapter must run on the same controller. Do not ship the client secret or adapter private key to guest devices.

## What the pipe carries

1. **Host policy.** `kui session host NAME APP IP:PORT --visitors --pipe POLICY.json Alice Bob` embeds a dedicated adapter certificate, issuer and subject mappings in the host profile. See [the provisioning example](../experiments/watch-fleet/oidc_lab.py). The certificate is an array of DER bytes. Each entry of `subjects` contains a unique `subject` and an allowed `account`. The maximum is eight. Provision the adapter independently with `kui session init` and distribute only its public certificate. A delegated site always disables manual operator approval. Invitations and enrolled devices require explicit `"allow_device":true` in the policy. A missing or revoked adapter cannot switch it to manual mode.
2. **Visitor binding.** With `browser/2` and the optional `browser-channel/1` offer a native click uses the current guest connection. Without that additional offer Desktop opens a separate pinned TLS connection with ALPN `kui-browser/1`. Both paths require the visitor identified by the 32-byte secret and the 12 ASCII hex request ID to match one pending request. The host returns 64 lowercase hex characters encoding a random 32-byte launch handle valid for up to 30 seconds. On the browser GET the adapter claims this handle over the pinned `kui-assert/1` channel using the same length framing as assertions and exactly one JSON field, `launch`. A successful reply contains 64 lowercase hex ticket characters and the 12-character request ID. The host replaces the handle with the ticket atomically. Failure closes the connection. The browser sees the handle and reference. The ticket and guest secret never enter the browser.
3. **Identity.** The [portal](../experiments/watch-fleet/oidc/portal.mjs) uses [openid-client](https://github.com/panva/openid-client) for discovery, PKCE, state, nonce, token exchange and ID-token verification including signature checks. A random HttpOnly SameSite cookie binds the callback to a live flow. The portal checks the local host, POST origin and form token. A successful callback leads to a separate consent page. An explicit approval POST is required. Issuer tokens stay inside the adapter.
4. **Assertion.** The [adapter](../experiments/watch-fleet/oidc/assert.mjs) authenticates to the document server on a separate TLS 1.3 connection with ALPN `kui-assert/1` and mutual leaf pins. A two-byte big-endian length prefixes at most 4096 bytes of JSON with exactly `ticket`, `issuer` and `subject`. One byte reports acceptance or refusal. Transport errors can leave the result uncertain. Check the viewer before retrying. The [native handler](../crates/kui-cli/src/session/visitor/pipe.rs) checks the configured issuer and subject, actor availability, expiry and request state. It consumes the ticket and installs the existing five-minute grant in the same critical section. The adapter cannot pick a scope, send an account name, confirm a purchase or start a document session with its adapter certificate.
5. **Revocation.** `kui session revoke NAME Alice` disables the local account. `kui session revoke-pipe NAME` disables all delegated approvals on this site. Both use persistent markers. The app sees changes on the next action or authorization refresh. A restart forgets tickets and grants while the shop retains the basket and order. Removing access at the external provider alone does not withdraw an already-issued Kui grant. There is no provider logout feed.

The host trusts the adapter to attest the subject. The browser link is transferable during its short lifetime. Keep it private. The comparison on the consent page depends on the user and cannot prove the browser is on the same device. Reopening a valid launch in the same browser profile replaces its earlier flow. The portal keeps up to 32 flows in memory for five minutes. The controller hosts the test adapter and browser contexts and provides no isolation from its own administrator. The protocol remains experimental.

## Reproduce and interpret the measurements

Install Chrome or set `KUI_CHROMIUM` and build the [fleet probe and matching Linux binaries](document-sessions.md#reproduce-the-measurements). Use the disposable realm above, with its callback port free. The automated driver accepts only the disposable Keycloak configuration or the original synthetic issuer. An arbitrary HTTPS provider requires interactive login.

```sh
python3 -B experiments/watch-fleet/documents.py --shop --oidc \
  --keycloak-config "$LAB/provider.json" \
  --ssh-config /path/to/ssh.conf --ip 192.168.1.20 --dns shop.lan --bob-ip \
  --server-lib-dir /path/to/private/linux/libraries
```

Two release runs used an x86-64 Ubuntu host, Alice on macOS with multicast DNS and Bob on arm64 Ubuntu using IPv4. Bob's VM runs on the Mac. Profile 2 applies 100 ± 35 ms one way and 256 kbps to DOC1 and the guest launch exchange. The clients used their own visitor stores. The driver opened their links in separate Chrome contexts on the Mac. Both site aliases appeared on the confirmation page. Keycloak and the adapter ran on the Mac. Browser redirects, TLS setup, the adapter's connection to Ubuntu and Bob's SSH hop used ordinary networking.

| Measured interval | Alice | Bob |
|---|---:|---:|
| Client process to launch URL, eight Alice and six Bob calls | 191–279 ms | 253–289 ms |
| First journey to the consent page in each run, including launch and automated password entry | 680 / 1229 ms | 644 / 1000 ms |
| First successful approval click to browser success in each run | 77 / 73 ms | 59 / 60 ms |

Bob cancelled his first request, so his first successful approval came on a later request. These small samples exclude human decision time, viewer refresh and purchase confirmation. Both runs rejected cross-visitor launch, old handoff, replay, cancellation, unmapped identity, stale confirmations and a consent outstanding across server restart. The test exercised both orders of competing device and browser approvals, account and adapter revocation and a single SQLite purchase.

A separate macOS release preview received the pinned DNS link through an OS URL event targeted at the temporary app. It preserved the installed handler. The native viewer opened Safari. Keycloak validated the demo password and the adapter checked the signed subject. During a three-second document cut, Safari showed approval while Kui still showed offline. Reconnecting restored the same $44 quote and required separate purchase confirmation. A second login returned focus to Kui from Safari. No production tenant, public HTTPS reverse proxy, Windows or Linux GUI was used.

Desktop, identity and protocol reviews caught a late launch after local cancellation, a malformed override blocking unrelated visits, a site alias mismatch and incomplete privacy checks. Re-review covered the fixes and the automation now limits navigation to the configured local endpoints and checks the subject and issuer stay out of the shop document.
