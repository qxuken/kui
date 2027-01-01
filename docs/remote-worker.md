# What does isolating a guest cost?

The [release shop](../addons/kit/samples/shop/README.md#fly-inside-the-shop)
now runs a packed Solar Shift in a child process. The dominant cost for
input was waiting for the next viewer frame. Keep the process boundary.
The [design draft](remote-design.md) measures early dispatch, split delivery and a standalone Wasm guest. The numbers below describe the earlier polling baseline.

```sh
python3 scripts/compare-remote.py --shop --transport --stats
# Compare the previous in-process trusted mode
python3 scripts/compare-remote.py --shop --inline-guest --transport --stats
```

## What to try

* Start the game, click to launch, expand, then press Ctrl+7. The new
  shop attaches to a viewer that still owns the running child.
* Allow saves for a flight. Click **Revoke saves** after a crystal. The
  game can still show its in-memory best. Stop and allow saves again to
  see the last persisted score. In a scratch run the score went from
  one to two across revocation and a shop restart. Relaunch read one.
* Click **Hang** and switch to Shell. A watchdog kills the spinning
  child after 500 ms without a frame reply. The viewer stayed live and
  displayed Shell. **Restart** returns to permission review.
* Click **Heap limit**. An attempted 32 MiB allocation exceeded the
  24 MiB Lua budget. The child exited and the viewer offered restart.
  Neither fault requires restarting the viewer or the server.

## Local boundary

The [viewer](../crates/kui-cli/src/remote/document/surface.rs) checks the
manifest and pins the pack before approval. The [supervisor](../crates/kui-cli/src/remote/document/worker.rs)
starts the same executable with a private command and an empty environment.
Only the approved pack crosses the local pipe at startup. No executable
content travels over the shop connection. The server sees the same slot ID.

Read-only assets inside a pack are intrinsic. Solar Shift no longer asks
for `assets.images`. We accept that spelling in old manifests for
compatibility. The implemented loader handles bundled PNGs. External
files or URLs get no API here. Future access needs a scoped grant.
The viewer owns the save path and gives the child an initial value if
approved. It checks the grant before applying each write, including
replies already in flight at revocation. Revoking access cannot erase
bytes the guest has learned. Stop and failure discard the grant.

The [guest adapter](../crates/kui-cli/src/remote/document/worker-guest.lua)
handles a small subset of the Lua UI with one interactive canvas. It emits
rows, columns, text, drawing commands and changed pixels. The
[viewer adapter](../crates/kui-cli/src/remote/document/worker-client.lua)
reuses static layers, maps image handles and builds the native view.
One frame may be outstanding. The previous view stays visible until
the reply arrives. Pointer motion coalesces and clicks are buffered
within a bound. The viewer never waits for a child reply on its UI thread.
Save reads and writes remain synchronous in the viewer.

**Use trusted local code only.** This demonstrates process failure
containment. The child runs under the same OS account, with no OS sandbox.
The Lua heap cap excludes native allocations. A 2 MiB frame limit, bounded
tree and private image handles do not fully validate adversarial rendering
cost or memory use. The control surface is inside the page. Explicit local
directory mappings and the inline comparison run inside the viewer.

## Measuring input and rendering

```sh
export CARGO_TARGET_DIR="$PWD/target"
cargo build --locked --release -p kui-cli
target/release/kui pack examples/lua/apps/solar-shift --format kui --out target/worker-demo
target/release/kui __surface-bench target/worker-demo/solar-shift-0.1.0.kui
uv run --script scripts/bench-shop-path.py
```

The private surface benchmark runs both modes, including trusted inline
execution. Use only the local example. It drives a moving pointer through
the native headless UI at 1060 × 730, warms up for half a second and
measures three seconds per case. It checks the flight is still active.
Each sample starts at pointer injection. The end is the first completed
viewer draw output built with that sample. UI time includes pointer dispatch,
layout and building output. Worker turnaround includes the pipe, scheduling,
game update and encoding through receipt on the I/O thread. Those stages
overlap. These figures exclude GPU presentation, input hardware, the rest
of the shop and network latency.

Three release runs on this Mac. Each value below is the median of the
three runs' corresponding statistics, in milliseconds. The final runs
produced one result per sampling interval after warmup (360 at 120 Hz
and 180 at 60 Hz). A separate earlier run missed seven of 360 worker
results at 120 Hz, so this is sensitive to scheduling.

| Mode | UI median | Worker turnaround median | Input to output median | Input to output p95 |
| --- | ---: | ---: | ---: | ---: |
| Inline 120 Hz | 0.186 | — | 0.186 | 0.231 |
| Worker 120 Hz | 0.250 | 0.133 | 8.558 | 10.084 |
| Inline 60 Hz | 0.226 | — | 0.226 | 0.305 |
| Worker 60 Hz | 0.266 | 0.143 | 16.917 | 20.204 |

The extra UI work was 0.064 ms at 120 Hz and 0.040 ms at 60 Hz.
The input penalty was 8.37 ms and 16.69 ms respectively. A median
reply contained 5,251 bytes, about 0.63 MB/s of local traffic at 120 Hz.
The viewer polls during view construction. Submitting input earlier and
consuming completed work just before composing could reduce the one-frame
delay. A blocking wait would couple viewer responsiveness to guest health.

## Does QUIC help this shop?

The [path benchmark](../scripts/bench-shop-path.py) runs an actual release
shop with the [aioquic and TLS adapters](../scripts/shop-path.py) on loopback.
It alternates transport order, discards two warmups per path and makes 30
fresh connections per transport with 10 sequential echoes per connection.
The first usable document includes connection setup. Asset timing starts
after the document and includes four serial requests and digest checks.
These historical values are upper median / p95 in milliseconds, without
simulated record delay. The original harness chose the higher middle
observation for even sample counts. The current harness averages the two.

| Operation | QUIC, one stream | TCP + TLS 1.3 |
| --- | ---: | ---: |
| Connect | 2.480 / 8.602 | 1.270 / 2.090 |
| First usable document | 52.604 / 56.706 | 52.820 / 67.727 |
| Four asset chunks | 18.668 / 19.980 | 19.166 / 22.066 |
| Warm probe echo | 4.979 / 5.688 | 4.984 / 5.567 |

The current shop gains little. These numbers include Python implementation
cost and host polling. They cannot predict Internet handshake times. The
usual shop simulator shapes application records outside the encrypted hop.

A second, synthetic experiment uses the same QUIC library. Delay delivery
by 20 ms each way, send 8 KiB of bulk data, then send a one-byte response
about 1 ms later. Measure from sending the small response until the client
can read it. For the loss cases discard the first large datagram at the
client. Each cell covers 15 fresh connections. The p95 is the maximum
at this sample size.

| Small reply, median / p95 ms | Shared stream | Separate streams |
| --- | ---: | ---: |
| Clean | 29.783 / 33.095 | 20.523 / 30.564 |
| One lost bulk datagram | 63.525 / 72.487 | 20.524 / 27.577 |

The small reply arrived **43 ms sooner** under this particular loss.
Both columns use QUIC. No comparable TCP packet loss was injected.
The result demonstrates [independent stream ordering](https://www.rfc-editor.org/rfc/rfc9000.html#section-2.2)
within a connection. Streams still share available bandwidth. The shop
itself currently sends everything on one ordered stream.

Keep TCP + TLS fallback. Separate asset delivery from interactive messages
in the application protocol first. Test a second QUIC stream and a second
TCP connection against the same workload. Preserve durable operation IDs
and receipts on both paths. A network change should never restart a game.
