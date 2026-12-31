# Pulse · a local live read preview

Watch a log grow or a build artifact change size. The native viewer draws the last 40 received size changes. A separate headless Kui process samples file metadata four times per second. **The watched file’s contents are never read by Pulse.** The demo uses a simulated rotating log when no file is selected.

## Try it

Build from the repository root. The preview is an opt-in feature. It has been exercised on macOS. Linux has a clock implementation but has not been validated.

```sh
cargo build --locked --release -p kui-cli --features watch-preview --target-dir target
target/release/kui run experiments/pulse --size 760x740
```

Choose a file or drop one onto the window, then press **Watch size**. You can also pass a path after `--`. Choosing a new path retires the current watch and asks for fresh approval. The publisher follows the path, including replacement files and symlinks. If it observes the file missing, it withdraws the watch. There is no persistent authorization.

* **B / KiB / MiB** changes the local display without a network request.
* **Link** cycles local, home and poor conditions and resets the history. Poor simulates 100 ± 35 ms each way and 256 kbps per direction on each connection.
* **Cut link** clears the graph, closes both sockets and attempts a fresh read after three seconds. Unit choice survives.
* **Stop** cancels retry, clears the graph and ends the publisher. A dead publisher requires another explicit start. Access ends after 15 minutes.

No Python process or staged workspace is needed to run the app. For a repeatable file change, use a scratch file. Run the first command and press Watch size, then run the second command from another terminal in the same directory.

```sh
touch target/pulse-example.log && target/release/kui run experiments/pulse -- target/pulse-example.log
printf 'one more line\n' >> target/pulse-example.log
```

## What is being tested

The [native module](../../crates/kui-cli/src/modules/watch.rs) is private to main Lua states with a `.kui-network-watch` marker and a preview build. The marker enables APIs for trusted code. It provides no sandbox. The UI and the publisher both have the privileges of the local user. The normal runner build omits the preview. The example uses local TLS over loopback, with no external discovery, HTTP service or remotely loaded code.

[The app](main.lua) passes the file path over a child input pipe after approval. The child returns a private endpoint, ephemeral certificate and per-session grant via its output pipe. Keep these out of logs. The data stream carries one MessagePack integer for each distinct size. The source samples even while the connection is down. Changes between observations can disappear. A peak is the maximum of the 40 retained observations, not an accounting record.

The host uses [a small session module](session.lua) to obtain fresh credit after accepting a replacement. Its application callback receives bytes, the previous managed value and an ordinal. It validates the application profile and computes the next managed value locally. The callback must be short and synchronous. An exception clears the managed state. The native transport does not interpret file names, bars, chart history or units.

The wire starts each record with `KW02`, a big-endian 32-bit length and one positional MessagePack record. The first credit includes an exact scope, expiry and random bearer credential. Each TLS connection is for one binding and one role. The host supplies generation and registration numbers for local dispatch. Unsupported versions stop the binding. This private same-build format has no version negotiation.

* The data socket permits one outstanding ticket. A replacement has an increasing publication ordinal and up to 131,008 opaque bytes. Confirming an unchanged ordinal consumes a ticket too. An identical successful sample refreshes source freshness without generating a new ordinal.
* The optional control socket checks the same permission independently. A denial or withdrawal takes precedence over queued data, even if no more data credit is available. A control response never renews the data lease. Either socket failing ends the current binding.
* The publisher checks source freshness against two seconds. The viewer checks the earlier of the grant deadline and five seconds from requesting data on a sleep-inclusive clock. Both clocks refer to the same host. A silent partition cannot promise instant withdrawal. A stalled UI can display an old frame until it runs again. The preview cannot erase screenshots or data retained by an app.
* The trial allows up to eight grants per publisher and 32 concurrent connection handlers to allow for turnover. Each active viewer normally uses two TLS connections and two threads on each side. No internet-facing deployment, untrusted peers, large fan-out or arbitrary resource guarantees are implied.

## Verify

```sh
cargo test --locked --release -p kui-cli --features watch-preview --bin kui modules::watch
python3 -B experiments/pulse/pulse_test.py
```

[The Rust tests](../../crates/kui-cli/src/modules/watch/tests.rs) cover malformed and oversized frames, grant consistency, retirement races, mismatched meaning and withholding credit during revocation. [The native test](pulse_test.py) uses a temporary file and a real child process. It checks zero, growth, truncation, unchanged confirmations, selection handoff, cancellation, child death, restart and deletion. It injects a drop event and exercises picker cancellation headlessly. Desktop picker confirmation and physical file drops still need human testing.
