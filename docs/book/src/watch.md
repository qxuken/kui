# Follow a changing value over a local connection

Suppose a dashboard shows a queue depth. If the depth changes from 8 to 11 to 4 while you resize the window, you probably want to see 4. If instead you need to bill for every job, skipping two events would be a serious bug. A **watch** answers the first question. It carries the latest value that its reader can use.

This chapter is an **experimental desktop lab** in the prototype checkout. It uses a private Lua module in a specially built runner. Run both ends on the same host with the same build. It is designed for trusted local apps. Keep real credentials and sensitive data out of the lab.

## Compare independent watches

From the repository root on macOS or Linux, build the optional runner and launch the lab.

```sh
cargo build --locked --release -p kui-cli --features watch-preview --target-dir target
target/release/kui run experiments/watch-mux --no-rename --size 1024x870
```

Watch lab runs the publisher and viewer in one app over real loopback TCP with mutual TLS. It creates a temporary client identity and enrolls its public certificate locally. The publisher grants each watch access to one source. There is no sign-in service.

Use Tab to move between controls and Enter to activate one. With keyboard focus on Stop 3, press Enter twice to stop and reopen that row.

Start with the session count at the top. It counts connections the server has admitted since launch. It stays at one when you reopen a single row.

1. **Slow and resume.** Row 2 starts slow. It waits 1.2 seconds before asking for another value. Watch its age grow while other sample numbers advance. Choose Resume 2. The next value can skip obsolete samples.
2. **Stop and revoke.** Stop 3 clears the sample. Open 3 requests a new read. Revoke 4 removes its grant until relaunch. The dashboard also controls the publisher, so it can hide the value before denial arrives.
3. **Drop connection.** All active rows share a socket. The drop clears their samples when they detect the loss. Wait for reconnect. The count increases, surviving rows get fresh snapshots, and the revoked row stays empty.
4. **End session.** This ends local access and stops the demo. Relaunch for a fresh identity. The lab also ends after 15 minutes.

Delay measures the last sample's trip to the app. Age measures time since that sample was created. A fast delivery can get very old while the reader waits.

## Read one value yourself

Create a scratch directory, copy the preview's Lua lifecycle helper and opt in with an empty marker. This exercise uses a POSIX shell. Keep the directory path in the same shell for the launch command.

```sh
lab=$(mktemp -d)
cp experiments/pulse/session.lua "$lab/session.lua"
touch "$lab/.kui-network-watch"
```

Save this entire listing as `main.lua` inside that directory. The script reads one synthetic value and exits. The app decides the meaning of the bytes. The enrollment specifies a public certificate, an authorized source number and an expiry time.

```lua
local net = assert(kui.__watch, "build the preview and check the marker")
local Session = require("session")

function init()
  local identity = net.identity()
  local deadline = net.now() + 30000
  local grant = {
    secret = kui.base64.encode(kui.crypto.random(32), {url=true}),
    scope = {
      issuer="lab", dataset="queue", epoch="demo",
      meaning="depth@1", recipient="meter", ["until"]=deadline
    }
  }
  local peer = {
    der=identity:certificate(), sources={1}, until_ms=deadline
  }
  local server, pubs, addr, cert =
    net.listen_authenticated({grant}, 0, {peer})
  local pool = identity:pool(addr, cert, 0)
  pubs[1]:publish("4")

  local function open(options, der)
    assert(der == cert)
    return pool:open(options)
  end
  local reader = Session.new({now=net.now, open=open}, {
    allow=true, link=0, grant=grant, addr=addr, der=cert
  }, function(bytes)
    return assert(tonumber(bytes))
  end)

  local timer = kui.timer.every(100, function()
    kui.dispatch({kind="clock"})
  end)
  return {server=server, pubs=pubs, pool=pool, reader=reader, timer=timer}
end

function update(msg)
  if msg.kind == "clock" then model.pubs[1]:publish("4") end
  local reader = model.reader
  reader.update(msg)
  local depth = reader.check()
  if depth ~= nil then
    print("Queue depth " .. depth)
    reader.close()
    model.timer:cancel()
    model.server:shutdown()
    kui.exit(0)
  elseif not reader.socket and not reader.retry then
    error("Watch ended with " .. reader.status)
  end
end

function view()
  return column{}
end
```

Run the example from the repository root.

```sh
target/release/kui run "$lab" --headless --no-rename
```

Expect `Queue depth 4`. Keep the server, publishers and pool alive while reading. The timer refreshes the synthetic source and lets the helper enforce deadlines and schedule retries during silence. The source must resample successfully at least once inside each two-second freshness window for a longer-lived watch. An identical sample renews freshness without creating a revision.

Here the app owns both endpoints and explicitly approves its own synthetic read with `allow=true`. For independent apps you would first need a trusted way to enroll the right certificate, convey the grant privately and obtain consent. The marker enables the module. It provides no isolation from other trusted Lua code in that app.

## Try separate machines

An uptime deadline from your laptop has no meaning on another computer. The separate headless experiment in `experiments/watch-fleet/README.md` gives the issuer ownership of expiry. It sends the time left, and each reader starts its own countdown before connecting. You can first run all three roles locally, then try two Linux guests on a trusted LAN. The check rotates a client key, restarts the issuer twice and verifies that ending Alice’s access leaves Bob’s watch live. The desktop example above stays on loopback.

The follow-up in `experiments/watch-fleet/ROTATION.md` lets a device enroll from an invitation and renew its watch key automatically. Try watching the counters while the issuer changes keys. Alice’s reader waits for both replacement values to catch up before switching. In the separate local `--restart` check with `KUI_LAB_SLOW_DISK=1`, the publisher exits while the readers stay alive. You should see a gap before fresh values arrive. The stable registrar pin lets an offline device learn the current issuer even after several rotations.

What if that registrar key must change too? After building the fleet host, try `python3 -B experiments/watch-fleet/recover.py --link 2 --faults`. Alice keeps reading through a planned change. Emergency recovery clears the old readings. Bob had already enrolled before going offline. He learns the replacement keys from a separately pinned witness. The drill assumes the host and witness remain trusted. Later the controller rolls back a revocation. See which cases the server catches and which require Bob’s saved observation. After a reader refuses an older checkpoint, restore matching current files and restart that reader. The deliberate witness outage includes an expected registry error before the harness restarts it. Look for the final PASS. See `experiments/watch-fleet/RECOVERY.md` for the limits.

The full comparison, limits and fault checks are in `experiments/watch-mux/README.md` in this checkout. Read `docs/watch-protocol.md` for details on authority, failure and scheduling. For local UI without a network, return to [Kit and the runner](runner.md).

## Keep an offline draft

A watch may skip an intermediate value. Treat an incoming revision as a
reason to pull changes. Keep a draft and its operation ID together in
SQLite before sending. Only an application receipt can settle that ID.

The [local replica experiment](https://github.com/qxuken/kui/blob/main/docs/local-replicas.md)
uses the authenticated document origin and a separate named request
export. It requires matching session-enabled builds. The local watch
above keeps its read-only contract. From the repository root on macOS
or Linux, try the two-increment example.

```sh
cargo build --locked --target-dir target -p kui-cli -p kui-watch-fleet --features document-sessions
target/debug/kui run experiments/replica --headless -- --checks
python3 -B experiments/watch-fleet/replicas.py --debug --link 2
```

The host commits both increments. The client ignores a reply, restarts
and sends both IDs again. The expected count is still two.
