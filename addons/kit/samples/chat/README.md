# Nightshift · chat prototype

The [bounded receipt demo](../../../../docs/remote-receipts.md) retains 64 decisions by default. Use `KUI_RECEIPT_LIMIT=0` for immediate expiry and `--rollback` to toggle a stale database with Ctrl+7. Keep the ledger’s `.witness` file with the live service.

## Two writers on one server

From the repository root, launch two release viewers with independent links.

```sh
python3 scripts/compare-remote.py --chat --pair --offline 25000 --stats
```

Alice and Bob share the same archive. Each starts at 350 ± 35 ms each way
and 256 kbps. Only the focused window responds to simulator shortcuts.
Use **Ctrl+4** and **Ctrl+6** if the OS captures function keys.

1. **Concurrent edits.** In both windows, click **Edit** on #1000000 in
   **# studio**. Type different text in each before saving. Press **F4**
   in Alice, then save in both windows. Bob commits r1 while Alice is
   offline for 25 seconds. On reconnect Alice sees Bob's text and her
   attempted edit together. Choose **Review** to revise her draft against
   the current row, then save. Both windows should show r2. Choose
   **Keep theirs** instead to discard the attempted edit.
2. **Lost acknowledgment.** Press **F6** in Alice before saving an edit
   on a fresh row, such as #999999. The viewer drops the next accepted
   write receipt and disconnects. Wait until Bob sees Alice's r1, then
   edit that row in Bob and save before Alice returns. Alice should show
   **Recovered · accepted #999999 · r1** and Bob's r2 on the card.
3. **Different subscriptions.** Switch Alice to **# print** while Bob
   edits in **# studio**. Return to studio. The cached view opens
   immediately and catches up. Try a heart from each viewer. They share
   the total and keep separate selections.

Close both viewers to stop the server. Use `--chat` alone for one larger
window with a 12-second outage. Add `--stats` for timing and wire sizes.

## Other things to try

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
4. Click **Latest** and press **F4** or **Ctrl+4** to go offline.
   Send two messages, then click a heart on an earlier message. Watch the
   cards, count and outbox as the connection returns. Cached pages still
   work offline. A jump outside the cache waits for the network.
5. Send `/reject` to try **Edit** and **Discard** on a rejected card.
6. **F3** or **Ctrl+3** cycles link profiles. **F1** and **F2** adjust delay.

## Recover after quitting the viewer

The launcher creates a temporary journal and per-client outboxes. Add
`--ledger target/operations-chat.sqlite` to keep them across launches.
Press **Ctrl+6** before sending, then **Ctrl+7** after Bob sees the post.
The host restarts on the same journal. Alice should recover the receipt
with one copy of her post. Try the same with a pending offline append.
See [shared operation IDs](../../../../docs/remote-operations.md).

For the older in-memory host and a manually configured outbox, run the
server separately after building the release CLI.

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
port, client name and server session. The viewer removes it when both lists empty.
Unsubmitted composer text stays in memory.

## What crosses the socket

* The [server](main.lua) generates the original million messages by ID
  and replays posts, edits, reactions and receipts from the journal. The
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

See the [experiment notes](../../../../docs/remote-collections.md) for
the recovery tests, local switching probe and research links.

The two workspaces share one trusted loopback process. The demo allows
editing anyone's message. A card keeps its original author and shows the
last editor with its revision. Client names are self-declared. The connection
has no authentication or encryption. The archive is synthetic. Cached pages and composer drafts live in the viewer.
The launcher stores pending writes and failed cards in plaintext by
journal ID and client name. A new journal has a different ID.
