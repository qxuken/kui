# Nightshift · chat prototype

Can a native viewer insert a complete message card offline, then reconcile
it with a million-message history using only a document and data updates?

Run this from the repository root to build and launch the release demo.

```sh
python3 scripts/compare-remote.py --chat
```

The simulator starts at 350 ± 35 ms each way and 256 kbps. Add `--stats`
to log response times and compressed document sizes. Close the viewer to
stop the demo server and discard the session.

## Try it

1. Click **Halfway** or enter `327680` in **Message ID**. Scroll, then
   resize the window. The sidebar shows cached messages and drawn cards.
   The scrollbar covers adjacent loaded pages. Use IDs for long jumps.
2. Click **Latest** and press **F4** or **Ctrl+4** for a 12-second outage.
   Send two messages, then click a heart on an earlier message. Watch the
   cards, count and outbox as the connection returns. Cached pages still
   work offline. A jump outside the cache waits for the network.
3. Send `/reject` to try **Edit** and **Discard** on a rejected card.
4. **F3** or **Ctrl+3** cycles link profiles. **F1** and **F2** adjust delay.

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
  and holds new posts, reactions and send receipts in memory. It supplies
  the card header and body as a document with four field bindings.
* The [installed viewer](../../../../crates/kui-cli/src/remote/document/timeline.lua)
  measures wrapped text locally. It retains up to six pages of 64 messages
  plus local posts and builds cards within 220 px of the visible area.
  Queued and confirmed messages share a template and stable operation ID.
* The viewer requests pages, sends text and assigns reaction state.
  Replaying an accepted send returns its original message. Repeating a
  reaction assignment leaves the same count. No Lua source or bytecode
  travels over the wire.

In a release run the initial document took 2,762 bytes, a page around
#500,000 took 2,019 bytes and reacting to a newly posted paragraph took
286 bytes. These are individual compressed server replies including their
length prefixes. The example text is repetitive and compresses well.

The experiment uses one viewer, one room and a trusted loopback connection
without authentication or encryption. Restarting the server resets the room.
The viewer handles one operation at a time, prioritizing queued changes over
page fetches. A large outbox can delay an uncached jump. The component knows
about messages and reactions, so a new interaction still requires installed
viewer support.
