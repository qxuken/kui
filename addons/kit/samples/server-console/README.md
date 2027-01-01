# Harbor server console prototype

Can a setting respond instantly while the operator can still tell what the
server actually applied? Harbor runs a Lua file monitor in `kui serve` and
displays its console in the installed native document viewer.

From the repository root, launch a private temporary workspace and a release viewer.

```sh
python3 scripts/compare-remote.py --console
```

The launcher simulates 350 ± 35 ms of delay each way, 256 kbit/s and a
12-second outage on F4. Pass `--stats` for record sizes, or override the
defaults with flags such as `--latency 700 --kbps 128 --offline 20000`.
Close the window to stop the demo and clean up the scratch files.

## Try it

1. Open **config** and **monitor.toml**. The preview shows what the host wrote.
   Watch the activity log as the monitor reads batches of files.
2. Switch **Auto scan** off. The switch moves immediately. The green
   **On server** summary, log and file preview change on confirmation.
   Use **Scan now** while paused to run a single batch.
3. Press **F5** and switch it back on. In Confirmed mode the control waits
   for the host. The title shows the mode. Press F5 again for prediction.
4. Select **8** files per scan. The host rejects this value, leaves the
   revision unchanged and returns the control to its accepted value.
   Try several choices quickly to see the last pending choice win.
5. Press **F4**. Rename the server, change the interval and set a different
   batch size. Check the draft count and the unchanged preview. The viewer
   reapplies matching drafts on reconnect. File actions and manual scans
   require a connection. F3 cycles the standard network profiles.

Ctrl+3, Ctrl+4 and Ctrl+5 also work. Text input stays local in both modes.
A draft exists only while the viewer runs. A replaced session or conflicting
host edit can discard it with a warning. Several settings commit separately.

## What runs where

- [main.lua](main.lua) owns the timer, validation, configuration and temporary
  files. Each session starts with seven small files. Browsing is read-only.
  The server binds each listed path to an action. The viewer receives the
  action ID, display names and requested preview text.
- [view.lua](view.lua) declares ordinary Kit controls. A value setter with
  `remote_draft = true` opts into offline editing and replay. The viewer
  coalesces unsent values by binding. Commands have no draft binding.
- [Document mode](../../../../crates/kui-document/README.md) sends a full
  snapshot at attach and changes thereafter. The log retains 32 events.
  A steady tick in the release demo took about 440–455 bytes including
  counters and framing, down from roughly 3 KB for a full populated view.
  The viewer still reconstructs the complete document locally.

This is a trusted, single-viewer loopback experiment. It has no authentication,
encryption, durable queue or access to real service management APIs.
