# Nightshift · chat prototype

Can a native viewer switch between cached collections, edit existing
rows and preserve drafts without knowing what a channel is?

Run this from the repository root to build and launch the release demo.

```sh
python3 scripts/compare-remote.py --chat
```

The simulator starts at 350 ± 35 ms each way and 256 kbps. Add `--stats`
to log response times and compressed document sizes. Close the viewer to
stop the demo server and discard the session.

## Try it

1. Wait for dots beside **# print** and **Print proofs**. Keep a draft in
   **# studio**. Press **F4** or **Ctrl+4** and switch to **# print**.
   Type a different draft, click **Edit** on a received message and **Save**.
   The original print draft returns. Check the edited row after reconnect.
2. Click **Thread** on studio message #999998 and **Back** to return.
   Try **Orbit** to switch to **# general**. An arrow means the destination
   needs a fetch. **# launch** starts cold so you can see the offline gap.
3. In **# studio**, click **Halfway** or enter `327680` in **Message ID**. Scroll, then
   resize the window. The sidebar shows cached messages and drawn cards.
   The scrollbar covers adjacent loaded pages. Use IDs for long jumps.
4. Click **Latest** and press **F4** or **Ctrl+4** for a 12-second outage.
   Send two messages, then click a heart on an earlier message. Watch the
   cards, count and outbox as the connection returns. Cached pages still
   work offline. A jump outside the cache waits for the network.
5. Send `/reject` to try **Edit** and **Discard** on a rejected card.
6. **F3** or **Ctrl+3** cycles link profiles. **F1** and **F2** adjust delay.

## Recover after quitting the viewer

The default queue lives in memory. To test a viewer restart, run the server
separately after building the release CLI.

```sh
target/release/kui serve addons/kit/samples/chat --mode document --listen 127.0.0.1:7891
```

In another terminal, create a private scratch directory once.

```sh
OUTBOX=$(mktemp -d)
target/release/kui connect 127.0.0.1:7891 --mode document --latency 350 --jitter 35 --kbps 256 --offline 12000 --outbox-dir "$OUTBOX"
```

Disconnect, send something and quit before reconnecting. Repeat just the
`connect` command with the same directory and running server. Pending
operations and rejected cards use a plaintext JSON file scoped to the
port and server session. The viewer removes it when both lists empty.
Unsubmitted composer text stays in memory.

## What crosses the socket

* The [server](main.lua) generates the original million messages by ID
  and holds new posts, reactions and send receipts in memory. The
  [view](view.lua) describes the whole window and the item template.
* The [installed collection viewer](../../../../crates/kui-cli/src/remote/document/collection.lua)
  measures wrapped text locally. It retains up to six pages of 64 messages
  per source plus local inserts and builds cards within 220 px of the visible area.
  Queued and confirmed rows share a template and stable operation ID.
* The server maps a message to flat fields. The viewer appends form values,
  assigns booleans or versioned text, and requests pages. Replaying an accepted append returns
  the same row. Assigning the same flag twice leaves the count unchanged.
  The wire carries neither Lua source nor bytecode.

Run `python3 scripts/compare-remote.py --checklist` to try a different
[server app](../checklist/main.lua) with the same viewer binary. Both use
the same [document and operations](../../../../crates/kui-document/README.md#collection-experiment).

In one release run the directory, layout and first studio page took
6,834 bytes compressed. Three background pages added 2,994 bytes.
The offline edit received a 306-byte confirmation. See the
[experiment notes](../../../../docs/remote-collections.md) for the local
switching probe and research links.

The two servers are logical workspaces on one trusted loopback process.
Five channels and three linked threads share one viewer. The demo allows
editing anyone’s message and keeps the original attribution. This is a
test permission. A real host would authorize edits per user and record
the editor. The connection has no authentication or encryption. The
archive is synthetic, and the process keeps changes and receipts in memory.
A restart resets the session. Cached pages and unsent drafts live in the
viewer window. Only the optional outbox survives a viewer restart.
